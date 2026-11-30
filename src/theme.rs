//! Central visual language for every panel the game draws.
//!
//! One palette, one panel constructor, one set of meter/row helpers. Screens
//! should reach for these instead of hand-rolling `Block::default()` chains
//! with raw ANSI colors, so the whole game reads as a single designed thing
//! rather than forty independently-coloured menus.
//!
//! Palette intent: a cold deep-water slate for chrome, warm accents for
//! anything the player earns (valu, xp, rarity), and a 16-colour fallback
//! never used - everything is truecolor RGB so the shades stay consistent
//! across terminal themes.

use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Padding};

// ---- palette ----------------------------------------------------------

/// Deepest fill · behind modal panels.
pub const BG: Color = Color::Rgb(14, 18, 25);
/// Panel body fill.
pub const BG_PANEL: Color = Color::Rgb(21, 27, 36);
/// Alternating row fill (zebra striping in long lists).
pub const BG_ROW: Color = Color::Rgb(27, 34, 45);
/// Selected row fill.
pub const BG_SEL: Color = Color::Rgb(38, 60, 82);
/// Header / section-strip fill.
pub const BG_HEAD: Color = Color::Rgb(31, 41, 54);

/// Resting border.
pub const BORDER: Color = Color::Rgb(58, 76, 95);
/// Border of the focused / foreground panel.
pub const BORDER_HI: Color = Color::Rgb(96, 148, 178);

/// Body text.
pub const TEXT: Color = Color::Rgb(201, 212, 224);
/// Secondary text (labels, units).
pub const DIM: Color = Color::Rgb(135, 150, 166);
/// Tertiary text (hints, disabled).
pub const MUTE: Color = Color::Rgb(86, 99, 113);

/// Primary accent · titles, cursors, keycaps.
pub const ACCENT: Color = Color::Rgb(94, 206, 200);
/// Secondary accent · water, links, counts.
pub const ACCENT2: Color = Color::Rgb(116, 165, 216);
/// Currency.
pub const GOLD: Color = Color::Rgb(232, 186, 76);
/// Success / xp / growth.
pub const GREEN: Color = Color::Rgb(126, 206, 122);
/// Failure / danger.
pub const RED: Color = Color::Rgb(224, 108, 117);
/// Warning / streaks.
pub const ORANGE: Color = Color::Rgb(224, 152, 74);
/// Rare / recipes / magic.
pub const MAGENTA: Color = Color::Rgb(198, 120, 221);

/// Five-step rarity ramp, indexed by difficulty/tier 1..=5.
pub const RARITY: [Color; 5] = [
    Color::Rgb(160, 172, 184), // common
    Color::Rgb(126, 206, 122), // uncommon
    Color::Rgb(116, 165, 216), // rare
    Color::Rgb(198, 120, 221), // epic
    Color::Rgb(232, 186, 76),  // legendary
];

/// Rarity colour for a 1-based tier. Anything above 5 stays legendary.
pub fn rarity(tier: u8) -> Color {
    RARITY[(tier.max(1) as usize - 1).min(RARITY.len() - 1)]
}

// ---- colour math ------------------------------------------------------

fn parts(c: Color) -> (u8, u8, u8) {
    match c {
        Color::Rgb(r, g, b) => (r, g, b),
        _ => (200, 200, 200),
    }
}

/// Linear blend between two colours. `t` is clamped to 0..=1.
pub fn mix(a: Color, b: Color, t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    let (ar, ag, ab) = parts(a);
    let (br, bg, bb) = parts(b);
    Color::Rgb(
        (ar as f32 + (br as f32 - ar as f32) * t) as u8,
        (ag as f32 + (bg as f32 - ag as f32) * t) as u8,
        (ab as f32 + (bb as f32 - ab as f32) * t) as u8,
    )
}

/// Scale a colour's brightness. `f > 1.0` lightens, `f < 1.0` darkens.
pub fn scale(c: Color, f: f32) -> Color {
    let (r, g, b) = parts(c);
    Color::Rgb(
        ((r as f32 * f).min(255.0)) as u8,
        ((g as f32 * f).min(255.0)) as u8,
        ((b as f32 * f).min(255.0)) as u8,
    )
}

/// Red -> amber -> green ramp for "how full is this" readouts.
pub fn gauge_color(frac: f32) -> Color {
    let f = frac.clamp(0.0, 1.0);
    if f < 0.5 {
        mix(RED, ORANGE, f * 2.0)
    } else {
        mix(ORANGE, GREEN, (f - 0.5) * 2.0)
    }
}

// ---- motion -----------------------------------------------------------
//
// Animation in this game is an attention budget, not decoration. The rule:
// ambient motion is near-invisible (a few RGB steps on a background), and
// full-strength motion is reserved for the instant something changes -
// money landing, a species discovered, a level gained. If everything
// pulses, nothing reads as important.

