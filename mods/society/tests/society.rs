use flecs_ecs::prelude::*;
use std::path::PathBuf;
use worldsim_base::agency::{self, ActionRequest};
use worldsim_base::population::{self, Member};
use worldsim_base::{Base, access, decide, life, space};
use worldsim_body::BodyMod;
use worldsim_engine::modhost::{self, ModSource};
use worldsim_engine::{Duration, Ent, Sim, Until};
use worldsim_needs::NeedsMod;
use worldsim_society::coarse::CoarseSociety;
use worldsim_society::norms::{self, Judgment};
use worldsim_society::{Economy, SocietyMod, business, household, jobs, money, property, school};

fn world() -> Sim {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mods = vec![
        ModSource::read(&root.join("../base")).unwrap(),
        ModSource::read(&root.join("../needs")).unwrap(),
        ModSource::read(&root.join("../body")).unwrap(),
        ModSource::read(&root).unwrap(),
        ModSource::read(&root.join("tests/fixture")).unwrap(),
    ];
    let mut sim = Sim::new();
    modhost::load(&mut sim, mods, &[&Base, &NeedsMod, &BodyMod, &SocietyMod]).unwrap();
    sim
}

fn e(sim: &Sim, id: &str) -> Ent {
    sim.def(&format!("t:{id}"))
        .unwrap_or_else(|| panic!("no def t:{id}"))
}

fn hold(sim: &mut Sim, who: &[Ent]) {
    for &p in who {
        agency::interrupt(sim, p);
        decide::set_external(sim, p, true);
    }
    sim.advance(Until::Time(sim.now()));
}

fn go(sim: &mut Sim, who: Ent, to: &str) {
    let to = e(sim, to);
    agency::act(sim, who, ActionRequest::new("base:go").target(to)).unwrap();
}

fn individuals(sim: &Sim) -> Vec<Ent> {
    let mut out = Vec::new();
    sim.world
        .query::<()>()
        .with(sim.id("base:Person"))
        .build()
        .each_entity(|e, _| out.push(Ent::from(e)));
    out
}

#[test]
fn money_is_conserved_while_the_world_runs() {
    let mut sim = world();
    let before = money::total(&sim);
    sim.advance(Until::Time(sim.now() + Duration::days(9)));
    assert_eq!(money::total(&sim), before);
    // Wages were paid on Saturday, from the shop to its sellers.
    let ann = e(&sim, "ann");
    assert!(money::balance(&sim, ann) != 50000);
}

#[test]
fn homes_are_private_and_locked() {
    let mut sim = world();
    let (ann, bob, kid) = (e(&sim, "ann"), e(&sim, "bob"), e(&sim, "kid"));
    hold(&mut sim, &[ann, bob, kid]);
    let (home, bedroom, fridge) = (e(&sim, "home"), e(&sim, "bedroom"), e(&sim, "fridge"));
    let bread = space::contents(&sim, fridge)[0];
    assert!(access::permitted(&sim, ann, home));
    assert!(access::permitted(&sim, ann, bread));
    assert!(access::permitted(&sim, kid, bread));
    assert!(!access::permitted(&sim, bob, home));
    assert!(!access::permitted(&sim, bob, bread));
    // The bedroom is Ann's own.
    assert!(!access::permitted(&sim, kid, bedroom));

    let go = ActionRequest::new("base:go").target(home);
    assert_eq!(
        agency::act(&mut sim, bob, go.clone()).unwrap_err().code,
        "society:locked"
    );
    agency::act(
        &mut sim,
        bob,
        ActionRequest::new("society:force_entry").target(home),
    )
    .unwrap();
    sim.advance(Until::Time(sim.now() + Duration::mins(5)));
    agency::act(&mut sim, bob, go).unwrap();
    sim.advance(Until::Time(sim.now() + Duration::mins(1)));
    assert_eq!(space::place_of(&sim, bob), Some(home));

    // Guests are let in by being invited.
    let h = household::household_of(&sim, ann).unwrap();
    property::admit(&sim, h, &[bob], 2);
    assert!(access::permitted(&sim, bob, home));
    assert!(!access::permitted(&sim, bob, bread));
}

