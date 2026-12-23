//! The pack: one big menu for equipment, accessories, storage and the
//! workbench. Equipment is a drawn body with a chip per slot; pieces are
//! dragged from the loose list onto the body (and back) with the mouse,
//! or moved with the keyboard. Talismans are dragged between the loose
//! pile and the accessory bag the same way.
//!
//! The menu holds only UI state. It reads the stores through [`Data`] and
//! answers input with an [`Action`] for the app to carry out, so every
//! change to the player still goes through one place.

use crate::accessories::{self, Recipe, TalismanId};
use crate::effects::{self, Ctx, Instrument, Stat, Tracker};
use crate::equipment::{BodySlot, Piece};
use crate::inventory::{Key, Sources, Stack, Tab, View};
use crate::theme;
use crossterm::event::KeyCode;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Equipment,
    Accessories,
    Inventory,
    Workbench,
    Journal,
}

impl Page {
    pub const ALL: [Page; 5] = [Page::Equipment, Page::Accessories, Page::Inventory, Page::Workbench, Page::Journal];

    pub fn label(self) -> &'static str {
        match self {
            Page::Equipment => "equipment",
            Page::Accessories => "accessories",
            Page::Inventory => "inventory",
            Page::Workbench => "workbench",
            Page::Journal => "journal",
        }
    }

    fn index(self) -> usize {
        Page::ALL.iter().position(|p| *p == self).unwrap()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListId {
    Gear,
    Inv,
    Bag,
    Loose,
    Craft,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hit {
    Page(Page),
    Tab(Tab),
    Sort,
    Slot(BodySlot),
    Row(ListId, usize),
    Area(ListId),
    Journal(crate::journal::Target),
}

/// What is being dragged.
#[derive(Clone, Debug, PartialEq)]
pub enum Payload {
    /// A loose piece of equipment.
    Piece(Piece),
    /// A piece being taken off its slot.
    Worn(BodySlot, Piece),
    /// A loose talisman.
    Loose(TalismanId),
    /// A talisman being taken out of the bag.
    Bagged(TalismanId),
}

#[derive(Clone, Debug)]
pub struct Drag {
    pub payload: Payload,
    pub label: String,
    pub rarity: u8,
    pub from: (u16, u16),
    pub at: (u16, u16),
    /// Moved off the cell it was picked up on: a real drag, not a click.
    pub live: bool,
}

/// What the menu asks the app to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Equip(Piece),
    Unequip(BodySlot),
    BagIn(TalismanId),
    BagOut(TalismanId),
    Craft(usize),
    UseBait(String),
    Close,
    Say(String),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mouse {
    Down,
    Up,
    Drag,
    Moved,
    Right,
    ScrollUp,
    ScrollDown,
}

/// Everything the menu reads.
pub struct Data<'a> {
    pub src: Sources<'a>,
    pub ctx: &'a Ctx,
    pub tracker: &'a Tracker,
    /// Watch, weather glass, astrolabe.
    pub knows: [bool; 3],
    /// Live stat totals from talismans and wear, non-zero only.
    pub totals: Vec<(Stat, f32)>,
    pub recipes: &'a [(Recipe, bool)],
    pub finds: &'a crate::discoveries::Ledger,
}

impl Data<'_> {
    fn knows(&self, i: Instrument) -> bool {
        self.knows[match i {
            Instrument::Watch => 0,
            Instrument::WeatherGlass => 1,
            Instrument::Astrolabe => 2,
        }]
    }
}

/// Slots down the left side of the body and the figure row each points at.
const LEFT: [(BodySlot, u16); 10] = [
    (BodySlot::Head, 0),
    (BodySlot::Eyes, 1),
    (BodySlot::Ears, 2),
    (BodySlot::Neck, 4),
    (BodySlot::Torso, 7),
    (BodySlot::Wrist, 9),
    (BodySlot::Hands, 11),
    (BodySlot::Waist, 12),
    (BodySlot::Legs, 15),
    (BodySlot::Feet, 19),
];

/// Slots down the right side: the back, the rod and its rig, the ring
/// hand and the tool.
const RIGHT: [(BodySlot, u16); 8] = [
    (BodySlot::Back, 5),
    (BodySlot::Rod, 7),
    (BodySlot::Reel, 8),
    (BodySlot::Line, 9),
    (BodySlot::Float, 10),
    (BodySlot::Lure, 11),
    (BodySlot::Finger, 13),
    (BodySlot::Tool, 16),
];

const FIGURE: [&str; 20] = [
    "       .---.       ",
    "      ( o o )      ",
    "     d(  -  )b     ",
    "       \\___/       ",
    "      ___|___      ",
    "   .-'       '-.   ",
    "  /  .       .  \\  ",
    " /  /|       |\\  \\ ",
    "/  / |       | \\  \\",
    "\\_/  |       |  \\_/",
    " ||  |       |  || ",
    " @@  |_______|  @@ ",
    "     |=======|     ",
    "     |   |   |     ",
    "     |   |   |     ",
    "     |   |   |     ",
    "     |   |   |     ",
    "     |   |   |     ",
    "    _|   |   |_    ",
    "   (___/   \\___)   ",
];
const FIG_W: u16 = 19;
const CHIP_W: u16 = 26;
const LEAD: u16 = 3;
/// Width of the whole body diagram.
pub const BODY_W: u16 = CHIP_W * 2 + LEAD * 2 + FIG_W;

/// Keyboard order of the slots: down the left, then down the right.
fn slot_order() -> Vec<BodySlot> {
    LEFT.iter().chain(RIGHT.iter()).map(|(s, _)| *s).collect()
}

pub struct Pack {
    pub page: Page,
    pub inv: View,
    pub gear: View,
    pub loose: View,
    /// Keyboard slot, an index into `slot_order`.
    pub slot: usize,
    /// Equipment focus: the body (true) or the loose list.
    pub on_slots: bool,
    /// Accessories focus: the bag (true) or the loose pile.
    pub on_bag: bool,
    pub bag_cursor: usize,
    pub bag_scroll: usize,
    pub craft_cursor: usize,
    pub craft_scroll: usize,
    /// Typing into the filter of the focused list.
    pub editing: bool,
    pub drag: Option<Drag>,
    pub pointer: Option<(u16, u16)>,
    /// What the pointer was over at the last mouse report.
    hover: Option<Hit>,
    pub msg: Option<String>,
    hits: Vec<(Rect, Hit, Option<(Payload, String, u8)>)>,
    rows: [usize; 5],
    bag_sorted: Vec<TalismanId>,
    bag_sig: (usize, u64),
    pub journal: crate::journal::Journal,
}

impl Pack {
    pub fn new(page: Page) -> Pack {
        Pack {
            page,
            inv: View::new(Tab::All),
            gear: View::new(Tab::Gear),
            loose: View::new(Tab::Trinkets),
            slot: 0,
            on_slots: true,
            on_bag: false,
            bag_cursor: 0,
            bag_scroll: 0,
            craft_cursor: 0,
            craft_scroll: 0,
            editing: false,
            drag: None,
            pointer: None,
            hover: None,
            msg: None,
            hits: Vec::new(),
            rows: [10; 5],
            bag_sorted: Vec::new(),
            bag_sig: (usize::MAX, 0),
            journal: Default::default(),
        }
    }

    fn list_ix(id: ListId) -> usize {
        id as usize
    }

