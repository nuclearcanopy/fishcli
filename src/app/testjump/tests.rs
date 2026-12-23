use super::*;
use crossterm::event::{KeyEvent, KeyModifiers};

const SEED_A: u32 = 0xDEAD_BEEF;
/// A second world: the seed a player called "tester" gets.
fn seed_b() -> u32 {
    crate::app::seed_from_name("tester")
}

fn app() -> App {
    let mut a = App::fresh();
    a.scene = Scene::Overworld;
    a
}

#[test]
fn every_checklist_entry_has_a_jump() {
    let missing: Vec<&str> = testlist::TestList::all().iter().map(|i| i.0).filter(|id| table(id).is_none()).collect();
    assert!(missing.is_empty(), "checklist entries with neither a setup nor a Nothing in testjump::table: {missing:?}");
}

#[test]
fn every_setup_is_well_formed() {
    let mut ids: Vec<&str> = testlist::TestList::all().iter().map(|i| i.0).collect();
    ids.push("no-such-entry");
    for id in ids {
        let Jump::Go(v) = jump_for(id, "Camping") else { continue };
        assert!(!v.is_empty(), "{id}: no variants");
        for s in v {
            assert!(!s.label.is_empty() && !s.steps.is_empty(), "{id}: empty setup");
            assert!(s.steps.iter().filter(|st| matches!(st, Go(_))).count() <= 1, "{id}: two Go steps");
            for st in s.steps {
                if let Cook(r) | Ingredients(r) = st {
                    assert!(crate::cooking::recipe(r).is_some(), "{id}: no recipe {r}");
                }
                if matches!(st, Enter) {
                    assert!(s.steps.iter().any(|x| matches!(x, Go(Build(..)) | Go(Layout(..)) | Go(Farm(FarmSpot::Hut, _)))), "{id}: Enter without a building");
                }
                if matches!(st, Use(_)) {
                    assert!(s.steps.contains(&Enter), "{id}: Use without Enter");
                }
                if matches!(st, Members(_) | JoinHere | Unjoin | Overdue(_) | Open(Menu::Store)) {
                    assert!(s.steps.iter().any(|x| matches!(x, Go(Farm(..)))), "{id}: a farm step without a farm");
                }
                if matches!(st, Go(Farm(_, Some(_)))) {
                    assert!(!s.steps.iter().any(|x| matches!(x, Hour(_) | Days(_))), "{id}: an hour step undoes the farm moment");
                }
            }
        }
    }
    // Unknown ids fall back by section, and say so where there is nothing.
    assert!(matches!(jump_for("in-new-thing", "Interiors"), Jump::Nothing(_)));
    assert!(hint("m-lag", "Other", 0).contains("nothing"));
    assert!(hint("in-church", "Interiors", 1).contains("(2/3)"));
}

/// Each finder lands on a standable tile beside what it names, or says
/// clearly that there is none.
fn check(seed: u32, things: &[(Thing, i32)], must: bool) {
    let w = World::new(seed);
    let from = (0, 2);
    for &(t, near) in things {
        match find(&w, from, t, 0) {
            Ok(f) => {
                assert!(standable(&w, f.stand.0, f.stand.1), "{t:?} seed {seed:x}: stands on {:?}", w.get_cached(f.stand.0, f.stand.1));
                assert!(cheb(f.stand, f.at) <= near, "{t:?} seed {seed:x}: {:?} is {} from {:?}", f.stand, cheb(f.stand, f.at), f.at);
                match t {
                    Build(kinds, lo, hi) => {
                        let b = f.build.expect("a building");
                        assert!(kinds.contains(&b.kind));
                        let size = crate::world::settlement_size_at(b.door.0, b.door.1, seed);
                        assert!(size >= lo && size <= hi, "{t:?}: size {size}");
                    }
                    Layout(k, _) => assert_eq!(f.build.map(|b| b.kind), Some(k)),
                    Tundra => assert_eq!(crate::world::cached_biome_at(f.stand.0, f.stand.1, seed), crate::world::Biome::Tundra),
                    Road(_) => assert_eq!(crate::roads::road_tile(f.stand.0, f.stand.1, seed), Some(Tile::Path)),
                    Kitchen => assert!(ring((-10, -28), 1, 1).contains(&f.stand)),
                    Shore | River => assert_eq!(w.get_cached(f.at.0, f.at.1), Tile::Water),
                    CampSite => assert!(crate::camp::check_site(&WildGround(&w), f.stand.0, f.stand.1).is_ok()),
                    Farm(spot, when) => check_farm(&w, &f, spot, when),
                    _ => {}
                }
            }
            Err(e) => {
                assert!(!must, "{t:?} seed {seed:x}: {e}");
                assert!(e.len() > 10, "{t:?}: unclear not-found: {e:?}");
            }
        }
    }
}