#[test]
fn shops_restock_and_sell() {
    let mut sim = world();
    let (ann, bob, kid) = (e(&sim, "ann"), e(&sim, "bob"), e(&sim, "kid"));
    hold(&mut sim, &[ann, bob, kid]);
    let (store, shop) = (e(&sim, "store"), e(&sim, "shop"));
    let stock = business::stock(&sim, store);
    assert_eq!(stock[0].1.len(), 20);
    // Before opening the shop is locked against customers.
    assert!(!business::is_open(&sim, store, sim.now()));
    sim.advance(Until::Time(
        sim.now() + Duration::hours(1) + Duration::mins(30),
    ));
    for (who, to) in [(ann, shop), (bob, shop)] {
        agency::act(&mut sim, who, ActionRequest::new("base:go").target(to)).unwrap();
    }
    sim.advance(Until::Time(sim.now() + Duration::mins(2)));
    let item = business::stock(&sim, store)[0].1[0];
    // Nobody is serving yet.
    assert_eq!(
        agency::check(&sim, bob, &ActionRequest::new("society:buy").target(item))
            .unwrap_err()
            .code,
        "society:unstaffed"
    );
    let seller = sim.def("t:job/seller").unwrap();
    agency::act(
        &mut sim,
        ann,
        ActionRequest::new("society:work").about(seller),
    )
    .unwrap();
    let before = (money::balance(&sim, bob), money::balance(&sim, store));
    agency::act(
        &mut sim,
        bob,
        ActionRequest::new("society:buy").target(item),
    )
    .unwrap();
    sim.advance(Until::Time(sim.now() + Duration::mins(2)));
    assert_eq!(property::explicit_owner(&sim, item), Some(bob));
    assert!(space::is_within(&sim, item, bob));
    assert_eq!(money::balance(&sim, bob), before.0 - 300);
    assert_eq!(money::balance(&sim, store), before.1 + 300);
    assert!(access::permitted(&sim, bob, item));

    // Taking without paying is theft, reported by the shopkeeper who saw it.
    let other = business::stock(&sim, store)[0].1[0];
    let (j, classes) = norms::judge(&sim, bob, &ActionRequest::new("base:take").target(other));
    assert_eq!(j, Judgment::Illegal);
    assert!(classes.contains(&"use_others".to_string()));
    agency::act(&mut sim, bob, ActionRequest::new("base:take").target(other)).unwrap();
    sim.advance(Until::Time(sim.now() + Duration::hours(30)));
    let record = bob
        .view(&sim.world)
        .try_cloned::<&worldsim_society::law::Record>()
        .unwrap();
    assert_eq!(record.offences.len(), 1, "{record:?}");
    // The goods were recovered to the shop.
    assert_eq!(property::explicit_owner(&sim, other), Some(store));
    assert!(!space::is_within(&sim, other, bob));
}

#[test]
fn renting_and_moving_in() {
    let mut sim = world();
    let (ann, bob, kid) = (e(&sim, "ann"), e(&sim, "bob"), e(&sim, "kid"));
    hold(&mut sim, &[ann, bob, kid]);
    let flat = e(&sim, "flat");
    assert!(household::household_of(&sim, bob).is_none());
    agency::act(
        &mut sim,
        bob,
        ActionRequest::new("society:rent_home").target(flat),
    )
    .unwrap();
    sim.advance(Until::Time(sim.now() + Duration::hours(1)));
    let bh = household::household_of(&sim, bob).expect("bob has a household");
    assert_eq!(household::home(&sim, bh), Some(flat));
    assert_eq!(money::balance(&sim, bob), 200000 - 100000);
    assert!(access::permitted(&sim, bob, flat));

    // Ann invites Bob to live with her; he gives up the flat and moves in.
    household::set_partners(&sim, ann, bob);
    go(&mut sim, ann, "street");
    sim.advance(Until::Time(sim.now() + Duration::mins(1)));
    agency::act(
        &mut sim,
        ann,
        ActionRequest::new("base:speak")
            .target(bob)
            .param("act", "society:act/invite_to_live"),
    )
    .unwrap();
    sim.advance(Until::Time(sim.now() + Duration::mins(1)));
    let home = e(&sim, "home");
    agency::act(
        &mut sim,
        bob,
        ActionRequest::new("society:move_in").target(home),
    )
    .unwrap();
    sim.advance(Until::Time(sim.now() + Duration::hours(3)));
    let ah = household::household_of(&sim, ann).unwrap();
    assert_eq!(household::household_of(&sim, bob), Some(ah));
    assert!(!sim.is_alive(bh));
    let l = household::lease(&sim, flat).unwrap();
    assert!(l.tenant.is_none() && l.listed);
    // Partners share the bedroom.
    assert!(access::permitted(&sim, bob, e(&sim, "bedroom")));
}

