//! The woodcutting scene: the tree being cut on a round plot of grass,
//! drawn with the overworld's camera and shading into the kitty panel.
//! The trunk carries a real face notch and back cut, the part above the
//! cut swings about the hinge when it goes, and the axe swings in an arc
//! about the hands. Also the stump the overworld shows afterwards.
//! Notes: docs/context/woodcutting.md.

use super::{facet, h2, hf, jit, r01, sheet, tree_kind, wrapped, Cam, Sink, Stand, Target, Tree, TreeSite, V3, PITCH, TAU, TOCAM};
use crate::chop::{ChipKind, Chopping, Kind, Phase, TreeLook, CUT_H, FELL};
use crate::world::{Biome, Dimension, Tile, World};

/// Seconds a game tick advances the scene.
pub const TICK_S: f32 = 0.05;
/// Output pixels per rendered pixel; the overworld uses 3, a close-up
/// wants a little more grain.
const DIV: i32 = 2;
/// Slope of the notch's top cut (rise per unit of depth).
const SLOPE: f32 = 1.15;
const KERF: f32 = 0.03;
const SIDES: usize = 24;

fn add(a: V3, b: V3) -> V3 {
    V3::new(a.x + b.x, a.y + b.y, a.z + b.z)
}
fn mul(a: V3, k: f32) -> V3 {
    V3::new(a.x * k, a.y * k, a.z * k)
}
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}
fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The overworld's look for the tree whose trunk is at (x, y): the same
/// species pick, bark and foliage cast `render_into` uses.
pub fn tree_look(world: &World, x: i32, y: i32) -> TreeLook {
    let mut site = TreeSite::default();
    for (a, b) in [(-2i32, 0i32), (2, 0), (0, -2), (0, 2), (-1, -1), (1, 1)] {
        match world.get_cached(x + a, y + b) {
            Tile::Sand | Tile::Seabed => site.sandy = true,
            Tile::Mountain | Tile::MountainSnow => site.cold = true,
            Tile::Water => site.wet = true,
            _ => {}
        }
    }
    if world.dim == Dimension::Surface {
        let b = crate::world::cached_biome_at(x, y, world.seed);
        let r = TreeSite::read(x, y, world.seed, b, true);
        (site.biome, site.berry, site.stand) = (r.biome, r.berry, r.stand);
    }
    let tundra = site.biome == Some(Biome::Tundra);
    let kind = tree_kind(x, y, site);
    let hue = (r01(x, y, 0x6104) - 0.5) * 0.11;
    let bark = match kind {
        Tree::Birch => jit([0.80, 0.75, 0.63], x, y, 0x6004, 0.07),
        Tree::Dead => jit([0.37, 0.31, 0.25], x, y, 0x6004, 0.14),
        Tree::Palm => jit([0.48, 0.37, 0.24], x, y, 0x6004, 0.14),
        Tree::Pine => jit([0.40, 0.25, 0.16], x, y, 0x6004, 0.12),
        Tree::Mangrove => jit([0.36, 0.30, 0.24], x, y, 0x6004, 0.12),
        Tree::Cypress => jit([0.42, 0.32, 0.24], x, y, 0x6004, 0.12),
        Tree::Baobab => jit([0.56, 0.48, 0.42], x, y, 0x6004, 0.08),
        Tree::Acacia => jit([0.30, 0.24, 0.18], x, y, 0x6004, 0.12),
        Tree::Joshua => jit([0.40, 0.34, 0.24], x, y, 0x6004, 0.12),
        Tree::Blossom => jit([0.30, 0.20, 0.18], x, y, 0x6004, 0.12),
        _ => jit([0.33, 0.23, 0.15], x, y, 0x6004, 0.18),
    };
    let cast = if site.stand == Stand::Maple && kind == Tree::Broadleaf {
        match h2(x, y, 0x6105) % 5 {
            0 => [2.10, 0.80, 0.40],
            1 => [1.80, 1.14, 0.44],
            2 => [1.34, 1.06, 0.62],
            3 => [2.30, 0.62, 0.36],
            _ => [1.0, 1.0, 1.0],
        }
    } else if site.stand == Stand::Elder {
        [0.80, 0.90, 0.92]
    } else if matches!(kind, Tree::Conifer | Tree::Pine | Tree::Mangrove | Tree::Cypress | Tree::Blossom | Tree::Joshua) {
        match h2(x, y, 0x6105) % 4 {
            0 => [0.84, 0.96, 1.12],
            1 => [1.10, 1.02, 0.86],
            2 => [0.92, 1.06, 0.94],
            _ => [1.0, 1.0, 1.0],
        }
    } else {
        match h2(x, y, 0x6105) % 12 {
            0..=3 => [1.0, 1.0, 1.0],
            4..=5 => [1.18, 1.03, 0.76],
            6..=7 => [0.80, 0.95, 1.14],
            8 => [0.90, 1.12, 0.88],
            9 => [1.34, 1.06, 0.62],
            10 => [1.80, 1.14, 0.44],
            _ => [1.40, 1.00, 0.62],
        }
    };
    let base = match kind {
        Tree::Conifer => [0.11 + hue * 0.3, 0.27 + hue, 0.14 - hue * 0.3],
        Tree::Pine => [0.13 + hue * 0.3, 0.29 + hue, 0.16 - hue * 0.3],
        Tree::Birch if tundra => [0.56 + hue, 0.44 + hue * 0.5, 0.16],
        Tree::Birch => [0.27 + hue, 0.45 + hue, 0.17 - hue * 0.4],
        Tree::Palm => [0.22 + hue, 0.43 + hue, 0.17 - hue * 0.4],
        Tree::Bush | Tree::Berry if tundra => [0.36 + hue, 0.34 + hue, 0.22],
        Tree::Bush | Tree::Berry => [0.19 + hue, 0.38 + hue, 0.15 - hue * 0.4],
        Tree::Dead => [0.37, 0.31, 0.25],
        Tree::Mangrove => [0.12 + hue * 0.4, 0.30 + hue, 0.14 - hue * 0.3],
        Tree::Cypress => [0.30 + hue, 0.40 + hue, 0.17 - hue * 0.3],
        Tree::Blossom if h2(x, y, 0x6125) % 4 == 0 => [0.88, 0.86, 0.84],
        Tree::Blossom => [0.88 + hue, 0.58 + hue, 0.68],
        Tree::Baobab => [0.24 + hue, 0.36 + hue, 0.14],
        Tree::Acacia => [0.30 + hue, 0.40 + hue, 0.15],
        Tree::Joshua => [0.36 + hue, 0.46 + hue, 0.22],
        Tree::Broadleaf => [0.16 + hue * 0.5, 0.36 + hue, 0.15 - hue * 0.4],
    };
    let leaf = [(base[0] * cast[0]).min(1.0), (base[1] * cast[1]).min(1.0), (base[2] * cast[2]).min(1.0)];
    let (kind, label) = match kind {
        Tree::Conifer => (Kind::Conifer, if site.stand == Stand::Taiga { "Taiga spruce" } else { "" }),
        Tree::Broadleaf => (
            Kind::Broadleaf,
            match site.stand {
                Stand::Maple => "Maple",
                Stand::Oak => "Oak",
                Stand::Elder => "Old-growth oak",
                _ if site.biome == Some(Biome::Swamp) => "Swamp willow",
                _ => "",
            },
        ),
        Tree::Birch => (Kind::Birch, if tundra { "Dwarf birch" } else { "" }),
        Tree::Dead => (Kind::Dead, ""),
        Tree::Palm => (Kind::Palm, ""),
        Tree::Bush => (Kind::Bush, if tundra { "Willow scrub" } else { "" }),
        Tree::Berry => (Kind::Bush, "Berry bush"),
        Tree::Pine => (Kind::Pine, if tundra { "Snow pine" } else { "Scots pine" }),
        Tree::Mangrove => (Kind::Mangrove, "Mangrove"),
        Tree::Cypress => (Kind::Cypress, "Bald cypress"),
        Tree::Blossom => (Kind::Blossom, if site.stand == Stand::Cherry { "Cherry" } else { "Apple" }),
        Tree::Baobab => (Kind::Baobab, "Baobab"),
        Tree::Acacia => (Kind::Acacia, "Acacia"),
        Tree::Joshua => (Kind::Joshua, "Joshua tree"),
    };
    let snow = tundra && matches!(kind, Kind::Conifer | Kind::Pine);
    TreeLook { kind, bark, leaf, snow, cold: site.cold, seed: h2(x, y, 0xC409), size: 1.0, label }
}

