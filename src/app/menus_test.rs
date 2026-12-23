//! Every menu is a centred popup over a live world (ui-popups.md).

use super::*;
use ratatui::{backend::TestBackend, Terminal};

/// Every menu scene the tests can build, by name, as a setup on a fresh
/// app standing in the overworld.
pub(crate) fn menus() -> Vec<(&'static str, fn(&mut App))> {
    vec![
        ("rod shop", |a| a.scene = Scene::RodShop { cursor: 0 }),
        ("skill tree", |a| a.scene = Scene::FishingSchool { cursor: 0, tab: 0 }),
        ("fishdex", |a| a.scene = Scene::Fishdex(Fishdex::new())),
        ("notes", |a| a.scene = Scene::Notes(NotesBuf::from_text("a line\nanother"))),
        ("pack inventory", |a| a.open_pack(crate::pack::Page::Inventory)),
        ("pack gear", |a| a.open_pack(crate::pack::Page::Equipment)),
        ("pack talismans", |a| a.open_pack(crate::pack::Page::Accessories)),
        ("pack workbench", |a| a.open_pack(crate::pack::Page::Workbench)),
        ("pack journal", |a| a.open_pack(crate::pack::Page::Journal)),
        ("help controls", |a| a.scene = Scene::Help(HelpTopic::Controls)),
        ("help commands", |a| a.scene = Scene::Help(HelpTopic::Commands)),
        ("stats", |a| a.scene = Scene::Stats),
        ("settings", |a| a.scene = Scene::Settings),
        ("quests", |a| a.scene = Scene::Quests { cursor: 0 }),
        ("map", |a| a.scene = Scene::Map { cam: crate::iso::relief::MapCam::at((a.player.x, a.player.y)) }),
        ("debug", |a| a.scene = Scene::Debug { cursor: 0 }),
        ("loot pool", |a| a.scene = Scene::LootPool { cursor: 0 }),
        ("fishmonger", |a| a.scene = Scene::Fishmonger { cursor: 0, step: FishmongerStep::PickFish }),
        ("fishmonger qty", |a| {
            a.scene = Scene::Fishmonger { cursor: 0, step: FishmongerStep::PickQuantity { picked: "Trout".into(), max: 4 } }
        }),
        ("mining", |a| {
            let ore = &crate::mining::ORES[0];
            a.scene = Scene::Mining(crate::mining::Mining::new(0, 0, a.world.dim, ore));
        }),
        ("tackle shop", |a| a.scene = Scene::TackleShop { slot_idx: 0, cursor: 0 }),
        ("bait shop", |a| a.scene = Scene::BaitShop { cursor: 0, from: None }),
        ("shipwright", |a| a.scene = Scene::Shipwright { cursor: 0 }),
        ("chopping", |a| {
            let mut r = 7;
            a.scene = Scene::Chopping(Box::new(crate::chop::Chopping::new(1, &mut r)));
        }),
        ("achievements", |a| a.scene = Scene::Achievements { cursor: 0 }),
        ("bug catch", |a| {
            let mut r = 7;
            let id = crate::bugs::defs().first().map(|d| d.id.clone()).unwrap_or_default();
            a.scene = Scene::BugCatch(crate::bug_catch::BugCatch::new(id, (0, 0), &mut r, 0, 0.0));
        }),
        ("scales", |a| a.scene = Scene::Scales { cursor: 0 }),
        ("lure bench", |a| a.scene = Scene::LureBench { cursor: 0 }),
        ("blacksmith", |a| a.scene = Scene::Blacksmith { cursor: 0 }),
        ("sell gear", |a| a.scene = Scene::SellGear { cursor: 0 }),
        ("smelt", |a| a.scene = Scene::Smelt { cursor: 0, typed: String::new() }),
        ("forge", |a| a.scene = Scene::Forge { cursor: 0, typed: String::new() }),
        ("camp", |a| a.open_camp_menu(false, false)),
        ("cookbook", |a| a.open_camp_menu(true, true)),
        ("palette", |a| a.mode = Mode::Command("w".into())),
        ("dialogue", |a| {
            let npc = crate::npc::npcs().iter().find(|n| !n.dialogue.is_empty()).unwrap();
            a.scene = Scene::Dialogue { npc, line: 0 };
            a.begin_talk(dialogue::Who::Roster);
            a.pop.talk.as_mut().unwrap().full = true;
        }),
        ("staff line", |a| {
            let npc = crate::wayfarer::Kind::Resident.npc();
            a.talk_line(npc, "Keeper", "keeper", "\"Rods behind the bar, if you want one.\"".into(), dialogue::LineAct::Rods);
            a.pop.talk.as_mut().unwrap().full = true;
        }),
        ("crop store", |a| {
            a.saved_play_secs = 60 * 1440 * 6 + 9 * 3600;
            let f = crate::farms::farms_in(-600, -300, -400, -150, a.world.seed).into_iter().next().expect("a farm");
            (a.player.x, a.player.y) = f.store_step;
            a.use_adjacent(f.store.door);
        }),
    ]
}