#[test]
fn rent_arrears_end_in_eviction() {
    let mut sim = world();
    let (ann, bob, kid) = (e(&sim, "ann"), e(&sim, "bob"), e(&sim, "kid"));
    hold(&mut sim, &[ann, bob, kid]);
    sim.res_mut::<Economy>().jobseeker_cents_per_month = 0;
    let flat = e(&sim, "flat");
    agency::act(
        &mut sim,
        bob,
        ActionRequest::new("society:rent_home").target(flat),
    )
    .unwrap();
    sim.advance(Until::Time(sim.now() + Duration::hours(1)));
    // Bob spends everything.
    let all = money::balance(&sim, bob);
    let out = money::outside(&sim);
    money::transfer(&mut sim, bob, out, all, "test").unwrap();
    sim.advance(Until::Time(sim.now() + Duration::days(100)));
    let l = household::lease(&sim, flat).unwrap();
    assert!(l.tenant.is_none(), "evicted: {l:?}");
    let bh = household::household_of(&sim, bob).unwrap();
    assert_eq!(household::home(&sim, bh), None);
}

#[test]
fn pupils_learn_when_taught() {
    let mut sim = world();
    let (ann, bob, kid) = (e(&sim, "ann"), e(&sim, "bob"), e(&sim, "kid"));
    hold(&mut sim, &[ann, bob, kid]);
    let class = e(&sim, "class");
    assert_eq!(school::enrolment(&sim, kid).unwrap().class, class);
    let start = school::school(&sim, e(&sim, "school")).unwrap();
    let init = school::init_learning(&sim, kid, &start);
    // Go to class at nine and sit the day out; the teacher's post is held by the coarse population.
    sim.advance(Until::Time(
        sim.now() + Duration::hours(1) + Duration::mins(55),
    ));
    go(&mut sim, kid, "classroom");
    sim.advance(Until::Time(sim.now() + Duration::mins(5)));
    agency::act(
        &mut sim,
        kid,
        ActionRequest::new("society:attend").about(class),
    )
    .unwrap();
    sim.advance(Until::Time(sim.now() + Duration::hours(7)));
    let l = kid
        .view(&sim.world)
        .try_cloned::<&school::Learning>()
        .unwrap();
    let gained: f64 = l
        .subjects
        .iter()
        .zip(init.subjects.iter())
        .map(|(a, b)| a.level - b.level)
        .sum();
    assert!(gained > 0.002, "learned {gained}");
    // The term ends on Friday: a report.
    sim.advance(Until::Time(sim.now() + Duration::days(5)));
    let r = kid
        .view(&sim.world)
        .try_cloned::<&school::Reports>()
        .unwrap();
    assert_eq!(r.list.len(), 1);
    assert_eq!(r.list[0].grades.len(), 2);
}

#[test]
fn norms_judge_by_place_and_company() {
    let mut sim = world();
    let (ann, bob, kid) = (e(&sim, "ann"), e(&sim, "bob"), e(&sim, "kid"));
    hold(&mut sim, &[ann, bob, kid]);
    let flirt = ActionRequest::new("base:speak")
        .target(bob)
        .param("act", "base:act/flirt");
    // On the street with Bob: flirting is fine between adults.
    go(&mut sim, ann, "street");
    sim.advance(Until::Time(sim.now() + Duration::mins(1)));
    assert_eq!(norms::judge(&sim, ann, &flirt).0, Judgment::Fine);
    // With a child there it is rude.
    go(&mut sim, kid, "street");
    sim.advance(Until::Time(sim.now() + Duration::mins(1)));
    assert_eq!(norms::judge(&sim, ann, &flirt).0, Judgment::Rude);
    // Sleeping in someone else's bed is using what is not yours.
    let bed = e(&sim, "bed");
    assert!(
        norms::classes(&sim, bob, &ActionRequest::new("needs:sleep").target(bed))
            .contains(&"use_others".to_string())
    );
}

