//! Businesses and institutions, shops, prices and the flow of stock.
//!
//! A [`Business`] is an organization entity (not a place) with [`Funds`], premises, opening hours and an
//! owner (`(OwnedBy, owner)` on the business). Its income is what it sells ([`Shop`]), what it bills the
//! wider economy for the work done in it (`revenue_cents_per_hour`: an office, a bus company, a clinic),
//! or a grant (a school funded by the council). Its costs are wages, wholesale stock, and its owner's
//! drawings.
//!
//! Stock is real: every unit on a shop's shelves is an item owned by the business. Each night the shop
//! buys from the wholesale trade (the `outside` account) what it needs to bring each line back to its
//! target, and the delivery arrives as items on the shelf; [`Restocked`] lets the food area take each
//! delivery in (freshness, a best-before date). What has gone off ([`gone_off`], the food area's judgement) is
//! written off before restocking and never sold. Customers buy with [`society:buy`](register): money to
//! the business, ownership and the goods to the buyer. Prices follow demand between a floor above cost
//! and a ceiling at twice the list price.

use crate::clock::{self, Shift};
use crate::household::{self, Household};
use crate::jobs;
use crate::money;
use crate::property;
use flecs_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use std::rc::Rc;
use worldsim_base::agency::{self, ActionDef, ActionRequest, Step};
use worldsim_base::matter::{self, CARRY_LIMIT_MG};
use worldsim_base::{Refusal, carry, life, space};
use worldsim_engine::{Duration, Ent, Sim, Time};

#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Business {
    /// Display only.
    pub name: String,
    #[serde(default)]
    pub premises: Vec<Ent>,
    /// When it is open to the public. Empty: never (an office).
    #[serde(default)]
    pub hours: Vec<Shift>,
    /// What the wider economy pays per hour of work done here.
    #[serde(default)]
    pub revenue_cents_per_hour: i64,
    /// A monthly grant, paid on the first of the month.
    #[serde(default)]
    pub grant: Option<Grant>,
    /// Funds kept back from the owner's weekly drawings.
    #[serde(default)]
    pub reserve_cents: i64,
    /// Share of funds above the reserve the owner draws each week, in thousandths.
    #[serde(default)]
    pub draw_permille: u32,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Grant {
    pub from: Ent,
    pub cents_per_month: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ShopLine {
    pub kind: Ent,
    /// The current price.
    pub price_cents: i64,
    /// The list price, around which the current price moves. Defaults to the first price.
    #[serde(default)]
    pub list_cents: i64,
    /// What the shop pays the wholesaler per unit.
    pub cost_cents: i64,
    /// Units the shop restocks to each night.
    pub target: u32,
    /// Units left at the last restock, to judge demand by; none before the first delivery.
    #[serde(default)]
    pub left_last: Option<u32>,
}

/// A business that sells goods from its shelves.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Shop {
    /// The container or place deliveries are put in.
    pub shelf: Ent,
    pub lines: Vec<ShopLine>,
    /// The duty of the positions that serve customers; empty means `sell` (a dispensary is served by a
    /// clinic's staff).
    #[serde(default)]
    pub duty: String,
}

/// On a kind whose sale the law restricts: an age limit (alcohol, tobacco) and prescription-only medicines.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Restricted {
    /// Buyers must be at least this old, in years.
    pub min_age: i64,
    /// Sold only to someone with a prescription for it.
    pub prescription: bool,
}

/// Whether `who` holds a prescription for `kind`: the health area answers. Without an answer, nobody does.
type PrescribedFn = Rc<dyn Fn(&Sim, Ent, Ent) -> bool>;

#[derive(Default)]
pub struct Prescriptions(Vec<PrescribedFn>);

pub fn add_prescription_source(sim: &mut Sim, f: impl Fn(&Sim, Ent, Ent) -> bool + 'static) {
    sim.res_mut::<Prescriptions>().0.push(Rc::new(f));
}

pub fn prescribed(sim: &Sim, who: Ent, kind: Ent) -> bool {
    sim.try_res::<Prescriptions>()
        .is_some_and(|p| p.0.iter().any(|f| f(sim, who, kind)))
}