    fn refresh(&mut self, d: &Data) {
        match self.page {
            Page::Equipment => self.gear.refresh(&d.src),
            Page::Accessories => self.loose.refresh(&d.src),
            Page::Inventory => self.inv.refresh(&d.src),
            Page::Workbench | Page::Journal => {}
        }
        let bag = &d.src.acc.bag;
        let sig = (bag.len(), bag.iter().fold(0u64, |a, b| a.wrapping_mul(31).wrapping_add(*b as u64)));
        if sig != self.bag_sig {
            let mut v: Vec<TalismanId> = bag.iter().copied().collect();
            v.sort_by(|a, b| {
                let (da, db) = (accessories::def(*a), accessories::def(*b));
                let ra = da.map(|d| d.rarity).unwrap_or(accessories::Rarity::Common);
                let rb = db.map(|d| d.rarity).unwrap_or(accessories::Rarity::Common);
                rb.cmp(&ra).then_with(|| {
                    da.map(|d| d.name.as_str()).unwrap_or("").cmp(db.map(|d| d.name.as_str()).unwrap_or(""))
                })
            });
            self.bag_sorted = v;
            self.bag_sig = sig;
        }
        if self.bag_cursor >= self.bag_sorted.len() {
            self.bag_cursor = self.bag_sorted.len().saturating_sub(1);
        }
        if self.craft_cursor >= d.recipes.len() {
            self.craft_cursor = d.recipes.len().saturating_sub(1);
        }
    }

    /// The bagged talisman under the bag cursor.
    pub fn bag_selected(&self) -> Option<TalismanId> {
        self.bag_sorted.get(self.bag_cursor).copied()
    }

    fn hit_at(&self, col: u16, row: u16) -> Option<&(Rect, Hit, Option<(Payload, String, u8)>)> {
        self.hits.iter().rev().find(|(r, _, _)| {
            col >= r.x && col < r.x + r.width && row >= r.y && row < r.y + r.height
        })
    }

    fn view_mut(&mut self, id: ListId) -> Option<&mut View> {
        match id {
            ListId::Gear => Some(&mut self.gear),
            ListId::Inv => Some(&mut self.inv),
            ListId::Loose => Some(&mut self.loose),
            _ => None,
        }
    }

    fn select(&mut self, id: ListId, i: usize) {
        match id {
            ListId::Gear => {
                self.gear.cursor = i;
                self.on_slots = false;
            }
            ListId::Inv => self.inv.cursor = i,
            ListId::Loose => {
                self.loose.cursor = i;
                self.on_bag = false;
            }
            ListId::Bag => {
                self.bag_cursor = i;
                self.on_bag = true;
            }
            ListId::Craft => self.craft_cursor = i,
        }
    }

    fn scroll_list(&mut self, id: ListId, d: i64) {
        let rows = self.rows[Self::list_ix(id)];
        match id {
            ListId::Bag => {
                let n = self.bag_sorted.len() as i64;
                self.bag_cursor = (self.bag_cursor as i64 + d).clamp(0, (n - 1).max(0)) as usize;
                follow(&mut self.bag_scroll, self.bag_cursor, rows, n as usize);
            }
            ListId::Craft => {
                self.craft_cursor = (self.craft_cursor as i64 + d).max(0) as usize;
            }
            _ => {
                if let Some(v) = self.view_mut(id) {
                    v.move_by(d);
                    v.follow(rows);
                }
            }
        }
    }

    // ---- mouse --------------------------------------------------------

    /// A mouse report, in cells. Returns what to do, if anything, and
    /// whether the menu needs a redraw.
    pub fn mouse(&mut self, kind: Mouse, col: u16, row: u16) -> (Option<Action>, bool) {
        self.pointer = Some((col, row));
        let hit = self.hit_at(col, row).cloned();
        self.hover = hit.as_ref().map(|h| h.1);
        match kind {
            Mouse::Moved => (None, true),
            Mouse::ScrollUp | Mouse::ScrollDown => {
                let d = if kind == Mouse::ScrollUp { -3 } else { 3 };
                match hit {
                    Some((_, Hit::Row(id, _) | Hit::Area(id), _)) => self.scroll_list(id, d),
                    Some((_, Hit::Journal(t), _)) => self.journal.wheel(t, d),
                    _ => {}
                }
                (None, true)
            }
            Mouse::Down => {
                self.drag = None;
                let Some((_, h, grab)) = hit else { return (None, true) };
                match h {
                    Hit::Page(p) => {
                        self.page = p;
                        self.editing = false;
                    }
                    Hit::Tab(t) => {
                        self.inv.tab = t;
                        self.inv.cursor = 0;
                        self.inv.scroll = 0;
                    }
                    Hit::Sort => {
                        let v = self.focused_view();
                        v.sort = v.sort.next();
                    }
                    Hit::Slot(s) => {
                        self.on_slots = true;
                        if let Some(i) = slot_order().iter().position(|x| *x == s) {
                            self.slot = i;
                        }
                    }
                    Hit::Row(id, i) => self.select(id, i),
                    Hit::Area(_) => {}
                    Hit::Journal(t) => self.journal.click(t),
                }
                if let Some((payload, label, rarity)) = grab {
                    self.drag = Some(Drag { payload, label, rarity, from: (col, row), at: (col, row), live: false });
                }
                (None, true)
            }
            Mouse::Drag => {
                if let Some(d) = &mut self.drag {
                    d.at = (col, row);
                    if (col, row) != d.from {
                        d.live = true;
                    }
                }
                (None, true)
            }
            Mouse::Up => {
                let Some(d) = self.drag.take() else { return (None, false) };
                if !d.live {
                    return (None, true);
                }
                let target = hit.map(|(_, h, _)| h);
                (drop_action(&d.payload, target), true)
            }
            Mouse::Right => {
                self.drag = None;
                let Some((_, h, grab)) = hit else { return (None, false) };
                if let Hit::Row(id, i) = h {
                    self.select(id, i);
                }
                if let Hit::Journal(t) = h {
                    self.journal.click(t);
                }
                if let Hit::Slot(s) = h {
                    self.on_slots = true;
                    if let Some(i) = slot_order().iter().position(|x| *x == s) {
                        self.slot = i;
                    }
                }
                let a = grab.and_then(|(p, _, _)| quick_action(&p));
                (a, true)
            }
        }
    }

    fn focused_view(&mut self) -> &mut View {
        match self.page {
            Page::Equipment => &mut self.gear,
            Page::Accessories => &mut self.loose,
            _ => &mut self.inv,
        }
    }

    // ---- keyboard -----------------------------------------------------