#[test]
fn population_round_trip_conserves_society() {
    let mut sim = world();
    let pop = e(&sim, "pop");
    let before_money = money::total(&sim);
    let coarse_before = pop.view(&sim.world).try_cloned::<&CoarseSociety>().unwrap();
    sim.refine(population::TRANSITION, pop).unwrap();
    let members: Vec<Ent> = individuals(&sim)
        .into_iter()
        .filter(|p| p.view(&sim.world).has(Member::id()))
        .collect();
    assert_eq!(members.len(), 7);
    let clerk = sim.def("t:job/clerk").unwrap();
    assert_eq!(
        members
            .iter()
            .filter(|m| jobs::holds(&sim, **m, clerk))
            .count(),
        1
    );
    assert!(
        members
            .iter()
            .all(|m| household::household_of(&sim, *m).is_some())
    );
    let kids: Vec<Ent> = members
        .iter()
        .copied()
        .filter(|m| !life::is_adult(&sim, *m))
        .collect();
    assert!(kids.iter().all(|k| school::enrolment(&sim, *k).is_some()));
    assert_eq!(money::total(&sim), before_money);
    // Refined residents may use their flat's food; outsiders may not.
    let food = space::contents(&sim, e(&sim, "pantry"))[0];
    let bob = e(&sim, "bob");
    assert!(!access::permitted(&sim, bob, food));
    let tenant_of_flat1 = household::lease(&sim, e(&sim, "pflat1")).unwrap().tenant;
    let resident = household::members(&sim, tenant_of_flat1)[0];
    assert!(access::permitted(&sim, resident, food));

    sim.advance(Until::Time(sim.now() + Duration::hours(5)));
    // Residents may have taken a vacancy meanwhile; what they hold is what is counted.
    let held: usize = members.iter().map(|m| jobs::jobs(&sim, *m).len()).sum();
    sim.coarsen(population::TRANSITION, pop).unwrap();
    let after = pop.view(&sim.world).try_cloned::<&CoarseSociety>().unwrap();
    assert_eq!(after.jobs.iter().map(|j| j.n as usize).sum::<usize>(), held);
    assert_eq!(after.pupils, coarse_before.pupils);
    assert_eq!(money::total(&sim), before_money);
    assert_eq!(
        household::lease(&sim, e(&sim, "pflat1")).unwrap().tenant,
        pop
    );
    // And again: the same people come back.
    sim.refine(population::TRANSITION, pop).unwrap();
    assert_eq!(money::total(&sim), before_money);
}

#[test]
fn coarse_population_eats_from_the_shops() {
    let mut sim = world();
    let store = e(&sim, "store");
    let pop = e(&sim, "pop");
    let before = money::balance(&sim, pop);
    let stocked = business::stock(&sim, store)[0].1.len();
    // Past the first night: the population ate from its pantry and bought the rest.
    sim.advance(Until::Time(sim.now() + Duration::hours(18)));
    let after_stock = business::stock(&sim, store)[0].1.len();
    assert!(after_stock < stocked || money::balance(&sim, pop) < before);
}

#[test]
fn births_join_the_mothers_household() {
    let mut sim = world();
    let ann = e(&sim, "ann");
    let spec = worldsim_base::PersonSpec {
        name: worldsim_base::life::PersonName {
            given: "Bea".into(),
            family: String::new(),
        },
        born: sim.now(),
        plan: sim.def("base:body/human_female").unwrap(),
        place: e(&sim, "home"),
    };
    let baby = worldsim_base::spawn_person(&mut sim, spec);
    sim.emit(worldsim_base::life::Birth {
        child: baby,
        mother: ann,
        father: None,
    });
    assert_eq!(
        household::household_of(&sim, baby),
        household::household_of(&sim, ann)
    );
    assert!(household::is_guardian(&sim, ann, baby));
    assert!(
        jobs::jobs(&sim, ann)
            .iter()
            .all(|j| j.leave_until.is_some())
    );
}

#[test]
fn a_shift_is_worked_to_its_end() {
    use std::cell::RefCell;
    use std::rc::Rc;
    let mut sim = world();
    let ann = e(&sim, "ann");
    let done: Rc<RefCell<Vec<(Ent, String, i64)>>> = Default::default();
    let d = done.clone();
    sim.subscribe::<agency::ActionCompleted>(move |sim, c| {
        if c.request.action == "society:work" {
            let m = worldsim_society::clock::minute_of_day(sim.now()) as i64;
            d.borrow_mut().push((c.actor, c.request.action.clone(), m));
        }
    });
    sim.advance(Until::Time(sim.now() + Duration::hours(14)));
    // The routine's alarm at the end of the shift lets the last hour finish rather than cutting it short.
    assert!(
        done.borrow()
            .iter()
            .any(|(who, _, m)| *who == ann && *m == 20 * 60),
        "{:?}",
        done.borrow()
    );
}