/// Changes whenever the picture would.
pub fn scene_key(c: &Chopping) -> u64 {
    let mut k = 0xcbf2_9ce4_8422_2325u64;
    let mut mix = |v: u64| {
        k ^= v;
        k = k.wrapping_mul(0x0100_0000_01b3);
    };
    mix((c.t * 60.0) as u64);
    mix(c.cut.to_bits() as u64);
    mix(c.fall.to_bits() as u64);
    mix(c.phase as u64);
    mix(c.chips.len() as u64);
    mix(c.tree.seed as u64);
    k
}

// ---- local geometry ---------------------------------------------------

/// A rigid motion: rotation about `axis` through `pivot`.
#[derive(Clone, Copy)]
struct Xf {
    pivot: V3,
    axis: V3,
    c: f32,
    s: f32,
}

impl Xf {
    fn id() -> Self {
        Self { pivot: V3::new(0.0, 0.0, 0.0), axis: V3::new(0.0, 1.0, 0.0), c: 1.0, s: 0.0 }
    }
    fn rot(pivot: V3, axis: V3, ang: f32) -> Self {
        let (s, c) = ang.sin_cos();
        Self { pivot, axis: axis.norm(), c, s }
    }
    fn v(&self, d: V3) -> V3 {
        let a = self.axis;
        let k = a.dot(d) * (1.0 - self.c);
        add(add(mul(d, self.c), mul(a.cross(d), self.s)), mul(a, k))
    }
    fn p(&self, p: V3) -> V3 {
        add(self.v(p.sub(self.pivot)), self.pivot)
    }
    /// `self` after `first`.
    fn then(self, first: Xf) -> impl Fn(V3) -> V3 {
        move |p| self.p(first.p(p))
    }
}

struct Poly {
    pts: Vec<V3>,
    ctr: V3,
    col: [f32; 3],
    sheet: bool,
    /// Drawn at this colour, unshaded (a face lit only by bounce that
    /// still has to read).
    flat: bool,
}

/// Polygons in a part's own frame, moved as one before drawing.
#[derive(Default)]
struct Kit {
    v: Vec<Poly>,
}

impl Kit {
    fn f(&mut self, pts: &[V3], ctr: V3, col: [f32; 3]) {
        self.v.push(Poly { pts: pts.to_vec(), ctr, col, sheet: false, flat: false });
    }
    fn sheet(&mut self, pts: &[V3], col: [f32; 3]) {
        self.v.push(Poly { pts: pts.to_vec(), ctr: pts[0], col, sheet: true, flat: false });
    }

    fn emit<F: Fn(V3) -> V3>(&self, t: &mut Target, cam: &Cam, xf: F, shade: &impl Fn(V3, [f32; 3], f32) -> [f32; 3]) {
        let mut buf = Vec::with_capacity(32);
        for p in &self.v {
            buf.clear();
            buf.extend(p.pts.iter().map(|&q| xf(q)));
            if p.flat {
                facet(t, cam, &buf, xf(p.ctr), p.col, 0.0, &|_: V3, c: [f32; 3], _: f32| c);
            } else if p.sheet {
                sheet(t, cam, &buf, p.col, 0.0, shade);
            } else {
                facet(t, cam, &buf, xf(p.ctr), p.col, 0.0, shade);
            }
        }
    }

    /// Tapered prism from `a` to `b`.
    fn prism(&mut self, a: V3, b: V3, ra: f32, rb: f32, sides: usize, col: [f32; 3], seed: u32) {
        let d = b.sub(a);
        if d.dot(d) < 1e-8 {
            return;
        }
        let (u, w) = super::perp(d.norm());
        let n = sides.max(3);
        let ring = |p: V3, r: f32, k: usize| {
            let (s, c) = (k as f32 * TAU / n as f32).sin_cos();
            add(p, add(mul(u, c * r), mul(w, s * r)))
        };
        let mid = mul(add(a, b), 0.5);
        for k in 0..n {
            let col = jit(col, k as i32, seed as i32, 0x7101, 0.10);
            self.f(&[ring(a, ra, k), ring(a, ra, k + 1), ring(b, rb, k + 1), ring(b, rb, k)], mid, col);
        }
        if rb > 0.012 {
            let cap: Vec<V3> = (0..n).map(|k| ring(b, rb, k)).collect();
            self.f(&cap, a, [col[0] * 1.5, col[1] * 1.45, col[2] * 1.3]);
        }
    }

    /// Lumpy foliage mass, after `super::blob`.
    #[allow(clippy::too_many_arguments)]
    fn lump(&mut self, ctr: V3, rad: f32, hh: f32, seed: u32, col: [f32; 3]) {
        let n = 7;
        let step = TAU / n as f32;
        let mut ring = Vec::with_capacity(n);
        let mut mid = Vec::with_capacity(n);
        for k in 0..n {
            let ki = k as i32;
            let a = k as f32 * step + (hf(ki, 1, seed) - 0.5) * step * 0.55;
            let rr = rad * (0.80 + 0.38 * hf(ki, 2, seed));
            let (s, c) = a.sin_cos();
            ring.push(V3::new(ctr.x + c * rr, ctr.y - hh * 0.10 + (hf(ki, 5, seed) - 0.5) * hh * 0.2, ctr.z + s * rr));
            let a2 = a + step * 0.5;
            let (s2, c2) = a2.sin_cos();
            mid.push(V3::new(ctr.x + c2 * rr * 0.62, ctr.y + hh * 0.62, ctr.z + s2 * rr * 0.62));
        }
        let top = V3::new(ctr.x + (hf(0, 3, seed) - 0.5) * rad * 0.3, ctr.y + hh, ctr.z + (hf(0, 4, seed) - 0.5) * rad * 0.3);
        let bot = V3::new(ctr.x, ctr.y - hh * 0.72, ctr.z);
        for k in 0..n {
            let k1 = (k + 1) % n;
            let tint = jit(col, k as i32, seed as i32, 0x6301, 0.10);
            self.f(&[ring[k], ring[k1], mid[k]], ctr, tint);
            self.f(&[mid[k], ring[k1], mid[k1]], ctr, [tint[0] * 1.04, tint[1] * 1.05, tint[2] * 1.02]);
            self.f(&[mid[k], mid[k1], top], ctr, [tint[0] * 1.08, tint[1] * 1.1, tint[2] * 1.04]);
            self.f(&[ring[k], ring[k1], bot], ctr, [tint[0] * 0.8, tint[1] * 0.84, tint[2] * 0.86]);
        }
    }

    /// One drooping conifer tier, after `super::bough`.
    #[allow(clippy::too_many_arguments)]
    fn skirt(&mut self, ctr: V3, rad: f32, hh: f32, seed: u32, col: [f32; 3], snow: bool) {
        let n = 9;
        let step = TAU / n as f32;
        let apex = V3::new(ctr.x, ctr.y + hh, ctr.z);
        let mut rim = Vec::with_capacity(n);
        let mut mid = Vec::with_capacity(n);
        for k in 0..n {
            let ki = k as i32;
            let a = k as f32 * step + (hf(ki, 1, seed) - 0.5) * step * 0.6;
            let rr = rad * (0.80 + 0.40 * hf(ki, 2, seed));
            let (s, c) = a.sin_cos();
            rim.push(V3::new(ctr.x + c * rr, ctr.y - hh * (0.14 + 0.2 * hf(ki, 3, seed)), ctr.z + s * rr));
            mid.push(V3::new(ctr.x + c * rr * 0.5, ctr.y + hh * 0.45, ctr.z + s * rr * 0.5));
        }
        let under = V3::new(ctr.x, ctr.y - hh * 0.05, ctr.z);
        for k in 0..n {
            let k1 = (k + 1) % n;
            let tint = jit(col, k as i32, seed as i32, 0x6302, 0.12);
            let top = if snow { [0.74, 0.78, 0.84] } else { [tint[0] * 1.08, tint[1] * 1.08, tint[2] * 1.06] };
            self.f(&[mid[k], mid[k1], apex], ctr, top);
            self.f(&[rim[k], rim[k1], mid[k1], mid[k]], ctr, [tint[0] * 0.94, tint[1] * 0.96, tint[2] * 0.95]);
            self.f(&[rim[k], rim[k1], under], apex, [tint[0] * 0.6, tint[1] * 0.66, tint[2] * 0.64]);
        }
    }
}