/// Phase of a diagonal `/////` band at a cell, in 0..1.
///
/// Bands run bottom-left to top-right (constant `x + y`) and sweep slowly
/// along that axis as `tick` advances. `period` is the band spacing in
/// cells; `ticks_per_cell` is how many ticks the pattern takes to move one
/// cell, so bigger = slower.
pub fn diag_wave(x: i32, y: i32, tick: u64, period: i32, ticks_per_cell: u64) -> f32 {
    let drift = (tick / ticks_per_cell.max(1)) as i32;
    let p = period.max(1);
    let phase = (x + y - drift).rem_euclid(p);
    phase as f32 / p as f32
}

/// Triangle wave in 0..1 with the given period in ticks. Smooth there-and
/// -back, so a pulse driven by it has no visible snap at the loop point.
pub fn pulse(tick: u64, period: u64) -> f32 {
    let p = period.max(1);
    let t = (tick % p) as f32 / p as f32;
    if t < 0.5 {
        t * 2.0
    } else {
        (1.0 - t) * 2.0
    }
}

/// Soft band profile: 1.0 at the crest of a `diag_wave` phase, falling to
/// 0 away from it. `width` is the fraction of the band that lights up.
pub fn band(phase: f32, width: f32) -> f32 {
    let w = width.clamp(0.01, 1.0);
    if phase > w {
        0.0
    } else {
        let t = phase / w;
        // raised cosine: no hard edge on either side of the crest
        0.5 - 0.5 * (t * std::f32::consts::TAU).cos()
    }
}

/// Per-character colour ramp across a string. The OpenCode-style gradient
/// title: each glyph sits one step further along `a` -> `b`.
pub fn gradient_text(s: &str, a: Color, b: Color) -> Vec<Span<'static>> {
    let n = s.chars().count().max(1);
    s.chars()
        .enumerate()
        .map(|(i, ch)| {
            let t = i as f32 / (n.saturating_sub(1).max(1)) as f32;
            Span::styled(ch.to_string(), Style::default().fg(mix(a, b, t)))
        })
        .collect()
}

/// `gradient_text` with a travelling highlight: the ramp is the base, and
/// a bright diagonal band sweeps along it. Used for attention flashes.
pub fn gradient_sweep(
    s: &str,
    a: Color,
    b: Color,
    hot: Color,
    tick: u64,
    intensity: f32,
) -> Vec<Span<'static>> {
    let n = s.chars().count().max(1);
    s.chars()
        .enumerate()
        .map(|(i, ch)| {
            let t = i as f32 / (n.saturating_sub(1).max(1)) as f32;
            let base = mix(a, b, t);
            let lit = band(diag_wave(i as i32, 0, tick, 14, 2), 0.6) * intensity.clamp(0.0, 1.0);
            Span::styled(
                ch.to_string(),
                Style::default()
                    .fg(mix(base, hot, lit))
                    .add_modifier(Modifier::BOLD),
            )
        })
        .collect()
}

/// Countdown-driven attention flash. Holds a tick budget that a caller
/// decrements; `intensity` eases out so the highlight fades rather than
/// snapping off.
#[derive(Default, Clone, Copy)]
pub struct Flash {
    left: u32,
    total: u32,
}

impl Flash {
    /// Arm the flash for `ticks`. Re-arming restarts it at full strength.
    pub fn fire(&mut self, ticks: u32) {
        self.left = ticks;
        self.total = ticks.max(1);
    }

    pub fn tick(&mut self) {
        self.left = self.left.saturating_sub(1);
    }

    pub fn active(&self) -> bool {
        self.left > 0
    }

    /// 1.0 the instant it fires, easing to 0 as it runs out.
    pub fn intensity(&self) -> f32 {
        if self.left == 0 {
            return 0.0;
        }
        let t = self.left as f32 / self.total as f32;
        t * t
    }
}

// ---- blocks -----------------------------------------------------------

/// Bare themed frame: rounded border, panel fill, no title.
pub fn frame() -> Block<'static> {
    Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(BORDER))
        .style(Style::default().bg(BG_PANEL).fg(TEXT))
}

/// Title text rendered as the diamond-prefixed accent chip used on every
/// panel header.
pub fn title<T: Into<String>>(t: T) -> Line<'static> {
    let t = t.into();
    let t = t.trim().to_string();
    Line::from(vec![
        Span::raw(" "),
        Span::styled(
            format!(" {} ", t),
            Style::default()
                .fg(ACCENT)
                .bg(BG_HEAD)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(" "),
    ])
}

/// Bottom-border hint strip, e.g. key legends. Rendered right-aligned by
/// `panel_hint`.
pub fn hint<T: Into<String>>(h: T) -> Line<'static> {
    let h = h.into();
    let h = h.trim();
    if h.is_empty() {
        return Line::from("");
    }
    Line::from(vec![
        Span::raw(" "),
        Span::styled(format!(" {} ", h), Style::default().fg(MUTE).bg(BG_HEAD)),
        Span::raw(" "),
    ])
}