const BUILDINGS: &[(Thing, i32)] = &[
    (Build(&[K::Cottage], 0, ANY), 1),
    (Build(&[K::LHouse], 0, ANY), 1),
    (Build(&[K::TwoStorey], 0, ANY), 1),
    (Build(&[K::DirtHut], 0, ANY), 1),
    (Build(&[K::Church], 14, ANY), 1),
    (Build(&[K::Church], 0, 13), 1),
    (Build(&[K::Shrine], 0, ANY), 1),
    (Build(&[K::Mill], 0, ANY), 1),
    (Build(&[K::Prison], 0, ANY), 1),
    (Build(&[K::Lighthouse], 0, ANY), 1),
    (Build(&[K::Watchtower], 0, ANY), 1),
    (Build(&[K::Warehouse], 0, ANY), 1),
    (Build(&[K::Roman], 0, ANY), 1),
    (Layout(K::Cottage, 1), 1),
    (Well, 7),
    (Village(6), 8),
    (Kitchen, 1),
];

const COUNTRY: &[(Thing, i32)] = &[
    (Road(Bend::Straight), 0),
    (Road(Bend::Bend), 0),
    (Road(Bend::Junction), 0),
    (Bridge, 40),
    (Shore, 1),
    (River, 1),
    (CampSite, 0),
    (Hamlet, 24),
    (StoneTown, 24),
    (LakeVillage, 3),
];

const FAR: &[(Thing, i32)] = &[(Pyramid, 8), (Mine, 8), (Portal, 8), (Tundra, 0)];

#[test]
fn finders_default_seed_buildings() {
    check(SEED_A, BUILDINGS, true);
}

#[test]
fn finders_default_seed_country() {
    check(SEED_A, COUNTRY, true);
}

#[test]
fn finders_default_seed_far() {
    check(SEED_A, FAR, true);
}

#[test]
fn finders_second_seed() {
    check(seed_b(), BUILDINGS, false);
    check(seed_b(), COUNTRY, false);
    check(seed_b(), FAR, false);
}

#[test]
fn time_weather_and_grants_do_what_they_say() {
    let mut a = app();
    a.apply_steps(&[Hour(9.0)], None, "t");
    assert_eq!((crate::gametime::hour_of_day(a.total_play_secs()), crate::gametime::minute_of_hour(a.total_play_secs())), (9, 0));
    a.apply_steps(&[Hour(19.5)], None, "t");
    assert_eq!((crate::gametime::hour_of_day(a.total_play_secs()), crate::gametime::minute_of_hour(a.total_play_secs())), (19, 30));
    let day = crate::gametime::game_days(a.total_play_secs());
    a.apply_steps(&[Days(7)], None, "t");
    assert_eq!(crate::gametime::game_days(a.total_play_secs()), day + 7);
    a.apply_steps(&[Weather(Weather::Thunderstorm)], None, "t");
    assert_eq!(a.current_weather(), Weather::Thunderstorm);
    a.apply_steps(&[Weather(Weather::Rain)], None, "t");
    assert_eq!(a.current_weather(), Weather::Rain);
    let (v, wd) = (a.player.valu, a.player.wood);
    a.apply_steps(&[Money(300), Wood(12), Item("pebble", 6), Ingot("iron", 3), Fish(2), Bait(5)], None, "t");
    assert_eq!((a.player.valu, a.player.wood), (v + 300, wd + 12));
    assert_eq!(a.player.items.iter().filter(|i| i.name == "pebble").count(), 6);
    assert_eq!(a.player.ingots.get("iron"), Some(&3));
    assert_eq!(a.player.inventory.len(), 2);
    assert_eq!(a.player.bait.count("earthworm"), 5);
    let said = a.narrator.last().unwrap_or_default().to_string();
    assert!(said.contains("300$V") && said.contains("12 wood"), "the narrator line does not say what was granted: {said}");
    // A new jump lets the day's weather back unless it pins its own.
    a.run_steps(vec![Hour(12.0)], "t".into());
    assert_eq!(crate::weather::pinned(), None);
    crate::weather::pin(None);
}