    pub fn key(&mut self, code: KeyCode, d: &Data) -> Option<Action> {
        if self.editing {
            if matches!(code, KeyCode::Esc | KeyCode::Enter) {
                self.editing = false;
                return None;
            }
            let v = self.focused_view();
            match code {
                KeyCode::Backspace => {
                    v.filter.pop();
                }
                KeyCode::Char(c) => {
                    v.filter.push(c);
                    v.cursor = 0;
                    v.scroll = 0;
                }
                _ => {}
            }
            return None;
        }
        match code {
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('i') => return Some(Action::Close),
            KeyCode::Char(c @ '1'..='5') => {
                self.page = Page::ALL[(c as u8 - b'1') as usize];
                return None;
            }
            KeyCode::Tab => {
                self.page = Page::ALL[(self.page.index() + 1) % Page::ALL.len()];
                return None;
            }
            KeyCode::BackTab => {
                self.page = Page::ALL[(self.page.index() + Page::ALL.len() - 1) % Page::ALL.len()];
                return None;
            }
            KeyCode::Char('/') if !matches!(self.page, Page::Workbench | Page::Journal) => {
                if self.page == Page::Accessories {
                    self.on_bag = false;
                }
                if self.page == Page::Equipment {
                    self.on_slots = false;
                }
                self.editing = true;
                return None;
            }
            KeyCode::Char('s') if !matches!(self.page, Page::Workbench | Page::Journal) => {
                let v = self.focused_view();
                v.sort = v.sort.next();
                return None;
            }
            _ => {}
        }
        let (dn, up) = (
            matches!(code, KeyCode::Char('j') | KeyCode::Down),
            matches!(code, KeyCode::Char('k') | KeyCode::Up),
        );
        let step = if dn { 1 } else if up { -1 } else { 0 };
        let page_step = match code {
            KeyCode::PageDown => 10,
            KeyCode::PageUp => -10,
            _ => 0,
        };
        let side = matches!(code, KeyCode::Char('h') | KeyCode::Left | KeyCode::Char('l') | KeyCode::Right);
        let enter = matches!(code, KeyCode::Enter | KeyCode::Char(' '));
        match self.page {
            Page::Journal => self.journal.key(code, d.finds),
            Page::Equipment => {
                if side {
                    self.on_slots = !self.on_slots;
                } else if self.on_slots {
                    let n = slot_order().len() as i64;
                    if step != 0 {
                        self.slot = ((self.slot as i64 + step).rem_euclid(n)) as usize;
                    }
                    let s = slot_order()[self.slot];
                    if enter || code == KeyCode::Char('u') {
                        return match d.src.body.in_slot(s) {
                            Some(_) => Some(Action::Unequip(s)),
                            None => {
                                // Jump to something that fits.
                                self.gear.filter.clear();
                                self.on_slots = false;
                                Some(Action::Say(format!("Nothing on your {}. Pick a piece from the list.", s.label())))
                            }
                        };
                    }
                } else {
                    if step != 0 || page_step != 0 {
                        self.scroll_list(ListId::Gear, step + page_step);
                    }
                    if enter {
                        if let Some(Stack { key: Key::Piece(p), .. }) = self.gear.selected() {
                            return Some(Action::Equip(p.clone()));
                        }
                    }
                }
            }
            Page::Accessories => {
                if side {
                    self.on_bag = !self.on_bag;
                } else if self.on_bag {
                    if step != 0 || page_step != 0 {
                        self.scroll_list(ListId::Bag, step + page_step);
                    }
                    if enter {
                        return self.bag_selected().map(Action::BagOut);
                    }
                } else {
                    if step != 0 || page_step != 0 {
                        self.scroll_list(ListId::Loose, step + page_step);
                    }
                    if enter {
                        if let Some(Stack { key: Key::Talisman(id), .. }) = self.loose.selected() {
                            return Some(Action::BagIn(*id));
                        }
                    }
                }
            }
            Page::Inventory => {
                if matches!(code, KeyCode::Char('h') | KeyCode::Left) {
                    let i = (self.inv.tab.index() + Tab::ALL.len() - 1) % Tab::ALL.len();
                    self.inv.tab = Tab::ALL[i];
                    self.inv.cursor = 0;
                    self.inv.scroll = 0;
                } else if matches!(code, KeyCode::Char('l') | KeyCode::Right) {
                    let i = (self.inv.tab.index() + 1) % Tab::ALL.len();
                    self.inv.tab = Tab::ALL[i];
                    self.inv.cursor = 0;
                    self.inv.scroll = 0;
                } else if step != 0 || page_step != 0 {
                    self.scroll_list(ListId::Inv, step + page_step);
                }
                if enter {
                    if let Some(st) = self.inv.selected() {
                        return match &st.key {
                            Key::Piece(p) => Some(Action::Equip(p.clone())),
                            Key::Talisman(id) => Some(Action::BagIn(*id)),
                            Key::Bait(b) => Some(Action::UseBait(b.clone())),
                            _ => None,
                        };
                    }
                }
            }
            Page::Workbench => {
                if step != 0 || page_step != 0 {
                    let n = d.recipes.len() as i64;
                    self.craft_cursor = (self.craft_cursor as i64 + step + page_step).clamp(0, (n - 1).max(0)) as usize;
                    follow(&mut self.craft_scroll, self.craft_cursor, self.rows[ListId::Craft as usize], n as usize);
                }
                if enter && !d.recipes.is_empty() {
                    return Some(Action::Craft(self.craft_cursor));
                }
            }
        }
        None
    }

    // ---- drawing ------------------------------------------------------

    pub fn render(&mut self, f: &mut Frame, area: Rect, d: &Data) {
        self.refresh(d);
        self.hits.clear();
        let hint = match self.page {
            Page::Equipment => "drag a piece onto the body  ·  h/l body or list  ·  enter wear / take off  ·  1-5 pages  ·  q leave",
            Page::Accessories => "drag into the bag  ·  h/l bag or pile  ·  enter move  ·  / filter  ·  s sort  ·  q leave",
            Page::Inventory => "h/l category  ·  / filter  ·  s sort  ·  enter use  ·  1-5 pages  ·  q leave",
            Page::Workbench => "j/k pick  ·  enter craft  ·  three of a talisman fuse into the next rarity  ·  q leave",
            Page::Journal => "click or h/l place  ·  click, wheel or j/k entry  ·  1-5 pages  ·  q leave",
        };
        let outer = theme::screen(format!("pack  ·  {}", self.page.label()), hint);
        let inner = outer.inner(area);
        f.render_widget(outer, area);
        if inner.height < 8 || inner.width < 40 {
            return;
        }
        // Page tabs.
        let mut x = inner.x;
        for p in Page::ALL {
            let label = format!(" {} {} ", p.index() + 1, p.label());
            let st = if p == self.page { theme::tab_active() } else { theme::tab_idle() };
            let w = label.chars().count() as u16;
            f.buffer_mut().set_stringn(x, inner.y, &label, w as usize, st);
            self.hits.push((Rect { x, y: inner.y, width: w, height: 1 }, Hit::Page(p), None));
            x += w + 1;
        }
        // Live bonuses, right-aligned on the tab row.
        let summary = summary_text(&d.totals, 6);
        if !summary.is_empty() {
            let w = summary.chars().count() as u16;
            if x + w + 2 < inner.x + inner.width {
                f.buffer_mut().set_stringn(inner.x + inner.width - w, inner.y, &summary, w as usize, Style::default().fg(theme::GREEN));
            }
        }
        let body = Rect { x: inner.x, y: inner.y + 2, width: inner.width, height: inner.height - 3 };
        match self.page {
            Page::Equipment => self.draw_equipment(f, body, d),
            Page::Accessories => self.draw_accessories(f, body, d),
            Page::Inventory => self.draw_inventory(f, body, d),
            Page::Workbench => self.draw_workbench(f, body, d),
            Page::Journal => {
                let hits = self.journal.render(f, body, d.finds);
                self.hits.extend(hits.into_iter().map(|(r, t)| (r, Hit::Journal(t), None)));
            }
        }
        if let Some(m) = &self.msg {
            let y = inner.y + inner.height - 1;
            f.buffer_mut().set_stringn(inner.x, y, m, inner.width as usize, Style::default().fg(theme::ACCENT));
        }
        self.draw_drag(f, area);
    }

    fn push_hit(&mut self, r: Rect, h: Hit, grab: Option<(Payload, String, u8)>) {
        self.hits.push((r, h, grab));
    }

    fn drag_slot(&self) -> Option<BodySlot> {
        match &self.drag {
            Some(Drag { payload: Payload::Piece(p), live: true, .. }) => p.slot(),
            _ => None,
        }
    }