/// Standard titled panel.
pub fn panel<T: Into<String>>(t: T) -> Block<'static> {
    frame().title(title(t))
}

/// Titled panel with a right-aligned key hint welded into the bottom border.
pub fn panel_hint<T: Into<String>, H: Into<String>>(t: T, h: H) -> Block<'static> {
    use ratatui::layout::Alignment;
    frame()
        .title(title(t))
        .title_bottom(hint(h).alignment(Alignment::Right))
}

/// Full-screen panel: titled, hinted, and padded one column so text never
/// kisses the border.
pub fn screen<T: Into<String>, H: Into<String>>(t: T, h: H) -> Block<'static> {
    panel_hint(t, h).padding(Padding::horizontal(1))
}

/// Small floating popup · brighter border, darker fill, reads as "on top".
pub fn popup<T: Into<String>>(t: T) -> Block<'static> {
    Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(BORDER_HI))
        .style(Style::default().bg(BG).fg(TEXT))
        .title(title(t))
}

// ---- rows -------------------------------------------------------------

/// Background for list row `i`, accounting for the cursor.
pub fn row_style(i: usize, selected: bool) -> Style {
    if selected {
        Style::default().bg(BG_SEL).fg(Color::Rgb(226, 236, 245))
    } else if i % 2 == 1 {
        Style::default().bg(BG_ROW).fg(TEXT)
    } else {
        Style::default().bg(BG_PANEL).fg(TEXT)
    }
}

/// Style for the row under the cursor. One definition so every list in
/// the game highlights the same way instead of each picking its own
/// saturated ANSI background.
pub fn sel_row() -> Style {
    Style::default()
        .fg(Color::Rgb(230, 240, 248))
        .bg(BG_SEL)
        .add_modifier(Modifier::BOLD)
}

/// Active tab chip in a tab strip.
pub fn tab_active() -> Style {
    Style::default()
        .fg(BG)
        .bg(ACCENT)
        .add_modifier(Modifier::BOLD)
}

/// Resting tab chip.
pub fn tab_idle() -> Style {
    Style::default().fg(DIM).bg(BG_HEAD)
}

/// Left gutter marker for a list row: a solid bar when selected, blank
/// otherwise. Keeps rows aligned whether or not they're current.
pub fn cursor_span(selected: bool) -> Span<'static> {
    if selected {
        Span::styled("▌", Style::default().fg(ACCENT))
    } else {
        Span::styled(" ", Style::default())
    }
}

/// Section heading inside a scrolling panel.
pub fn section<T: Into<String>>(t: T) -> Line<'static> {
    let t = t.into();
    Line::from(vec![
        Span::styled("▸ ", Style::default().fg(ACCENT)),
        Span::styled(
            t.to_uppercase(),
            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
        ),
    ])
}

/// `label ....... value` row with a dotted leader, so wide panels stay
/// readable without a table widget.
pub fn kv(label: &str, value: Span<'static>, width: usize) -> Line<'static> {
    let used = label.chars().count() + value.content.chars().count();
    let dots = width.saturating_sub(used + 4);
    Line::from(vec![
        Span::styled("  ".to_string(), Style::default()),
        Span::styled(label.to_string(), Style::default().fg(DIM)),
        Span::styled(
            format!(" {} ", ".".repeat(dots)),
            Style::default().fg(Color::Rgb(38, 48, 60)),
        ),
        value,
    ])
}

/// A keycap chip, e.g. the `[f]` in a hint strip.
pub fn key(k: &str) -> Span<'static> {
    Span::styled(
        k.to_string(),
        Style::default()
            .fg(Color::Rgb(226, 236, 245))
            .bg(Color::Rgb(44, 58, 74))
            .add_modifier(Modifier::BOLD),
    )
}

// ---- meters -----------------------------------------------------------

const EIGHTHS: [char; 8] = ['▏', '▎', '▍', '▌', '▋', '▊', '▉', '█'];

/// Horizontal meter with sub-cell precision. Returns spans so callers can
/// prepend a label or append a readout.
pub fn meter(frac: f32, width: usize, fg: Color) -> Vec<Span<'static>> {
    meter_on(frac, width, fg, Color::Rgb(30, 38, 48))
}