#[test]
fn a_cooking_setup_stands_at_the_fire_with_the_recipe_ready() {
    let mut a = app();
    let Jump::Go(v) = jump_for("k-chop", "Cooking") else { panic!() };
    a.run_steps(v[0].steps.to_vec(), "k-chop".into());
    let p = a.camp.pitch.clone().expect("a camp");
    assert_eq!((a.player.x, a.player.y), (p.x, p.y));
    assert!(a.camp.complete(Part::Kitchen) && a.camp.tier(Part::Kitchen) >= 2);
    let i = crate::cooking::index_of("carp-stew").unwrap();
    assert_eq!(a.camp_cookbook_sel(), Some(i));
    for (id, n) in crate::cooking::RECIPES[i].ings {
        let ing = crate::cooking::ing_by(id).unwrap();
        let have = a.player.inventory.iter().filter(|f| crate::cooking::fish_fits(ing, f)).count()
            + a.player.items.iter().filter(|it| it.name.eq_ignore_ascii_case(ing.id)).count()
            + a.player.bait.count(&crate::crops::bait_id(ing.id)) as usize;
        assert!(have as u32 >= *n, "short of {id}");
    }
    assert!(crate::cooking::RECIPES[i].tier <= a.camp.tier(Part::Kitchen));
    crate::weather::pin(None);
}

#[test]
fn back_returns_to_where_the_jump_started() {
    let mut a = app();
    let start = (a.player.x, a.player.y);
    a.run_steps(vec![Go(Well), Hour(12.0)], "t".into());
    assert_ne!((a.player.x, a.player.y), start);
    a.handle_key(KeyEvent::new(KeyCode::F(11), KeyModifiers::SHIFT));
    assert_eq!((a.player.x, a.player.y), start);
    a.jump_back();
    assert_eq!((a.player.x, a.player.y), start, "a second back moved");
}

#[test]
fn a_jump_from_indoors_or_mid_build_leaves_a_clean_state() {
    let mut a = app();
    a.run_steps(vec![Go(Build(HOUSES, 0, ANY)), Enter], "in".into());
    assert!(a.indoors.is_some(), "did not get indoors");
    for _ in 0..6 {
        a.tick();
    }
    a.run_steps(vec![Go(CampSite), Kit([1, 1, 1])], "camp".into());
    assert!(a.indoors.is_none() && a.fade.is_none() && a.indoor_folk.is_empty());
    assert!(standable(&a.world, a.player.x, a.player.y));
    // Mid build.
    a.camp.pitch = Some(crate::camp::Pitch { x: a.player.x, y: a.player.y, ..Default::default() });
    a.camp_start_build();
    assert!(a.camp_busy(), "no build started");
    a.run_steps(vec![Go(Well)], "well".into());
    assert!(!a.camp_busy() && a.menu.is_none() && matches!(a.scene, Scene::Overworld));
    assert!(standable(&a.world, a.player.x, a.player.y));
}

#[test]
fn f10_ticks_and_f11_jumps() {
    let mut a = app();
    assert!(a.testlist.select("ppl-me"));
    let hour = crate::gametime::hour_of_day(a.total_play_secs());
    assert_ne!(hour, 12);
    a.handle_key(KeyEvent::new(KeyCode::F(10), KeyModifiers::NONE));
    assert_eq!(crate::gametime::hour_of_day(a.total_play_secs()), hour, "F10 ran the jump");
    assert!(a.testlist.select("ppl-me"));
    a.handle_key(KeyEvent::new(KeyCode::F(11), KeyModifiers::NONE));
    assert_eq!(crate::gametime::hour_of_day(a.total_play_secs()), 12, "F11 did not run the jump");
    assert_eq!(a.testlist.selected().2, 1, "F11 again should run the next variant");
    crate::weather::pin(None);
}