    fn draw_equipment(&mut self, f: &mut Frame, area: Rect, d: &Data) {
        if area.width < BODY_W + 24 || area.height < 8 {
            return;
        }
        let left_w = BODY_W.min(area.width.saturating_sub(30));
        let fig_x = area.x + CHIP_W + LEAD;
        let top = area.y + 1;
        let fig_style = Style::default().fg(theme::DIM);
        for (i, line) in FIGURE.iter().enumerate() {
            let y = top + i as u16;
            if y >= area.y + area.height {
                break;
            }
            f.buffer_mut().set_stringn(fig_x, y, line, FIG_W as usize, fig_style);
        }
        let order = slot_order();
        let want = self.drag_slot();
        let dragging = self.drag.as_ref().is_some_and(|d| d.live);
        let over = match self.hover {
            Some(Hit::Slot(s)) => Some(s),
            _ => None,
        };
        for (side, slots) in [(0u8, &LEFT[..]), (1u8, &RIGHT[..])] {
            for (slot, row) in slots.iter().copied() {
                let y = top + row;
                if y >= area.y + area.height {
                    continue;
                }
                let x = if side == 0 { area.x } else { fig_x + FIG_W + LEAD };
                let selected = self.on_slots && order[self.slot] == slot;
                let piece = d.src.body.in_slot(slot);
                let fits = want == Some(slot);
                let mut bg = if selected { theme::BG_SEL } else { theme::BG_ROW };
                if dragging {
                    bg = if fits {
                        if over == Some(slot) { theme::mix(theme::GREEN, theme::BG, 0.35) } else { theme::mix(theme::GREEN, theme::BG, 0.7) }
                    } else {
                        theme::BG_PANEL
                    };
                }
                let label = format!(" {:<6}", slot.label());
                let (name, fg) = match &piece {
                    Some(p) => (p.name(), theme::rarity(p.rarity())),
                    None => ("·".to_string(), theme::MUTE),
                };
                let lock = if slot.locked() { "*" } else { "" };
                let room = CHIP_W as usize - 8 - lock.len();
                let text = format!("{}{lock}", fit(&name, room));
                let buf = f.buffer_mut();
                theme::fill(buf, Rect { x, y, width: CHIP_W, height: 1 }, bg);
                buf.set_stringn(x, y, &label, 7, Style::default().fg(if dragging && !fits { theme::MUTE } else { theme::DIM }).bg(bg));
                buf.set_stringn(x + 8, y, &text, room + 1, Style::default().fg(fg).bg(bg).add_modifier(if piece.is_some() { Modifier::BOLD } else { Modifier::empty() }));
                // Leader to the figure.
                let lead_c = if selected || (dragging && fits) { theme::ACCENT } else { theme::BORDER };
                let lx = if side == 0 { x + CHIP_W } else { fig_x + FIG_W };
                buf.set_stringn(lx, y, "\u{2500}\u{2500}\u{2574}", 3, Style::default().fg(lead_c));
                let grab = piece.clone().map(|p| {
                    let (n, r) = (p.name(), p.rarity());
                    (Payload::Worn(slot, p), n, r)
                });
                let grab = if slot.locked() { None } else { grab };
                self.push_hit(Rect { x, y, width: CHIP_W, height: 1 }, Hit::Slot(slot), grab);
            }
        }
        // Under the figure: what the worn pieces add.
        let y0 = top + FIGURE.len() as u16 + 1;
        if y0 + 1 < area.y + area.height {
            let mut lines = vec![Line::from(Span::styled("worn", Style::default().fg(theme::ACCENT).add_modifier(Modifier::BOLD)))];
            let mut any = false;
            for (id, fx) in d.src.body.wardrobe.active() {
                for (i, e) in fx.iter().enumerate() {
                    let on = effects::live(id, i, e, d.ctx, d.tracker);
                    lines.push(effect_line(e, on, unknown(e, d), id, i, d));
                    any = true;
                }
            }
            if d.knows[0] {
                lines.push(Line::from(Span::styled("  watch on: the almanac shows the time and date", Style::default().fg(theme::DIM))));
                any = true;
            }
            if !any {
                lines.push(Line::from(Span::styled("  nothing yet. A watch on the wrist shows the time.", Style::default().fg(theme::MUTE))));
            }
            let r = Rect { x: area.x, y: y0, width: left_w, height: area.y + area.height - y0 };
            f.render_widget(Paragraph::new(lines), r);
        }
        // The loose list.
        let lx = area.x + left_w + 2;
        if lx + 20 > area.x + area.width {
            return;
        }
        let list = Rect { x: lx, y: area.y, width: area.x + area.width - lx, height: area.height };
        let detail_h = 4u16.min(list.height / 3);
        let head = format!("loose gear  {}   sort {}{}", self.gear.len(), self.gear.sort.label(), filter_hint(&self.gear.filter, self.editing && !self.on_slots));
        f.buffer_mut().set_stringn(list.x, list.y, &head, list.width as usize, Style::default().fg(theme::ACCENT));
        self.push_hit(Rect { x: list.x + head.find("sort").unwrap_or(0) as u16, y: list.y, width: 12, height: 1 }, Hit::Sort, None);
        let rows = Rect { x: list.x, y: list.y + 1, width: list.width, height: list.height - 1 - detail_h };
        let unequip_target = matches!(self.drag, Some(Drag { payload: Payload::Worn(..), live: true, .. }));
        if unequip_target {
            theme::fill(f.buffer_mut(), rows, theme::mix(theme::GREEN, theme::BG, 0.8));
        }
        self.draw_stacks(f, rows, ListId::Gear, !self.on_slots, |st| {
            st.key_piece().map(|p| p.slot().map(|s| s.label()).unwrap_or("")).unwrap_or("").to_string()
        });
        // Detail.
        let dr = Rect { x: list.x, y: rows.y + rows.height, width: list.width, height: detail_h };
        let sel: Option<(String, u8, String)> = if self.on_slots {
            let s = order[self.slot];
            Some(match d.src.body.in_slot(s) {
                Some(p) => (format!("{}  ({})", p.name(), s.label()), p.rarity(), p.blurb()),
                None => (format!("{}: empty", s.label()), 1, slot_help(s).to_string()),
            })
        } else {
            self.gear.selected().and_then(|st| match &st.key {
                Key::Piece(p) => Some((
                    format!("{}  (goes on the {})", p.name(), p.slot().map(|s| s.label()).unwrap_or("?")),
                    p.rarity(),
                    p.blurb(),
                )),
                _ => None,
            })
        };
        if let Some((name, r, blurb)) = sel {
            let lines = vec![
                Line::from(Span::styled(name, Style::default().fg(theme::rarity(r)).add_modifier(Modifier::BOLD))),
                Line::from(Span::styled(blurb, Style::default().fg(theme::DIM))),
            ];
            f.render_widget(Paragraph::new(lines).wrap(ratatui::widgets::Wrap { trim: true }), dr);
        }
    }