/// Fresh-cut sapwood.
const WOOD: [f32; 3] = [0.88, 0.74, 0.50];

struct Shape {
    /// Trunk radius at the cut and where the trunk ends.
    r: f32,
    top_y: f32,
    top_r: f32,
    /// Where the crown sits, for its shadow and the camera.
    /// Whole tree height.
    h: f32,
    crown: V3,
    crown_r: f32,
}

fn shape(t: &TreeLook) -> Shape {
    let g = t.girth();
    let r = 0.30 * g;
    let h = g.sqrt()
        * match t.kind {
            Kind::Conifer => 4.3,
            Kind::Broadleaf => 3.5,
            Kind::Birch => 3.9,
            Kind::Dead => 2.9,
            Kind::Palm => 3.8,
            Kind::Bush => 1.7,
            Kind::Pine => 4.4,
            Kind::Mangrove => 3.0,
            Kind::Cypress => 4.4,
            Kind::Blossom => 3.3,
            Kind::Baobab => 3.2,
            Kind::Acacia => 3.4,
            Kind::Joshua => 2.6,
        };
    let w = 1.05 * g.sqrt();
    let (top_y, top_r, cy, cr) = match t.kind {
        Kind::Conifer => (h * 0.97, r * 0.12, h * 0.55, w * 0.9),
        Kind::Broadleaf => (h * 0.52, r * 0.78, h * 0.82, w * 1.2),
        Kind::Birch => (h * 0.80, r * 0.40, h * 0.75, w * 0.7),
        Kind::Dead => (h * 0.70, r * 0.55, h * 0.7, w * 0.4),
        Kind::Palm => (h, r * 0.62, h, w * 1.0),
        Kind::Bush => (h * 0.45, r * 0.5, h * 0.6, w * 0.8),
        Kind::Pine => (h * 0.86, r * 0.32, h * 0.9, w * 0.85),
        Kind::Mangrove => (h * 0.5, r * 0.75, h * 0.75, w * 1.15),
        Kind::Cypress => (h * 0.97, r * 0.15, h * 0.62, w * 0.8),
        Kind::Blossom => (h * 0.52, r * 0.78, h * 0.8, w * 1.1),
        Kind::Baobab => (h * 0.72, r * 0.72, h * 0.85, w * 0.9),
        Kind::Acacia => (h * 0.55, r * 0.6, h * 0.92, w * 1.4),
        Kind::Joshua => (h * 0.55, r * 0.7, h * 0.75, w * 0.6),
    };
    Shape { r, h, top_y, top_r, crown: V3::new(0.0, cy, 0.0), crown_r: cr }
}

/// Unit direction in the ground plane at angle `a`.
fn dir(a: f32) -> (f32, f32) {
    let (s, c) = a.sin_cos();
    (c, s)
}

