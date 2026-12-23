//! The item card beside a menu list: a turning 3D model of the selected
//! item over blank popup cells, plus its stats (docs/context/item-preview.md).
//!
//! Menus call `split` for their columns and `card` to draw it; `card`
//! only records where the image goes. After the frame is composed,
//! `present` renders and places it as a kitty image, again only when the
//! item, the rect or the turn step changed.

use crate::iso::preview::{BaitLook, CropShape, Item, TackleLook};
use crate::theme;
use ratatui::{
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Paragraph},
    Frame,
};
use std::cell::Cell;
use std::time::Instant;

/// Longest image side in pixels; kitty scales it up to the cell box.
const MAX_PX: i32 = 240;
/// One turn step: the image is redrawn at most this often.
const STEP_MS: u128 = 90;
/// Turn rate, radians a second.
const SPIN: f32 = 0.9;
/// Narrowest menu inner width that gets a card.
const MIN_INNER_W: u16 = 64;

thread_local! {
    static WANT: Cell<Option<(Rect, Item)>> = const { Cell::new(None) };
    static SHOWN: Cell<Option<(Rect, Item, u32)>> = const { Cell::new(None) };
}

/// Forget last frame's request. Called at the top of `App::render`.
pub fn reset() {
    WANT.with(|w| w.set(None));
}

/// The terminal dropped every image (`kitty::clear`): show it again.
pub fn forget() {
    SHOWN.with(|s| s.set(None));
}

/// The image the last composed frame asked for, if any.
pub fn wanted() -> Option<(Rect, Item)> {
    WANT.with(|w| w.get())
}

/// List and card columns of a menu's inner rect; no card when the menu
/// is too small to spare one.
pub fn split(inner: Rect) -> (Rect, Option<Rect>) {
    if inner.width < MIN_INNER_W || inner.height < 8 {
        return (inner, None);
    }
    let cw = (inner.width * 2 / 5).clamp(26, 40);
    let list = Rect { width: inner.width - cw - 1, ..inner };
    let card = Rect { x: inner.right() - cw, width: cw, ..inner };
    (list, Some(card))
}

/// Rows of image for a card body `w` wide with `h` rows, `text` of them
/// taken by the stats. Cells are taken as twice as tall as wide, so the
/// stage is near square; under four rows there is no image at all.
pub fn image_rows(w: u16, h: u16, text: u16) -> u16 {
    let rows = h.saturating_sub(text + 1).min(w / 2 + 1);
    if rows < 4 {
        0
    } else {
        rows
    }
}

/// Draw the card into `r`: a framed panel titled `name`, the item's
/// stage on top and `lines` under it.
pub fn card(frame: &mut Frame, r: Rect, name: &str, item: Option<Item>, lines: Vec<Line<'static>>) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(theme::BORDER_HI))
        .style(Style::default().bg(theme::BG_PANEL).fg(theme::TEXT))
        .title(Span::styled(
            format!(" {name} "),
            Style::default().fg(theme::ACCENT).add_modifier(Modifier::BOLD),
        ));
    let inner = block.inner(r);
    frame.render_widget(block, r);
    let rows = if item.is_some() { image_rows(inner.width, inner.height, lines.len() as u16) } else { 0 };
    if let (Some(item), true) = (item, rows > 0) {
        let img = Rect { height: rows, ..inner };
        let buf = frame.buffer_mut();
        for y in img.top()..img.bottom() {
            for x in img.left()..img.right() {
                buf[(x, y)].set_char(' ').set_style(Style::default().bg(theme::BG_PANEL));
            }
        }
        WANT.with(|w| w.set(Some((img, item))));
    }
    let text = Rect { y: inner.y + rows, height: inner.height - rows, ..inner };
    frame.render_widget(Paragraph::new(lines), text);
}

/// A "label  value" stats row.
pub fn stat(label: &str, value: impl Into<String>, fg: Color) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!(" {label:<10}"), Style::default().fg(theme::DIM)),
        Span::styled(value.into(), Style::default().fg(fg).add_modifier(Modifier::BOLD)),
    ])
}

/// A stats row comparing this item's `now` against the equipped `was`,
/// with the change coloured by whether more is better.
pub fn versus(label: &str, now: f64, was: f64, unit: &str, more_is_better: bool) -> Line<'static> {
    let d = now - was;
    let (txt, fg) = if d.abs() < 1e-9 {
        ("  = equipped".to_string(), theme::MUTE)
    } else {
        let good = (d > 0.0) == more_is_better;
        (format!("  {}{}{unit}", if d > 0.0 { "+" } else { "-" }, trim(d.abs())), if good { theme::GREEN } else { theme::RED })
    };
    Line::from(vec![
        Span::styled(format!(" {label:<10}"), Style::default().fg(theme::DIM)),
        Span::styled(format!("{}{unit}", trim(now)), Style::default().fg(theme::TEXT).add_modifier(Modifier::BOLD)),
        Span::styled(txt, Style::default().fg(fg)),
    ])
}

