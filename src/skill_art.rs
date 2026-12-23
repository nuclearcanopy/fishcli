//! Pixel art for the fishing school skill tree: bevelled nodes with
//! icons, glowing prerequisite edges, nameplates and tier bands, drawn
//! into an RGBA buffer that `kitty::request_panel` puts over the popup.
//! Everything is placed in cell units by the caller; text (labels, tier
//! numerals) is ratatui on top of the image.

/// Icon drawn on a node face.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Icon {
    Hook,
    Shield,
    Chevrons,
    Clock,
    Star,
    Sun,
    Moon,
    Coin,
    Leaf,
    Wave,
    Anchor,
    Pickaxe,
    Gem,
    Eye,
    Heart,
    Book,
    Flame,
    Crown,
}

/// Pick an icon from a node's id and effect.
pub fn icon_for(id: &str, effect: &str) -> Icon {
    let has = |k: &str| id.contains(k) || effect.contains(k);
    if id.ends_with("devotion") || has("transcend") || has("master_angler") || has("foreman") {
        return Icon::Crown;
    }
    if has("stamina") || has("lungs") || has("second") {
        return Icon::Heart;
    }
    if has("diamond") || has("crystal") || has("rare_ore") || has("seam") {
        return Icon::Gem;
    }
    if has("morning") || has("dawn") || has("early") {
        return Icon::Sun;
    }
    if has("night") || has("midnight") || has("noct") {
        return Icon::Moon;
    }
    if has("rare") || has("variant") || has("lucky") || has("abyssal") || has("favor") || has("inspired") {
        return Icon::Star;
    }
    if has("mining") || has("ore") || has("vein") || has("tunnel") || has("blast") || has("wall")
        || has("pickaxe") || has("typo") || has("descent")
    {
        return Icon::Pickaxe;
    }
    if has("anchor") || has("compass") || has("depth") || has("capacity") {
        return Icon::Anchor;
    }
    if has("eye") || has("reveal") || has("fog") || has("mapped") || has("lighthouse") || has("weather")
        || has("vision")
    {
        return Icon::Eye;
    }
    if has("bite") || has("patience") || has("cooldown") || has("gate") || has("recast") {
        return Icon::Clock;
    }
    if has("valu") || has("value") || has("coin") || has("assayer") {
        return Icon::Coin;
    }
    if has("biome") || has("walker") || has("season") || has("trapper") || has("coral") {
        return Icon::Leaf;
    }
    if has("xp") || has("archiv") || has("dialogue") || has("learner") {
        return Icon::Book;
    }
    if has("spi") || has("fey") || has("soul") || has("ghost") || has("legacy") {
        return Icon::Flame;
    }
    if has("rect_h") || has("yank") || has("wide") || has("iron") {
        return Icon::Chevrons;
    }
    if has("inertia") || has("coyote") || has("tension") || has("escape") || has("steady") {
        return Icon::Shield;
    }
    if has("mar-") || has("water") || has("ocean") || has("boat") || has("tide") || has("sea") {
        return Icon::Wave;
    }
    Icon::Hook
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NodeState {
    /// Tier closed or no parent learned.
    Locked,
    /// Can take a point now.
    Ready,
    /// Has ranks, can take more.
    Learned,
    Mastered,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    /// Centre, in cells from the image's top-left.
    pub cx: f32,
    pub cy: f32,
    pub rank: u32,
    pub max: u32,
    pub state: NodeState,
    pub icon: Icon,
    pub selected: bool,
    /// Unlock animation progress 0..1, or `None`.
    pub flash: Option<f32>,
    /// Nameplate under the node: left, top, width in cells (one row).
    pub plate: (f32, f32, f32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EdgeState {
    /// Parent unlearned.
    Dark,
    /// Parent learned, child not yet.
    Primed,
    /// Both learned.
    Lit,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Edge {
    pub from: usize,
    pub to: usize,
    pub state: EdgeState,
    pub flash: Option<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Band {
    /// Top and bottom row (cells) of a tier.
    pub y0: f32,
    pub y1: f32,
    pub open: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tree {
    pub cols: u16,
    pub rows: u16,
    /// Branch colour.
    pub tint: [u8; 3],
    pub radius_cells: f32,
    pub bands: Vec<Band>,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
}

impl Tree {
    /// Stable key of what would be drawn; equal keys draw the same image.
    pub fn key(&self, cw: i32, ch: i32) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        format!("{self:?}").hash(&mut h);
        (cw, ch).hash(&mut h);
        h.finish() | 1
    }
}

type Rgb = [f32; 3];

struct Canvas {
    w: i32,
    h: i32,
    px: Vec<Rgb>,
}

impl Canvas {
    fn blend(&mut self, x: i32, y: i32, c: Rgb, a: f32) {
        if x < 0 || y < 0 || x >= self.w || y >= self.h || a <= 0.0 {
            return;
        }
        let a = a.min(1.0);
        let p = &mut self.px[(y * self.w + x) as usize];
        for k in 0..3 {
            p[k] += (c[k] - p[k]) * a;
        }
    }

    /// Add light (for glows), clamped later.
    fn add(&mut self, x: i32, y: i32, c: Rgb, a: f32) {
        if x < 0 || y < 0 || x >= self.w || y >= self.h || a <= 0.0 {
            return;
        }
        let p = &mut self.px[(y * self.w + x) as usize];
        for k in 0..3 {
            p[k] += c[k] * a;
        }
    }

    /// Visit pixels in a box around `(x, y)` with radius `r`.
    fn each(&mut self, x: f32, y: f32, r: f32, mut f: impl FnMut(&mut Canvas, i32, i32, f32, f32)) {
        let (x0, x1) = ((x - r).floor() as i32, (x + r).ceil() as i32);
        let (y0, y1) = ((y - r).floor() as i32, (y + r).ceil() as i32);
        for py in y0.max(0)..=y1.min(self.h - 1) {
            for px in x0.max(0)..=x1.min(self.w - 1) {
                f(self, px, py, px as f32 + 0.5 - x, py as f32 + 0.5 - y);
            }
        }
    }
}

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

fn scale(a: Rgb, s: f32) -> Rgb {
    [a[0] * s, a[1] * s, a[2] * s]
}

/// Coverage of a signed distance with a one-pixel soft edge.
fn cover(d: f32) -> f32 {
    (0.5 - d).clamp(0.0, 1.0)
}

fn seg_dist(px: f32, py: f32, a: (f32, f32), b: (f32, f32)) -> f32 {
    let (vx, vy) = (b.0 - a.0, b.1 - a.1);
    let (wx, wy) = (px - a.0, py - a.1);
    let l2 = vx * vx + vy * vy;
    let t = if l2 > 0.0 { ((wx * vx + wy * vy) / l2).clamp(0.0, 1.0) } else { 0.0 };
    let (dx, dy) = (wx - vx * t, wy - vy * t);
    (dx * dx + dy * dy).sqrt()
}

/// Signed distance to a closed polygon (negative inside).
fn poly_dist(px: f32, py: f32, v: &[(f32, f32)]) -> f32 {
    let mut d = f32::MAX;
    let mut inside = false;
    let n = v.len();
    for i in 0..n {
        let (a, b) = (v[i], v[(i + n - 1) % n]);
        d = d.min(seg_dist(px, py, a, b));
        if ((a.1 > py) != (b.1 > py)) && px < (b.0 - a.0) * (py - a.1) / (b.1 - a.1) + a.0 {
            inside = !inside;
        }
    }
    if inside { -d } else { d }
}

/// Icon shapes in unit space (-1..1, y down). Positive shapes add ink,
/// `Cut` shapes remove it.
enum Sh {
    Disc(f32, f32, f32),
    Ring(f32, f32, f32, f32),
    Seg(f32, f32, f32, f32, f32),
    /// Centre, radius, width, start and end angle (radians, y down).
    Arc(f32, f32, f32, f32, f32, f32),
    Poly(Vec<(f32, f32)>),
    Cut(Box<Sh>),
}

impl Sh {
    /// Signed distance in unit space.
    fn dist(&self, u: f32, v: f32) -> f32 {
        match self {
            Sh::Disc(x, y, r) => ((u - x).powi(2) + (v - y).powi(2)).sqrt() - r,
            Sh::Ring(x, y, r, w) => (((u - x).powi(2) + (v - y).powi(2)).sqrt() - r).abs() - w / 2.0,
            Sh::Seg(x0, y0, x1, y1, w) => seg_dist(u, v, (*x0, *y0), (*x1, *y1)) - w / 2.0,
            Sh::Arc(x, y, r, w, a0, a1) => {
                let mut a = (v - y).atan2(u - x);
                if a < *a0 {
                    a += std::f32::consts::TAU;
                }
                if a <= *a1 {
                    (((u - x).powi(2) + (v - y).powi(2)).sqrt() - r).abs() - w / 2.0
                } else {
                    let e0 = (x + r * a0.cos(), y + r * a0.sin());
                    let e1 = (x + r * a1.cos(), y + r * a1.sin());
                    let d0 = ((u - e0.0).powi(2) + (v - e0.1).powi(2)).sqrt();
                    let d1 = ((u - e1.0).powi(2) + (v - e1.1).powi(2)).sqrt();
                    d0.min(d1) - w / 2.0
                }
            }
            Sh::Poly(p) => poly_dist(u, v, p),
            Sh::Cut(s) => s.dist(u, v),
        }
    }
}

fn icon_shapes(icon: Icon) -> Vec<Sh> {
    use std::f32::consts::PI;
    use Sh::*;
    let star = |r0: f32, r1: f32, n: usize| -> Vec<(f32, f32)> {
        (0..n * 2)
            .map(|i| {
                let a = -PI / 2.0 + i as f32 * PI / n as f32;
                let r = if i % 2 == 0 { r0 } else { r1 };
                (r * a.cos(), r * a.sin())
            })
            .collect()
    };
    match icon {
        Icon::Hook => vec![
            Ring(0.15, -0.72, 0.14, 0.12),
            Seg(0.15, -0.58, 0.15, 0.25, 0.17),
            Arc(-0.15, 0.25, 0.3, 0.17, 0.0, PI),
            Seg(-0.45, 0.25, -0.45, -0.05, 0.15),
            Poly(vec![(-0.45, -0.22), (-0.62, 0.02), (-0.3, 0.02)]),
        ],
        Icon::Shield => vec![
            Poly(vec![(0.0, -0.8), (0.65, -0.55), (0.55, 0.2), (0.0, 0.8), (-0.55, 0.2), (-0.65, -0.55)]),
            Cut(Box::new(Poly(vec![(0.0, -0.5), (0.0, 0.5), (-0.38, 0.1), (-0.42, -0.38)]))),
        ],
        Icon::Chevrons => vec![
            Seg(-0.55, -0.05, 0.0, -0.6, 0.2),
            Seg(0.0, -0.6, 0.55, -0.05, 0.2),
            Seg(-0.55, 0.5, 0.0, -0.05, 0.2),
            Seg(0.0, -0.05, 0.55, 0.5, 0.2),
        ],
        Icon::Clock => vec![
            Ring(0.0, 0.0, 0.65, 0.16),
            Seg(0.0, 0.0, 0.0, -0.42, 0.13),
            Seg(0.0, 0.0, 0.3, 0.15, 0.13),
            Disc(0.0, 0.0, 0.1),
        ],
        Icon::Star => vec![Poly(star(0.85, 0.36, 5))],
        Icon::Sun => {
            let mut v = vec![Disc(0.0, 0.0, 0.38)];
            for i in 0..8 {
                let a = i as f32 * PI / 4.0;
                v.push(Seg(0.55 * a.cos(), 0.55 * a.sin(), 0.8 * a.cos(), 0.8 * a.sin(), 0.13));
            }
            v
        }
        Icon::Moon => vec![Disc(0.0, 0.0, 0.68), Cut(Box::new(Disc(0.32, -0.22, 0.58)))],
        Icon::Coin => vec![
            Ring(0.0, 0.0, 0.66, 0.15),
            Ring(0.0, 0.0, 0.42, 0.07),
            Seg(0.0, -0.25, 0.0, 0.25, 0.14),
        ],
        Icon::Leaf => vec![
            Poly(vec![(-0.6, 0.6), (-0.6, 0.0), (-0.35, -0.45), (0.1, -0.7), (0.7, -0.7), (0.65, -0.15), (0.4, 0.3), (0.0, 0.6)]),
            Cut(Box::new(Seg(-0.5, 0.5, 0.45, -0.45, 0.09))),
            Seg(-0.6, 0.6, -0.8, 0.8, 0.12),
        ],
        Icon::Wave => {
            let mut v = Vec::new();
            for &(y, w) in &[(-0.25f32, 0.15f32), (0.3, 0.15)] {
                let pts: Vec<(f32, f32)> = (0..=12)
                    .map(|i| {
                        let x = -0.8 + i as f32 * 1.6 / 12.0;
                        (x, y + 0.16 * (x * PI * 1.6).sin())
                    })
                    .collect();
                for p in pts.windows(2) {
                    v.push(Seg(p[0].0, p[0].1, p[1].0, p[1].1, w));
                }
            }
            v
        }
        Icon::Anchor => vec![
            Ring(0.0, -0.62, 0.15, 0.11),
            Seg(0.0, -0.46, 0.0, 0.7, 0.15),
            Seg(-0.32, -0.25, 0.32, -0.25, 0.13),
            Arc(0.0, 0.1, 0.58, 0.14, 0.15, PI - 0.15),
            Poly(vec![(-0.72, 0.02), (-0.5, 0.3), (-0.8, 0.32)]),
            Poly(vec![(0.72, 0.02), (0.5, 0.3), (0.8, 0.32)]),
        ],
        Icon::Pickaxe => vec![
            Arc(0.0, 0.55, 1.0, 0.2, -PI * 0.78, -PI * 0.22),
            Seg(0.05, -0.42, -0.45, 0.8, 0.16),
        ],
        Icon::Gem => vec![
            Poly(vec![(-0.4, -0.55), (0.4, -0.55), (0.75, -0.15), (0.0, 0.75), (-0.75, -0.15)]),
            Cut(Box::new(Seg(-0.75, -0.15, 0.75, -0.15, 0.07))),
            Cut(Box::new(Seg(-0.2, -0.15, 0.0, 0.7, 0.06))),
            Cut(Box::new(Seg(0.2, -0.15, 0.0, 0.7, 0.06))),
        ],
        Icon::Eye => vec![
            Arc(0.0, 0.55, 0.95, 0.13, -PI * 0.8, -PI * 0.2),
            Arc(0.0, -0.55, 0.95, 0.13, PI * 0.2, PI * 0.8),
            Disc(0.0, 0.0, 0.25),
        ],
        Icon::Heart => vec![
            Disc(-0.3, -0.22, 0.34),
            Disc(0.3, -0.22, 0.34),
            Poly(vec![(-0.62, -0.1), (0.62, -0.1), (0.0, 0.7)]),
        ],
        Icon::Book => vec![
            Poly(vec![(-0.75, -0.5), (-0.05, -0.35), (-0.05, 0.6), (-0.75, 0.45)]),
            Poly(vec![(0.75, -0.5), (0.05, -0.35), (0.05, 0.6), (0.75, 0.45)]),
        ],
        Icon::Flame => vec![
            Poly(vec![(0.0, -0.85), (0.35, -0.3), (0.55, 0.15), (0.4, 0.55), (0.0, 0.75), (-0.4, 0.55), (-0.55, 0.15), (-0.3, -0.2), (-0.12, 0.0)]),
            Cut(Box::new(Disc(0.0, 0.38, 0.2))),
        ],
        Icon::Crown => vec![
            Poly(vec![(-0.7, 0.45), (-0.75, -0.45), (-0.35, -0.05), (0.0, -0.6), (0.35, -0.05), (0.75, -0.45), (0.7, 0.45)]),
            Seg(-0.7, 0.62, 0.7, 0.62, 0.14),
        ],
    }
}

/// Ink coverage of `icon` at unit point (u, v); `px` is one pixel in unit space.
fn icon_cover(shapes: &[Sh], u: f32, v: f32, px: f32) -> f32 {
    let mut ink = 0.0f32;
    let mut cut = 0.0f32;
    for s in shapes {
        let c = cover(s.dist(u, v) / px);
        match s {
            Sh::Cut(_) => cut = cut.max(c),
            _ => ink = ink.max(c),
        }
    }
    ink * (1.0 - cut)
}

fn cubic(p: [(f32, f32); 4], t: f32) -> (f32, f32) {
    let m = 1.0 - t;
    let (a, b, c, d) = (m * m * m, 3.0 * m * m * t, 3.0 * m * t * t, t * t * t);
    (
        a * p[0].0 + b * p[1].0 + c * p[2].0 + d * p[3].0,
        a * p[0].1 + b * p[1].1 + c * p[2].1 + d * p[3].1,
    )
}

/// Draw `tree` into `out` (RGBA, `w * h * 4`) at `cw` x `ch` pixels a cell.
pub fn draw(tree: &Tree, cw: i32, ch: i32, out: &mut [u8]) {
    let (w, h) = (tree.cols as i32 * cw, tree.rows as i32 * ch);
    if out.len() < (w * h * 4) as usize || w <= 0 || h <= 0 {
        return;
    }
    let tint: Rgb = [tree.tint[0] as f32 / 255.0, tree.tint[1] as f32 / 255.0, tree.tint[2] as f32 / 255.0];
    let (cwf, chf) = (cw as f32, ch as f32);
    let mut cv = Canvas { w, h, px: vec![[0.0; 3]; (w * h) as usize] };

    // Backdrop: deep vertical gradient, faint tint wash, vignette, dot grid.
    let top: Rgb = [0.055, 0.07, 0.11];
    let bot: Rgb = [0.025, 0.03, 0.05];
    for y in 0..h {
        let fy = y as f32 / h as f32;
        for x in 0..w {
            let fx = x as f32 / w as f32;
            let mut c = mix(top, bot, fy);
            let (dx, dy) = (fx - 0.5, fy - 0.35);
            let glow = (1.0 - (dx * dx * 1.4 + dy * dy * 2.2).sqrt() * 1.6).max(0.0);
            c = mix(c, scale(tint, 0.16), glow * 0.5);
            let vig = 1.0 - ((fx - 0.5).powi(2) + (fy - 0.5).powi(2)) * 0.9;
            c = scale(c, vig.max(0.5));
            cv.px[(y * w + x) as usize] = c;
        }
    }
    let step = (cw * 2).max(8);
    for y in (step / 2..h).step_by(step as usize) {
        for x in (step / 2..w).step_by(step as usize) {
            cv.add(x, y, scale(tint, 0.25), 0.35);
        }
    }

    // Tier bands: a hairline between tiers, closed tiers shaded and hatched.
    for (i, b) in tree.bands.iter().enumerate() {
        let (y0, y1) = ((b.y0 * chf) as i32, (b.y1 * chf) as i32);
        if !b.open {
            for y in y0.max(0)..y1.min(h) {
                for x in 0..w {
                    let hatch = ((x + y) / 3) % 6 == 0;
                    let k = if hatch { 0.55 } else { 0.62 };
                    let p = &mut cv.px[(y * w + x) as usize];
                    *p = scale(*p, k);
                }
            }
        }
        if i > 0 {
            for x in 0..w {
                let fx = x as f32 / w as f32;
                let a = 0.22 * (1.0 - (fx - 0.5).abs() * 1.8).max(0.0);
                cv.blend(x, y0, scale(tint, 0.8), a);
            }
        }
    }

    let r = tree.radius_cells * chf;
    let centre = |n: &Node| (n.cx * cwf, n.cy * chf);

    // Edges: cubic from the parent's foot to the child's head.
    for e in &tree.edges {
        let (Some(a), Some(b)) = (tree.nodes.get(e.from), tree.nodes.get(e.to)) else {
            continue;
        };
        let (ax, ay) = centre(a);
        let (bx, by) = centre(b);
        let (ay, by) = (ay + r * 0.9, by - r * 0.9);
        let k = ((by - ay) * 0.5).max(r * 0.5);
        let p = [(ax, ay), (ax, ay + k), (bx, by - k), (bx, by)];
        let n = 24;
        let pts: Vec<(f32, f32)> = (0..=n).map(|i| cubic(p, i as f32 / n as f32)).collect();
        let (core, col, glow, ga): (f32, Rgb, f32, f32) = match e.state {
            EdgeState::Dark => (1.6, [0.22, 0.25, 0.31], 0.0, 0.0),
            EdgeState::Primed => (1.8, scale(tint, 0.55), 5.0, 0.18),
            EdgeState::Lit => (2.6, mix(tint, [1.0, 1.0, 1.0], 0.35), 9.0, 0.45),
        };
        let pad = core + glow * 2.0 + 2.0;
        let (minx, maxx) = (ax.min(bx) - pad, ax.max(bx) + pad);
        let (miny, maxy) = (ay.min(by) - pad, ay.max(by) + pad);
        // Nearest distance per pixel, each segment only touching its own box.
        let (bx0, by0) = ((minx.floor() as i32).max(0), (miny.floor() as i32).max(0));
        let (bx1, by1) = ((maxx.ceil() as i32).min(w - 1), (maxy.ceil() as i32).min(h - 1));
        if bx1 < bx0 || by1 < by0 {
            continue;
        }
        let bw = (bx1 - bx0 + 1) as usize;
        let mut near = vec![f32::MAX; bw * (by1 - by0 + 1) as usize];
        for sg in pts.windows(2) {
            let (sx0, sx1) = (sg[0].0.min(sg[1].0) - pad, sg[0].0.max(sg[1].0) + pad);
            let (sy0, sy1) = (sg[0].1.min(sg[1].1) - pad, sg[0].1.max(sg[1].1) + pad);
            for py in (sy0.floor() as i32).max(by0)..=(sy1.ceil() as i32).min(by1) {
                for px in (sx0.floor() as i32).max(bx0)..=(sx1.ceil() as i32).min(bx1) {
                    let d = seg_dist(px as f32 + 0.5, py as f32 + 0.5, sg[0], sg[1]);
                    let slot = &mut near[(py - by0) as usize * bw + (px - bx0) as usize];
                    *slot = slot.min(d);
                }
            }
        }
        for py in by0..=by1 {
            for px in bx0..=bx1 {
                let d = near[(py - by0) as usize * bw + (px - bx0) as usize];
                if d > pad {
                    continue;
                }
                if glow > 0.0 {
                    let g = (-(d * d) / (glow * glow)).exp() * ga;
                    cv.add(px, py, tint, g);
                }
                cv.blend(px, py, col, cover(d - core / 2.0));
                if e.state == EdgeState::Lit {
                    cv.blend(px, py, [1.0, 1.0, 1.0], cover(d - 0.5) * 0.5);
                }
            }
        }
        // A pulse running down a freshly opened edge.
        if let Some(t) = e.flash {
            let (sx, sy) = cubic(p, t.clamp(0.0, 1.0));
            let fade = 1.0 - t * 0.5;
            cv.each(sx, sy, 14.0, |c, x, y, dx, dy| {
                let d2 = dx * dx + dy * dy;
                c.add(x, y, mix(tint, [1.0, 1.0, 1.0], 0.6), (-d2 / 30.0).exp() * 1.4 * fade);
            });
        }
    }

    // Nameplates under the edges' ends but over their lines.
    for n in &tree.nodes {
        let (l, t, pw) = n.plate;
        let (x0, y0) = (l * cwf, t * chf + 1.0);
        let (x1, y1) = ((l + pw) * cwf, (t + 1.0) * chf - 1.0);
        let rad = ((y1 - y0) * 0.5).max(1.0);
        let (mx, my) = ((x0 + x1) * 0.5, (y0 + y1) * 0.5);
        let (hx, hy) = (((x1 - x0) * 0.5 - rad).max(0.0), (y1 - y0) * 0.5 - rad);
        let fill: Rgb = match n.state {
            NodeState::Locked => [0.05, 0.055, 0.07],
            _ => mix([0.05, 0.06, 0.08], tint, 0.18),
        };
        let edge: Rgb = if n.selected { [1.0, 0.86, 0.5] } else { scale(tint, 0.35) };
        cv.each(mx, my, (x1 - x0) * 0.5 + 2.0, |c, x, y, dx, dy| {
            let qx = (dx.abs() - hx).max(0.0);
            let qy = (dy.abs() - hy).max(0.0);
            let d = (qx * qx + qy * qy).sqrt() - rad;
            c.blend(x, y, fill, cover(d) * 0.92);
            c.blend(x, y, edge, cover(d.abs() - 0.5) * 0.8);
        });
    }

    // Nodes.
    let light = (-0.55f32, -0.83f32);
    let gold: Rgb = [1.0, 0.82, 0.38];
    for n in &tree.nodes {
        let (x, y) = centre(n);
        let shapes = icon_shapes(n.icon);
        let (face, rim, ink, halo): (Rgb, Rgb, Rgb, f32) = match n.state {
            NodeState::Locked => ([0.09, 0.1, 0.13], [0.3, 0.32, 0.37], [0.32, 0.34, 0.4], 0.0),
            NodeState::Ready => (scale(tint, 0.3), mix([0.5, 0.52, 0.58], tint, 0.4), mix(tint, [1.0; 3], 0.5), 0.18),
            NodeState::Learned => (scale(tint, 0.62), mix([0.8, 0.82, 0.88], tint, 0.35), [0.97, 0.98, 1.0], 0.5),
            NodeState::Mastered => (scale(tint, 0.75), gold, [1.0, 0.97, 0.85], 0.8),
        };
        // Halo.
        if halo > 0.0 {
            let hc = if n.state == NodeState::Mastered { mix(tint, gold, 0.5) } else { tint };
            cv.each(x, y, r * 2.2, |c, px, py, dx, dy| {
                let d = (dx * dx + dy * dy).sqrt() - r;
                if d > 0.0 {
                    let s = r * 0.55;
                    c.add(px, py, hc, (-(d * d) / (s * s)).exp() * halo * 0.6);
                }
            });
        }
        // Drop shadow.
        cv.each(x + 2.0, y + 3.0, r + 4.0, |c, px, py, dx, dy| {
            let d = (dx * dx + dy * dy).sqrt() - r;
            c.blend(px, py, [0.0, 0.0, 0.0], ((2.5 - d) / 5.0).clamp(0.0, 1.0) * 0.55);
        });
        let inner = r * 0.8;
        cv.each(x, y, r + 1.0, |c, px, py, dx, dy| {
            let dist = (dx * dx + dy * dy).sqrt();
            let a = cover(dist - r);
            if a <= 0.0 {
                return;
            }
            let (nx, ny) = if dist > 0.0 { (dx / dist, dy / dist) } else { (0.0, 0.0) };
            let lit = -(nx * light.0 + ny * light.1);
            let col = if dist > inner {
                // Bevelled rim: lit on the upper left, shaded lower right.
                let t = (dist - inner) / (r - inner);
                let bevel = lit * (1.0 - (t - 0.5).abs() * 1.4);
                let base = scale(rim, 0.8 + 0.45 * bevel);
                // Groove where the rim meets the face.
                if t < 0.15 { scale(base, 0.5) } else { base }
            } else {
                // Domed face: lighter towards the light, darker at the edge.
                let fall = dist / inner;
                let mut c0 = scale(face, 1.15 - 0.45 * fall * fall + 0.25 * lit * fall);
                let (sx, sy) = (dx + inner * 0.35, dy + inner * 0.45);
                let spec = (-(sx * sx + sy * sy * 1.8) / (inner * inner * 0.12)).exp();
                c0 = mix(c0, [1.0, 1.0, 1.0], spec * 0.22);
                c0
            };
            c.blend(px, py, col, a);
            // Icon.
            if dist < inner {
                let unit = inner * 0.62;
                let pxu = 1.0 / unit;
                let shadow = icon_cover(&shapes, (dx - 1.0) / unit, (dy - 1.2) / unit, pxu);
                c.blend(px, py, [0.0, 0.0, 0.0], shadow * 0.55);
                let ink_a = icon_cover(&shapes, dx / unit, dy / unit, pxu);
                c.blend(px, py, ink, ink_a);
            }
        });
        // Rank pips along the lower rim.
        if n.max > 0 {
            let span = (n.max as f32 - 1.0) * 0.36;
            let pr = (r * 0.12).max(1.6);
            for i in 0..n.max {
                let ang = std::f32::consts::FRAC_PI_2 + span / 2.0 - i as f32 * 0.36;
                let (qx, qy) = (x + r * 0.9 * ang.cos(), y + r * 0.9 * ang.sin());
                let on = i < n.rank;
                let pc: Rgb = if on {
                    if n.state == NodeState::Mastered { gold } else { mix(tint, [1.0; 3], 0.55) }
                } else {
                    [0.06, 0.07, 0.09]
                };
                cv.each(qx, qy, pr + 1.5, |c, px, py, dx, dy| {
                    let d = (dx * dx + dy * dy).sqrt();
                    c.blend(px, py, [0.0, 0.0, 0.0], cover(d - pr - 0.8) * 0.8);
                    c.blend(px, py, pc, cover(d - pr));
                    if on {
                        c.add(px, py, pc, (-(d * d) / (pr * pr * 4.0)).exp() * 0.35);
                    }
                });
            }
        }
        // Ready nodes wear a thin tinted ring; the cursor a gold one with ticks.
        let ring = |c: &mut Canvas, rr: f32, wdt: f32, col: Rgb, a: f32| {
            c.each(x, y, rr + wdt + 2.0, |c, px, py, dx, dy| {
                let d = ((dx * dx + dy * dy).sqrt() - rr).abs() - wdt / 2.0;
                c.blend(px, py, col, cover(d) * a);
            });
        };
        if n.state == NodeState::Ready && !n.selected {
            ring(&mut cv, r + 3.0, 1.2, tint, 0.6);
        }
        if n.selected {
            ring(&mut cv, r + 4.0, 2.0, gold, 1.0);
            for q in 0..4 {
                let a = std::f32::consts::FRAC_PI_4 + q as f32 * std::f32::consts::FRAC_PI_2;
                let (ux, uy) = (a.cos(), a.sin());
                let p0 = (x + ux * (r + 6.0), y + uy * (r + 6.0));
                let p1 = (x + ux * (r + 11.0), y + uy * (r + 11.0));
                cv.each(x, y, r + 13.0, |c, px, py, _, _| {
                    let d = seg_dist(px as f32 + 0.5, py as f32 + 0.5, p0, p1) - 1.2;
                    c.blend(px, py, gold, cover(d));
                });
            }
        }
        // Unlock burst: an expanding ring and a flare.
        if let Some(t) = n.flash {
            let t = t.clamp(0.0, 1.0);
            let rr = r * (1.0 + t * 1.3);
            let a = (1.0 - t).powi(2);
            ring(&mut cv, rr, 3.0 * (1.0 - t) + 1.0, mix(tint, [1.0; 3], 0.6), a);
            cv.each(x, y, r * 1.6, |c, px, py, dx, dy| {
                let d2 = dx * dx + dy * dy;
                c.add(px, py, [1.0, 1.0, 1.0], (-d2 / (r * r * 0.8)).exp() * a * 0.6);
            });
        }
    }

    for (i, p) in cv.px.iter().enumerate() {
        let o = i * 4;
        // Soft shoulder instead of a hard clip, so stacked glow stays smooth.
        for k in 0..3 {
            let v = p[k].max(0.0);
            let v = if v > 0.8 { 0.8 + (1.0 - (-(v - 0.8) * 5.0).exp()) * 0.2 } else { v };
            out[o + k] = (v.powf(1.0 / 1.15) * 255.0).round().clamp(0.0, 255.0) as u8;
        }
        out[o + 3] = 255;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_node_gets_an_icon_and_icons_have_ink() {
        for n in crate::skill_tree::nodes() {
            let i = icon_for(&n.id, &n.effect);
            let shapes = icon_shapes(i);
            let mut ink = 0;
            for y in 0..32 {
                for x in 0..32 {
                    let (u, v) = (x as f32 / 16.0 - 1.0, y as f32 / 16.0 - 1.0);
                    if icon_cover(&shapes, u, v, 1.0 / 16.0) > 0.5 {
                        ink += 1;
                    }
                }
            }
            assert!(ink > 20, "{} {i:?} has {ink} inked pixels", n.id);
        }
    }

    #[test]
    fn draw_fills_the_buffer_and_lights_a_learned_node() {
        let mk = |state| Tree {
            cols: 20,
            rows: 8,
            tint: [120, 200, 240],
            radius_cells: 0.9,
            bands: vec![Band { y0: 0.0, y1: 4.0, open: true }, Band { y0: 4.0, y1: 8.0, open: false }],
            nodes: vec![Node {
                cx: 10.0,
                cy: 2.0,
                rank: 1,
                max: 3,
                state,
                icon: Icon::Hook,
                selected: true,
                flash: None,
                plate: (7.0, 3.0, 6.0),
            }],
            edges: vec![],
        };
        let (cw, ch) = (8, 16);
        let mut a = vec![0u8; 20 * 8 * cw * ch * 4];
        let mut b = a.clone();
        draw(&mk(NodeState::Locked), cw as i32, ch as i32, &mut a);
        draw(&mk(NodeState::Learned), cw as i32, ch as i32, &mut b);
        assert!(a.chunks(4).all(|p| p[3] == 255));
        let sum = |v: &[u8]| v.iter().map(|&x| x as u64).sum::<u64>();
        assert!(sum(&b) > sum(&a));
        assert_ne!(mk(NodeState::Locked).key(cw as i32, ch as i32), mk(NodeState::Learned).key(cw as i32, ch as i32));
    }
}