/// Why the law forbids selling `item` to `buyer`, if it does.
pub fn sale_forbidden(sim: &Sim, buyer: Ent, item: Ent) -> Option<Refusal> {
    let r = item.view(&sim.world).try_cloned::<&Restricted>()?;
    if r.min_age > 0 && life::age_years(sim, buyer).is_none_or(|a| a < r.min_age) {
        return Some(Refusal::new(
            "society:underage",
            life::display_name(sim, item),
        ));
    }
    if r.prescription && !kind_of(sim, item).is_some_and(|k| prescribed(sim, buyer, k)) {
        return Some(Refusal::new(
            "society:prescription_only",
            life::display_name(sim, item),
        ));
    }
    None
}

#[derive(Serialize, Clone, Debug)]
pub struct Restocked {
    pub shop: Ent,
    pub kind: Ent,
    pub items: Vec<Ent>,
}

#[derive(Serialize, Clone, Debug)]
pub struct Purchased {
    pub buyer: Ent,
    /// Whose the goods now are (the buyer, their household).
    pub owner: Ent,
    pub shop: Ent,
    pub items: Vec<Ent>,
    pub cents: i64,
}

/// Goods a coarse population bought and consumed without them existing as individuals' things.
#[derive(Serialize, Clone, Debug)]
pub struct Consumed {
    pub population: Ent,
    pub shop: Ent,
    pub kind: Ent,
    pub count: u32,
}

/// How much food energy (kcal) one unit of a kind provides, for deciding what counts as groceries. The
/// food area may install its own reading; by default it is `needs:Food`.
type KcalOf = Rc<dyn Fn(&Sim, Ent) -> Option<f64>>;

pub struct FoodValue(pub KcalOf);

pub fn set_food_value(sim: &mut Sim, f: impl Fn(&Sim, Ent) -> Option<f64> + 'static) {
    sim.insert_res(FoodValue(Rc::new(f)));
}

/// Whether a thing has gone off and is no longer fit to sell or eat. The food area installs this; by default
/// nothing goes off.
type GoneOffFn = Rc<dyn Fn(&Sim, Ent) -> bool>;

pub struct GoneOff(pub GoneOffFn);

pub fn set_gone_off(sim: &mut Sim, f: impl Fn(&Sim, Ent) -> bool + 'static) {
    sim.insert_res(GoneOff(Rc::new(f)));
}

pub fn gone_off(sim: &Sim, e: Ent) -> bool {
    sim.try_res::<GoneOff>().is_some_and(|g| (g.0)(sim, e))
}

/// Goods thrown away because they went off: a shop's or institution's stock, or a coarse population's food.
#[derive(Serialize, Clone, Debug)]
pub struct WrittenOff {
    pub owner: Ent,
    pub kind: Ent,
    pub count: u32,
}

/// Deletes `items`, which `owner` throws away, and reports them per kind.
pub fn write_off(sim: &mut Sim, owner: Ent, items: Vec<Ent>) {
    let mut by_kind: std::collections::BTreeMap<Ent, u32> = Default::default();
    for e in items {
        if let Some(k) = kind_of(sim, e) {
            *by_kind.entry(k).or_default() += 1;
        }
        sim.delete(e);
    }
    for (kind, count) in by_kind {
        sim.emit(WrittenOff { owner, kind, count });
    }
}

/// kcal in one unit of `kind_or_item`, if it is food.
pub fn kcal(sim: &Sim, e: Ent) -> Option<f64> {
    (sim.res::<FoodValue>().0)(sim, e).filter(|k| *k > 0.0)
}

fn needs_food(sim: &Sim, e: Ent) -> Option<f64> {
    sim.names
        .get_json(&sim.world, e.into(), "needs:Food")
        .and_then(|v| v.get("kcal").and_then(|k| k.as_f64()))
}

pub fn business(sim: &Sim, b: Ent) -> Option<Business> {
    if !sim.is_alive(b) {
        return None;
    }
    b.view(&sim.world).try_cloned::<&Business>()
}

