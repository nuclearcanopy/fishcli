//! The world's key map, in one table: what each menu key opens, and the
//! keys the world itself owns. Help, the status bar and the tests read
//! it from here (docs/context/ui-popups.md).
//!
//! There are no modes. In the world a menu key opens its menu; in a menu
//! the menu's own keys win, and its bind key (or Esc) closes it. While a
//! text field has focus (name prompt, notes, filters, the palette, ore
//! names) letters type and nothing here fires.

use super::{App, HelpTopic, Mode, NotesBuf, Scene};
use crate::fishdex::Fishdex;
use crate::pack::Page;
use crossterm::event::KeyCode;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Menu {
    Pack,
    Gear,
    Talismans,
    Journal,
    Quests,
    Skills,
    Stats,
    Achievements,
    Fishdex,
    Cookbook,
    Camp,
    Map,
    Notes,
    Settings,
    Help,
    Palette,
}

pub struct Bind {
    pub keys: &'static [KeyCode],
    pub menu: Menu,
    /// What the key reads as in help and the status bar.
    pub cap: &'static str,
    pub what: &'static str,
}

use KeyCode::{Char, F};

pub const BINDS: &[Bind] = &[
    Bind { keys: &[Char('i')], menu: Menu::Pack, cap: "i", what: "inventory (the pack)" },
    Bind { keys: &[Char('g')], menu: Menu::Gear, cap: "g", what: "gear: what you wear" },
    Bind { keys: &[Char('t')], menu: Menu::Talismans, cap: "t", what: "talismans and accessories" },
    Bind { keys: &[Char('r')], menu: Menu::Journal, cap: "r", what: "journal: records of your finds" },
    Bind { keys: &[Char('q')], menu: Menu::Quests, cap: "q", what: "quests, the daily and the bounty" },
    Bind { keys: &[Char('u')], menu: Menu::Skills, cap: "u", what: "skill tree: spend skill points" },
    Bind { keys: &[Char('p')], menu: Menu::Stats, cap: "p", what: "player stats" },
    Bind { keys: &[Char('v')], menu: Menu::Achievements, cap: "v", what: "achievements" },
    Bind { keys: &[Char('e')], menu: Menu::Fishdex, cap: "e", what: "fishdex" },
    Bind { keys: &[Char('b')], menu: Menu::Cookbook, cap: "b", what: "cookbook" },
    Bind { keys: &[Char('c')], menu: Menu::Camp, cap: "c", what: "camp menu" },
    Bind { keys: &[Char('m')], menu: Menu::Map, cap: "m", what: "map of where you've been" },
    Bind { keys: &[Char('n')], menu: Menu::Notes, cap: "n", what: "notebook" },
    Bind { keys: &[Char('o')], menu: Menu::Settings, cap: "o / esc", what: "settings (esc too, when nothing else is up)" },
    Bind { keys: &[Char('?'), F(1)], menu: Menu::Help, cap: "? / F1", what: "this help" },
    Bind { keys: &[Char(':'), Char('/')], menu: Menu::Palette, cap: ": or /", what: "command palette: type a command, enter runs it" },
];

/// Keys the world uses for itself, which no menu bind may take.
pub const WORLD: &[(&[KeyCode], &str, &str)] = &[
    (&[Char('f')], "f", "use what you face: talk, door, water"),
    (&[Char('x')], "x", "inspect what you face"),
    (&[Char(' ')], "space", "cast / set strength / hook on ! / reel in"),
    (&[Char('w'), Char('a'), Char('s'), Char('d'), KeyCode::Up, KeyCode::Down, KeyCode::Left, KeyCode::Right], "wasd / arrows", "walk about inside a building"),
    (&[KeyCode::Esc], "esc", "cancel a cast; closes any menu"),
    (&[F(7), F(8), F(9), F(10)], "F7-F10", "playtest checklist: prev, next, hide, tick"),
];

/// The bind a key is, exactly as pressed.
pub fn bind_for(code: KeyCode) -> Option<Menu> {
    BINDS.iter().find(|b| b.keys.contains(&code)).map(|b| b.menu)
}

/// The bind a key press is in the world, where Shift does not matter.
pub fn world_bind(code: KeyCode) -> Option<Menu> {
    bind_for(match code {
        Char(c) => Char(c.to_ascii_lowercase()),
        c => c,
    })
}

/// The status bar legend.
pub fn legend() -> String {
    "click walk  ·  f use  ·  i pack  ·  q quests  ·  c camp  ·  m map  ·  ? keys  ·  : command".to_string()
}

