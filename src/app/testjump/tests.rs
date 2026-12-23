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
                    assert!(s.steps.iter().any(|x| matches!(x, Go(Build(..)) | Go(Layout(..)))), "{id}: Enter without a building");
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
            + a.player.items.iter().filter(|it| it.name.eq_ignore_ascii_case(ing.id)).count();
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