/// Trunk below and above the cut, with the notch and back cut opened to
/// the chop's depths; the crown goes into `up` too.
fn build_tree(c: &Chopping, low: &mut Kit, up: &mut Kit) -> Shape {
    let t = &c.tree;
    let sh = shape(t);
    let r = sh.r;
    let hc = CUT_H;
    let ff = FELL.1.atan2(FELL.0);
    let d = 0.62 * r * c.face();
    let b = 1.18 * r * c.back();
    let (an, ab) = (
        (d > 0.002).then(|| ((r - d) / r).clamp(-1.0, 1.0).acos()),
        (b > 0.002).then(|| ((r - b) / r).clamp(-1.0, 1.0).acos()),
    );
    let mut angs: Vec<f32> = (0..SIDES).map(|k| k as f32 * TAU / SIDES as f32).collect();
    if let Some(a) = an {
        angs.extend([ff - a, ff + a]);
    }
    if let Some(a) = ab {
        let bb = ff + std::f32::consts::PI;
        angs.extend([bb - a - 1e-3, bb - a + 1e-3, bb + a - 1e-3, bb + a + 1e-3]);
    }
    for a in &mut angs {
        *a = a.rem_euclid(TAU);
    }
    angs.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let s_of = |a: f32| (a - ff).cos();
    // Height of the upper piece's underside at angle `a`, on the bark.
    let under = |a: f32| {
        let s = r * s_of(a);
        if d > 0.002 && s > r - d - 1e-5 {
            hc + (s - (r - d)) * SLOPE
        } else if b > 0.002 && -s > r - b {
            hc + KERF
        } else {
            hc
        }
    };
    let pal = |a: f32, y: f32, rad: f32| {
        let (x, z) = dir(a);
        V3::new(x * rad, y, z * rad)
    };
    let flare = |y: f32| r * (1.0 + 0.32 * (-y.max(0.0) / 0.11).exp());
    let n = angs.len();
    let birch = t.kind == Kind::Birch;
    let bark_at = |k: usize, row: i32| {
        let ki = (angs[k] / TAU * 40.0) as i32;
        let mut col = jit(t.bark, ki, row + t.seed as i32 % 97, 0x7201, if birch { 0.05 } else { 0.16 });
        // Furrows: every few columns run darker.
        if !birch && ki % 3 == 0 {
            col = [col[0] * 0.72, col[1] * 0.70, col[2] * 0.68];
        }
        if birch && hf(ki / 2, row, t.seed ^ 0x77) < 0.22 {
            col = [0.16, 0.14, 0.13];
        }
        col
    };
    // Stump: from below the ground to the cut.
    let lows = [-0.05, 0.06, 0.15, hc];
    for (i, w) in lows.windows(2).enumerate() {
        for k in 0..n {
            let k1 = (k + 1) % n;
            let ctr = V3::new(0.0, (w[0] + w[1]) * 0.5, 0.0);
            low.f(
                &[pal(angs[k], w[0], flare(w[0])), pal(angs[k1], w[0], flare(w[0])), pal(angs[k1], w[1], flare(w[1])), pal(angs[k], w[1], flare(w[1]))],
                ctr,
                bark_at(k, i as i32),
            );
        }
    }
    // Stump top: sapwood, then rings toward the heart.
    let top: Vec<V3> = angs.iter().map(|&a| pal(a, hc, flare(hc))).collect();
    let below = V3::new(0.0, hc - 0.3, 0.0);
    low.f(&top, below, WOOD);
    for (k, (fr, dy)) in [(0.78, 0.0015), (0.55, 0.003), (0.32, 0.0045)].iter().enumerate() {
        let ring: Vec<V3> = angs.iter().map(|&a| pal(a, hc + dy, flare(hc) * fr)).collect();
        let shade = 0.93 - 0.08 * k as f32;
        let col = if k == 2 { [0.66, 0.47, 0.30] } else { [WOOD[0] * shade, WOOD[1] * shade, WOOD[2] * (shade - 0.04)] };
        let inner: Vec<V3> = angs.iter().map(|&a| pal(a, hc + dy + 0.0008, flare(hc) * (fr - 0.04))).collect();
        low.f(&ring, below, [col[0] * 0.9, col[1] * 0.86, col[2] * 0.82]);
        low.f(&inner, below, col);
    }
    // The notch floor lies in the top cut's shadow toward the hinge.
    if let Some(a) = an {
        let m = 10;
        let seg = |frac: f32, dy: f32| -> Vec<V3> {
            let c0 = ((r - d * frac) / r).clamp(-1.0, 1.0).acos().min(a);
            (0..=m).map(|i| pal(ff - c0 + 2.0 * c0 * i as f32 / m as f32, hc + dy, r * 1.001)).collect()
        };
        if c.fall < 0.3 {
            low.f(&seg(1.0, 0.0055), below, [0.20, 0.14, 0.09]);
            low.f(&seg(0.45, 0.007), below, [WOOD[0] * 0.92, WOOD[1] * 0.9, WOOD[2] * 0.86]);
        }
    }
    // The back cut reads as a dark slit until the tree goes.
    if let Some(a) = ab.filter(|_| c.fall < 0.3) {
        let bb = ff + std::f32::consts::PI;
        let m = 8;
        let pts: Vec<V3> = (0..=m).map(|i| pal(bb - a + 2.0 * a * i as f32 / m as f32, hc + 0.006, flare(hc) * 1.002)).collect();
        low.f(&pts, below, [0.07, 0.05, 0.035]);
    }
    // Torn hinge fibres once it has gone over.
    if matches!(c.phase, Phase::Falling | Phase::Down) {
        let (fx, fz) = FELL;
        for i in 0..6 {
            let lat = (i as f32 / 5.0 - 0.5) * 1.4 * r;
            let s0 = (r - d) - 0.06 - 0.1 * hf(i, 1, t.seed);
            let p = V3::new(fx * s0 - fz * lat, hc, fz * s0 + fx * lat);
            let tip = V3::new(p.x + fx * 0.03, hc + 0.05 + 0.07 * hf(i, 2, t.seed), p.z + fz * 0.03);
            low.prism(p, tip, 0.022, 0.004, 3, [0.80, 0.66, 0.44], t.seed + i as u32);
        }
    }

    // Upper trunk: underside ring follows the cuts, then tapers.
    let mut ys = vec![0.0f32];
    let span = sh.top_y - hc;
    // The first ring clears the deepest notch's top cut.
    let clear = hc + 0.62 * r * SLOPE + 0.05;
    for f in [0.06, 0.18, 0.36, 0.6, 1.0] {
        let y = (hc + span * f).max(clear + span * f * 0.5);
        ys.push(y.min(sh.top_y.max(clear + 0.1)));
    }
    let bend = |y: f32| {
        if t.kind == Kind::Palm {
            let f = ((y - hc) / span).max(0.0);
            let (bx, bz) = (-FELL.1 * 0.5 - FELL.0 * 0.2, FELL.0 * 0.5 - FELL.1 * 0.2);
            (bx * f * f, bz * f * f)
        } else {
            (0.0, 0.0)
        }
    };
    let rad_at = |y: f32| lerp(r, sh.top_r, ((y - hc) / span).clamp(0.0, 1.0).powf(0.8));
    let pt = |k: usize, i: usize| {
        let y = if i == 0 { under(angs[k]) } else { ys[i] };
        let rr = if i == 0 { r } else { rad_at(y) };
        let (ox, oz) = bend(y);
        let p = pal(angs[k], y, rr);
        V3::new(p.x + ox, p.y, p.z + oz)
    };
    for i in 0..ys.len() - 1 {
        let ym = if i == 0 { hc + 0.05 } else { (ys[i] + ys[i + 1]) * 0.5 };
        let (ox, oz) = bend(ym);
        let ctr = V3::new(ox, ym, oz);
        for k in 0..n {
            let k1 = (k + 1) % n;
            let mut col = bark_at(k, 10 + i as i32);
            if t.kind == Kind::Palm && i % 2 == 1 {
                col = [col[0] * 0.82, col[1] * 0.8, col[2] * 0.78];
            }
            up.f(&[pt(k, i), pt(k1, i), pt(k1, i + 1), pt(k, i + 1)], ctr, col);
        }
    }
    // Underside: notch roof, hinge and kerf ceiling.
    let above = V3::new(0.0, hc + 0.6, 0.0);
    let base: Vec<V3> = (0..n).map(|k| pt(k, 0)).collect();
    let hub = V3::new(0.0, hc + if d > 0.0 { 0.0 } else { 0.0 }, 0.0);
    for k in 0..n {
        up.f(&[hub, base[k], base[(k + 1) % n]], above, WOOD);
    }
    // The notch's top cut, exact: an arc of bark down to the chord.
    if let Some(a) = an {
        let m = 12;
        let roof: Vec<V3> = (0..=m)
            .map(|i| {
                let ang = ff - a + 2.0 * a * i as f32 / m as f32;
                pal(ang, under(ang).max(hc), r)
            })
            .collect();
        // Faces down, so it is lit from below only: paint it brighter.
        up.v.push(Poly { pts: roof, ctr: above, col: [WOOD[0] * 0.80, WOOD[1] * 0.76, WOOD[2] * 0.68], sheet: false, flat: true });
    }
    // Top of a broken or ending trunk.
    let last = ys.len() - 1;
    let cap: Vec<V3> = (0..n).map(|k| pt(k, last)).collect();
    if sh.top_r > 0.05 {
        up.f(&cap, V3::new(0.0, 0.0, 0.0), [t.bark[0] * 1.3, t.bark[1] * 1.25, t.bark[2] * 1.2]);
    }

    crown(t, &sh, up);
    sh
}

