//! Bonds formed and broken by what people do together. Every conversation in which two people speak to
//! each other is a contact between them; after it, their relationship is reviewed from both sides.
//! People who have talked often and like each other become friends; two single adults drawn to each
//! other who are close become partners, which the society mod learns as a couple
//! (`household::set_partners`, after which they may move in together); partners whose affection has
//! gone break up and are exes; friends who have fallen out stop being friends.

use crate::convo::ConversationEnded;
use crate::ties::{self, Bond, Tie};
use worldsim_base::{invariant, life};
use worldsim_engine::{Ent, Sim};
use worldsim_society::household;

/// Contacts before people count as friends, and how familiar and fond each must be of the other.
pub const FRIEND_CONTACTS: u32 = 5;
pub const FRIEND_FAMILIARITY: f32 = 0.4;
pub const FRIEND_AFFECTION: f32 = 0.25;
/// Below this affection on either side a friendship is over.
pub const FRIEND_LOST: f32 = 0.1;
/// Contacts, familiarity, affection and (guarded) attraction each side needs before two people pair up.
pub const PARTNER_CONTACTS: u32 = 6;
pub const PARTNER_FAMILIARITY: f32 = 0.45;
pub const PARTNER_AFFECTION: f32 = 0.5;
pub const PARTNER_ATTRACTION: f32 = 0.45;
/// Partners break up when either one's affection for the other falls below this. (Attraction is not
/// required to last: plenty of couples stay together without it.)
pub const BREAKUP_AFFECTION: f32 = 0.0;

pub fn on_conversation_ended(sim: &mut Sim, e: &ConversationEnded) {
    let mut pairs: Vec<(Ent, Ent)> = Vec::new();
    for &(a, b) in &e.exchanged {
        let p = if a < b { (a, b) } else { (b, a) };
        if !pairs.contains(&p)
            && [a, b]
                .iter()
                .all(|x| sim.is_alive(*x) && life::is_person(sim, *x))
        {
            pairs.push(p);
        }
    }
    let now = sim.now();
    for &(a, b) in &pairs {
        for (x, y) in [(a, b), (b, a)] {
            ties::with_tie(sim, x, y, |t| {
                t.contacts = t.contacts.saturating_add(1);
                t.last = now;
            });
        }
        review(sim, a, b);
    }
}

fn has(t: &Tie, b: Bond) -> bool {
    t.bonds.contains(&b)
}

fn romantic(t: &Tie) -> bool {
    t.bonds.iter().any(|b| b.is_romantic())
}

fn family(t: &Tie) -> bool {
    t.bonds.iter().any(|b| b.is_family() && !b.is_romantic())
}

/// Whether `who` is in a couple, as society or their ties know it.
fn taken(sim: &Sim, who: Ent) -> bool {
    !household::partners(sim, who).is_empty()
        || ties::ties(sim, who).is_some_and(|ts| ts.list.iter().any(romantic))
}

fn unbond(sim: &mut Sim, a: Ent, b: Ent, bond: Bond) {
    ties::with_tie(sim, a, b, |t| t.bonds.retain(|x| *x != bond));
    ties::with_tie(sim, b, a, |t| t.bonds.retain(|x| *x != bond.converse()));
}

/// Reviews the relationship between `a` and `b` from both sides and changes their bonds to fit it.
pub fn review(sim: &mut Sim, a: Ent, b: Ent) {
    let (Some(ab), Some(ba)) = (ties::tie(sim, a, b), ties::tie(sim, b, a)) else {
        return;
    };
    let now = sim.now();
    let both = |f: &dyn Fn(&Tie) -> bool| f(&ab) && f(&ba);
    let either = |f: &dyn Fn(&Tie) -> bool| f(&ab) || f(&ba);

    if romantic(&ab) && romantic(&ba) {
        let gone = either(&|t: &Tie| t.affection < BREAKUP_AFFECTION);
        if gone {
            unbond(sim, a, b, Bond::Partner);
            ties::bond(sim, a, b, Bond::Ex);
            household::end_partnership(sim, a, b);
        }
        return;
    }

    if has(&ab, Bond::Friend) && either(&|t: &Tie| t.affection < FRIEND_LOST) {
        unbond(sim, a, b, Bond::Friend);
    } else if !has(&ab, Bond::Friend)
        && !family(&ab)
        && both(&|t: &Tie| {
            t.contacts >= FRIEND_CONTACTS
                && t.familiarity_at(now) >= FRIEND_FAMILIARITY
                && t.affection >= FRIEND_AFFECTION
        })
    {
        ties::bond(sim, a, b, Bond::Friend);
    }

    let may_pair = invariant::check(sim, [a, b]).is_ok()
        && !either(&|t: &Tie| family(t) || has(t, Bond::Ex))
        && !taken(sim, a)
        && !taken(sim, b)
        && ties::attraction(sim, a, b) >= PARTNER_ATTRACTION
        && ties::attraction(sim, b, a) >= PARTNER_ATTRACTION
        && both(&|t: &Tie| {
            t.contacts >= PARTNER_CONTACTS
                && t.familiarity_at(now) >= PARTNER_FAMILIARITY
                && t.affection >= PARTNER_AFFECTION
        });
    if may_pair {
        ties::bond(sim, a, b, Bond::Partner);
        household::set_partners(sim, a, b);
    }
}