impl App {
    /// Open a menu from the world.
    pub(crate) fn open_menu(&mut self, m: Menu) {
        self.menu = None;
        match m {
            Menu::Pack => self.open_pack(Page::Inventory),
            Menu::Gear => self.open_pack(Page::Equipment),
            Menu::Talismans => self.open_pack(Page::Accessories),
            Menu::Journal => self.open_pack(Page::Journal),
            Menu::Quests => self.scene = Scene::Quests { cursor: 0 },
            Menu::Skills => self.scene = Scene::FishingSchool { cursor: 0, tab: 0 },
            Menu::Stats => self.scene = Scene::Stats,
            Menu::Achievements => self.scene = Scene::Achievements { cursor: 0 },
            Menu::Fishdex => {
                self.narrator.say("You leaf through the fishdex.");
                self.scene = Scene::Fishdex(Fishdex::new());
            }
            Menu::Cookbook | Menu::Camp => {
                let k = self.is_near_cooking_pot();
                self.open_camp_menu(m == Menu::Cookbook, k);
            }
            Menu::Map => {
                self.mark_seen_around_player();
                self.scene = Scene::Map { offset: (0, 0) };
            }
            Menu::Notes => {
                self.narrator.say("You open your notebook.");
                self.scene = Scene::Notes(NotesBuf::from_text(&crate::notes::load()));
            }
            Menu::Settings => self.scene = Scene::Settings,
            Menu::Help => self.scene = Scene::Help(HelpTopic::Controls),
            Menu::Palette => self.mode = Mode::Command(String::new()),
        }
        if m != Menu::Palette {
            self.mode = Mode::Insert;
        }
    }

    /// The menu that is up, as its bind knows it, if its bind key is
    /// free to close it (no text field focused).
    pub(crate) fn open_bind(&self) -> Option<Menu> {
        if matches!(self.mode, Mode::Command(_)) {
            return None;
        }
        if let Some(p) = &self.camp_rt.panel {
            return Some(if p.tab == super::camp::Tab::Cook { Menu::Cookbook } else { Menu::Camp });
        }
        Some(match &self.scene {
            Scene::Pack(p) if !p.editing => match p.page {
                Page::Inventory => Menu::Pack,
                Page::Equipment => Menu::Gear,
                Page::Accessories => Menu::Talismans,
                Page::Journal => Menu::Journal,
                Page::Workbench => return None,
            },
            Scene::Quests { .. } => Menu::Quests,
            Scene::FishingSchool { .. } => Menu::Skills,
            Scene::Stats => Menu::Stats,
            Scene::Achievements { .. } => Menu::Achievements,
            Scene::Fishdex(d) if !d.editing_filter => Menu::Fishdex,
            Scene::Map { .. } => Menu::Map,
            Scene::Settings => Menu::Settings,
            Scene::Help(_) => Menu::Help,
            _ => return None,
        })
    }

    /// A key pressed while a menu is up: its own bind closes it, and in
    /// the pack another page's bind turns to that page. True if used.
    pub(crate) fn menu_bind_key(&mut self, code: KeyCode) -> bool {
        let (Some(open), Some(want)) = (self.open_bind(), bind_for(code)) else {
            return false;
        };
        if want == open {
            if self.camp_rt.panel.is_some() {
                self.camp_rt.panel = None;
            } else {
                self.scene = Scene::Overworld;
            }
            return true;
        }
        let page = |m: Menu| match m {
            Menu::Pack => Some(Page::Inventory),
            Menu::Gear => Some(Page::Equipment),
            Menu::Talismans => Some(Page::Accessories),
            Menu::Journal => Some(Page::Journal),
            _ => None,
        };
        if let (Scene::Pack(p), Some(to)) = (&mut self.scene, page(want)) {
            p.page = to;
            return true;
        }
        if let (Some(panel), Menu::Camp | Menu::Cookbook) = (self.camp_rt.panel.as_mut(), want) {
            panel.tab = if want == Menu::Cookbook { super::camp::Tab::Cook } else { super::camp::Tab::Camp };
            panel.sel = 0;
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_two_world_keys_collide() {
        let mut seen: Vec<KeyCode> = Vec::new();
        let all = BINDS.iter().flat_map(|b| b.keys.iter()).chain(WORLD.iter().flat_map(|w| w.0.iter()));
        for k in all {
            assert!(!seen.contains(k), "{k:?} is bound twice");
            seen.push(*k);
        }
        // Menu binds are lowercase letters or symbols; nothing hangs off
        // the indoor walk keys or the menus' own j/k/h/l navigation.
        for b in BINDS {
            for k in b.keys {
                assert!(!matches!(k, Char('h' | 'j' | 'k' | 'l' | 'w' | 'a' | 's' | 'd')), "{k:?} is a movement key");
            }
        }
    }

    #[test]
    fn every_menu_has_exactly_one_bind() {
        use Menu::*;
        for m in [Pack, Gear, Talismans, Journal, Quests, Skills, Stats, Achievements, Fishdex, Cookbook, Camp, Map, Notes, Settings, Help, Palette] {
            assert_eq!(BINDS.iter().filter(|b| b.menu == m).count(), 1, "{m:?}");
        }
    }
}