pub(crate) fn app() -> App {
    let mut a = App::fresh();
    a.scene = Scene::Overworld;
    a
}

pub(crate) fn draw(a: &mut App, w: u16, h: u16) -> ratatui::buffer::Buffer {
    let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
    t.draw(|f| a.render(f)).unwrap();
    t.backend().buffer().clone()
}

fn is_world(buf: &ratatui::buffer::Buffer, x: u16, y: u16) -> bool {
    buf[(x, y)].style().bg == Some(crate::kitty::SENTINEL)
}

#[test]
fn every_menu_is_a_centred_popup_over_the_world() {
    for (name, setup) in menus() {
        let mut a = app();
        setup(&mut a);
        let buf = draw(&mut a, 200, 60);
        let r = popup::last().unwrap_or_else(|| panic!("{name}: drew no popup"));
        let v = Rect::new((200 - MAX_W) / 2, (60 - MAX_H) / 2, MAX_W, MAX_H - STATUS_H);
        // The world is still on screen round it: the middle of each edge
        // of the world view is kitty surface, not menu. (Corners hold the
        // HUD: almanac, log and purse.)
        let (mx, my) = (v.x + v.width / 2, v.y + v.height / 2);
        for (x, y) in [(v.x + 1, my), (v.right() - 2, my), (mx, v.y + 1), (mx, v.bottom() - 2)] {
            let docked = matches!(name, "dialogue" | "staff line");
            if docked && y > my {
                continue; // docked on the bottom edge by design
            }
            assert!(is_world(&buf, x, y), "{name}: corner ({x},{y}) covered, popup {r:?}");
        }
        assert!(r.width < v.width && r.height < v.height, "{name}: fullscreen {r:?}");
        if !matches!(name, "dialogue" | "staff line") {
            let (l, rt) = (r.x - v.x, v.right() - r.right());
            let (t, b) = (r.y - v.y, v.bottom() - r.bottom());
            assert!(l.abs_diff(rt) <= 1 && t.abs_diff(b) <= 1, "{name}: off centre {r:?}");
        }
    }
}

#[test]
fn tiny_terminals_do_not_panic_with_any_menu() {
    for (_, setup) in menus() {
        for (w, h) in [(1, 1), (10, 4), (60, 20), (100, 30), (139, 29), (140, 30), (141, 31)] {
            let mut a = app();
            setup(&mut a);
            draw(&mut a, w, h);
        }
    }
}

pub(crate) fn dump(buf: &ratatui::buffer::Buffer) -> String {
    let mut s = String::new();
    for y in 0..buf.area.height {
        for x in 0..buf.area.width {
            let c = &buf[(x, y)];
            s.push_str(if is_world(buf, x, y) { "." } else if c.symbol().is_empty() { " " } else { c.symbol() });
        }
        s.push('\n');
    }
    s
}