    /// Draw a stack list from a view into `r`, recording row hits.
    fn draw_stacks(&mut self, f: &mut Frame, r: Rect, id: ListId, focused: bool, tag: impl Fn(&Stack) -> String) {
        let ix = Self::list_ix(id);
        self.rows[ix] = r.height as usize;
        self.push_hit(r, Hit::Area(id), None);
        let view = match id {
            ListId::Gear => &mut self.gear,
            ListId::Inv => &mut self.inv,
            _ => &mut self.loose,
        };
        view.follow(r.height as usize);
        let (scroll, cursor, len) = (view.scroll, view.cursor, view.len());
        if len == 0 {
            f.buffer_mut().set_stringn(r.x + 2, r.y, "(nothing here)", r.width as usize, Style::default().fg(theme::MUTE));
            return;
        }
        let mut grabs = Vec::new();
        let dragged = self.drag.as_ref().filter(|d| d.live).map(|d| d.payload.clone());
        let view = match id {
            ListId::Gear => &self.gear,
            ListId::Inv => &self.inv,
            _ => &self.loose,
        };
        for row in 0..r.height as usize {
            let i = scroll + row;
            let Some(st) = view.get(i) else { break };
            let y = r.y + row as u16;
            let sel = focused && i == cursor;
            let base = theme::row_style(i, sel);
            let payload = stack_payload(st);
            let is_dragged = payload.is_some() && payload == dragged;
            let name_c = if is_dragged { theme::MUTE } else { theme::rarity(st.rarity) };
            let buf = f.buffer_mut();
            theme::fill(buf, Rect { x: r.x, y, width: r.width, height: 1 }, base.bg.unwrap_or(theme::BG_PANEL));
            let w = r.width as usize;
            let count = if st.count > 1 { format!("x{}", st.count) } else { String::new() };
            let value = if st.value > 0 { format!("{}$V", st.value) } else { String::new() };
            let t = tag(st);
            let name_w = (w * 2 / 5).clamp(12, 34);
            let mut x = r.x;
            let put = |buf: &mut Buffer, x: &mut u16, s: &str, width: usize, st: Style| {
                buf.set_stringn(*x, y, s, width, st);
                *x += width as u16;
            };
            put(buf, &mut x, if sel { "\u{258c}" } else { " " }, 1, base.fg(theme::ACCENT));
            put(buf, &mut x, &fit(&st.name, name_w), name_w + 1, base.fg(name_c).add_modifier(Modifier::BOLD));
            put(buf, &mut x, &format!("{count:>7}"), 8, base.fg(theme::ACCENT2));
            if !t.is_empty() {
                put(buf, &mut x, &format!("{:<8}", fit(&t, 8)), 9, base.fg(theme::DIM));
            }
            put(buf, &mut x, &format!("{value:>8}"), 9, base.fg(theme::GOLD));
            let rest = (r.x + r.width).saturating_sub(x + 1) as usize;
            if rest > 4 {
                buf.set_stringn(x + 1, y, &fit(&st.note, rest), rest, base.fg(theme::MUTE));
            }
            let grab = payload.map(|p| (p, st.name.clone(), st.rarity));
            grabs.push((Rect { x: r.x, y, width: r.width, height: 1 }, Hit::Row(id, i), grab));
        }
        self.hits.extend(grabs);
    }

    fn draw_accessories(&mut self, f: &mut Frame, area: Rect, d: &Data) {
        let detail_h = 9u16.min(area.height / 2);
        let panes_h = area.height - detail_h;
        let bag_w = area.width * 9 / 20;
        let found = d.src.acc.found.len();
        let head = format!(
            "bag {}  ·  loose {}  ·  found {} of {}  ·  every talisman in the bag is active; a second copy does nothing",
            d.src.acc.bag.len(),
            d.src.acc.loose_total(),
            found,
            accessories::all().len(),
        );
        f.buffer_mut().set_stringn(area.x, area.y, &head, area.width as usize, Style::default().fg(theme::DIM));
        // Bag pane.
        let bag = Rect { x: area.x, y: area.y + 2, width: bag_w, height: panes_h.saturating_sub(2) };
        let drop_bag = matches!(self.drag, Some(Drag { payload: Payload::Loose(_), live: true, .. }));
        let drop_loose = matches!(self.drag, Some(Drag { payload: Payload::Bagged(_), live: true, .. }));
        let title_st = |focus: bool| Style::default().fg(if focus { theme::ACCENT } else { theme::DIM }).add_modifier(Modifier::BOLD);
        f.buffer_mut().set_stringn(bag.x, bag.y, "accessory bag", bag.width as usize, title_st(self.on_bag));
        let rows = Rect { x: bag.x, y: bag.y + 1, width: bag.width, height: bag.height.saturating_sub(1) };
        if drop_bag {
            theme::fill(f.buffer_mut(), rows, theme::mix(theme::GREEN, theme::BG, 0.8));
        }
        self.rows[ListId::Bag as usize] = rows.height as usize;
        self.push_hit(rows, Hit::Area(ListId::Bag), None);
        follow(&mut self.bag_scroll, self.bag_cursor, rows.height as usize, self.bag_sorted.len());
        if self.bag_sorted.is_empty() {
            f.buffer_mut().set_stringn(rows.x + 2, rows.y, "(empty) drag talismans here", rows.width as usize, Style::default().fg(theme::MUTE));
        }
        let mut grabs = Vec::new();
        for row in 0..rows.height as usize {
            let i = self.bag_scroll + row;
            let Some(&id) = self.bag_sorted.get(i) else { break };
            let Some(def) = accessories::def(id) else { continue };
            let y = rows.y + row as u16;
            let sel = self.on_bag && i == self.bag_cursor;
            let base = theme::row_style(i, sel);
            let live = def.effects.iter().enumerate().any(|(k, e)| effects::live(id, k, e, d.ctx, d.tracker));
            let buf = f.buffer_mut();
            theme::fill(buf, Rect { x: rows.x, y, width: rows.width, height: 1 }, base.bg.unwrap_or(theme::BG_PANEL));
            buf.set_stringn(rows.x, y, if sel { "\u{258c}" } else { " " }, 1, base.fg(theme::ACCENT));
            let hidden = def.effects.iter().any(|e| unknown(e, d).is_some());
            let (mark, mc) = if def.reveals.is_some() || (live && !hidden) {
                ("\u{25cf}", theme::GREEN)
            } else if hidden {
                ("?", theme::MUTE)
            } else {
                ("\u{25cb}", theme::MUTE)
            };
            buf.set_stringn(rows.x + 1, y, mark, 1, base.fg(mc));
            let nw = rows.width.saturating_sub(4) as usize;
            buf.set_stringn(rows.x + 3, y, &fit(&def.name, nw), nw, base.fg(theme::rarity(def.rarity.tier())));
            grabs.push((Rect { x: rows.x, y, width: rows.width, height: 1 }, Hit::Row(ListId::Bag, i), Some((Payload::Bagged(id), def.name.clone(), def.rarity.tier()))));
        }
        self.hits.extend(grabs);
        // Loose pane.
        let lx = bag.x + bag.width + 2;
        let loose = Rect { x: lx, y: bag.y, width: area.x + area.width - lx, height: bag.height };
        let head = format!("loose talismans  {}   sort {}{}", self.loose.len(), self.loose.sort.label(), filter_hint(&self.loose.filter, self.editing));
        f.buffer_mut().set_stringn(loose.x, loose.y, &head, loose.width as usize, title_st(!self.on_bag));
        self.push_hit(Rect { x: loose.x + head.find("sort").unwrap_or(0) as u16, y: loose.y, width: 12, height: 1 }, Hit::Sort, None);
        let lrows = Rect { x: loose.x, y: loose.y + 1, width: loose.width, height: loose.height.saturating_sub(1) };
        if drop_loose {
            theme::fill(f.buffer_mut(), lrows, theme::mix(theme::GREEN, theme::BG, 0.8));
        }
        self.draw_stacks(f, lrows, ListId::Loose, !self.on_bag, |_| String::new());
        // Detail.
        let dr = Rect { x: area.x, y: area.y + panes_h, width: area.width, height: detail_h };
        let id = if self.on_bag {
            self.bag_selected()
        } else {
            match self.loose.selected() {
                Some(Stack { key: Key::Talisman(id), .. }) => Some(*id),
                _ => None,
            }
        };
        if let Some(def) = id.and_then(accessories::def) {
            let bagged = d.src.acc.bag.contains(&def.id);
            let mut lines = vec![
                Line::from(vec![
                    Span::styled(def.name.clone(), Style::default().fg(theme::rarity(def.rarity.tier())).add_modifier(Modifier::BOLD)),
                    Span::styled(format!("   {}", def.rarity.label()), Style::default().fg(theme::rarity(def.rarity.tier()))),
                    Span::styled(if bagged { "   in the bag" } else { "   loose" }, Style::default().fg(if bagged { theme::GREEN } else { theme::MUTE })),
                ]),
                Line::from(Span::styled(def.flavor.clone(), Style::default().fg(theme::DIM).add_modifier(Modifier::ITALIC))),
            ];
            for (i, e) in def.effects.iter().enumerate() {
                let on = bagged && effects::live(def.id, i, e, d.ctx, d.tracker);
                lines.push(effect_line(e, on, unknown(e, d), def.id, i, d));
            }
            if let Some(r) = def.reveals {
                let what = match r {
                    Instrument::WeatherGlass => "weather",
                    Instrument::Astrolabe => "season and moon",
                    Instrument::Watch => "time and date",
                };
                lines.push(Line::from(vec![
                    Span::styled(if bagged { "  \u{25cf} " } else { "  \u{25cb} " }, Style::default().fg(if bagged { theme::GREEN } else { theme::MUTE })),
                    Span::styled(format!("shows the {what} on the almanac"), Style::default().fg(theme::TEXT)),
                ]));
            }
            if !bagged {
                lines.push(Line::from(Span::styled("  put it in the bag to make it active", Style::default().fg(theme::MUTE))));
            }
            f.render_widget(Paragraph::new(lines), dr);
        }
    }