pub fn shop(sim: &Sim, b: Ent) -> Option<Shop> {
    if !sim.is_alive(b) {
        return None;
    }
    b.view(&sim.world).try_cloned::<&Shop>()
}

pub fn is_open(sim: &Sim, b: Ent, t: Time) -> bool {
    business(sim, b).is_some_and(|biz| clock::running(&biz.hours, t).is_some())
}

/// Whether `who` owns `b`, directly or through their household.
pub fn is_owner(sim: &Sim, who: Ent, b: Ent) -> bool {
    match property::explicit_owner(sim, b) {
        Some(o) if o == who => true,
        Some(o) if o.view(&sim.world).has(Household::id()) => {
            household::household_of(sim, who) == Some(o)
        }
        _ => false,
    }
}

/// The kind (prefab) a thing is an instance of.
pub fn kind_of(sim: &Sim, item: Ent) -> Option<Ent> {
    item.view(&sim.world)
        .target(flecs::IsA::ID, 0)
        .map(Ent::from)
}

/// The shop and line a thing is on sale under: a unit of a kind the shop sells, owned by the shop.
pub fn for_sale(sim: &Sim, item: Ent) -> Option<(Ent, ShopLine)> {
    let owner = property::explicit_owner(sim, item)?;
    let s = shop(sim, owner)?;
    let kind = kind_of(sim, item)?;
    s.lines
        .into_iter()
        .find(|l| l.kind == kind)
        .map(|l| (owner, l))
}

/// The lowest current price of a kind in any shop.
pub fn going_price(sim: &Sim, kind: Ent) -> Option<i64> {
    let mut best: Option<i64> = None;
    sim.world.each_entity::<&Shop>(|_, s| {
        for l in s.lines.iter().filter(|l| l.kind == kind) {
            best = Some(best.map_or(l.price_cents, |b| b.min(l.price_cents)));
        }
    });
    best
}

/// Every unit on sale at `shop` (anywhere on its premises), by line.
pub fn stock(sim: &Sim, shop_e: Ent) -> Vec<(Ent, Vec<Ent>)> {
    let Some(s) = shop(sim, shop_e) else {
        return Vec::new();
    };
    let mut by_kind: Vec<(Ent, Vec<Ent>)> = s.lines.iter().map(|l| (l.kind, Vec::new())).collect();
    for e in property::owned_by(sim, shop_e) {
        if let Some(k) = kind_of(sim, e)
            && let Some(slot) = by_kind.iter_mut().find(|(kind, _)| *kind == k)
            && !space::container(sim, e).is_some_and(|c| life::is_person(sim, c))
        {
            slot.1.push(e);
        }
    }
    for (_, v) in by_kind.iter_mut() {
        v.sort();
    }
    by_kind
}

/// Whether someone is serving at `b` now: an employee whose duty is `sell` working on the premises, or
/// a post held by a coarse population.
pub fn staffed(sim: &Sim, b: Ent) -> bool {
    let duty = shop(sim, b)
        .map(|s| s.duty)
        .filter(|d| !d.is_empty())
        .unwrap_or_else(|| "sell".into());
    jobs::duty_covered(sim, b, &duty, None)
}

