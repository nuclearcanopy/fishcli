//! Centred popup panels over the live world (docs/context/ui-popups.md).
//!
//! Every menu draws into a rect from `open`: centred in the viewport,
//! sized to what the menu asked for, never more than `MAX_FRAC` of the
//! viewport each way (all of it only when the viewport itself is tiny).
//! The world is drawn first (`App::render_world_layer`), so whatever the
//! popup and its shadow leave uncovered keeps showing the kitty image.

use super::{viewport, App, Scene};
use ratatui::{buffer::Buffer, layout::Rect, style::Style, widgets::Clear, Frame};
use std::cell::Cell;

/// Largest share of the viewport a popup takes, in each direction.
pub const MAX_FRAC: f32 = 0.8;
/// Smallest popup worth drawing; smaller asks are grown to this.
pub const MIN_W: u16 = 30;
pub const MIN_H: u16 = 3;
/// Below this viewport size a popup may fill the whole viewport.
const SMALL_W: u16 = 80;
const SMALL_H: u16 = 22;

thread_local! {
    /// Union of every popup rect drawn this frame, for mouse routing.
    static LAST: Cell<Option<Rect>> = const { Cell::new(None) };
}

/// Forget last frame's popups. Called at the top of `App::render`.
pub fn reset() {
    LAST.with(|l| l.set(None));
}

/// The cells the popups of the last frame covered, if any.
pub fn last() -> Option<Rect> {
    LAST.with(|l| l.get())
}

/// Record a rect as popup, without drawing (for panels laid out by hand).
pub fn note(r: Rect) {
    LAST.with(|l| l.set(Some(match l.get() { Some(p) => p.union(r), None => r })));
}

/// Largest popup the viewport allows.
pub fn max_size(view: Rect) -> (u16, u16) {
    if view.width < SMALL_W || view.height < SMALL_H {
        return (view.width, view.height);
    }
    ((view.width as f32 * MAX_FRAC) as u16, (view.height as f32 * MAX_FRAC) as u16)
}

/// A `want_w` x `want_h` popup, clamped and centred in `view`.
pub fn rect_in(view: Rect, want_w: u16, want_h: u16) -> Rect {
    let (mw, mh) = max_size(view);
    let w = want_w.max(MIN_W).min(mw);
    let h = want_h.max(MIN_H).min(mh);
    Rect {
        x: view.x + (view.width - w) / 2,
        y: view.y + (view.height - h) / 2,
        width: w,
        height: h,
    }
}

/// Where a popup of this size would go this frame.
pub fn rect(frame: &Frame, want_w: u16, want_h: u16) -> Rect {
    rect_in(viewport(frame), want_w, want_h)
}

/// Seat a popup: shadow, cleared slab, recorded for the mouse. Draw the
/// menu's own block into the returned rect.
pub fn open(frame: &mut Frame, want_w: u16, want_h: u16) -> Rect {
    let r = rect(frame, want_w, want_h);
    seat(frame, r);
    r
}

/// `open` for a rect the caller placed (the dialogue dock).
pub fn seat(frame: &mut Frame, r: Rect) {
    let view = viewport(frame);
    shadow(frame.buffer_mut(), r, view);
    frame.render_widget(Clear, r);
    note(r);
}

/// The one-cell drop shadow right of and below `r`, clipped inside the
/// world frame's border.
/// A flat dark fill: over the world it cuts the image away, which is
/// what makes it read as a shadow.
pub fn shadow(buf: &mut Buffer, r: Rect, view: Rect) {
    let st = Style::default().bg(SHADOW);
    let cells = (r.y + 1..r.bottom()).map(|y| (r.right(), y)).chain((r.x + 1..=r.right()).map(|x| (x, r.bottom())));
    for (x, y) in cells {
        if x + 1 < view.right() && y + 1 < view.bottom() && x < buf.area.right() && y < buf.area.bottom() {
            buf[(x, y)].set_char(' ').set_style(st);
        }
    }
}

pub const SHADOW: ratatui::style::Color = ratatui::style::Color::Rgb(5, 7, 10);

/// First row to draw so row `cursor` of `total` stays in a window of
/// `visible`, kept near the middle.
pub fn scroll_for(cursor: usize, total: usize, visible: usize) -> usize {
    if visible == 0 || total <= visible {
        return 0;
    }
    cursor.saturating_sub(visible / 2).min(total - visible)
}

/// Height a list popup asks for: its rows plus `chrome` rows of border,
/// headers and footers.
pub fn tall(rows: usize, chrome: u16) -> u16 {
    (rows.min(400) as u16).saturating_add(chrome)
}

/// Popup UI state that outlives a frame.
#[derive(Default)]
pub struct PopState {
    /// Free scroll for text popups without a cursor (stats, help).
    pub scroll: usize,
    kind: Option<std::mem::Discriminant<Scene>>,
    /// The conversation, while `Scene::Dialogue` is up.
    pub talk: Option<super::dialogue::Talk>,
}

impl PopState {
    /// Reset the scroll when a different scene comes up.
    pub fn track(&mut self, scene: &Scene) {
        let k = std::mem::discriminant(scene);
        if self.kind != Some(k) {
            self.kind = Some(k);
            self.scroll = 0;
        }
    }
}