    fn draw_inventory(&mut self, f: &mut Frame, area: Rect, _d: &Data) {
        // Category tabs with counts.
        let mut x = area.x;
        let counts = *self.inv.counts();
        for t in Tab::ALL {
            let n = counts[t.index()];
            let label = format!(" {} {} ", t.label(), n);
            let w = label.chars().count() as u16;
            if x + w > area.x + area.width {
                break;
            }
            let st = if t == self.inv.tab {
                theme::tab_active()
            } else if n == 0 {
                Style::default().fg(theme::MUTE).bg(theme::BG_HEAD)
            } else {
                theme::tab_idle()
            };
            f.buffer_mut().set_stringn(x, area.y, &label, w as usize, st);
            self.push_hit(Rect { x, y: area.y, width: w, height: 1 }, Hit::Tab(t), None);
            x += w + 1;
        }
        let head = format!(
            "{} stacks   sort {}{}",
            self.inv.len(),
            self.inv.sort.label(),
            filter_hint(&self.inv.filter, self.editing)
        );
        f.buffer_mut().set_stringn(area.x, area.y + 1, &head, area.width as usize, Style::default().fg(theme::DIM));
        self.push_hit(Rect { x: area.x + head.find("sort").unwrap_or(0) as u16, y: area.y + 1, width: 12, height: 1 }, Hit::Sort, None);
        let detail_h = 3u16;
        let rows = Rect { x: area.x, y: area.y + 3, width: area.width, height: area.height.saturating_sub(3 + detail_h) };
        let (rows, card) = crate::app::preview::split(rows);
        if let (Some(c), Some(st)) = (card, self.inv.selected()) {
            let mut body = vec![crate::app::preview::stat("carried", format!("x{}", st.count), theme::TEXT)];
            if st.value > 0 {
                body.push(crate::app::preview::stat("sells", format!("{}$V each", st.value), theme::GOLD));
                body.push(crate::app::preview::stat("stack", format!("{}$V", st.value * st.count), theme::GOLD));
            }
            body.push(crate::app::preview::stat("rarity", format!("{} of 5", st.rarity), theme::rarity(st.rarity)));
            let item = crate::app::preview::for_stack(st);
            crate::app::preview::card(f, c, &st.name.clone(), Some(item), body);
        }
        let all = self.inv.tab == Tab::All;
        self.draw_stacks(f, rows, ListId::Inv, true, move |st| if all { st.tab.label().to_string() } else { String::new() });
        if let Some(st) = self.inv.selected() {
            let dr = Rect { x: area.x, y: rows.y + rows.height, width: area.width, height: detail_h };
            let what = match &st.key {
                Key::Piece(_) => "enter: wear it",
                Key::Talisman(_) => "enter: put it in the accessory bag",
                Key::Bait(_) => "enter: bait the hook with it",
                _ => "",
            };
            let lines = vec![
                Line::from(vec![
                    Span::styled(st.name.clone(), Style::default().fg(theme::rarity(st.rarity)).add_modifier(Modifier::BOLD)),
                    Span::styled(format!("   x{}", st.count), Style::default().fg(theme::ACCENT2)),
                    Span::styled(format!("   {what}"), Style::default().fg(theme::MUTE)),
                ]),
                Line::from(Span::styled(st.note.clone(), Style::default().fg(theme::DIM))),
            ];
            f.render_widget(Paragraph::new(lines).wrap(ratatui::widgets::Wrap { trim: true }), dr);
        }
    }

    fn draw_workbench(&mut self, f: &mut Frame, area: Rect, d: &Data) {
        let rows = Rect { x: area.x, y: area.y, width: area.width, height: area.height.saturating_sub(3) };
        self.rows[ListId::Craft as usize] = rows.height as usize;
        self.push_hit(rows, Hit::Area(ListId::Craft), None);
        follow(&mut self.craft_scroll, self.craft_cursor, rows.height as usize, d.recipes.len());
        let mut hits = Vec::new();
        for row in 0..rows.height as usize {
            let i = self.craft_scroll + row;
            let Some((r, ok)) = d.recipes.get(i) else { break };
            let y = rows.y + row as u16;
            let sel = i == self.craft_cursor;
            let base = theme::row_style(i, sel);
            let buf = f.buffer_mut();
            theme::fill(buf, Rect { x: rows.x, y, width: rows.width, height: 1 }, base.bg.unwrap_or(theme::BG_PANEL));
            buf.set_stringn(rows.x, y, if sel { "\u{258c}" } else { " " }, 1, base.fg(theme::ACCENT));
            let (mark, mc) = if *ok { ("\u{2713}", theme::GREEN) } else { ("\u{00b7}", theme::MUTE) };
            buf.set_stringn(rows.x + 1, y, mark, 1, base.fg(mc));
            let rarity = match r.out {
                accessories::Out::Talisman(id) => accessories::def(id).map(|d| d.rarity.tier()).unwrap_or(1),
                accessories::Out::Wear(w) => crate::equipment::wear(w).map(|w| w.rarity).unwrap_or(1),
            };
            let nw = 34usize.min(rows.width as usize / 2);
            buf.set_stringn(rows.x + 3, y, &fit(&r.out.name(), nw), nw, base.fg(if *ok { theme::rarity(rarity) } else { theme::DIM }).add_modifier(Modifier::BOLD));
            let parts: Vec<String> = r.parts.iter().map(|p| p.label()).collect();
            let pw = (rows.width as usize).saturating_sub(nw + 6);
            buf.set_stringn(rows.x + 5 + nw as u16, y, &fit(&parts.join(" + "), pw), pw, base.fg(theme::MUTE));
            hits.push((Rect { x: rows.x, y, width: rows.width, height: 1 }, Hit::Row(ListId::Craft, i), None));
        }
        self.hits.extend(hits);
        if d.recipes.is_empty() {
            f.buffer_mut().set_stringn(rows.x + 2, rows.y, "(no recipes)", rows.width as usize, Style::default().fg(theme::MUTE));
        }
        if let Some((r, _)) = d.recipes.get(self.craft_cursor) {
            let blurb = match r.out {
                accessories::Out::Talisman(id) => accessories::def(id).map(|d| d.effect_lines().join(", ")).unwrap_or_default(),
                accessories::Out::Wear(w) => Piece::Wear(w.to_string()).blurb(),
            };
            let dr = Rect { x: area.x, y: rows.y + rows.height, width: area.width, height: 3 };
            f.render_widget(
                Paragraph::new(vec![
                    Line::from(Span::styled(r.out.name(), Style::default().fg(theme::TEXT).add_modifier(Modifier::BOLD))),
                    Line::from(Span::styled(blurb, Style::default().fg(theme::DIM))),
                ])
                .wrap(ratatui::widgets::Wrap { trim: true }),
                dr,
            );
        }
    }