fn trim(v: f64) -> String {
    if (v - v.round()).abs() < 1e-6 {
        format!("{}", v.round() as i64)
    } else {
        format!("{v:.1}")
    }
}

/// Wrap `text` into muted rows `w` wide, at most `max` of them.
pub fn blurb(text: &str, w: u16, max: usize) -> Vec<Line<'static>> {
    let w = (w as usize).saturating_sub(2).max(8);
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    for word in text.split_whitespace() {
        if !cur.is_empty() && cur.len() + 1 + word.len() > w {
            out.push(std::mem::take(&mut cur));
        }
        if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(word);
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out.truncate(max);
    out.into_iter().map(|l| Line::from(Span::styled(format!(" {l}"), Style::default().fg(theme::MUTE)))).collect()
}

/// Render and place the image the frame asked for, or take the last one
/// down. Cheap when nothing moved: one comparison.
pub fn present() {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    let start = *START.get_or_init(Instant::now);
    let shown = SHOWN.with(|s| s.get());
    let Some((r, item)) = wanted() else {
        if shown.is_some() {
            crate::kitty::paint_preview(None);
            SHOWN.with(|s| s.set(None));
        }
        return;
    };
    let step = (start.elapsed().as_millis() / STEP_MS) as u32;
    if shown == Some((r, item, step)) {
        return;
    }
    let (cw, ch) = crate::kitty::cell_px();
    let (pw, ph) = (r.width as i32 * cw, r.height as i32 * ch);
    let k = (MAX_PX as f32 / pw.max(ph).max(1) as f32).min(1.0);
    let (pw, ph) = (((pw as f32 * k) as i32).max(8), ((ph as f32 * k) as i32).max(8));
    let angle = step as f32 * STEP_MS as f32 / 1000.0 * SPIN + 0.6;
    let px = crate::iso::preview::render_item(&item, pw, ph, angle);
    crate::kitty::paint_preview(Some((&px, pw, ph, r.x, r.y, r.width, r.height)));
    SHOWN.with(|s| s.set(Some((r, item, step))));
}

// ---- items to models ----------------------------------------------------

pub fn rod(tier: u32) -> Item {
    Item::Rod(tier)
}

/// A bait by id: its look and colour.
pub fn bait(id: &str) -> Item {
    let (l, c) = match id {
        "earthworm" => (BaitLook::Worm, [200, 110, 120]),
        "minnow" => (BaitLook::Minnow, [150, 170, 185]),
        "shrimp" => (BaitLook::Shrimp, [235, 130, 95]),
        "cricket" => (BaitLook::Cricket, [95, 80, 50]),
        "glowfly" => (BaitLook::Moth, [210, 240, 120]),
        "midnight-moth" => (BaitLook::Moth, [110, 100, 160]),
        "honey-bait" => (BaitLook::Jar, [230, 170, 60]),
        "atlantean-roe" => (BaitLook::Roe, [250, 140, 80]),
        "fey-lure" => (BaitLook::Gem, [200, 150, 250]),
        "infernal-scale" => (BaitLook::Gem, [240, 90, 50]),
        "ancient-bait" => (BaitLook::Jar, [140, 120, 100]),
        _ if crate::bait::is_crop_bait(id) => (BaitLook::Jar, [170, 200, 100]),
        _ => (BaitLook::Worm, hue(id)),
    };
    Item::Bait(l, c)
}

pub fn tackle(slot: crate::tackle::Slot, tier: u32) -> Item {
    use crate::tackle::Slot;
    let l = match slot {
        Slot::Hat => TackleLook::Hat,
        Slot::Vest => TackleLook::Vest,
        Slot::Line => TackleLook::Line,
        Slot::Lure => TackleLook::Lure,
        Slot::Reel => TackleLook::Reel,
        Slot::Float => TackleLook::Float,
    };
    Item::Tackle(l, tier)
}

pub fn fish(name: &str, rare: bool) -> Item {
    Item::Fish { seed: seed(name), rare }
}