/// Nightly restock and price review of one shop.
pub(crate) fn restock(sim: &mut Sim, shop_e: Ent) {
    let Some(mut s) = shop(sim, shop_e) else {
        return;
    };
    let mut stock = stock(sim, shop_e);
    let off: Vec<Ent> = stock
        .iter()
        .flat_map(|(_, items)| items.iter().copied())
        .filter(|e| gone_off(sim, *e))
        .collect();
    for (_, items) in stock.iter_mut() {
        items.retain(|e| !off.contains(e));
    }
    write_off(sim, shop_e, off);
    for line in s.lines.iter_mut() {
        let have = stock
            .iter()
            .find(|(k, _)| *k == line.kind)
            .map(|(_, v)| v.len() as u32)
            .unwrap_or(0);
        if line.list_cents == 0 {
            line.list_cents = line.price_cents;
        }
        // Demand since the last delivery: sold out raises the price, much left over lowers it.
        let sold = line.target.saturating_sub(have.min(line.target));
        if line.target > 0 && line.left_last.is_some() {
            let floor = line.cost_cents + line.cost_cents / 10 + 1;
            let ceiling = line.list_cents * 2;
            if sold * 10 >= line.target * 9 {
                line.price_cents = (line.price_cents * 103 / 100).max(line.price_cents + 1);
            } else if sold * 10 <= line.target * 3 {
                line.price_cents = line.price_cents * 98 / 100;
            }
            line.price_cents = line
                .price_cents
                .clamp(floor.min(ceiling), ceiling.max(floor));
        }
        line.left_last = Some(have);
        let want = line.target.saturating_sub(have);
        if want == 0 || line.cost_cents < 0 {
            continue;
        }
        let affordable = if line.cost_cents == 0 {
            want
        } else {
            (money::available(sim, shop_e) / line.cost_cents).clamp(0, want as i64) as u32
        };
        if affordable == 0 {
            continue;
        }
        let out = money::outside(sim);
        if money::transfer(
            sim,
            shop_e,
            out,
            line.cost_cents * affordable as i64,
            "society:wholesale",
        )
        .is_err()
        {
            continue;
        }
        let mut items = Vec::with_capacity(affordable as usize);
        for _ in 0..affordable {
            let e = matter::spawn_item(sim, line.kind, s.shelf);
            property::set_owner(sim, e, shop_e);
            items.push(e);
        }
        sim.emit(Restocked {
            shop: shop_e,
            kind: line.kind,
            items,
        });
    }
    shop_e.view(&sim.world).set(s);
}

/// Who pays for, and owns, what `actor` buys: their household for groceries (`params.for =
/// "household"`), else themselves.
fn buyer(sim: &Sim, actor: Ent, req: &ActionRequest) -> Ent {
    if req.params.get("for").and_then(|v| v.as_str()) == Some("household")
        && let Some(h) = household::household_of(sim, actor)
    {
        return h;
    }
    actor
}

fn price_of(sim: &Sim, items: &[Ent]) -> Result<(Ent, i64), Refusal> {
    let mut shop_e = None;
    let mut total = 0;
    for &i in items {
        let (s, line) = for_sale(sim, i)
            .ok_or_else(|| Refusal::new("society:not_for_sale", life::display_name(sim, i)))?;
        if shop_e.is_some_and(|x| x != s) {
            return Err(Refusal::new("society:several_shops", "one shop at a time"));
        }
        shop_e = Some(s);
        total += line.price_cents;
    }
    shop_e
        .map(|s| (s, total))
        .ok_or_else(|| Refusal::new("base:bad_request", "expects items to buy"))
}

fn validate_buy(sim: &Sim, actor: Ent, req: &ActionRequest) -> Result<(), Refusal> {
    let (shop_e, total) = price_of(sim, &req.targets)?;
    let here = space::place_of(sim, actor);
    for &i in &req.targets {
        if let Some(r) = sale_forbidden(sim, actor, i) {
            return Err(r);
        }
        if space::place_of(sim, i) != here {
            return Err(Refusal::new(
                "base:out_of_reach",
                life::display_name(sim, i),
            ));
        }
    }
    let now = sim.now();
    if !is_open(sim, shop_e, now) {
        return Err(Refusal::new(
            "society:closed",
            life::display_name(sim, shop_e),
        ));
    }
    if !staffed(sim, shop_e) {
        return Err(Refusal::new(
            "society:unstaffed",
            life::display_name(sim, shop_e),
        ));
    }
    let carried = carry::load_mg(sim, actor);
    let adding: i64 = req
        .targets
        .iter()
        .map(|e| carry::total_mass_mg(sim, *e))
        .sum();
    if carried + adding > CARRY_LIMIT_MG {
        return Err(Refusal::new("base:too_heavy", "more than can be carried"));
    }
    let payer = buyer(sim, actor, req);
    let can = money::available(sim, payer)
        + if payer != actor {
            money::available(sim, actor)
        } else {
            0
        };
    if can < total {
        return Err(Refusal::new(
            "society:insufficient_funds",
            format!("costs {total} cents"),
        ));
    }
    Ok(())
}