    fn draw_drag(&self, f: &mut Frame, area: Rect) {
        let Some(d) = &self.drag else { return };
        if !d.live {
            return;
        }
        let label = format!(" \u{2725} {} ", fit(&d.label, 30));
        let w = label.chars().count() as u16;
        let x = (d.at.0 + 1).min((area.x + area.width).saturating_sub(w));
        let y = d.at.1.min(area.y + area.height - 1);
        f.buffer_mut().set_stringn(
            x,
            y,
            &label,
            w as usize,
            Style::default().fg(theme::rarity(d.rarity)).bg(theme::BG_HEAD).add_modifier(Modifier::BOLD),
        );
    }
}

impl Stack {
    fn key_piece(&self) -> Option<&Piece> {
        match &self.key {
            Key::Piece(p) => Some(p),
            _ => None,
        }
    }
}

fn stack_payload(st: &Stack) -> Option<Payload> {
    match &st.key {
        Key::Piece(p) => Some(Payload::Piece(p.clone())),
        Key::Talisman(id) => Some(Payload::Loose(*id)),
        _ => None,
    }
}

/// What a finished drag does, by where it landed.
pub fn drop_action(p: &Payload, target: Option<Hit>) -> Option<Action> {
    match (p, target?) {
        (Payload::Piece(piece), Hit::Slot(s)) => Some(if piece.slot() == Some(s) {
            Action::Equip(piece.clone())
        } else {
            Action::Say(format!(
                "{} goes on the {}, not the {}.",
                piece.name(),
                piece.slot().map(|x| x.label()).unwrap_or("?"),
                s.label()
            ))
        }),
        (Payload::Worn(s, _), Hit::Area(ListId::Gear | ListId::Inv) | Hit::Row(ListId::Gear | ListId::Inv, _)) => {
            Some(Action::Unequip(*s))
        }
        (Payload::Loose(id), Hit::Area(ListId::Bag) | Hit::Row(ListId::Bag, _)) => Some(Action::BagIn(*id)),
        (Payload::Bagged(id), Hit::Area(ListId::Loose) | Hit::Row(ListId::Loose, _)) => Some(Action::BagOut(*id)),
        _ => None,
    }
}

/// Right-click: the obvious move for whatever was clicked.
fn quick_action(p: &Payload) -> Option<Action> {
    Some(match p {
        Payload::Piece(x) => Action::Equip(x.clone()),
        Payload::Worn(s, _) => Action::Unequip(*s),
        Payload::Loose(id) => Action::BagIn(*id),
        Payload::Bagged(id) => Action::BagOut(*id),
    })
}

fn follow(scroll: &mut usize, cursor: usize, rows: usize, len: usize) {
    if rows == 0 {
        return;
    }
    if cursor < *scroll {
        *scroll = cursor;
    } else if cursor >= *scroll + rows {
        *scroll = cursor + 1 - rows;
    }
    *scroll = (*scroll).min(len.saturating_sub(rows));
}

pub fn fit(s: &str, w: usize) -> String {
    if s.chars().count() <= w {
        s.to_string()
    } else if w == 0 {
        String::new()
    } else {
        let mut t: String = s.chars().take(w - 1).collect();
        t.push('\u{2026}');
        t
    }
}

fn filter_hint(f: &str, editing: bool) -> String {
    if editing {
        format!("   filter: {f}\u{2581}")
    } else if !f.is_empty() {
        format!("   filter: {f}")
    } else {
        "   / filter".to_string()
    }
}

fn slot_help(s: BodySlot) -> &'static str {
    match s {
        BodySlot::Wrist => "A watch here shows the time and date on the almanac.",
        BodySlot::Head | BodySlot::Torso => "Hats and vests come from the tackle shop.",
        BodySlot::Line | BodySlot::Reel | BodySlot::Float | BodySlot::Lure => "Rod rig. Bought at the tackle shop.",
        BodySlot::Neck | BodySlot::Finger | BodySlot::Feet | BodySlot::Tool => "Forged by a blacksmith.",
        BodySlot::Back => "Your cape grows with your achievements.",
        BodySlot::Rod => "Rods come from the rod shop.",
        _ => "Crafted at the workbench, or found.",
    }
}

/// Which instrument an effect's gate is waiting on, if the player lacks it.
fn unknown(e: &effects::Effect, d: &Data) -> Option<Instrument> {
    e.when.iter().filter_map(|c| c.needs()).find(|i| !d.knows(*i))
}

fn effect_line(e: &effects::Effect, on: bool, unk: Option<Instrument>, owner: u32, idx: usize, d: &Data) -> Line<'static> {
    let (mark, mc, state) = if let Some(q) = &e.seq {
        let (step, armed) = d.tracker.progress(owner, idx, d.ctx);
        if armed && on {
            ("\u{25cf}", theme::GREEN, "armed".to_string())
        } else if armed {
            ("\u{25d0}", theme::ORANGE, "armed, waiting on the moment".to_string())
        } else {
            ("\u{25cb}", theme::MUTE, format!("{step}/{} steps", q.steps.len()))
        }
    } else if let Some(i) = unk {
        let what = match i {
            Instrument::Watch => "a watch",
            Instrument::WeatherGlass => "a weather glass",
            Instrument::Astrolabe => "an astrolabe",
        };
        ("?", theme::MUTE, format!("unknown without {what}"))
    } else if on {
        ("\u{25cf}", theme::GREEN, if e.when.is_empty() { "always".into() } else { "now".into() })
    } else {
        ("\u{25cb}", theme::MUTE, "not now".into())
    };
    Line::from(vec![
        Span::styled(format!("  {mark} "), Style::default().fg(mc)),
        Span::styled(e.describe(), Style::default().fg(if on { theme::TEXT } else { theme::DIM })),
        Span::styled(format!("  [{state}]"), Style::default().fg(mc)),
    ])
}