#[test]
fn commands_wait_for_the_secret_and_then_work() {
    let mut a = app();
    let start = (a.player.x, a.player.y);
    a.execute_command("tp 40 -120");
    assert_eq!((a.player.x, a.player.y), start, "tp worked while locked");
    a.jump.unlocked = true;
    a.execute_command("tp 40 -120");
    assert!(cheb((a.player.x, a.player.y), (40, -120)) <= 3);
    a.execute_command("back");
    assert_eq!((a.player.x, a.player.y), start);
    a.execute_command("time 9:30");
    assert_eq!(crate::gametime::hour_of_day(a.total_play_secs()), 9);
    a.execute_command("give wood 7");
    assert_eq!(a.player.wood, 7);
    a.execute_command("give salt 2");
    assert_eq!(a.player.items.iter().filter(|i| i.name == "salt").count(), 2);
    a.execute_command("weather storm");
    assert_eq!(a.current_weather(), Weather::Thunderstorm);
    a.execute_command("weather auto");
    assert_eq!(crate::weather::pinned(), None);
    a.execute_command("camp 2 3 1");
    assert_eq!(a.camp.tiers, [2, 3, 1]);
    a.execute_command("speed 2");
    assert_eq!(a.jump.speed(), 2.0);
    // The game's own `camp` and `cook` still open the menu.
    assert!(!is_cmd("camp") && !is_cmd("cook") && is_cmd("cook carp stew") && is_cmd("where"));
}

// ---- farms ----

const FARMS: &[(Thing, i32)] = &[
    (Farm(FarmSpot::Gate, None), 2),
    (Farm(FarmSpot::Hut, None), 1),
    (Farm(FarmSpot::Store, None), 2),
    (Farm(FarmSpot::Field(Grow::Ripe), None), 3),
    (Farm(FarmSpot::Field(Grow::Ploughed), None), 3),
    (Farm(FarmSpot::Gate, Some(FarmWhen::Acts(&[Act::Plough], 5.0, 20.0))), 4),
    (Farm(FarmSpot::Gate, Some(FarmWhen::Acts(&[Act::Feed], 4.5, 8.5))), 4),
    (Farm(FarmSpot::Gate, Some(FarmWhen::Acts(&[Act::Rest], 11.0, 15.0))), 4),
    (Farm(FarmSpot::Store, Some(FarmWhen::Stocked)), 2),
    (Farm(FarmSpot::Hut, Some(FarmWhen::Rain)), 1),
];

/// What a farm finder promised holds at the minute it chose.
fn check_farm(w: &World, f: &Found, spot: FarmSpot, when: Option<FarmWhen>) {
    let seed = w.seed;
    let farm = farm_by_town(f.town.expect("a farm town"), seed).expect("the farm");
    let t = f.minute.unwrap_or(0.0);
    match spot {
        FarmSpot::Hut => assert_eq!(f.build.map(|b| b.kind), Some(K::FarmHut)),
        FarmSpot::Store if when.is_none() => assert_eq!(f.at, farm.store.door),
        FarmSpot::Gate if when.is_none() => assert_eq!(f.at, farm.gate),
        FarmSpot::Field(g) => {
            let (fi, field) = farm.field_at(f.at.0, f.at.1).expect("beside a field tile");
            let i = field.index_of(f.at.0, f.at.1).unwrap();
            assert!(grow_is(g, crate::farms::life::look(&farm, fi, i, t, seed).stage), "{g:?} at {:?}", f.at);
        }
        _ => {}
    }
    match when {
        Some(FarmWhen::Acts(acts, ..)) => {
            let ok = (0..farm.farmers).any(|k| crate::farms::life::farmer_at(&farm, k, t, seed).is_some_and(|p| acts.contains(&p.act) && p.tile == f.at));
            assert!(ok, "no farmer at {acts:?} on {:?} at minute {t}", f.at);
        }
        Some(FarmWhen::Rain) => {
            let p = crate::farms::life::day_plan(&farm, (t / FARM_DAY).floor() as i64, seed);
            assert!(p.rain >= 0.8 || p.storm);
        }
        Some(FarmWhen::Stocked) => {
            assert!(crate::farms::life::deposited(&farm, t, seed).iter().map(|e| e.1).sum::<u32>() >= 15);
        }
        None => {}
    }
}