fn do_buy(sim: &mut Sim, actor: Ent, req: &ActionRequest) {
    let Ok((shop_e, total)) = price_of(sim, &req.targets) else {
        return;
    };
    let owner = buyer(sim, actor, req);
    let paid = if owner != actor {
        household::pay_from_household(sim, owner, shop_e, total, "society:purchase")
    } else {
        money::transfer_upto(sim, actor, shop_e, total, "society:purchase")
    };
    if paid < total {
        // Refund a short payment; the sale does not happen.
        money::transfer_upto(sim, shop_e, owner, paid, "society:refund");
        return;
    }
    for &i in &req.targets {
        property::set_owner(sim, i, owner);
    }
    pack(sim, actor, owner, shop_e, &req.targets);
    sim.emit(Purchased {
        buyer: actor,
        owner,
        shop: shop_e,
        items: req.targets.clone(),
        cents: total,
    });
}

/// Carrier bags a shop packs what it sells in, at its till: the kind, what it charges for one and what one
/// costs it. On a shop's business.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Till {
    pub bag: Ent,
    #[serde(default)]
    pub price_cents: i64,
    #[serde(default)]
    pub cost_cents: i64,
}

/// Hands what was bought to the buyer the way it can be carried: into a bag or pocket they have, into their
/// hands if all of it fits there, and otherwise packed into the shop's carrier bags (charged to `payer`),
/// which they then carry; whatever is left is an armful.
fn pack(sim: &mut Sim, buyer: Ent, payer: Ent, shop_e: Ent, goods: &[Ent]) {
    let mut loose = Vec::new();
    for &i in goods {
        match carry::stow_for(sim, buyer, i) {
            Some(bag) => space::put_in(sim, i, bag),
            None => loose.push(i),
        }
    }
    let need: f32 = loose.iter().map(|i| carry::load(sim, *i)).sum();
    let till = shop_e.view(&sim.world).try_cloned::<&Till>();
    let Some(till) = till.filter(|_| need > carry::free_hands(sim, buyer, &[]) + 1e-3) else {
        for i in loose {
            carry::receive(sim, buyer, i);
        }
        return;
    };
    let Some(shelf) = shop(sim, shop_e).map(|s| s.shelf) else {
        return;
    };
    let mut bags: Vec<Ent> = Vec::new();
    for i in loose {
        let into = bags
            .iter()
            .copied()
            .find(|b| carry::fits_in(sim, i, *b).is_ok());
        let bag = match into {
            Some(b) => b,
            None => {
                let b = matter::spawn_item(sim, till.bag, shelf);
                if carry::fits_in(sim, i, b).is_err() {
                    sim.delete(b);
                    carry::receive(sim, buyer, i);
                    continue;
                }
                property::set_owner(sim, b, payer);
                bags.push(b);
                b
            }
        };
        space::put_in(sim, i, bag);
    }
    let n = bags.len() as i64;
    if n > 0 {
        money::transfer_upto(sim, payer, shop_e, till.price_cents * n, "society:bag");
        let out = money::outside(sim);
        money::transfer_upto(sim, shop_e, out, till.cost_cents * n, "society:wholesale");
    }
    for b in bags {
        carry::receive(sim, buyer, b);
    }
}

/// The containers in a dwelling food is kept in, largest first: fixtures, not things one carries about.
pub fn larders(sim: &Sim, dwelling: Ent) -> Vec<Ent> {
    let mut out = Vec::new();
    for p in property::dwelling_places(sim, dwelling) {
        for e in space::contents(sim, p) {
            if matter::is_item(sim, e) {
                continue;
            }
            if let Some(c) = e.view(&sim.world).try_cloned::<&matter::Container>() {
                out.push((c.capacity_ul, e));
            }
        }
    }
    out.sort_by_key(|(c, e)| (std::cmp::Reverse(*c), *e));
    out.into_iter().map(|(_, e)| e).collect()
}