/// A mouse report as the popups see it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PopMouse {
    Down,
    Moved,
    ScrollUp,
    ScrollDown,
}

fn inside(r: Rect, col: u16, row: u16) -> bool {
    col >= r.x && col < r.right() && row >= r.y && row < r.bottom()
}

impl App {
    /// A popup is up and owns the mouse: no click reaches the world.
    pub fn popup_open(&self) -> bool {
        self.popup_scene() || matches!(self.mode, super::Mode::Command(_)) || self.camp_rt.panel.is_some()
    }

    /// Whether a cell is on last frame's popups.
    pub fn on_popup(&self, col: u16, row: u16) -> bool {
        last().is_some_and(|r| inside(r, col, row))
    }

    /// The mouse while a popup is up. A click outside every popup is Esc
    /// (minigames ignore it, so a stray click never forfeits one); the
    /// wheel is up/down; nothing walks the player. True to redraw.
    pub fn popup_mouse(&mut self, m: PopMouse, col: u16, row: u16) -> bool {
        use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};
        let key = |code| KeyEvent { code, modifiers: KeyModifiers::NONE, kind: KeyEventKind::Press, state: KeyEventState::NONE };
        let talking = matches!(self.scene, Scene::Dialogue { .. });
        match m {
            PopMouse::Moved => talking && self.talk_hover(col, row),
            PopMouse::ScrollUp | PopMouse::ScrollDown => {
                self.handle_key(key(if m == PopMouse::ScrollUp { KeyCode::Up } else { KeyCode::Down }));
                true
            }
            PopMouse::Down => {
                if talking && self.talk_click(col, row) {
                    return true;
                }
                // A click on the chopping screen swings.
                if matches!(self.scene, Scene::Chopping(_)) && self.on_popup(col, row) {
                    self.handle_key(key(KeyCode::Char(' ')));
                    return true;
                }
                let game = matches!(self.scene, Scene::Mining(_) | Scene::Chopping(_) | Scene::BugCatch(_));
                if matches!(self.scene, Scene::Mining(_)) && self.on_popup(col, row) {
                    self.handle_key(key(KeyCode::Char(' ')));
                    return true;
                }
                if !self.on_popup(col, row) && !game {
                    self.handle_key(key(KeyCode::Esc));
                }
                true
            }
        }
    }
}

impl App {
    /// Scenes that are full views of their own rather than menus: the
    /// reel and boss fights replace the world, the overworld is the world,
    /// the perf overlay draws itself over it, and the name prompt runs
    /// before the player's world exists.
    pub(crate) fn popup_scene(&self) -> bool {
        !matches!(
            self.scene,
            Scene::Overworld | Scene::Perf | Scene::Fishing(_) | Scene::Boss(_) | Scene::NamePrompt(_)
        )
    }

    /// The world view: framed viewport, kitty surface, almanac HUD. The
    /// overworld draws this; every popup scene draws it first, then itself.
    pub(crate) fn render_world_layer(&mut self, frame: &mut Frame) {
        self.sync_world_light();
        let area = viewport(frame);
        // Title carries the place you're standing in; the border
        // footer carries the raw coordinates and dimension, so the
        // chrome reads as a map cartouche instead of a debug print.
        let where_now = self.current_location.clone().unwrap_or_else(|| self.world.dim.label().to_string());
        // The biome lives in the status bar; keep it out of here.
        let block = crate::theme::panel_hint(where_now, format!("{},{}", self.player.x, self.player.y));
        let inner = block.inner(area);
        frame.render_widget(block, area);
        let _world_scope = crate::perf::Scope::new("render.world");
        frame.render_widget(crate::world::WorldSurface, inner);
        crate::perf::flush_world_atomics();
        let knows = self.knows_all();
        super::render_world_hud(
            frame,
            inner,
            knows,
            self.total_play_secs(),
            self.world.dim,
            self.current_biome.unwrap_or(crate::world::Biome::Meadow),
            self.world.seed,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn popups_are_centred_and_never_fill_a_normal_viewport() {
        let view = Rect::new(0, 0, 150, 49);
        for (w, h) in [(10, 3), (60, 20), (400, 400)] {
            let r = rect_in(view, w, h);
            assert!(r.width <= 120 && r.height <= 39, "{r:?}");
            assert!(r.width >= MIN_W && r.height >= MIN_H);
            let (l, rt) = (r.x - view.x, view.right() - r.right());
            let (t, b) = (r.y - view.y, view.bottom() - r.bottom());
            assert!(l.abs_diff(rt) <= 1 && t.abs_diff(b) <= 1, "{r:?} off centre");
        }
    }

    #[test]
    fn a_tiny_viewport_lets_a_popup_fill_it() {
        for (vw, vh) in [(0, 0), (1, 1), (20, 6), (79, 21)] {
            let view = Rect::new(2, 3, vw, vh);
            let r = rect_in(view, 200, 200);
            assert!(r.width <= vw && r.height <= vh);
            assert!(view.union(r) == view || vw == 0 || vh == 0);
        }
    }

    #[test]
    fn scroll_keeps_the_cursor_in_view() {
        for total in [0, 3, 10, 50] {
            for cur in 0..total {
                let top = scroll_for(cur, total, 7);
                assert!(cur >= top && (cur < top + 7 || total <= 7));
            }
        }
    }
}