fn crown(t: &TreeLook, sh: &Shape, up: &mut Kit) {
    let s = t.seed;
    let w = sh.crown_r;
    let top = sh.top_y;
    let r = sh.r;
    match t.kind {
        Kind::Conifer | Kind::Cypress => {
            let h = sh.h;
            let narrow = if t.kind == Kind::Cypress { 0.8 } else { 1.0 };
            let nt = 7;
            for k in 0..nt {
                let f = k as f32 / (nt - 1) as f32;
                let y = h * (0.40 + 0.56 * f);
                let rad = w * 1.25 * narrow * (1.0 - 0.74 * f * narrow) * (0.9 + 0.2 * hf(k, 0, s));
                let lit = 1.0 + 0.14 * f;
                let col = [t.leaf[0] * lit, t.leaf[1] * lit, t.leaf[2] * lit];
                up.skirt(V3::new(0.0, y, 0.0), rad, h * (0.21 - 0.08 * f), s + k as u32, col, t.snow);
            }
        }
        Kind::Broadleaf | Kind::Bush | Kind::Blossom | Kind::Mangrove => {
            let fk = V3::new(0.0, top, 0.0);
            let nb = if t.kind == Kind::Bush { 5 } else { 4 };
            let h = sh.h;
            for k in 0..nb {
                let a = (k as f32 / nb as f32 + hf(0, 9, s)) * TAU;
                let (dx, dz) = dir(a);
                let out = w * (0.45 + 0.35 * hf(k, 1, s));
                let tip = V3::new(dx * out, h * (0.70 + 0.14 * hf(k, 2, s)), dz * out);
                up.prism(fk, tip, r * 0.5, r * 0.22, 5, t.bark, s + k as u32);
                up.lump(V3::new(tip.x, tip.y + 0.1 * w, tip.z), w * 0.62 * (0.85 + 0.3 * hf(k, 3, s)), w * 0.48, s + 40 + k as u32, jit(t.leaf, k, 3, s, 0.10));
            }
            up.lump(V3::new(0.0, h * 0.93, 0.0), w * 0.66, w * 0.46, s + 60, [t.leaf[0] * 1.12, t.leaf[1] * 1.12, t.leaf[2] * 1.08]);
        }
        Kind::Pine | Kind::Acacia => {
            // Bare trunk, then a flat crown: an umbrella of wide, low masses.
            let h = sh.h;
            let flat = if t.kind == Kind::Acacia { 0.24 } else { 0.34 };
            let nb = if t.kind == Kind::Acacia { 3 } else { 4 };
            let fk = V3::new(0.0, top, 0.0);
            for k in 0..nb {
                let a = (k as f32 / nb as f32 + hf(0, 9, s)) * TAU;
                let (dx, dz) = dir(a);
                let out = w * (0.35 + 0.3 * hf(k, 1, s));
                let tip = V3::new(dx * out, h * (0.86 + 0.06 * hf(k, 2, s)), dz * out);
                up.prism(fk, tip, sh.top_r, sh.top_r * 0.5, 4, t.bark, s + k as u32);
                up.lump(tip, w * 0.62, w * flat, s + 30 + k as u32, jit(t.leaf, k, 4, s, 0.1));
            }
            up.lump(V3::new(0.0, h * 0.95, 0.0), w * 0.75, w * flat, s + 50, [t.leaf[0] * 1.1, t.leaf[1] * 1.1, t.leaf[2] * 1.06]);
        }
        Kind::Baobab | Kind::Joshua => {
            // Stubby arms, each ending in a small tuft.
            let h = sh.h;
            let fk = V3::new(0.0, top, 0.0);
            let na = if t.kind == Kind::Baobab { 6 } else { 4 };
            for k in 0..na {
                let a = (k as f32 / na as f32 + hf(0, 9, s)) * TAU;
                let (dx, dz) = dir(a);
                let out = w * (0.5 + 0.3 * hf(k, 1, s));
                let tip = V3::new(dx * out, h * (0.82 + 0.12 * hf(k, 2, s)), dz * out);
                up.prism(fk, tip, sh.top_r * 0.55, sh.top_r * 0.3, 5, t.bark, s + k as u32);
                let (rad, hh) = if t.kind == Kind::Baobab { (w * 0.32, w * 0.22) } else { (w * 0.22, w * 0.3) };
                up.lump(tip, rad, hh, s + 70 + k as u32, jit(t.leaf, k, 6, s, 0.1));
            }
        }
        Kind::Birch => {
            let h = top / 0.80;
            up.prism(V3::new(0.0, top - 0.02, 0.0), V3::new(0.0, h * 0.98, 0.0), sh.top_r, 0.02, 5, t.bark, s);
            for k in 0..4 {
                let y = h * (0.56 + 0.14 * k as f32);
                let o = V3::new((hf(k, 1, s) - 0.5) * 0.4, y, (hf(k, 2, s) - 0.5) * 0.4);
                up.lump(o, w * (1.0 - 0.15 * k as f32), w * 0.62, s + k as u32, jit(t.leaf, k, 5, s, 0.1));
            }
        }
        Kind::Dead => {
            let fk = V3::new(0.0, top, 0.0);
            up.prism(fk, V3::new(0.05, top + 0.55, -0.03), sh.top_r, 0.03, 5, t.bark, s);
            for k in 0..5 {
                let a = (k as f32 / 5.0 + hf(0, 7, s)) * TAU;
                let (dx, dz) = dir(a);
                let y0 = top * (0.55 + 0.4 * hf(k, 3, s));
                let p0 = V3::new(0.0, y0, 0.0);
                let out = 0.6 + 0.5 * hf(k, 4, s);
                let mid = V3::new(dx * out * 0.55, y0 + 0.35, dz * out * 0.55);
                let tip = V3::new(dx * out, y0 + 0.7 + 0.3 * hf(k, 5, s), dz * out);
                up.prism(p0, mid, r * 0.28, r * 0.16, 4, t.bark, s + k as u32);
                up.prism(mid, tip, r * 0.16, 0.012, 3, t.bark, s + 9 + k as u32);
            }
        }
        Kind::Palm => {
            let (bx, bz) = (-FELL.1 * 0.5 - FELL.0 * 0.2, FELL.0 * 0.5 - FELL.1 * 0.2);
            let ct = V3::new(bx, top, bz);
            for k in 0..9 {
                let a = (k as f32 / 9.0 + hf(0, 8, s)) * TAU;
                let (sa, ca) = a.sin_cos();
                let ln = w * 1.6 * (0.8 + 0.4 * hf(k, 1, s));
                let m = V3::new(ct.x + ca * ln * 0.46, ct.y + 0.3, ct.z + sa * ln * 0.46);
                let e = V3::new(ct.x + ca * ln, ct.y - 0.45, ct.z + sa * ln);
                let off = |p: V3, ww: f32| (V3::new(p.x - sa * ww, p.y, p.z + ca * ww), V3::new(p.x + sa * ww, p.y, p.z - ca * ww));
                let (a0, b0) = off(ct, 0.04);
                let (a1, b1) = off(m, 0.26);
                let (a2, b2) = off(e, 0.06);
                let col = jit(t.leaf, k, 1, s, 0.1);
                up.sheet(&[a0, a1, b1, b0], col);
                up.sheet(&[a1, a2, b2, b1], [col[0] * 0.88, col[1] * 0.92, col[2] * 0.88]);
            }
            up.lump(ct, 0.16, 0.12, s, [0.40, 0.30, 0.16]);
        }
    }
}

/// The plot: an oval of grass with a soil edge, stones and tufts, and
/// chips already lying round the foot of the tree.
fn build_ground(c: &Chopping, g: &mut Kit) {
    let (fx, fz) = FELL;
    let ctr = V3::new(fx * 1.0, 0.0, fz * 1.0);
    let (ra, rb) = (3.7, 2.5);
    let na = 40;
    let nr = 6;
    let s = c.tree.seed;
    let at = |i: usize, j: usize| {
        let a = i as f32 * TAU / na as f32;
        let rr = j as f32 / nr as f32;
        let wob = 1.0 + 0.04 * (a * 3.0 + s as f32).sin() + 0.03 * (a * 7.0).cos();
        let (ca, sa) = a.sin_cos();
        let (u, v) = (sa * ra * rr * wob, ca * rb * rr * wob);
        V3::new(ctr.x + fx * u - fz * v, 0.0, ctr.z + fz * u + fx * v)
    };
    let below = V3::new(ctr.x, -1.0, ctr.z);
    let grass = if c.tree.snow { [0.70, 0.73, 0.78] } else if c.tree.kind == Kind::Palm { [0.62, 0.55, 0.36] } else { [0.24, 0.36, 0.17] };
    let dirt = [0.36, 0.27, 0.18];
    for j in 0..nr {
        for i in 0..na {
            let p = [at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1)];
            let m = mul(add(p[0], p[2]), 0.5);
            let near = (m.x * m.x + m.z * m.z).sqrt();
            let k = smooth(1.0 - (near - 0.35) / 0.9) * 0.75;
            let n = super::fbm(m.x * 1.7, m.z * 1.7, s, 3);
            let base = [lerp(grass[0], dirt[0], k), lerp(grass[1], dirt[1], k), lerp(grass[2], dirt[2], k)];
            let col = [base[0] * (0.84 + 0.3 * n), base[1] * (0.86 + 0.28 * n), base[2] * (0.86 + 0.26 * n)];
            if j == 0 {
                g.f(&[p[0], p[2], p[3]], below, col);
            } else {
                g.f(&p, below, col);
            }
        }
    }
    // Soil edge.
    for i in 0..na {
        let (a, b) = (at(i, nr), at(i + 1, nr));
        let lo = |p: V3, k: f32| V3::new(p.x * 0.97 + ctr.x * 0.03, -0.42 * k, p.z * 0.97 + ctr.z * 0.03);
        g.f(&[a, b, lo(b, 1.0), lo(a, 1.0)], V3::new(ctr.x, 0.0, ctr.z), jit([0.30, 0.21, 0.14], i as i32, 0, s, 0.12));
        g.f(&[lo(a, 1.0), lo(b, 1.0), lo(b, 1.6), lo(a, 1.6)], V3::new(ctr.x, 0.0, ctr.z), jit([0.22, 0.17, 0.13], i as i32, 1, s, 0.12));
    }
    // Tufts and stones.
    let lift = |p: V3, y: f32| V3::new(p.x, y, p.z);
    for k in 0..46 {
        let i = (h2(k, 1, s) % na as u32) as usize;
        let rr = 0.2 + 0.75 * hf(k, 2, s);
        let a = i as f32 * TAU / na as f32;
        let (ca, sa) = a.sin_cos();
        let (u, v) = (sa * ra * rr, ca * rb * rr);
        let p = V3::new(ctr.x + fx * u - fz * v, 0.0, ctr.z + fz * u + fx * v);
        if p.x * p.x + p.z * p.z < 0.5 {
            continue;
        }
        if k % 9 == 0 {
            let col = jit([0.46, 0.45, 0.43], k, 3, s, 0.12);
            g.lump(lift(p, 0.03), 0.09 + 0.07 * hf(k, 4, s), 0.07, s + k as u32, col);
            continue;
        }
        let col = jit([grass[0] * 1.2, grass[1] * 1.25, grass[2] * 1.1], k, 5, s, 0.15);
        for b in 0..3 {
            let ang = b as f32 * 2.1 + hf(k, 6, s) * 3.0;
            let (dx, dz) = dir(ang);
            let base = V3::new(p.x + dx * 0.03, 0.0, p.z + dz * 0.03);
            let tip = V3::new(p.x + dx * 0.1, 0.13 + 0.08 * hf(k + b, 7, s), p.z + dz * 0.1);
            g.sheet(&[V3::new(base.x - dz * 0.025, 0.0, base.z + dx * 0.025), tip, V3::new(base.x + dz * 0.025, 0.0, base.z - dx * 0.025)], col);
        }
    }
    // Chips already down, more as the cut deepens.
    let lying = (c.progress() * 46.0) as i32;
    for k in 0..lying {
        let face = k % 3 != 0 || c.back() == 0.0;
        let sgn = if face { 1.0 } else { -1.0 };
        let out = 0.42 + 1.1 * hf(k, 11, s).powf(1.4);
        let side = (hf(k, 12, s) - 0.5) * 1.6;
        let p = V3::new(fx * out * sgn - fz * side, 0.006 + 0.0004 * k as f32, fz * out * sgn + fx * side);
        let a = hf(k, 13, s) * TAU;
        let (dx, dz) = dir(a);
        let (l, w) = (0.05 + 0.04 * hf(k, 14, s), 0.025);
        let col = if k % 4 == 0 { c.tree.bark } else { jit(WOOD, k, 15, s, 0.12) };
        g.f(
            &[
                V3::new(p.x - dx * l - dz * w, p.y, p.z - dz * l + dx * w),
                V3::new(p.x + dx * l - dz * w, p.y, p.z + dz * l + dx * w),
                V3::new(p.x + dx * l + dz * w, p.y, p.z + dz * l - dx * w),
                V3::new(p.x - dx * l + dz * w, p.y, p.z - dz * l - dx * w),
            ],
            V3::new(p.x, -1.0, p.z),
            col,
        );
    }
}