/// Shops with food on their shelves and open at `t`, with their first premises, nearest first from
/// `from` by walking distance.
pub fn food_shops(sim: &Sim, from: Ent, t: Time) -> Vec<(Ent, Ent, f32)> {
    let mut shops = Vec::new();
    sim.world
        .each_entity::<&Shop>(|e, _| shops.push(Ent::from(e)));
    let mut out = Vec::new();
    for s in shops {
        if !is_open(sim, s, t) {
            continue;
        }
        let Some(b) = business(sim, s) else { continue };
        let Some(&at) = b.premises.first() else {
            continue;
        };
        let has_food = stock(sim, s)
            .iter()
            .any(|(k, v)| !v.is_empty() && kcal(sim, *k).is_some());
        if !has_food {
            continue;
        }
        let Some(route) = space::route(sim, from, at) else {
            continue;
        };
        out.push((s, at, route.iter().map(|(_, d)| d).sum::<f32>()));
    }
    out.sort_by(|a, b| a.2.total_cmp(&b.2).then(a.0.cmp(&b.0)));
    out
}

/// Items to buy at `shop` for about `kcal_wanted` kcal of food, cheapest per kcal first, within
/// `budget` cents and, for someone carrying `carried_mg` already, what they can carry.
pub fn basket(
    sim: &Sim,
    shop_e: Ent,
    kcal_wanted: f64,
    budget: i64,
    carried_mg: Option<i64>,
) -> Vec<Ent> {
    let Some(s) = shop(sim, shop_e) else {
        return Vec::new();
    };
    let mut lines: Vec<(f64, i64, Vec<Ent>)> = stock(sim, shop_e)
        .into_iter()
        .filter_map(|(k, items)| {
            let kc = kcal(sim, k)?;
            let price = s.lines.iter().find(|l| l.kind == k)?.price_cents;
            Some((price as f64 / kc, price, items))
        })
        .collect();
    lines.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (mut got, mut spent, mut mass) = (0.0, 0i64, carried_mg.unwrap_or(0));
    let mut out = Vec::new();
    // Round-robin over lines so a basket has some variety.
    let mut idx = vec![0usize; lines.len()];
    'outer: while got < kcal_wanted {
        let mut any = false;
        for (li, (_, price, items)) in lines.iter().enumerate() {
            if got >= kcal_wanted {
                break 'outer;
            }
            let Some(&item) = items.get(idx[li]) else {
                continue;
            };
            if gone_off(sim, item) {
                idx[li] += 1;
                any = true;
                continue;
            }
            let m = matter::mass_mg(sim, item);
            if spent + price > budget || (carried_mg.is_some() && mass + m > CARRY_LIMIT_MG) {
                continue;
            }
            idx[li] += 1;
            spent += price;
            mass += m;
            got += kcal(sim, item).unwrap_or(0.0);
            out.push(item);
            any = true;
        }
        if !any {
            break;
        }
    }
    out
}

/// Weekly: wages are paid by [`jobs::payroll`]; then owners draw on what is left above the reserve.
pub(crate) fn owner_draws(sim: &mut Sim) {
    let mut all = Vec::new();
    sim.world
        .each_entity::<&Business>(|e, b| all.push((Ent::from(e), b.clone())));
    for (e, b) in all {
        if b.draw_permille == 0 {
            continue;
        }
        let Some(owner) = property::explicit_owner(sim, e) else {
            continue;
        };
        let surplus = money::balance(sim, e) - b.reserve_cents;
        if surplus > 0 {
            let draw = money::permille(surplus, b.draw_permille);
            money::transfer_upto(sim, e, owner, draw, "society:drawings");
        }
    }
}

pub(crate) fn grants(sim: &mut Sim) {
    let mut all = Vec::new();
    sim.world
        .each_entity::<&Business>(|e, b| all.push((Ent::from(e), b.grant)));
    for (e, g) in all {
        if let Some(g) = g {
            money::transfer_upto(sim, g.from, e, g.cents_per_month, "society:grant");
        }
    }
}