#[test]
fn the_law_limits_sales_and_homes_restock_their_supplies() {
    use worldsim_society::supplies;
    let mut sim = world();
    let (ann, bob, kid) = (e(&sim, "ann"), e(&sim, "bob"), e(&sim, "kid"));
    hold(&mut sim, &[ann, bob, kid]);
    let (store, shop, h) = (e(&sim, "store"), e(&sim, "shop"), e(&sim, "h_ann"));
    let (wine, pills) = (e(&sim, "wine"), e(&sim, "pills"));

    // The home keeps the three bottles it started with, and buys more when down to one.
    let home = e(&sim, "home");
    let lines = supplies::supplies(&sim, home)
        .expect("supplies taken from the home")
        .lines;
    assert_eq!(
        lines.len(),
        1,
        "only what a shop sells and is not food: {lines:?}"
    );
    assert_eq!((lines[0].kind, lines[0].min, lines[0].target), (wine, 1, 3));
    assert_eq!(lines[0].store, e(&sim, "cupboard"));
    assert!(supplies::shortfalls(&sim, h).is_empty());
    for b in space::contents(&sim, e(&sim, "cupboard")) {
        sim.delete(b);
    }
    assert_eq!(supplies::shortfalls(&sim, h), vec![(wine, 3)]);

    sim.advance(Until::Time(
        sim.now() + Duration::hours(1) + Duration::mins(30),
    ));
    for who in [ann, bob, kid] {
        agency::act(&mut sim, who, ActionRequest::new("base:go").target(shop)).unwrap();
    }
    sim.advance(Until::Time(sim.now() + Duration::mins(2)));
    let seller = sim.def("t:job/seller").unwrap();
    agency::act(
        &mut sim,
        ann,
        ActionRequest::new("society:work").about(seller),
    )
    .unwrap();
    let unit = |kind: Ent| {
        business::stock(&sim, store)
            .into_iter()
            .find(|(k, _)| *k == kind)
            .unwrap()
            .1[0]
    };
    let buy = |item: Ent| ActionRequest::new("society:buy").target(item);
    let (w, p) = (unit(wine), unit(pills));
    assert_eq!(
        agency::check(&sim, kid, &buy(w)).unwrap_err().code,
        "society:underage"
    );
    assert!(agency::check(&sim, bob, &buy(w)).is_ok());
    assert_eq!(
        agency::check(&sim, bob, &buy(p)).unwrap_err().code,
        "society:prescription_only"
    );
    business::add_prescription_source(&mut sim, move |_, who, kind| who == bob && kind == pills);
    assert!(agency::check(&sim, bob, &buy(p)).is_ok());
    assert_eq!(
        agency::check(&sim, kid, &buy(p)).unwrap_err().code,
        "society:prescription_only"
    );
}

#[test]
fn a_big_shop_is_packed_into_carrier_bags() {
    use worldsim_base::carry::{self, Dims, How};
    let mut sim = world();
    let (ann, bob, kid) = (e(&sim, "ann"), e(&sim, "bob"), e(&sim, "kid"));
    hold(&mut sim, &[ann, bob, kid]);
    let (store, shop) = (e(&sim, "store"), e(&sim, "shop"));
    let bag = sim.def("base:item/carrier_bag").unwrap();
    store.view(&sim.world).set(business::Till {
        bag,
        price_cents: 10,
        cost_cents: 3,
    });
    e(&sim, "bread").view(&sim.world).set(Dims {
        mm: [280, 120, 110],
    });
    sim.advance(Until::Time(
        sim.now() + Duration::hours(1) + Duration::mins(30),
    ));
    for who in [ann, bob] {
        agency::act(&mut sim, who, ActionRequest::new("base:go").target(shop)).unwrap();
    }
    sim.advance(Until::Time(sim.now() + Duration::mins(2)));
    let seller = sim.def("t:job/seller").unwrap();
    agency::act(
        &mut sim,
        ann,
        ActionRequest::new("society:work").about(seller),
    )
    .unwrap();
    let loaves: Vec<Ent> = business::stock(&sim, store)[0].1[..6].to_vec();
    let mut req = ActionRequest::new("society:buy");
    req.targets = loaves.clone();
    let before = money::balance(&sim, bob);
    agency::act(&mut sim, bob, req).unwrap();
    sim.advance(Until::Time(sim.now() + Duration::mins(3)));
    let bags: Vec<Ent> = carry::held(&sim, bob)
        .into_iter()
        .map(|(b, _)| b)
        .filter(|b| {
            b.view(&sim.world)
                .has(worldsim_base::matter::Container::id())
        })
        .collect();
    assert!(!bags.is_empty());
    for l in &loaves {
        let c = space::container(&sim, *l).unwrap();
        assert!(bags.contains(&c), "every loaf is in a carrier bag");
    }
    for (_, c) in carry::held(&sim, bob) {
        assert!(matches!(c.how, How::Left | How::Right));
    }
    assert_eq!(
        money::balance(&sim, bob),
        before - 6 * 300 - 10 * bags.len() as i64
    );
}