/// Axe at the moment of impact, in the scene frame: handle, head, the
/// edge, and two gloved hands. Returns the pivot (hands), the swing
/// axis, and the two edge corners for the motion trail.
fn build_axe(c: &Chopping, k: &mut Kit, face: bool) -> (V3, V3, V3, V3) {
    let (fx, fz) = FELL;
    let sp = c.strike_point(face);
    let s = V3::new(sp[0], sp[1], sp[2]);
    let sg = if face { 1.0 } else { -1.0 };
    // Edge points into the trunk; the handle runs along the bark's
    // tangent, out toward the viewer.
    let e = V3::new(-fx * sg, 0.0, -fz * sg);
    let mut tan = V3::new(-fz, 0.0, fx);
    if tan.dot(TOCAM) < 0.0 {
        tan = mul(tan, -1.0);
    }
    // A downward diagonal chop: hands up and out in front.
    // Out to the side the cut is on, on screen, so the handle reads.
    let _ = tan;
    let side = if face { 1.0 } else { -1.0 };
    let rx = V3::new(0.7071 * side, 0.0, -0.7071 * side);
    let hdir = add(add(mul(rx, 0.62), V3::new(0.0, 0.70, 0.0)), mul(e, -0.22)).norm();
    let w = hdir.cross(e).norm();
    let h0 = add(s, mul(e, -0.15));
    let len = 1.3;
    let pivot = add(h0, mul(hdir, len * 0.86));
    let butt = add(h0, mul(hdir, len));
    let ash = [0.66, 0.50, 0.31];
    k.prism(add(h0, mul(hdir, -0.06)), butt, 0.032, 0.036, 6, ash, 0xA7E);
    // Grip wrap near the butt.
    k.prism(add(butt, mul(hdir, -0.2)), add(butt, mul(hdir, -0.02)), 0.041, 0.041, 6, [0.26, 0.17, 0.10], 0xA7F);
    // Head: a wedge from a squared poll to a flared edge.
    let hd = c.axe.head;
    let at = |a: f32, b: f32, cc: f32| add(h0, add(mul(e, a), add(mul(hdir, b), mul(w, cc))));
    let (pe, ph, pt) = (-0.12, 0.08, 0.055);
    let (ee, eh) = (0.27, 0.2);
    let p = [at(pe, ph, pt), at(pe, -ph, pt), at(pe, -ph, -pt), at(pe, ph, -pt)];
    let m = [at(0.085, 0.085, 0.028), at(0.085, -0.105, 0.028), at(0.085, -0.105, -0.028), at(0.085, 0.085, -0.028)];
    let ed = [at(ee, eh, 0.003), at(ee, -eh * 1.15, 0.003), at(ee, -eh * 1.15, -0.003), at(ee, eh, -0.003)];
    let ctr = at(0.02, 0.0, 0.0);
    let dark = [hd[0] * 0.55, hd[1] * 0.55, hd[2] * 0.6];
    let bright = [(hd[0] * 1.55).min(1.0), (hd[1] * 1.55).min(1.0), (hd[2] * 1.5).min(1.0)];
    k.f(&p, add(ctr, mul(e, 0.1)), dark);
    for i in 0..4 {
        let j = (i + 1) % 4;
        let col = if i % 2 == 0 { hd } else { [hd[0] * 0.8, hd[1] * 0.8, hd[2] * 0.85] };
        k.f(&[p[i], p[j], m[j], m[i]], ctr, col);
        k.f(&[m[i], m[j], ed[j], ed[i]], ctr, if i % 2 == 0 { bright } else { col });
    }
    k.f(&[ed[0], ed[1], ed[2], ed[3]], ctr, [1.0, 0.98, 0.94]);
    // Hands.
    let glove = [0.42, 0.27, 0.15];
    k.lump(add(butt, mul(hdir, -0.10)), 0.065, 0.06, 0x61, glove);
    k.lump(add(pivot, mul(hdir, -0.16)), 0.065, 0.06, 0x62, glove);
    // Swings in the plane of handle and edge: a positive turn lifts
    // the head away from the bark.
    let axis = hdir.cross(e).norm();
    (pivot, axis, ed[0], ed[1])
}

/// Swing angle for an axe pose: 0 at the bark, wound back at -1.
fn swing_ang(pose: f32, _face: bool) -> f32 {
    (1.0 - pose) * 1.05
}