pub(crate) fn nightly(sim: &mut Sim) {
    let mut shops = Vec::new();
    sim.world
        .each_entity::<&Shop>(|e, _| shops.push(Ent::from(e)));
    shops.sort();
    for s in shops {
        restock(sim, s);
    }
    let mut kept = Vec::new();
    sim.world
        .each_entity::<&Provision>(|e, _| kept.push(Ent::from(e)));
    kept.sort();
    for b in kept {
        provision(sim, b);
    }
}

pub(crate) fn register(sim: &mut Sim) -> anyhow::Result<()> {
    sim.component::<Business>("society:Business")?;
    sim.component::<Shop>("society:Shop")?;
    sim.component::<Till>("society:Till")?;
    sim.component::<Restricted>("society:Restricted")?;
    sim.world
        .component::<Restricted>()
        .add_trait::<(flecs::OnInstantiate, flecs::Inherit)>();
    sim.insert_res(Prescriptions::default());
    add_prescription_source(sim, worldsim_body::pharma::prescribed);
    sim.component::<Provision>("society:Provision")?;
    sim.observable::<Restocked>("society:Restocked")?;
    sim.observable::<Purchased>("society:Purchased")?;
    sim.observable::<Consumed>("society:Consumed")?;
    sim.observable::<WrittenOff>("society:WrittenOff")?;
    sim.insert_res(FoodValue(Rc::new(needs_food)));

    agency::define(
        sim,
        ActionDef::new("society:buy")
            .form(
                worldsim_base::form::Form::new()
                    .slot(worldsim_base::form::Slot::object("what", &["base:Item"]).many()),
            )
            .validate(validate_buy)
            .duration(|_, _, req, _| Duration::secs(60 + 8 * req.targets.len() as u64))
            .effect(|sim, actor, req, _| {
                do_buy(sim, actor, req);
                Step::Done
            }),
    )?;

    // Putting the shopping away: groceries (unless another mod plans them) into the home's larders, supplies
    // where they are kept.
    agency::define(
        sim,
        ActionDef::new("society:put_away")
            .form(worldsim_base::form::Form::new())
            .validate(|sim, actor, _| {
                let home = household::home_of(sim, actor)
                    .ok_or_else(|| Refusal::new("society:homeless", "no home"))?;
                if !household::at_home(sim, actor) {
                    return Err(Refusal::new(
                        "base:out_of_reach",
                        life::display_name(sim, home),
                    ));
                }
                if to_put_away(sim, actor).is_empty() {
                    return Err(Refusal::new("base:not_held", "nothing to put away"));
                }
                Ok(())
            })
            .duration(|sim, actor, _, _| {
                Duration::secs(30 + 5 * to_put_away(sim, actor).len() as u64)
            })
            .effect(|sim, actor, _, _| {
                let Some(home) = household::home_of(sim, actor) else {
                    return Step::Done;
                };
                let larders = larders(sim, home);
                let places = property::dwelling_places(sim, home);
                for (item, store) in to_put_away(sim, actor) {
                    let kept = (!store.is_none()
                        && sim.is_alive(store)
                        && space::place_of(sim, store).is_some_and(|p| places.contains(&p)))
                    .then_some(store);
                    let fits = || {
                        larders.iter().copied().find(|l| {
                            let cap = l
                                .view(&sim.world)
                                .try_cloned::<&matter::Container>()
                                .map(|c| c.capacity_ul)
                                .unwrap_or(0);
                            let used: i64 = space::contents(sim, *l)
                                .iter()
                                .map(|e| matter::volume_ul(sim, *e))
                                .sum();
                            used + matter::volume_ul(sim, item) <= cap
                        })
                    };
                    let into = kept.or_else(fits).or_else(|| space::place_of(sim, actor));
                    if let Some(into) = into {
                        space::put_in(sim, item, into);
                    }
                }
                Step::Done
            }),
    )?;
    Ok(())
}

