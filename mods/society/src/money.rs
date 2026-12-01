//! Money: balances in cents, and transfers, the only way money moves.
//!
//! Money is never created or destroyed inside the town. What comes from or goes to the wider economy (a
//! wholesaler, a state pension, the revenue of an office serving clients elsewhere) moves to or from the
//! `outside` account, which like the town treasury is [`Sovereign`] and may run a deficit. So the sum of
//! every balance is constant, which tests check.

use crate::Economy;
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use worldsim_base::Refusal;
use worldsim_engine::{Ent, Sim, Time};

/// Money held: by a person, a household, a business, an institution, or a coarse population.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Funds {
    pub cents: i64,
}

/// An account that may go below zero: a government, the wider economy.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, Default)]
pub struct Sovereign;

/// Money moved. `purpose` is a namespaced code (`"society:wage"`), never display text.
#[derive(Serialize, Clone, Debug)]
pub struct Payment {
    pub from: Ent,
    pub to: Ent,
    pub cents: i64,
    pub purpose: String,
    pub at: Time,
}

pub fn balance(sim: &Sim, e: Ent) -> i64 {
    if !sim.is_alive(e) {
        return 0;
    }
    e.view(&sim.world)
        .try_cloned::<&Funds>()
        .map(|f| f.cents)
        .unwrap_or(0)
}

fn sovereign(sim: &Sim, e: Ent) -> bool {
    e.view(&sim.world).has(Sovereign::id())
}

/// What `e` can pay right now.
pub fn available(sim: &Sim, e: Ent) -> i64 {
    if sovereign(sim, e) {
        i64::MAX / 4
    } else {
        balance(sim, e).max(0)
    }
}

fn add(sim: &Sim, e: Ent, cents: i64) {
    let cur = balance(sim, e);
    e.view(&sim.world).set(Funds { cents: cur + cents });
}

/// Moves `cents` from `from` to `to`, all or nothing.
pub fn transfer(
    sim: &mut Sim,
    from: Ent,
    to: Ent,
    cents: i64,
    purpose: &str,
) -> Result<(), Refusal> {
    if cents < 0 {
        return transfer(sim, to, from, -cents, purpose);
    }
    if !sim.is_alive(from) || !sim.is_alive(to) {
        return Err(Refusal::new("society:no_account", "payer or payee is gone"));
    }
    if cents == 0 || from == to {
        return Ok(());
    }
    if available(sim, from) < cents {
        return Err(Refusal::new(
            "society:insufficient_funds",
            format!("{} of {cents} cents", balance(sim, from)),
        ));
    }
    add(sim, from, -cents);
    add(sim, to, cents);
    let at = sim.now();
    sim.emit(Payment {
        from,
        to,
        cents,
        purpose: purpose.to_string(),
        at,
    });
    Ok(())
}

/// Moves as much of `cents` as `from` can pay. Returns the amount moved.
pub fn transfer_upto(sim: &mut Sim, from: Ent, to: Ent, cents: i64, purpose: &str) -> i64 {
    let amount = cents.min(available(sim, from)).max(0);
    match transfer(sim, from, to, amount, purpose) {
        Ok(()) => amount,
        Err(_) => 0,
    }
}

/// `part` of `cents` in thousandths, rounded down: integer shares keep sums exact.
pub fn permille(cents: i64, part: u32) -> i64 {
    (cents as i128 * part as i128 / 1000) as i64
}

/// Splits `total` into `n` integer shares that add up to it exactly.
pub fn split(total: i64, n: usize) -> Vec<i64> {
    if n == 0 {
        return Vec::new();
    }
    let base = total.div_euclid(n as i64);
    let rem = total.rem_euclid(n as i64) as usize;
    (0..n).map(|i| base + i64::from(i < rem)).collect()
}

pub fn outside(sim: &Sim) -> Ent {
    sim.res::<Economy>().outside
}

pub fn treasury(sim: &Sim) -> Ent {
    sim.res::<Economy>().treasury
}

/// Sum of every balance in the world.
pub fn total(sim: &Sim) -> i128 {
    let mut sum = 0i128;
    sim.world
        .each_entity::<&Funds>(|_, f| sum += f.cents as i128);
    sum
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_are_exact() {
        assert_eq!(split(10, 3), vec![4, 3, 3]);
        assert_eq!(split(-10, 3).iter().sum::<i64>(), -10);
        assert_eq!(permille(1999, 500), 999);
    }
}