fn summary_text(totals: &[(Stat, f32)], max: usize) -> String {
    let parts: Vec<String> = totals
        .iter()
        .take(max)
        .map(|(s, v)| {
            if s.flat() {
                format!("{:+} {}", v.round() as i32, s.label())
            } else {
                format!("{:+}% {}", v.round() as i32, s.label())
            }
        })
        .collect();
    if parts.is_empty() {
        String::new()
    } else {
        format!("now: {}", parts.join("  "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inventory::tests::Fixture;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    fn screen(term: &Terminal<TestBackend>) -> String {
        let buf = term.backend().buffer();
        let mut s = String::new();
        for y in 0..buf.area.height {
            for x in 0..buf.area.width {
                s.push_str(buf[(x, y)].symbol());
            }
            s.push('\n');
        }
        s
    }

    fn data<'a>(fx: &'a Fixture, ctx: &'a Ctx, recipes: &'a [(Recipe, bool)]) -> Data<'a> {
        Data {
            src: fx.sources(),
            ctx,
            tracker: &fx.acc.tracker,
            knows: [true, false, false],
            totals: vec![(Stat::FishingSpeed, 12.0), (Stat::StaminaMax, 5.0)],
            recipes,
            finds: {
                static L: std::sync::OnceLock<crate::discoveries::Ledger> = std::sync::OnceLock::new();
                L.get_or_init(Default::default)
            },
        }
    }

    fn draw(p: &mut Pack, fx: &Fixture, w: u16, h: u16) -> String {
        let ctx = Ctx::default();
        let recipes: Vec<(Recipe, bool)> = accessories::recipes().iter().cloned().map(|r| (r, false)).collect();
        let d = data(fx, &ctx, &recipes);
        let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
        term.draw(|f| p.render(f, f.area(), &d)).unwrap();
        screen(&term)
    }

    fn fixture() -> Fixture {
        let mut fx = Fixture::new(400, 60);
        fx.wardrobe.grant("shell-earring", 1);
        fx.wardrobe.worn.insert("wrist".into(), "brass-chronometer".into());
        fx.gear.add_owned("copper-boots");
        fx.gear.feet = Some("copper-boots".into());
        fx.tackle.set_tier(crate::tackle::Slot::Hat, 2);
        fx.acc.grant(accessories::STORM_GLASS, 1);
        fx.acc.bag_in(accessories::STORM_GLASS).unwrap();
        fx.acc.grant(300, 1);
        fx.acc.bag_in(300).unwrap();
        fx
    }

    #[test]
    fn the_equipment_page_draws_a_body_and_takes_a_drag() {
        let fx = fixture();
        let mut p = Pack::new(Page::Equipment);
        let out = draw(&mut p, &fx, 150, 40);
        println!("{out}");
        assert!(out.contains("( o o )"));
        assert!(out.contains("wrist  Brass Chronometer"));
        assert!(out.contains("feet   Copper Boots"));
        assert!(out.contains("loose gear"));
        // Pick the earring up from the list and drag it over the ears.
        let row = p
            .hits
            .iter()
            .find(|(_, _, g)| matches!(g, Some((Payload::Piece(Piece::Wear(w)), _, _)) if w == "shell-earring"))
            .map(|(r, _, _)| *r)
            .expect("earring row");
        let ears = p.hits.iter().find(|(_, h, _)| *h == Hit::Slot(BodySlot::Ears)).map(|(r, _, _)| *r).unwrap();
        p.mouse(Mouse::Down, row.x + 3, row.y);
        p.mouse(Mouse::Drag, ears.x + 4, ears.y);
        let mid = draw(&mut p, &fx, 150, 40);
        println!("{mid}");
        assert!(mid.contains("\u{2725} Shell Earring"));
        let (a, _) = p.mouse(Mouse::Up, ears.x + 4, ears.y);
        assert_eq!(a, Some(Action::Equip(Piece::Wear("shell-earring".into()))));
        // The wrong slot says so instead.
        let feet = p.hits.iter().find(|(_, h, _)| *h == Hit::Slot(BodySlot::Feet)).map(|(r, _, _)| *r).unwrap();
        p.mouse(Mouse::Down, row.x + 3, row.y);
        p.mouse(Mouse::Drag, feet.x + 2, feet.y);
        let (a, _) = p.mouse(Mouse::Up, feet.x + 2, feet.y);
        assert!(matches!(a, Some(Action::Say(_))), "{a:?}");
        // A worn piece dragged back to the list comes off.
        let wrist = p.hits.iter().find(|(_, h, _)| *h == Hit::Slot(BodySlot::Wrist)).map(|(r, _, _)| *r).unwrap();
        p.mouse(Mouse::Down, wrist.x + 9, wrist.y);
        p.mouse(Mouse::Drag, row.x + 10, row.y + 2);
        let (a, _) = p.mouse(Mouse::Up, row.x + 10, row.y + 2);
        assert_eq!(a, Some(Action::Unequip(BodySlot::Wrist)));
    }

    #[test]
    fn the_accessories_page_lists_the_bag_and_moves_by_drag() {
        let fx = fixture();
        let mut p = Pack::new(Page::Accessories);
        p.on_bag = true;
        p.bag_cursor = 0;
        let out = draw(&mut p, &fx, 150, 40);
        println!("{out}");
        assert!(out.contains("accessory bag"));
        assert!(out.contains("Storm Glass"));
        assert!(out.contains("Fisher's Rosary"));
        assert!(out.contains("0/3 steps"), "sequence progress shown");
        let loose = p
            .hits
            .iter()
            .find(|(_, _, g)| matches!(g, Some((Payload::Loose(_), _, _))))
            .cloned()
            .expect("a loose talisman");
        let Some((Payload::Loose(id), _, _)) = loose.2 else { unreachable!() };
        let bag = p.hits.iter().find(|(_, h, _)| *h == Hit::Area(ListId::Bag)).map(|(r, _, _)| *r).unwrap();
        p.mouse(Mouse::Down, loose.0.x + 2, loose.0.y);
        p.mouse(Mouse::Drag, bag.x + 3, bag.y + bag.height - 1);
        let (a, _) = p.mouse(Mouse::Up, bag.x + 3, bag.y + bag.height - 1);
        assert_eq!(a, Some(Action::BagIn(id)));
    }

    #[test]
    fn the_inventory_page_has_category_tabs_and_filters() {
        let fx = fixture();
        let mut p = Pack::new(Page::Inventory);
        let out = draw(&mut p, &fx, 150, 36);
        println!("{out}");
        for t in ["all", "fish", "ore", "wood", "bait", "gear", "trinkets", "junk"] {
            assert!(out.contains(&format!(" {t} ")), "tab {t}");
        }
        let ctx = Ctx::default();
        let recipes = vec![];
        let d = data(&fx, &ctx, &recipes);
        p.key(KeyCode::Char('/'), &d);
        for c in "copper".chars() {
            p.key(KeyCode::Char(c), &d);
        }
        p.key(KeyCode::Enter, &d);
        let out = draw(&mut p, &fx, 150, 36);
        println!("{out}");
        assert!(out.contains("filter: copper"));
        assert!(out.contains("copper ingot"));
        // Click the trinkets tab.
        let tab = p.hits.iter().find(|(_, h, _)| *h == Hit::Tab(Tab::Trinkets)).map(|(r, _, _)| *r).unwrap();
        p.mouse(Mouse::Down, tab.x + 1, tab.y);
        assert_eq!(p.inv.tab, Tab::Trinkets);
    }

    /// The journal takes the mouse through the pack like the other pages.
    #[test]
    fn the_journal_page_takes_clicks_and_the_wheel() {
        use crate::journal::Target;
        let fx = fixture();
        let ctx = Ctx::default();
        let mut l = crate::discoveries::Ledger::default();
        l.found.extend(crate::discoveries::all_ids().filter(|id| id >> 26 == crate::discoveries::Site::Forest as u32).take(20));
        let d = Data { finds: &l, ..data(&fx, &ctx, &[]) };
        let mut p = Pack::new(Page::Journal);
        let mut term = Terminal::new(TestBackend::new(120, 36)).unwrap();
        let mut draw = |p: &mut Pack| {
            term.draw(|f| p.render(f, f.area(), &d)).unwrap();
        };
        let cell = |p: &Pack, t: Target| p.hits.iter().find(|(_, h, _)| *h == Hit::Journal(t)).map(|(r, _, _)| (r.x + 1, r.y)).unwrap();
        draw(&mut p);
        let (x, y) = cell(&p, Target::Place(1));
        p.mouse(Mouse::Down, x, y);
        p.mouse(Mouse::Up, x, y);
        assert_eq!(p.journal.site, 1);
        draw(&mut p);
        let (x, y) = cell(&p, Target::Entry(3));
        p.mouse(Mouse::Down, x, y);
        assert_eq!(p.journal.cursor, 3);
        p.mouse(Mouse::ScrollDown, x, y);
        assert_eq!(p.journal.cursor, 6);
        p.mouse(Mouse::ScrollUp, x, y);
        assert_eq!(p.journal.cursor, 3);
        let (x, y) = cell(&p, Target::Place(4));
        p.mouse(Mouse::ScrollDown, x, y);
        assert_eq!((p.journal.site, p.journal.cursor), (2, 0));
    }

    #[test]
    fn the_workbench_lists_recipes() {
        let fx = fixture();
        let mut p = Pack::new(Page::Workbench);
        let out = draw(&mut p, &fx, 150, 36);
        println!("{out}");
        assert!(out.contains("Storm Glass"));
        assert!(out.contains("Tin Wristwatch"));
    }
}