/// What `actor` would put away at home, each with where it is kept (none: a larder).
fn to_put_away(sim: &Sim, actor: Ent) -> Vec<(Ent, Ent)> {
    let mut out: Vec<(Ent, Ent)> = crate::supplies::carried(sim, actor);
    if sim
        .try_res::<crate::routine::GroceriesElsewhere>()
        .is_none()
    {
        let groceries: Vec<(Ent, Ent)> = groceries_carried(sim, actor)
            .into_iter()
            .filter(|g| !out.iter().any(|(e, _)| e == g))
            .map(|g| (g, Ent::NONE))
            .collect();
        out.extend(groceries);
    }
    out
}

/// Food the actor carries that was bought for their household.
pub fn groceries_carried(sim: &Sim, actor: Ent) -> Vec<Ent> {
    let h = household::household_of(sim, actor);
    carry::at_hand(sim, actor)
        .into_iter()
        .filter(|e| {
            kcal(sim, *e).is_some() && h.is_some() && property::explicit_owner(sim, *e) == h
        })
        .collect()
}

/// When the world starts: goods of a shop's lines already on its premises are its stock, and every shop
/// gets its first delivery.
pub(crate) fn open_shops(sim: &mut Sim) {
    let mut shops = Vec::new();
    sim.world.each_entity::<(&Shop, &Business)>(|e, (s, b)| {
        shops.push((Ent::from(e), s.clone(), b.premises.clone()))
    });
    shops.sort_by_key(|(e, _, _)| *e);
    for (e, s, premises) in shops {
        let mut stack: Vec<Ent> = premises
            .iter()
            .flat_map(|p| space::contents(sim, *p))
            .collect();
        while let Some(x) = stack.pop() {
            if life::is_person(sim, x) || x.view(&sim.world).has(space::Place::id()) {
                continue;
            }
            if property::explicit_owner(sim, x).is_none()
                && kind_of(sim, x).is_some_and(|k| s.lines.iter().any(|l| l.kind == k))
            {
                property::set_owner(sim, x, e);
            }
            stack.extend(space::contents(sim, x));
        }
        restock(sim, e);
    }
    let mut kept = Vec::new();
    sim.world
        .each_entity::<&Provision>(|e, _| kept.push(Ent::from(e)));
    kept.sort();
    for b in kept {
        provision(sim, b);
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ProvisionLine {
    pub kind: Ent,
    pub cost_cents: i64,
    pub target: u32,
}

/// Supplies a business keeps for the people it serves, free to them and not for sale: a school's lunches,
/// an office kitchen. Restocked nightly like a shop's shelves.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Provision {
    pub store: Ent,
    pub lines: Vec<ProvisionLine>,
}

pub(crate) fn provision(sim: &mut Sim, b: Ent) {
    let Some(p) = b.view(&sim.world).try_cloned::<&Provision>() else {
        return;
    };
    let (off, held): (Vec<Ent>, Vec<Ent>) = space::contents(sim, p.store)
        .into_iter()
        .partition(|e| gone_off(sim, *e));
    write_off(sim, b, off);
    for line in &p.lines {
        let have = held
            .iter()
            .filter(|e| kind_of(sim, **e) == Some(line.kind))
            .count() as u32;
        let want = line.target.saturating_sub(have);
        let affordable = if line.cost_cents <= 0 {
            want
        } else {
            (money::available(sim, b) / line.cost_cents).clamp(0, want as i64) as u32
        };
        let out = money::outside(sim);
        if affordable == 0
            || money::transfer(
                sim,
                b,
                out,
                line.cost_cents * affordable as i64,
                "society:supplies",
            )
            .is_err()
        {
            continue;
        }
        let mut items = Vec::new();
        for _ in 0..affordable {
            let e = matter::spawn_item(sim, line.kind, p.store);
            property::set_owner(sim, e, b);
            items.push(e);
        }
        sim.emit(Restocked {
            shop: b,
            kind: line.kind,
            items,
        });
    }
}