/// Draw the scene into `px` (RGBA, `w` by `h`).
pub fn draw(c: &Chopping, w: i32, h: i32, px: &mut [u8]) {
    let (lw, lh) = ((w / DIV).max(1), (h / DIV).max(1));
    let sky = [0.0, 0.0, 0.0];
    let mut t = Target::new(lw, lh, sky);
    // Clear here, serially: the panel is small and the pool may be busy.
    t.unclear = None;
    t.col.fill(sky);
    t.depth.fill(f32::INFINITY);
    let sh = shape(&c.tree);
    let fall_f = smooth(c.lean() / 1.45);
    // Camera: close on the cut while chopping, easing out to take in
    // the whole tree as it comes down.
    let (fx, fz) = FELL;
    let tall = sh.top_y.max(sh.crown.y + sh.crown_r * 0.5);
    let view_h = lerp(3.1, (tall * 0.82 + 1.0).max(3.4), fall_f);
    let along = lerp(0.35, tall * 0.42, fall_f);
    let shk = c.shake * c.shake;
    let jig = (c.t * 97.0).sin() * 0.018 * shk;
    let origin = V3::new(fx * along + jig, lerp(1.05, 0.55, fall_f) + (c.t * 83.0).cos() * 0.012 * shk, fz * along);
    let scale = lh as f32 / (view_h * PITCH.cos() * 1.12);
    let cam = Cam::new(lw as f32, lh as f32, scale, origin);
    let sun = V3::new(0.55, 0.72, 0.42).norm();
    let (amb, amb_dn, sun_col) = ([0.36, 0.40, 0.50], [0.20, 0.17, 0.13], [1.02, 0.90, 0.72]);
    let shade = move |n: V3, base: [f32; 3], _occ: f32| -> [f32; 3] {
        let lit = wrapped(n.dot(sun));
        let sk = 0.5 + 0.5 * n.y;
        [
            base[0] * (amb_dn[0] + (amb[0] - amb_dn[0]) * sk + sun_col[0] * lit),
            base[1] * (amb_dn[1] + (amb[1] - amb_dn[1]) * sk + sun_col[1] * lit),
            base[2] * (amb_dn[2] + (amb[2] - amb_dn[2]) * sk + sun_col[2] * lit),
        ]
    };

    let mut g = Kit::default();
    build_ground(c, &mut g);
    g.emit(&mut t, &cam, |p| p, &shade);

    let (mut low, mut up) = (Kit::default(), Kit::default());
    let sh = {
        let _ = sh;
        build_tree(c, &mut low, &mut up)
    };
    let d = 0.62 * sh.r * c.face();
    let hinge = V3::new(fx * (sh.r - d), CUT_H, fz * (sh.r - d));
    let lean = c.lean();
    let fall = Xf::rot(hinge, V3::new(fz, 0.0, -fx), lean);

    // Shadows on the grass, toward the far side from the sun.
    let to_ground = |p: V3| V3::new(p.x - sun.x * p.y / sun.y, 0.004, p.z - sun.z * p.y / sun.y);
    let crown = fall.p(sh.crown);
    let cg = to_ground(crown);
    let rr = sh.crown_r * 1.05;
    let ell: Vec<(f32, f32, f32)> = (0..16)
        .map(|i| {
            let (dx, dz) = dir(i as f32 * TAU / 16.0);
            cam.project(V3::new(cg.x + dx * rr, 0.004, cg.z + dz * rr * 0.8))
        })
        .collect();
    let cc = cam.project(cg);
    for i in 0..16 {
        t.whole().tri_blend(cc, ell[i], ell[(i + 1) % 16], [0.02, 0.04, 0.03], 0.34, i > 0);
    }
    let foot = V3::new(0.0, 0.004, 0.0);
    let top = to_ground(fall.p(V3::new(0.0, sh.top_y * 0.9, 0.0)));
    let (ux, uz) = {
        let (dx, dz) = (top.x - foot.x, top.z - foot.z);
        let l = (dx * dx + dz * dz).sqrt().max(1e-3);
        (-dz / l * sh.r, dx / l * sh.r)
    };
    t.quad_blend(
        [
            cam.project(V3::new(foot.x + ux, 0.004, foot.z + uz)),
            cam.project(V3::new(top.x + ux * 0.5, 0.004, top.z + uz * 0.5)),
            cam.project(V3::new(top.x - ux * 0.5, 0.004, top.z - uz * 0.5)),
            cam.project(V3::new(foot.x - ux, 0.004, foot.z - uz)),
        ],
        [0.02, 0.04, 0.03],
        0.30,
    );

    low.emit(&mut t, &cam, |p| p, &shade);
    up.emit(&mut t, &cam, |p| fall.p(p), &shade);

    // The axe, while there is a tree to swing at.
    if c.phase == Phase::Cutting || (c.phase == Phase::Creak && c.phase_t < 0.4) {
        let face = c.swing.map_or(c.face() < 1.0, |s| s.face);
        let mut ak = Kit::default();
        let (pivot, axis, e0, e1) = build_axe(c, &mut ak, face);
        let (pose, recoil) = c.axe_pose();
        let swing = Xf::rot(pivot, axis, swing_ang(pose, face));
        let kick = Xf::rot(pivot, V3::new(-fz, 0.0, fx), recoil * 0.5);
        ak.emit(&mut t, &cam, kick.then(swing), &shade);
        // Motion trail through the strike.
        if let Some(s) = c.swing {
            let st = s.t - crate::chop::WINDUP;
            if st > 0.0 && st < crate::chop::STRIKE + 0.06 {
                let steps = 7;
                let at = |q: f32, p: V3| kick.then(Xf::rot(pivot, axis, swing_ang(q, face)))(p);
                for i in 0..steps {
                    let q0 = pose - 0.9 * (i + 1) as f32 / steps as f32;
                    let q1 = pose - 0.9 * i as f32 / steps as f32;
                    let a = 0.2 * (1.0 - i as f32 / steps as f32);
                    let p = [at(q0, e0), at(q1, e0), at(q1, e1), at(q0, e1)].map(|v| cam.project(v));
                    t.quad_blend(p, [0.95, 0.93, 0.85], a);
                }
            }
        }
    }

    chips(c, &mut t, &cam, &shade, scale);
    resolve(&t, w, h, px);
}

fn chips(c: &Chopping, t: &mut Target, cam: &Cam, shade: &impl Fn(V3, [f32; 3], f32) -> [f32; 3], scale: f32) {
    for ch in &c.chips {
        let p = cam.project(V3::new(ch.p[0], ch.p[1], ch.p[2]));
        let r = (ch.size * scale).max(0.8);
        let a = ch.spin + c.t * ch.spin * 0.6;
        let (s, co) = a.sin_cos();
        let q = |u: f32, v: f32| (p.0 + (u * co - v * s) * r, p.1 + (u * s + v * co) * r, p.2 - 0.02);
        let pts = [q(-1.0, -0.5), q(1.0, -0.5), q(1.0, 0.5), q(-1.0, 0.5)];
        let flip = 0.75 + 0.25 * (a * 1.7).sin();
        match ch.kind {
            ChipKind::Wood => t.quad(pts, shade(V3::new(0.2, 0.9, 0.3).norm(), [WOOD[0] * flip, WOOD[1] * flip, WOOD[2] * flip], 0.0)),
            ChipKind::Bark => t.quad(pts, shade(V3::new(0.2, 0.9, 0.3).norm(), [c.tree.bark[0] * flip, c.tree.bark[1] * flip, c.tree.bark[2] * flip], 0.0)),
            ChipKind::Leaf => t.quad(pts, shade(V3::new(0.0, 1.0, 0.0), [c.tree.leaf[0] * flip * 1.1, c.tree.leaf[1] * flip * 1.1, c.tree.leaf[2] * flip], 0.0)),
            ChipKind::Spark => {
                let k = (ch.life / 0.3).min(1.0);
                t.quad_blend(pts, [1.0, 0.92, 0.6], 0.9 * k);
            }
            ChipKind::Dust => {
                let k = (ch.life / 1.2).min(1.0);
                let rr = r * (2.2 - k);
                let pts: Vec<(f32, f32, f32)> = (0..8)
                    .map(|i| {
                        let (dx, dy) = dir(i as f32 * TAU / 8.0);
                        (p.0 + dx * rr, p.1 + dy * rr * 0.7, p.2 - 0.02)
                    })
                    .collect();
                for i in 1..7 {
                    t.whole().tri_blend(pts[0], pts[i], pts[i + 1], [0.62, 0.55, 0.42], 0.30 * k, i > 1);
                }
            }
        }
    }
}

/// Backdrop, vignette, dither and gamma, then the point upscale.
fn resolve(t: &Target, w: i32, h: i32, px: &mut [u8]) {
    const BAYER: [[f32; 4]; 4] = [[0.0, 8.0, 2.0, 10.0], [12.0, 4.0, 14.0, 6.0], [3.0, 11.0, 1.0, 9.0], [15.0, 7.0, 13.0, 5.0]];
    let (lw, lh) = (t.w, t.h);
    let mut row = vec![[0u8; 4]; lw as usize];
    let (cx, cy) = (lw as f32 * 0.5, lh as f32 * 0.42);
    let inv = 1.0 / (cx * cx + cy * cy);
    for y in 0..h {
        let ly = (y / DIV).min(lh - 1);
        if y % DIV == 0 || y == 0 {
            for x in 0..lw {
                let i = (ly * lw + x) as usize;
                let dx = x as f32 - cx;
                let dy = ly as f32 - cy;
                let r2 = (dx * dx + dy * dy) * inv;
                let mut c = t.col[i];
                if t.depth[i].is_infinite() {
                    // A dim clearing round the plot.
                    let k = (1.0 - r2).max(0.0);
                    c = [0.045 + 0.06 * k, 0.055 + 0.075 * k, 0.07 + 0.07 * k];
                }
                let vig = 1.0 - 0.38 * r2;
                let b = BAYER[(ly & 3) as usize][(x & 3) as usize] / 16.0 - 0.5;
                let g = |v: f32| (((v * vig + b * 0.02).clamp(0.0, 1.0)).powf(1.0 / 1.9) * 255.0) as u8;
                row[x as usize] = [g(c[0]), g(c[1]), g(c[2]), 255];
            }
        }
        let o = (y * w * 4) as usize;
        for x in 0..w {
            let lx = ((x / DIV).min(lw - 1)) as usize;
            px[o + x as usize * 4..o + x as usize * 4 + 4].copy_from_slice(&row[lx]);
        }
    }
}