/// Text dumps of every popup, for reading by eye: world cells print as
/// `.`. `cargo test --release dump_popups -- --ignored`, output in
/// /tmp/fishcli-popup-dumps.
#[test]
#[ignore]
fn dump_popups() {
    let dir = std::path::Path::new("/tmp/fishcli-popup-dumps");
    std::fs::create_dir_all(dir).unwrap();
    for (name, setup) in menus() {
        for (w, h) in [(200, 60), (140, 30), (100, 30)] {
            let mut a = app();
            setup(&mut a);
            let buf = draw(&mut a, w, h);
            std::fs::write(dir.join(format!("{}-{w}x{h}.txt", name.replace(' ', "-"))), dump(&buf)).unwrap();
        }
    }
}

/// What a popup costs the frame loop on top of plain play: the text
/// layer's compose time and the kitty spans the surface splits into.
/// The world bitmap is the same size either way. `cargo test --release
/// popup_cost -- --ignored --nocapture`.
#[test]
#[ignore]
fn popup_cost() {
    let n = 300;
    let mut rows = Vec::new();
    let mut all: Vec<(&'static str, fn(&mut App))> = vec![("overworld", |_| {})];
    all.extend(menus());
    for (name, setup) in all {
        let mut a = app();
        setup(&mut a);
        let mut t = Terminal::new(TestBackend::new(150, 50)).unwrap();
        t.draw(|f| a.render(f)).unwrap();
        let t0 = std::time::Instant::now();
        let mut spans = 0;
        for _ in 0..n {
            let done = t.draw(|f| a.render(f)).unwrap();
            spans = crate::kitty::scan_surface(done.buffer).len();
        }
        let us = t0.elapsed().as_secs_f64() * 1e6 / n as f64;
        rows.push(format!("{name:<16} {us:>8.1} us/frame  {spans:>3} spans"));
    }
    println!("{}", rows.join("\n"));
}

fn press(a: &mut App, code: KeyCode) {
    use crossterm::event::{KeyEventState, KeyModifiers};
    a.handle_key(KeyEvent { code, modifiers: KeyModifiers::NONE, kind: KeyEventKind::Press, state: KeyEventState::NONE });
}

fn typing(a: &mut App, s: &str) {
    for c in s.chars() {
        press(a, KeyCode::Char(c));
    }
}

#[test]
fn every_menu_key_opens_from_the_world_and_closes_again() {
    use keys::{Menu, BINDS};
    for b in BINDS {
        let mut a = app();
        let k = b.keys[0];
        press(&mut a, k);
        assert!(a.popup_open(), "{:?}: {k:?} opened nothing", b.menu);
        if b.menu == Menu::Palette {
            press(&mut a, KeyCode::Esc);
        } else if b.menu == Menu::Notes {
            // Letters type into the notebook; Esc saves and leaves.
            typing(&mut a, "n");
            assert!(matches!(&a.scene, Scene::Notes(n) if n.to_text().contains('n')));
            press(&mut a, KeyCode::Esc);
        } else {
            assert_eq!(a.open_bind(), Some(b.menu), "{:?} is not what {k:?} shows", b.menu);
            press(&mut a, k);
        }
        assert!(!a.popup_open(), "{:?}: {k:?} did not close it", b.menu);
        // Esc closes it too.
        press(&mut a, k);
        press(&mut a, KeyCode::Esc);
        assert!(!a.popup_open(), "{:?}: esc did not close it", b.menu);
    }
}

#[test]
fn esc_in_the_world_brings_up_the_settings() {
    let mut a = app();
    press(&mut a, KeyCode::Esc);
    assert!(matches!(a.scene, Scene::Settings));
}

#[test]
fn letters_in_a_text_field_never_open_menus() {
    let mut a = app();
    a.scene = Scene::NamePrompt(String::new());
    typing(&mut a, "iqgmcbe");
    assert!(matches!(&a.scene, Scene::NamePrompt(s) if s == "iqgmcbe"));
    let mut a = app();
    press(&mut a, KeyCode::Char(':'));
    typing(&mut a, "iqm");
    assert!(matches!(&a.mode, Mode::Command(s) if s == "iqm"));
    assert!(matches!(a.scene, Scene::Overworld));
}

#[test]
fn the_palette_runs_commands_and_the_hidden_one() {
    let mut a = app();
    press(&mut a, KeyCode::Char(':'));
    typing(&mut a, "stats");
    press(&mut a, KeyCode::Enter);
    assert!(matches!(a.scene, Scene::Stats) && matches!(a.mode, Mode::Insert));
    let mut a = app();
    press(&mut a, KeyCode::Char('/'));
    typing(&mut a, "supersecretdebugmenu");
    press(&mut a, KeyCode::Enter);
    assert!(matches!(a.scene, Scene::Debug { .. }), "the debug console did not open");
}

#[test]
fn a_click_outside_a_popup_closes_it_and_never_walks() {
    let mut a = app();
    let at = (a.player.x, a.player.y);
    a.scene = Scene::Stats;
    draw(&mut a, 200, 60);
    assert!(!a.on_popup(26, 6));
    a.popup_mouse(popup::PopMouse::Down, 26, 6);
    assert!(matches!(a.scene, Scene::Overworld));
    for _ in 0..30 {
        a.tick();
    }
    assert_eq!((a.player.x, a.player.y), at);
    assert!(a.walk_path.is_empty());
    // Inside: it stays up.
    a.scene = Scene::Stats;
    draw(&mut a, 200, 60);
    let r = popup::last().unwrap();
    a.popup_mouse(popup::PopMouse::Down, r.x + 2, r.y + 2);
    assert!(matches!(a.scene, Scene::Stats));
}

#[test]
fn the_world_keeps_running_behind_a_menu() {
    let mut a = app();
    a.wayfarers = Default::default();
    a.villagers = Default::default();
    // Stand on a long road until somebody comes along it.
    let mut ways = crate::roads::ways_near(-400, -500, 400, -20, a.world.seed);
    ways.sort_by_key(|w| w.id);
    let w = ways.iter().find(|w| w.pts.len() >= 60).expect("a road north of home");
    let p = w.pts[w.pts.len() / 2];
    (a.player.x, a.player.y) = (p.0.round() as i32, p.1.round() as i32);
    for _ in 0..400_000 {
        a.anim_tick += 1;
        a.tick_people();
        if !a.world.people.is_empty() {
            break;
        }
    }
    assert!(!a.world.people.is_empty(), "nobody on the road");
    a.scene = Scene::Quests { cursor: 0 };
    let before: Vec<(f32, f32)> = a.world.people.iter().map(|w| w.pos).collect();
    let t0 = a.anim_tick;
    for _ in 0..60 {
        a.tick();
    }
    assert!(matches!(a.scene, Scene::Quests { .. }));
    assert_eq!(a.anim_tick, t0 + 60);
    let after: Vec<(f32, f32)> = a.world.people.iter().map(|w| w.pos).collect();
    assert_ne!(before, after, "the road stood still behind the menu");
    // And the world is drawn under it.
    let buf = draw(&mut a, 200, 60);
    assert!(is_world(&buf, 30, 10));
}

#[test]
fn a_cast_holds_while_a_popup_is_up() {
    let mut a = app();
    let fish = &crate::fishlist::fish()[0];
    a.cast = Some(CastState {
        phase: CastPhase::Biting,
        fish,
        bobber: (a.player.x, a.player.y + 2),
        cast_pos: 0.0,
        cast_vel: 0.0,
        cast_strength: 0.5,
        wait_ticks_left: 0,
        bite_ticks_left: 5,
        flew_at: 0,
        bit_at: 0,
        hotspot: false,
    });
    a.scene = Scene::Stats;
    for _ in 0..40 {
        a.tick();
    }
    assert!(a.cast.is_some(), "the fish slipped off behind the menu");
}

fn school(a: &mut App, pts: u32) {
    a.daily_bonus_points = pts;
    a.scene = Scene::FishingSchool { cursor: 0, tab: 0 };
}

#[test]
fn skill_school_learns_walks_and_gates_tiers() {
    let mut a = app();
    school(&mut a, 10);
    press(&mut a, KeyCode::Enter);
    assert_eq!(a.skill_tree.rank("ang-quick-strike"), 1);
    assert!(a.skill_flash.as_ref().is_some_and(|(id, _)| id == "ang-quick-strike"));
    // Tier II is shut at one Angler point: the step down lands but cannot learn.
    press(&mut a, KeyCode::Char('j'));
    let Scene::FishingSchool { cursor, .. } = a.scene else { panic!() };
    assert_eq!(crate::skill_tree::tier_of(crate::skill_tree::nodes_in_tree(crate::skill_tree::TreeBranch::Angler)[cursor]), 1);
    press(&mut a, KeyCode::Enter);
    assert_eq!(a.skill_tree.spent, 1);
    press(&mut a, KeyCode::Char('k'));
    press(&mut a, KeyCode::Enter);
    press(&mut a, KeyCode::Char('j'));
    press(&mut a, KeyCode::Enter);
    assert_eq!(a.skill_tree.spent, 3);
    // Branch switch by number and tab.
    press(&mut a, KeyCode::Char('5'));
    assert!(matches!(a.scene, Scene::FishingSchool { tab: 4, .. }));
    press(&mut a, KeyCode::Tab);
    assert!(matches!(a.scene, Scene::FishingSchool { tab: 0, .. }));
}

#[test]
fn skill_school_asks_for_its_picture() {
    let mut a = app();
    school(&mut a, 6);
    press(&mut a, KeyCode::Enter);
    let buf = draw(&mut a, 150, 49);
    let text = dump(&buf);
    assert!(text.contains("Quick Strike"), "{text}");
    assert!(text.contains("Tier I"), "{text}");
}

/// `FISHCLI_SKILL_STILL=/tmp/tree.png cargo test skill_tree_still -- --ignored`
#[test]
#[ignore]
fn skill_tree_still() {
    let out = std::env::var("FISHCLI_SKILL_STILL").unwrap_or("/tmp/fishcli-skill-tree.png".into());
    let mut a = app();
    school(&mut a, 40);
    for _ in 0..4 {
        press(&mut a, KeyCode::Enter);
    }
    press(&mut a, KeyCode::Char('j'));
    for _ in 0..3 {
        press(&mut a, KeyCode::Enter);
    }
    press(&mut a, KeyCode::Char('l'));
    press(&mut a, KeyCode::Enter);
    press(&mut a, KeyCode::Char('j'));
    press(&mut a, KeyCode::Enter);
    // Mid-animation of the last rank.
    a.anim_tick = a.skill_flash.as_ref().map_or(0, |f| f.1) + 8;
    let _ = crate::kitty::take_panel();
    let buf = draw(&mut a, 150, 49);
    println!("{}", dump(&buf));
    let p = crate::kitty::take_panel().expect("no panel requested");
    let (cw, ch) = crate::kitty::cell_px();
    let (w, h) = (p.cols as i32 * cw, p.rows as i32 * ch);
    let mut px = vec![0u8; (w * h * 4) as usize];
    let t0 = std::time::Instant::now();
    (p.draw)(&mut px, w, h);
    println!("draw {:.1} ms", t0.elapsed().as_secs_f64() * 1000.0);
    let f = std::fs::File::create(&out).unwrap();
    let mut e = png::Encoder::new(std::io::BufWriter::new(f), w as u32, h as u32);
    e.set_color(png::ColorType::Rgba);
    e.set_depth(png::BitDepth::Eight);
    e.write_header().unwrap().write_image_data(&px).unwrap();
    println!("wrote {out} {w}x{h}");
}