/// `meter`, with highlights sweeping along the fill.
///
/// `phase` advances with wall time, so the sweep runs at the same speed
/// whatever the refresh rate. Each pulse holds dark for most of its
/// length and then ramps hard into the highlight, which is what gives
/// the leading edge its slash shape rather than a sine glow.
///
/// One span per cell, because the colour changes every cell. That is
/// fine at the width of a status bar and nowhere near the cost of
/// anything the renderer does.
pub fn meter_pulse(
    frac: f32,
    width: usize,
    fg: Color,
    trough: Color,
    phase: f32,
) -> Vec<Span<'static>> {
    if width == 0 {
        return Vec::new();
    }
    /// Pulses visible along the whole bar at once.
    const PULSES: f32 = 2.2;
    /// Fraction of a pulse spent ramping up. The rest is flat.
    const EDGE: f32 = 0.22;

    let hot = mix(fg, Color::Rgb(255, 255, 255), 0.62);
    let f = frac.clamp(0.0, 1.0);
    let exact = f * width as f32;
    let full = exact.floor() as usize;
    let rem = exact - full as f32;

    let lit_at = |i: usize| -> f32 {
        let t = i as f32 / width as f32;
        let s = (t * PULSES - phase).rem_euclid(1.0);
        if s > 1.0 - EDGE {
            (s - (1.0 - EDGE)) / EDGE
        } else {
            0.0
        }
    };

    let mut spans = Vec::with_capacity(width + 1);
    for i in 0..full.min(width) {
        spans.push(Span::styled(
            "█".to_string(),
            Style::default().fg(mix(fg, hot, lit_at(i))).bg(trough),
        ));
    }
    if full < width {
        let idx = (rem * 8.0).round() as usize;
        if idx > 0 {
            spans.push(Span::styled(
                EIGHTHS[(idx - 1).min(7)].to_string(),
                Style::default().fg(mix(fg, hot, lit_at(full))).bg(trough),
            ));
            if full + 1 < width {
                spans.push(Span::styled(
                    " ".repeat(width - full - 1),
                    Style::default().bg(trough),
                ));
            }
        } else {
            spans.push(Span::styled(
                " ".repeat(width - full),
                Style::default().bg(trough),
            ));
        }
    }
    spans
}

/// `meter` with an explicit trough colour.
pub fn meter_on(frac: f32, width: usize, fg: Color, trough: Color) -> Vec<Span<'static>> {
    if width == 0 {
        return Vec::new();
    }
    let f = frac.clamp(0.0, 1.0);
    let exact = f * width as f32;
    let full = exact.floor() as usize;
    let rem = exact - full as f32;
    let mut spans = Vec::with_capacity(3);
    if full > 0 {
        spans.push(Span::styled(
            "█".repeat(full.min(width)),
            Style::default().fg(fg).bg(trough),
        ));
    }
    if full < width {
        let idx = (rem * 8.0).round() as usize;
        if idx > 0 {
            spans.push(Span::styled(
                EIGHTHS[(idx - 1).min(7)].to_string(),
                Style::default().fg(fg).bg(trough),
            ));
            if full + 1 < width {
                spans.push(Span::styled(
                    " ".repeat(width - full - 1),
                    Style::default().bg(trough),
                ));
            }
        } else {
            spans.push(Span::styled(
                " ".repeat(width - full),
                Style::default().bg(trough),
            ));
        }
    }
    spans
}

/// Meter whose fill colour walks the red->green ramp with its own value.
pub fn meter_auto(frac: f32, width: usize) -> Vec<Span<'static>> {
    meter(frac, width, gauge_color(frac))
}

// ---- layout -----------------------------------------------------------

/// Centre a `w × h` rect inside `area`, clamped to fit.
pub fn centered(area: Rect, w: u16, h: u16) -> Rect {
    let w = w.min(area.width);
    let h = h.min(area.height);
    Rect {
        x: area.x + (area.width - w) / 2,
        y: area.y + (area.height - h) / 2,
        width: w,
        height: h,
    }
}

/// Paint a flat fill over `area`. Used to seat modals on an opaque slab
/// before drawing, so world glyphs never bleed through.
pub fn fill(buf: &mut ratatui::buffer::Buffer, area: Rect, bg: Color) {
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            buf[(x, y)].set_char(' ').set_style(Style::default().bg(bg));
        }
    }
}

/// Darken whatever is already in `area` so a modal reads as foreground.
/// Cheaper and prettier than a hard `Clear` for overlays that want to keep
/// a hint of the world behind them.
pub fn dim_area(buf: &mut ratatui::buffer::Buffer, area: Rect, amount: f32) {
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            let cell = &mut buf[(x, y)];
            let st = cell.style();
            // An untouched cell reports Color::Reset, which has no RGB to
            // blend · treat it as the base fill instead of a mid grey.
            let rgb = |c: Option<Color>, fallback: Color| match c {
                Some(v @ Color::Rgb(..)) => v,
                _ => fallback,
            };
            let fg = rgb(st.fg, TEXT);
            let bg = rgb(st.bg, BG);
            cell.set_style(
                Style::default()
                    .fg(mix(fg, BG, amount))
                    .bg(mix(bg, BG, amount)),
            );
        }
    }
}