/// A crop by display name: shape and colour guessed from the word.
pub fn crop(name: &str) -> Item {
    let n = name.to_ascii_lowercase();
    let has = |w: &[&str]| w.iter().any(|k| n.contains(k));
    let shape = if has(&["carrot", "parsnip", "radish", "leek", "corn"]) {
        CropShape::Long
    } else if has(&["cabbage", "lettuce", "kale", "spinach", "herb"]) {
        CropShape::Leafy
    } else if has(&["wheat", "barley", "oat", "rye", "rice", "flax"]) {
        CropShape::Grain
    } else {
        CropShape::Round
    };
    let rgb = if has(&["carrot", "pumpkin", "orange"]) {
        [235, 130, 40]
    } else if has(&["tomato", "berry", "apple", "beet", "radish"]) {
        [210, 50, 50]
    } else if has(&["cabbage", "lettuce", "kale", "pea", "bean", "spinach", "herb", "leek"]) {
        [110, 190, 80]
    } else if has(&["wheat", "barley", "oat", "rye", "corn", "rice", "flax"]) {
        [225, 190, 90]
    } else if has(&["potato", "turnip", "onion"]) {
        [200, 165, 110]
    } else {
        hue(&n)
    };
    Item::Crop(shape, rgb)
}

pub fn dish(name: &str) -> Item {
    Item::Dish(hue(name))
}

/// A metal by name, for ingots and ore.
pub fn metal(name: &str) -> [u8; 3] {
    let n = name.to_ascii_lowercase();
    let has = |k: &str| n.contains(k);
    if has("copper") {
        [200, 120, 70]
    } else if has("iron") {
        [170, 170, 175]
    } else if has("gold") {
        [235, 190, 70]
    } else if has("silver") || has("tin") {
        [215, 220, 230]
    } else if has("mithril") {
        [150, 210, 230]
    } else if has("coal") {
        [50, 50, 55]
    } else {
        hue(&n)
    }
}

/// The model for an inventory stack.
pub fn for_stack(st: &crate::inventory::Stack) -> Item {
    use crate::equipment::Piece;
    use crate::inventory::Key;
    use crate::item::Category;
    match &st.key {
        Key::Fish(_) | Key::Item(Category::Fish, _) => fish(&st.name, st.rarity >= 4),
        Key::Fossil(_) => Item::Ore([205, 195, 170]),
        Key::Item(Category::Plant, n) => crop(n),
        Key::Item(Category::Mineral, n) => Item::Ore(metal(n)),
        Key::Item(..) | Key::Wood => Item::Crate,
        Key::Ingot(n) => Item::Ingot(metal(n)),
        Key::Bait(id) => bait(id),
        Key::Piece(Piece::Rod(t)) => rod(*t),
        Key::Piece(Piece::Tackle(s, t)) => tackle(*s, *t),
        Key::Piece(_) => Item::Crate,
        Key::Talisman(id) => Item::Bait(BaitLook::Gem, hue(&id.to_string())),
    }
}

fn seed(s: &str) -> u32 {
    s.bytes().fold(2166136261u32, |h, b| (h ^ b as u32).wrapping_mul(16777619))
}

/// A stable, fairly saturated colour from a name.
fn hue(s: &str) -> [u8; 3] {
    let h = (seed(s) % 360) as f32 / 60.0;
    let x = (1.0 - (h % 2.0 - 1.0).abs()) * 150.0 + 70.0;
    let (hi, lo) = (220.0, 70.0);
    let c = match h as u32 {
        0 => [hi, x, lo],
        1 => [x, hi, lo],
        2 => [lo, hi, x],
        3 => [lo, x, hi],
        4 => [x, lo, hi],
        _ => [hi, lo, x],
    };
    c.map(|v: f32| v as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn card_layout_fits_every_size() {
        for w in [30u16, 50, 63, 64, 80, 100, 160, 240] {
            for h in [5u16, 8, 12, 20, 40, 70] {
                let inner = Rect { x: 3, y: 2, width: w, height: h };
                let (list, card) = split(inner);
                assert!(list.width > 0 && list.right() <= inner.right());
                if let Some(c) = card {
                    assert!(list.right() < c.x, "{w}x{h} overlaps");
                    assert!(c.right() <= inner.right() && c.bottom() <= inner.bottom());
                    assert!(list.width >= 30, "{w}x{h} list {}", list.width);
                    let body_w = c.width - 2;
                    let body_h = c.height - 2;
                    for text in [0u16, 4, 8, 20] {
                        let rows = image_rows(body_w, body_h, text);
                        assert!(rows == 0 || rows >= 4);
                        assert!(rows + text <= body_h || rows == 0);
                    }
                } else {
                    assert_eq!(list, inner);
                }
            }
        }
    }

    #[test]
    fn names_map_to_stable_models() {
        assert_eq!(crop("Carrot"), crop("Carrot"));
        assert!(matches!(crop("Wheat"), Item::Crop(CropShape::Grain, _)));
        assert!(matches!(bait("earthworm"), Item::Bait(BaitLook::Worm, _)));
        assert_ne!(fish("Trout", false), fish("Pike", false));
    }
}