#[test]
fn finders_farms() {
    check(SEED_A, FARMS, true);
    check(seed_b(), FARMS, false);
}

/// The farm the player stands at or beside.
fn farm_here(a: &App) -> FarmRef {
    crate::farms::farms_near(a.player.x, a.player.y, a.world.seed)
        .min_by_key(|f| cheb(f.gate, (a.player.x, a.player.y)))
        .expect("not at a farm")
}

#[test]
fn a_farm_moment_moves_the_clock_to_it() {
    let mut a = app();
    let before = a.farm_clock();
    a.run_steps(vec![Go(Farm(FarmSpot::Gate, Some(FarmWhen::Acts(&[Act::Plough], 5.0, 20.0))))], "plough".into());
    let t = a.farm_clock();
    assert!(t > before);
    let farm = farm_here(&a);
    let ploughing = (0..farm.farmers).any(|k| crate::farms::life::farmer_at(&farm, k, t, a.world.seed).is_some_and(|p| p.act == Act::Plough));
    assert!(ploughing, "nobody ploughing at the minute jumped to");
    assert!(standable(&a.world, a.player.x, a.player.y));
}

#[test]
fn memberships_cap_and_lapse() {
    let mut a = app();
    let Jump::Go(v) = jump_for("fm-cap", "Farms") else { panic!() };
    a.run_steps(v[0].steps.to_vec(), "cap".into());
    assert_eq!(a.farm_ledger.members.len(), 4, "{:?}", a.farm_ledger.members);
    let Scene::CropStore { town, .. } = a.scene else { panic!("the store did not open") };
    assert!(a.farm_ledger.member(town).is_none(), "joined the store being tested");
    let Jump::Go(v) = jump_for("fm-lapse", "Farms") else { panic!() };
    a.run_steps(v[0].steps.to_vec(), "owed".into());
    let week = crate::farms::ledger::week_of(a.farm_clock());
    assert_eq!(a.farm_ledger.due(week).len(), 1);
    a.run_steps(v[1].steps.to_vec(), "lapse".into());
    let n = a.farm_ledger.members.len();
    a.tick_farm_ledger();
    assert_eq!(a.farm_ledger.members.len(), n - 1, "the overdue membership did not lapse");
}

#[test]
fn farm_cooking_and_the_tavern_bar() {
    let mut a = app();
    let Jump::Go(v) = jump_for("fm-cook", "Farms") else { panic!() };
    a.run_steps(v[0].steps.to_vec(), "cook".into());
    assert_eq!(a.camp_cookbook_sel(), crate::cooking::index_of("oat-porridge"));
    assert!(a.player.bait.count(&crate::crops::bait_id("oats")) >= 2);
    assert!(a.player.bait.count(&crate::crops::bait_id("milk")) >= 1);
    crate::weather::pin(None);
    let Jump::Go(v) = jump_for("in-tavern", "Interiors") else { panic!() };
    a.run_steps(v[2].steps.to_vec(), "bar".into());
    assert!(a.indoors.is_some(), "not inside the tavern");
    let plan = a.indoors.as_ref().unwrap().plan.clone();
    let bar = plan.items.iter().find(|i| i.kind == crate::interior::Furn::Bar).expect("a bar");
    // Walk up to the bar: within reach of it, or its rod rack opened.
    for _ in 0..400 {
        if !matches!(a.scene, Scene::Overworld) {
            break;
        }
        a.tick();
    }
    let near = a.indoors.as_ref().is_some_and(|i| (bar.x - 1..=bar.x + bar.w).contains(&i.cell.0) && (bar.y - 1..=bar.y + bar.h).contains(&i.cell.1));
    assert!(near || matches!(a.scene, Scene::RodShop { .. }), "did not get to the bar");
}

#[test]
fn farm_commands() {
    let mut a = app();
    a.jump.unlocked = true;
    a.execute_command("farmday feed");
    farm_here(&a);
    a.execute_command("member 2");
    assert_eq!(a.farm_ledger.members.len(), 2);
    assert!(matches!(a.scene, Scene::CropStore { .. }));
    assert!(is_cmd("farmday rain") && !is_cmd("farmday") && !is_cmd("member"));
}