/// The stump left on the map, at a felled tree's trunk cell: a short
/// collar of bark with a pale top and a ring.
#[allow(clippy::too_many_arguments)]
pub(super) fn stump<S: Sink>(t: &mut S, cam: &Cam, foot: V3, wx: i32, wy: i32, occ: f32, shade: &impl Fn(V3, [f32; 3], f32) -> [f32; 3]) {
    let rs = 0.82 + 0.44 * r01(wx, wy, 0x6006);
    let bark = jit([0.33, 0.23, 0.15], wx, wy, 0x6004, 0.18);
    let r = 0.15 * rs;
    let hgt = 0.15;
    let n = 7;
    let ring = |y: f32, rr: f32, k: usize| {
        let (s, c) = (k as f32 * TAU / n as f32).sin_cos();
        V3::new(foot.x + c * rr, foot.y + y, foot.z + s * rr)
    };
    let ctr = V3::new(foot.x, foot.y + hgt * 0.5, foot.z);
    for k in 0..n {
        let col = jit(bark, k as i32, wx, 0x7301, 0.14);
        facet(t, cam, &[ring(-0.02, r * 1.25, k), ring(-0.02, r * 1.25, k + 1), ring(hgt, r, k + 1), ring(hgt, r, k)], ctr, col, occ, shade);
    }
    // The top slants a little, as felled tops do.
    let top: Vec<V3> = (0..n).map(|k| {
        let p = ring(hgt, r, k);
        V3::new(p.x, p.y + (p.x - foot.x) * 0.25, p.z)
    }).collect();
    facet(t, cam, &top, V3::new(foot.x, foot.y, foot.z), WOOD, occ, shade);
    let inner: Vec<V3> = top.iter().map(|p| V3::new(foot.x + (p.x - foot.x) * 0.5, p.y + 0.004, foot.z + (p.z - foot.z) * 0.5)).collect();
    facet(t, cam, &inner, V3::new(foot.x, foot.y, foot.z), [0.70, 0.52, 0.33], occ, shade);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chop::Hit;

    fn felled(level: u32, kind: Kind, cuts: usize) -> Chopping {
        let mut r = 7;
        let mut c = Chopping::with(TreeLook::plain(kind, 1.0), level, 1.0, &mut r);
        for _ in 0..cuts {
            c.cut = (c.cut + c.bite(Hit::Perfect)).min(c.work);
        }
        c
    }

    fn png(path: &str, w: i32, h: i32, px: &[u8]) {
        let f = std::fs::File::create(path).unwrap();
        let mut e = png::Encoder::new(std::io::BufWriter::new(f), w as u32, h as u32);
        e.set_color(png::ColorType::Rgba);
        e.set_depth(png::BitDepth::Eight);
        e.write_header().unwrap().write_image_data(px).unwrap();
    }

    #[test]
    fn chop_scene_draws_tree_and_notch() {
        let (w, h) = (360, 300);
        let mut a = vec![0u8; (w * h * 4) as usize];
        let mut b = a.clone();
        draw(&felled(1, Kind::Broadleaf, 0), w, h, &mut a);
        draw(&felled(1, Kind::Broadleaf, 3), w, h, &mut b);
        let diff = a.chunks(4).zip(b.chunks(4)).filter(|(x, y)| x != y).count();
        assert!(diff > 40, "the notch changes the picture: {diff} px");
    }

    /// Stills of the scene, mid-swing and down, every kind.
    /// `FISHCLI_CHOP_STILL=/tmp/chop cargo test chop_still -- --ignored`
    #[test]
    #[ignore]
    fn chop_still() {
        let out = std::env::var("FISHCLI_CHOP_STILL").unwrap_or("/tmp/fishcli-chop".into());
        let (w, h) = (700, 520);
        let mut px = vec![0u8; (w * h * 4) as usize];
        for (name, kind) in [("oak", Kind::Broadleaf), ("pine", Kind::Conifer), ("birch", Kind::Birch), ("dead", Kind::Dead), ("palm", Kind::Palm), ("bush", Kind::Bush), ("pine2", Kind::Pine), ("mangrove", Kind::Mangrove), ("cypress", Kind::Cypress), ("cherry", Kind::Blossom), ("baobab", Kind::Baobab), ("acacia", Kind::Acacia), ("joshua", Kind::Joshua)] {
            let mut c = felled(20, kind, 0);
            c.cut = c.work * 0.32;
            // Mid-swing, just after a clean bite.
            c.needle_force(c.zone);
            c.swing();
            for _ in 0..7 {
                c.tick(0.05);
            }
            let mut best = f64::MAX;
            for _ in 0..8 {
                let t0 = std::time::Instant::now();
                draw(&c, w, h, &mut px);
                best = best.min(t0.elapsed().as_secs_f64() * 1000.0);
            }
            println!("{name}: draw {best:.2} ms (best of 8, {w}x{h})");
            png(&format!("{out}-{name}-swing.png"), w, h, &px);
            if kind == Kind::Broadleaf || kind == Kind::Conifer {
                // Wind-up, back cut, and the tree down.
                let mut c2 = felled(20, kind, 0);
                c2.cut = c2.work * 0.75;
                c2.needle_force(c2.zone);
                c2.swing();
                for _ in 0..3 {
                    c2.tick(0.05);
                }
                draw(&c2, w, h, &mut px);
                png(&format!("{out}-{name}-windup.png"), w, h, &px);
                c2.cut = c2.work - 0.01;
                for _ in 0..40 {
                    if c2.ready() {
                        c2.needle_force(c2.zone);
                        c2.swing();
                    }
                    c2.tick(0.05);
                }
                draw(&c2, w, h, &mut px);
                png(&format!("{out}-{name}-falling.png"), w, h, &px);
                for _ in 0..40 {
                    c2.tick(0.05);
                }
                draw(&c2, w, h, &mut px);
                png(&format!("{out}-{name}-down.png"), w, h, &px);
            }
        }
        println!("wrote {out}-*.png");
    }

    /// A felled tree shows a stump on the map, and only while chopped.
    /// Writes `FISHCLI_CHOP_STILL-stump.png` (before and after) too.
    #[test]
    fn chop_stump_on_the_map() {
        let mut world = World::new(0xDEAD_BEEF);
        let mut found = None;
        'out: for y in -40..40 {
            for x in -40..40 {
                if world.get(x, y) == Tile::TreeTrunk {
                    if let Some(a) = crate::world::find_tree_anchor_pub(x, y, world.seed) {
                        if a == (x, y) {
                            found = Some(a);
                            break 'out;
                        }
                    }
                }
            }
        }
        let (ax, ay) = found.expect("a tree near the origin");
        assert!(!world.stump_at(ax, ay));
        let (w, h) = (360, 240);
        let player = (ax - 1, ay + 1);
        let before = super::super::render(&world, player, w, h, (1.0, 1.0, 1.0), 13.0, 40.0, super::super::Air::default(), super::super::Marks::default());
        world.chop_tree(ax, ay, 600);
        assert!(world.stump_at(ax, ay));
        assert!(!world.stump_at(ax, ay - 1) || world.get(ax, ay - 1) == Tile::TreeTrunk);
        let after = super::super::render(&world, player, w, h, (1.0, 1.0, 1.0), 13.0, 40.0, super::super::Air::default(), super::super::Marks::default());
        assert_ne!(before.px, after.px);
        if let Ok(out) = std::env::var("FISHCLI_CHOP_STILL") {
            let mut both = before.px.clone();
            both.extend_from_slice(&after.px);
            png(&format!("{out}-stump.png"), w, h * 2, &both);
        }
    }
}
