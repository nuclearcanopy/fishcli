//! Item previews for menus: one model, turning slowly on a lit stage,
//! drawn with the world's rasteriser (docs/context/item-preview.md).
//!
//! Model space is y up, centred on the origin and kept inside the unit
//! sphere, so any item fits the stage at any angle.

use super::{blob, facet, jit, limb, sheet, Cam, Sink, Target, V3, TAU, TOCAM};

/// Bait shapes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BaitLook {
    Worm,
    Minnow,
    Shrimp,
    Cricket,
    Moth,
    Jar,
    Roe,
    Gem,
}

/// Tackle shapes, one per slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TackleLook {
    Hat,
    Vest,
    Line,
    Lure,
    Reel,
    Float,
}

/// Crop silhouettes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CropShape {
    Round,
    Long,
    Leafy,
    Grain,
}

/// What a preview shows. Colours are display sRGB.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Item {
    Rod(u32),
    Bait(BaitLook, [u8; 3]),
    Tackle(TackleLook, u32),
    Fish { seed: u32, rare: bool },
    Ingot([u8; 3]),
    Ore([u8; 3]),
    Crop(CropShape, [u8; 3]),
    Dish([u8; 3]),
    Crate,
}

/// Display sRGB to the rasteriser's linear light.
fn lin(c: [u8; 3]) -> [f32; 3] {
    c.map(|v| (v as f32 / 255.0).powf(1.9))
}

fn hx(rgb: u32) -> [f32; 3] {
    lin([(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8])
}

fn scale(c: [f32; 3], k: f32) -> [f32; 3] {
    c.map(|v| (v * k).min(1.0))
}

/// The model under a turn about y, through the fixed iso camera.
struct Rig<'a, S: Sink> {
    t: &'a mut S,
    cam: Cam,
    sin: f32,
    cos: f32,
}

/// Key light over the viewer's left shoulder, a cool fill from the right
/// and a rim, so the turn reads on flat-shaded facets.
fn shade(n: V3, col: [f32; 3], glow: f32) -> [f32; 3] {
    let key = V3::new(-0.15, 0.85, 0.55).norm();
    let fill = V3::new(0.75, 0.15, -0.2).norm();
    let d = n.dot(key).max(0.0);
    let f = n.dot(fill).max(0.0);
    let h = V3::new(key.x + TOCAM.x, key.y + TOCAM.y, key.z + TOCAM.z).norm();
    let spec = n.dot(h).max(0.0).powi(28) * 0.30;
    let rim = (1.0 - n.dot(TOCAM).max(0.0)).powi(3) * 0.18;
    let l = 0.22 + 0.80 * d + 0.16 * f;
    let lit = [l * glow.min(1.0) + (glow - 1.0).max(0.0); 3];
    [
        (col[0] * lit[0] + spec + rim * 0.55).min(1.0),
        (col[1] * lit[1] + spec + rim * 0.75).min(1.0),
        (col[2] * lit[2] + spec + rim).min(1.0),
    ]
}

impl<S: Sink> Rig<'_, S> {
    fn p(&self, x: f32, y: f32, z: f32) -> V3 {
        V3::new(x * self.cos + z * self.sin, y, -x * self.sin + z * self.cos)
    }
    fn pv(&self, v: [f32; 3]) -> V3 {
        self.p(v[0], v[1], v[2])
    }

    fn limb(&mut self, a: [f32; 3], b: [f32; 3], ra: f32, rb: f32, sides: usize, col: [f32; 3]) {
        self.limb_glow(a, b, ra, rb, sides, col, 1.0);
    }

    #[allow(clippy::too_many_arguments)]
    fn limb_glow(&mut self, a: [f32; 3], b: [f32; 3], ra: f32, rb: f32, sides: usize, col: [f32; 3], glow: f32) {
        let (a, b) = (self.pv(a), self.pv(b));
        limb(&mut *self.t, &self.cam, a, b, ra, rb, sides, col, glow, &shade);
    }

    /// A closed hull face, given in model space.
    fn face(&mut self, pts: &[[f32; 3]], ctr: [f32; 3], col: [f32; 3], glow: f32) {
        let v: Vec<V3> = pts.iter().map(|&p| self.pv(p)).collect();
        let c = self.pv(ctr);
        facet(&mut *self.t, &self.cam, &v, c, col, glow, &shade);
    }

    /// A two-sided sheet: fins, wings, leaves.
    fn leaf(&mut self, pts: &[[f32; 3]], col: [f32; 3]) {
        let v: Vec<V3> = pts.iter().map(|&p| self.pv(p)).collect();
        sheet(&mut *self.t, &self.cam, &v, col, 1.0, &shade);
    }

    /// A box with a top `taper` times its base.
    fn cuboid(&mut self, c: [f32; 3], h: [f32; 3], taper: f32, col: [f32; 3]) {
        let k = |sx: f32, sy: f32, sz: f32| {
            let t = if sy > 0.0 { taper } else { 1.0 };
            [c[0] + sx * h[0] * t, c[1] + sy * h[1], c[2] + sz * h[2] * t]
        };
        let f = [
            [k(-1., -1., -1.), k(1., -1., -1.), k(1., -1., 1.), k(-1., -1., 1.)],
            [k(-1., 1., -1.), k(1., 1., -1.), k(1., 1., 1.), k(-1., 1., 1.)],
            [k(-1., -1., -1.), k(1., -1., -1.), k(1., 1., -1.), k(-1., 1., -1.)],
            [k(-1., -1., 1.), k(1., -1., 1.), k(1., 1., 1.), k(-1., 1., 1.)],
            [k(-1., -1., -1.), k(-1., -1., 1.), k(-1., 1., 1.), k(-1., 1., -1.)],
            [k(1., -1., -1.), k(1., -1., 1.), k(1., 1., 1.), k(1., 1., -1.)],
        ];
        for q in f {
            self.face(&q, c, col, 1.0);
        }
    }

    /// A surface of revolution. `rings` are (position along the axis,
    /// radius across, radius deep, colour); `along` maps (axis position,
    /// across, deep) to model space.
    fn loft(&mut self, rings: &[(f32, f32, f32, [f32; 3])], sides: usize, along: impl Fn(f32, f32, f32) -> [f32; 3]) {
        let step = TAU / sides as f32;
        for w in rings.windows(2) {
            let ((u0, a0, b0, c0), (u1, a1, b1, _)) = (w[0], w[1]);
            let mid = along((u0 + u1) * 0.5, 0.0, 0.0);
            for k in 0..sides {
                let (s0, k0) = (k as f32 * step).sin_cos();
                let (s1, k1) = ((k + 1) as f32 * step).sin_cos();
                let mut q: Vec<[f32; 3]> = Vec::with_capacity(4);
                for v in [along(u0, a0 * k0, b0 * s0), along(u1, a1 * k0, b1 * s0), along(u1, a1 * k1, b1 * s1), along(u0, a0 * k1, b0 * s1)] {
                    let same = |o: &[f32; 3]| (0..3).all(|i| (o[i] - v[i]).abs() < 1e-5);
                    if !q.iter().any(same) {
                        q.push(v);
                    }
                }
                if q.len() >= 3 {
                    self.face(&q, mid, c0, 1.0);
                }
            }
        }
    }

    /// A capped cylinder centred on `c`, along y, or z if `along_z`.
    fn drum(&mut self, c: [f32; 3], half: f32, r: f32, along_z: bool, col: [f32; 3]) {
        let rings = [(-half, 0.0, 0.0, col), (-half, r, r, col), (half, r, r, col), (half, 0.0, 0.0, col)];
        if along_z {
            self.loft(&rings, 12, |u, x, y| [c[0] + x, c[1] + y, c[2] + u]);
        } else {
            self.loft(&rings, 12, |u, x, z| [c[0] + x, c[1] + u, c[2] + z]);
        }
    }

    fn ball(&mut self, c: [f32; 3], r: f32, col: [f32; 3]) {
        let rings: Vec<(f32, f32, f32, [f32; 3])> = (0..=6)
            .map(|i| {
                let a = i as f32 / 6.0 * std::f32::consts::PI;
                (-r * a.cos(), r * a.sin(), r * a.sin(), col)
            })
            .collect();
        self.loft(&rings, 8, |u, x, z| [c[0] + x, c[1] + u, c[2] + z]);
    }

    fn lump(&mut self, c: [f32; 3], r: f32, hh: f32, seed: u32, col: [f32; 3]) {
        let ctr = self.pv(c);
        blob(&mut *self.t, &self.cam, ctr, r, hh, 7, seed, col, 1.0, &shade);
    }
}

/// Rod blank colours by tier band: wood, fibreglass, carbon, graphite,
/// cosmic, then the two legendary rods.
fn rod_look(tier: u32) -> ([f32; 3], [f32; 3], f32) {
    match tier {
        0..=20 => (hx(0xb08a52), hx(0x7a4b2a), 1.0),
        21..=60 => (hx(0x3f8f8a), hx(0xd8d8d0), 1.0),
        61..=120 => (hx(0x2a2d33), hx(0xd4a640), 1.0),
        121..=180 => (hx(0x3a4f7a), hx(0x9fd8ff), 1.0),
        181..=200 => (hx(0x6b3fa8), hx(0xf0b8ff), 1.25),
        201 => (hx(0xe8c050), hx(0xfff2c0), 1.35),
        _ => (hx(0xf0f0ff), hx(0x80ffe0), 1.45),
    }
}

fn rod<S: Sink>(r: &mut Rig<S>, tier: u32) {
    let t = (tier.min(200) as f32) / 200.0;
    let (blank, wrap, glow) = rod_look(tier);
    let len = 1.08 + 0.10 * t;
    let (bx, by) = (-0.55 * len, -0.80 * len);
    let (tx, ty) = (0.55 * len, 0.85 * len);
    let at = |f: f32| [bx + (tx - bx) * f, by + (ty - by) * f, 0.0];
    // Handle: cork low tiers, EVA black above.
    let grip = if tier <= 60 { hx(0xc9a26b) } else { hx(0x1c1c20) };
    r.limb(at(0.0), at(0.24), 0.075, 0.065, 7, grip);
    r.limb(at(0.24), at(0.27), 0.064, 0.058, 7, wrap);
    r.limb_glow(at(0.27), at(1.0), 0.045, 0.013, 6, blank, glow);
    // Guides: wraps along the blank, more on a better rod.
    let guides = 4 + (t * 4.0) as usize;
    for g in 0..guides {
        let f = 0.38 + 0.60 * g as f32 / guides as f32;
        let p = at(f);
        let s = 0.030 - 0.016 * f;
        r.cuboid([p[0], p[1], p[2] + 0.02], [s, s, s * 1.4], 1.0, wrap);
    }
    // Reel under the handle; bigger and brighter with tier.
    let rr = 0.10 + 0.08 * t;
    let c = at(0.30);
    let c = [c[0] + 0.07, c[1] - 0.06, 0.0];
    let body = if tier <= 20 { hx(0x707070) } else { scale(wrap, 0.9) };
    r.drum(c, 0.06, rr, true, body);
    r.drum([c[0], c[1], c[2] + 0.085], 0.025, rr * 0.35, true, hx(0x303034));
    r.cuboid([c[0] + rr * 0.6, c[1], c[2] + 0.14], [0.03, 0.03, 0.03], 1.0, hx(0xe0e0e0));
}

fn fish_body<S: Sink>(r: &mut Rig<S>, len: f32, deep: f32, belly: [f32; 3], back: [f32; 3], fin: [f32; 3], seed: u32) {
    let prof = [0.0, 0.55, 0.85, 1.0, 0.92, 0.70, 0.42, 0.16];
    let n = prof.len() as f32 - 1.0;
    let rings: Vec<(f32, f32, f32, [f32; 3])> = prof
        .iter()
        .enumerate()
        .map(|(i, &k)| {
            let u = -len + 2.0 * len * i as f32 / n;
            let c = jit(if i % 2 == 0 { back } else { scale(back, 0.92) }, i as i32, 3, seed, 0.06);
            (u, deep * k, deep * k * 0.45, c)
        })
        .collect();
    r.loft(&rings, 8, |u, y, z| [-u, y, z]);
    // Belly stripe as a lower lofted strip is costly; tint the jaw instead.
    r.ball([len * 0.82, -deep * 0.15, 0.0], deep * 0.32, belly);
    // Eyes.
    for s in [-1.0, 1.0] {
        r.cuboid([len * 0.78, deep * 0.18, s * deep * 0.30], [0.035, 0.035, 0.02], 1.0, hx(0x101014));
    }
    // Tail, dorsal and pelvic fins.
    let tx = -len;
    r.leaf(&[[tx + 0.08, 0.0, 0.0], [tx - 0.28, deep * 0.95, 0.0], [tx - 0.18, 0.0, 0.0], [tx - 0.28, -deep * 0.95, 0.0]], fin);
    r.leaf(&[[len * 0.25, deep * 0.9, 0.0], [-len * 0.05, deep * 1.45, 0.0], [-len * 0.35, deep * 0.6, 0.0]], fin);
    r.leaf(&[[len * 0.1, -deep * 0.8, 0.0], [-len * 0.15, -deep * 1.15, 0.0], [-len * 0.25, -deep * 0.6, 0.0]], fin);
}

fn h32(seed: u32, k: u32) -> f32 {
    super::hf(seed as i32, k as i32, 0x51ab)
}

fn fish<S: Sink>(r: &mut Rig<S>, seed: u32, rare: bool) {
    let hue = h32(seed, 1);
    let palette = [0x4f7a5a, 0x7d8a96, 0xb0603a, 0x3b6ea8, 0xc0a040, 0x8a5aa0, 0x6aa0a0, 0xa04848];
    let back = hx(palette[(hue * palette.len() as f32) as usize % palette.len()]);
    let back = if rare { scale(back, 1.15) } else { back };
    let fin = if rare { hx(0xffd870) } else { scale(back, 0.7) };
    let deep = 0.24 + 0.14 * h32(seed, 2);
    fish_body(r, 0.72, deep, hx(0xe8e4d8), back, fin, seed);
}

fn bait<S: Sink>(r: &mut Rig<S>, look: BaitLook, rgb: [u8; 3]) {
    let c = lin(rgb);
    match look {
        BaitLook::Worm => {
            let pts: Vec<[f32; 3]> = (0..=10)
                .map(|i| {
                    let f = i as f32 / 10.0;
                    let a = f * TAU * 0.9;
                    [(-0.7 + 1.4 * f), 0.25 * a.sin() - 0.1, 0.3 * (a * 0.5).cos()]
                })
                .collect();
            for (i, w) in pts.windows(2).enumerate() {
                let rr = 0.11 - 0.004 * i as f32;
                r.limb(w[0], w[1], rr, rr, 7, jit(c, i as i32, 1, 9, 0.08));
            }
        }
        BaitLook::Minnow => fish_body(r, 0.6, 0.18, hx(0xf0f0f0), c, scale(c, 0.8), 3),
        BaitLook::Shrimp => {
            for i in 0..7 {
                let a = i as f32 / 6.0 * 2.6 - 0.4;
                let p = [0.45 * a.cos(), 0.45 * a.sin() - 0.1, 0.0];
                r.ball(p, 0.20 - 0.018 * i as f32, jit(c, i, 2, 7, 0.06));
            }
            r.leaf(&[[0.45, -0.1, 0.0], [0.9, 0.35, 0.05], [0.85, 0.30, -0.05]], scale(c, 1.2));
        }
        BaitLook::Cricket | BaitLook::Moth => {
            r.loft(
                &[(-0.6, 0.0, 0.0, c), (-0.45, 0.16, 0.16, c), (0.1, 0.2, 0.2, c), (0.45, 0.14, 0.14, c), (0.6, 0.0, 0.0, c)],
                7,
                |u, y, z| [u, y, z],
            );
            let wing = if look == BaitLook::Moth { scale(c, 1.3) } else { scale(c, 0.6) };
            let span = if look == BaitLook::Moth { 0.85 } else { 0.35 };
            for s in [-1.0, 1.0] {
                r.leaf(&[[0.25, 0.15, 0.0], [-0.1, 0.35, s * span], [-0.55, 0.2, s * span * 0.7], [-0.3, 0.15, 0.0]], wing);
                if look == BaitLook::Cricket {
                    r.limb([-0.1, 0.0, s * 0.12], [-0.45, 0.35, s * 0.3], 0.03, 0.02, 4, scale(c, 0.7));
                    r.limb([-0.45, 0.35, s * 0.3], [-0.7, -0.3, s * 0.35], 0.02, 0.015, 4, scale(c, 0.7));
                }
            }
        }
        BaitLook::Jar => {
            let glass = c;
            r.loft(
                &[(-0.6, 0.0, 0.0, glass), (-0.6, 0.45, 0.45, glass), (0.3, 0.48, 0.48, glass), (0.45, 0.32, 0.32, glass), (0.5, 0.0, 0.0, glass)],
                10,
                |u, x, z| [x, u, z],
            );
            r.drum([0.0, 0.51, 0.0], 0.09, 0.36, false, hx(0x8a5a30));
        }
        BaitLook::Roe => {
            for i in 0..14 {
                let (a, b) = (h32(i, 3) * TAU, h32(i, 4) * 2.0 - 1.0);
                let rad = 0.42 * h32(i, 5).sqrt();
                r.ball([rad * a.cos(), b * 0.25 - 0.1, rad * a.sin()], 0.17, jit(c, i as i32, 5, 3, 0.1));
            }
        }
        BaitLook::Gem => {
            let top = [0.0, 0.8, 0.0];
            let bot = [0.0, -0.8, 0.0];
            let ring: Vec<[f32; 3]> = (0..6).map(|k| {
                let a = k as f32 / 6.0 * TAU;
                [0.45 * a.cos(), 0.1, 0.45 * a.sin()]
            }).collect();
            for k in 0..6 {
                let (a, b) = (ring[k], ring[(k + 1) % 6]);
                r.face(&[a, b, top], [0.0, 0.0, 0.0], jit(c, k as i32, 1, 4, 0.12), 1.15);
                r.face(&[a, b, bot], [0.0, 0.0, 0.0], scale(c, 0.8), 1.15);
            }
        }
    }
}

/// Tier tint for tackle: bronze, silver, gold, then jewel.
fn tier_tint(tier: u32) -> [f32; 3] {
    match tier {
        0..=2 => hx(0xa8784a),
        3..=4 => hx(0xc8ccd2),
        5..=6 => hx(0xe0b84a),
        _ => hx(0x7fd8e0),
    }
}

fn tackle<S: Sink>(r: &mut Rig<S>, look: TackleLook, tier: u32) {
    let m = tier_tint(tier);
    match look {
        TackleLook::Hat => {
            let straw = if tier <= 2 { hx(0xd8c080) } else { scale(m, 0.85) };
            r.drum([0.0, -0.17, 0.0], 0.03, 0.9, false, straw);
            r.loft(
                &[(-0.14, 0.48, 0.48, straw), (0.30, 0.44, 0.44, straw), (0.45, 0.30, 0.30, straw), (0.48, 0.0, 0.0, straw)],
                12,
                |u, x, z| [x, u, z],
            );
            r.drum([0.0, -0.05, 0.0], 0.07, 0.49, false, hx(0x8a3030));
        }
        TackleLook::Vest => {
            let cloth = scale(m, 0.6);
            r.cuboid([0.0, 0.0, 0.0], [0.55, 0.7, 0.25], 0.85, cloth);
            for (x, y) in [(-0.28, -0.25), (0.28, -0.25), (-0.28, 0.2), (0.28, 0.2)] {
                r.cuboid([x, y, 0.25], [0.17, 0.14, 0.04], 1.0, scale(cloth, 1.3));
            }
            r.cuboid([0.0, 0.0, 0.26], [0.03, 0.7, 0.03], 1.0, hx(0x303030));
        }
        TackleLook::Line => {
            r.drum([0.0, -0.41, 0.0], 0.04, 0.7, false, m);
            r.drum([0.0, 0.0, 0.0], 0.37, 0.45, false, hx(0x5fb0d0));
            r.drum([0.0, 0.41, 0.0], 0.04, 0.7, false, m);
        }
        TackleLook::Reel => {
            r.drum([0.0, 0.0, 0.0], 0.3, 0.6, true, m);
            r.drum([0.0, 0.0, 0.375], 0.075, 0.2, true, hx(0x303034));
            r.limb([0.0, 0.0, 0.45], [0.45, 0.25, 0.5], 0.05, 0.05, 5, hx(0x303034));
            r.ball([0.45, 0.25, 0.55], 0.1, hx(0xe8e0d0));
            r.cuboid([0.0, -0.75, 0.0], [0.12, 0.15, 0.4], 1.0, scale(m, 0.7));
        }
        TackleLook::Lure => {
            let body = jit(m, tier as i32, 2, 8, 0.2);
            r.loft(
                &[(-0.7, 0.0, 0.0, body), (-0.5, 0.22, 0.14, body), (0.1, 0.30, 0.18, body), (0.55, 0.16, 0.10, body), (0.7, 0.0, 0.0, body)],
                8,
                |u, y, z| [u, y, z],
            );
            r.leaf(&[[0.62, -0.05, 0.0], [0.95, -0.25, 0.0], [0.65, -0.18, 0.0]], hx(0xd0d0d8));
            for x in [-0.2, 0.3] {
                r.limb([x, -0.28, 0.0], [x, -0.5, 0.0], 0.015, 0.015, 4, hx(0xc0c0c8));
                r.limb([x, -0.5, 0.0], [x + 0.12, -0.38, 0.0], 0.015, 0.015, 4, hx(0xc0c0c8));
            }
        }
        TackleLook::Float => {
            r.ball([0.0, 0.2, 0.0], 0.42, hx(0xd83030));
            r.ball([0.0, -0.2, 0.0], 0.40, hx(0xf0f0f0));
            r.limb([0.0, 0.55, 0.0], [0.0, 0.95, 0.0], 0.04, 0.03, 5, m);
            r.limb([0.0, -0.55, 0.0], [0.0, -0.85, 0.0], 0.04, 0.02, 5, m);
        }
    }
}

fn crop<S: Sink>(r: &mut Rig<S>, shape: CropShape, rgb: [u8; 3]) {
    let c = lin(rgb);
    let leaf = hx(0x4f9a40);
    match shape {
        CropShape::Round => {
            r.ball([0.0, -0.1, 0.0], 0.55, c);
            r.limb([0.0, 0.42, 0.0], [0.05, 0.62, 0.0], 0.04, 0.03, 5, hx(0x6a4a2a));
            r.leaf(&[[0.05, 0.55, 0.0], [0.45, 0.75, 0.15], [0.3, 0.55, 0.1]], leaf);
        }
        CropShape::Long => {
            r.loft(&[(-0.85, 0.0, 0.0, c), (-0.3, 0.14, 0.14, c), (0.3, 0.22, 0.22, c), (0.5, 0.2, 0.2, c), (0.55, 0.0, 0.0, c)], 8, |u, x, z| [x, u, z]);
            for k in 0..3 {
                let a = k as f32 / 3.0 * TAU;
                r.leaf(&[[0.0, 0.5, 0.0], [0.3 * a.cos(), 0.95, 0.3 * a.sin()], [0.12 * a.cos(), 0.95, 0.12 * a.sin() + 0.08]], leaf);
            }
        }
        CropShape::Leafy => {
            for k in 0..6 {
                let a = k as f32 / 6.0 * TAU;
                r.lump([0.25 * a.cos(), -0.1 + 0.05 * k as f32, 0.25 * a.sin()], 0.35, 0.35, k, jit(c, k as i32, 2, 5, 0.1));
            }
            r.lump([0.0, 0.25, 0.0], 0.35, 0.3, 9, c);
        }
        CropShape::Grain => {
            for k in 0..5 {
                let a = k as f32 / 5.0 * TAU;
                let base = [0.12 * a.cos(), -0.8, 0.12 * a.sin()];
                let top = [0.3 * a.cos(), 0.2, 0.3 * a.sin()];
                r.limb(base, top, 0.025, 0.02, 4, hx(0xa8a050));
                r.limb(top, [top[0] * 1.2, 0.75, top[2] * 1.2], 0.07, 0.03, 6, c);
            }
        }
    }
}

fn dish<S: Sink>(r: &mut Rig<S>, rgb: [u8; 3]) {
    let bowl = hx(0xe6ddc8);
    r.loft(
        &[(-0.45, 0.0, 0.0, bowl), (-0.45, 0.3, 0.3, bowl), (-0.3, 0.55, 0.55, bowl), (0.0, 0.78, 0.78, bowl), (0.08, 0.80, 0.80, bowl), (0.08, 0.0, 0.0, bowl)],
        14,
        |u, x, z| [x, u, z],
    );
    let food = lin(rgb);
    for k in 0..5 {
        let a = k as f32 / 5.0 * TAU;
        r.lump([0.32 * a.cos(), 0.12, 0.32 * a.sin()], 0.3, 0.18, k, jit(food, k as i32, 4, 2, 0.12));
    }
    r.lump([0.0, 0.22, 0.0], 0.35, 0.22, 11, food);
}

fn ingot<S: Sink>(r: &mut Rig<S>, rgb: [u8; 3]) {
    let c = lin(rgb);
    r.cuboid([0.0, -0.15, 0.0], [0.75, 0.28, 0.38], 0.72, c);
    r.cuboid([0.0, -0.55, 0.0], [0.6, 0.12, 0.3], 0.85, scale(c, 0.85));
}

fn ore<S: Sink>(r: &mut Rig<S>, rgb: [u8; 3]) {
    r.lump([0.0, -0.1, 0.0], 0.7, 0.55, 3, hx(0x6a6660));
    let c = lin(rgb);
    for k in 0..5u32 {
        let a = h32(k, 7) * TAU;
        let (x, z) = (0.45 * a.cos(), 0.45 * a.sin());
        let y = 0.1 + 0.3 * h32(k, 8);
        r.cuboid([x, y, z], [0.12, 0.2, 0.12], 0.3, jit(c, k as i32, 1, 6, 0.1));
    }
}

fn crate_box<S: Sink>(r: &mut Rig<S>) {
    let wood = hx(0xa87a48);
    r.cuboid([0.0, 0.0, 0.0], [0.6, 0.6, 0.6], 1.0, wood);
    let slat = hx(0x7a5430);
    for s in [-1.0, 1.0] {
        r.cuboid([0.0, s * 0.5, 0.62], [0.6, 0.08, 0.03], 1.0, slat);
        r.cuboid([0.62, s * 0.5, 0.0], [0.03, 0.08, 0.6], 1.0, slat);
        r.cuboid([0.0, s * 0.5, -0.62], [0.6, 0.08, 0.03], 1.0, slat);
        r.cuboid([-0.62, s * 0.5, 0.0], [0.03, 0.08, 0.6], 1.0, slat);
    }
}

fn build<S: Sink>(r: &mut Rig<S>, item: &Item) {
    match *item {
        Item::Rod(t) => rod(r, t),
        Item::Bait(l, c) => bait(r, l, c),
        Item::Tackle(l, t) => tackle(r, l, t),
        Item::Fish { seed, rare } => fish(r, seed, rare),
        Item::Ingot(c) => ingot(r, c),
        Item::Ore(c) => ore(r, c),
        Item::Crop(s, c) => crop(r, s, c),
        Item::Dish(c) => dish(r, c),
        Item::Crate => crate_box(r),
    }
}

/// Triangles in an item's model at a given turn (tests, budgets).
#[cfg(test)]
pub fn tri_count(item: &Item, angle: f32) -> usize {
    let mut m = super::Mesh::default();
    let cam = Cam::new(64.0, 64.0, 24.0, V3::new(0.0, 0.0, 0.0));
    let mut r = Rig { t: &mut m, cam, sin: angle.sin(), cos: angle.cos() };
    build(&mut r, item);
    m.v.len()
}

/// Panel background the stage fades into at its edges (theme BG_PANEL).
const EDGE: [f32; 3] = [21.0, 27.0, 36.0];
/// The stage's lit centre.
const GLOW: [f32; 3] = [44.0, 58.0, 76.0];

/// Draw `item` turned `angle` radians into a `w` x `h` RGB image,
/// supersampled 2x. The item fills the stage whatever its aspect.
pub fn render_item(item: &Item, w: i32, h: i32, angle: f32) -> Vec<u8> {
    let (w, h) = (w.max(1), h.max(1));
    let (sw, sh) = (w * 2, h * 2);
    let mut t = Target::new(sw, sh, [0.0; 3]);
    t.settle();
    let s = sw.min(sh) as f32 * 0.42;
    let cam = Cam::new(sw as f32, sh as f32 * 0.94, s, V3::new(0.0, 0.0, 0.0));
    {
        let mut r = Rig { t: &mut t, cam, sin: angle.sin(), cos: angle.cos() };
        build(&mut r, item);
    }
    static GAMMA: std::sync::OnceLock<[u8; 1024]> = std::sync::OnceLock::new();
    let gamma = GAMMA.get_or_init(|| {
        let mut g = [0u8; 1024];
        for (i, v) in g.iter_mut().enumerate() {
            *v = ((i as f32 / 1023.0).powf(1.0 / 1.9) * 255.0) as u8;
        }
        g
    });
    let mut out = vec![0u8; (w * h * 3) as usize];
    let (fw, fh) = (w as f32, h as f32);
    for y in 0..h {
        for x in 0..w {
            // Stage: a soft radial glow and a contact shadow below centre.
            let (dx, dy) = ((x as f32 + 0.5) / fw - 0.5, (y as f32 + 0.5) / fh - 0.5);
            let r2 = (dx * dx + dy * dy) * 3.2;
            let g = (1.0 - r2).clamp(0.0, 1.0).powf(1.5);
            let (ex, ey) = (dx / 0.30, (dy - 0.40) / 0.05);
            let shadow = (1.0 - (ex * ex + ey * ey)).clamp(0.0, 1.0) * 0.45;
            let bg: [f32; 3] = std::array::from_fn(|k| (EDGE[k] + (GLOW[k] - EDGE[k]) * g) * (1.0 - shadow));
            let mut acc = [0.0f32; 3];
            for (ox, oy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let i = ((y * 2 + oy) * sw + x * 2 + ox) as usize;
                if t.depth[i].is_finite() {
                    let c = t.col[i];
                    for k in 0..3 {
                        acc[k] += gamma[(c[k].clamp(0.0, 1.0) * 1023.0) as usize] as f32;
                    }
                } else {
                    for k in 0..3 {
                        acc[k] += bg[k];
                    }
                }
            }
            let o = ((y * w + x) * 3) as usize;
            for k in 0..3 {
                out[o + k] = (acc[k] * 0.25).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> Vec<Item> {
        let mut v = vec![Item::Rod(1), Item::Rod(80), Item::Rod(150), Item::Rod(200), Item::Rod(201), Item::Rod(202)];
        for l in [BaitLook::Worm, BaitLook::Minnow, BaitLook::Shrimp, BaitLook::Cricket, BaitLook::Moth, BaitLook::Jar, BaitLook::Roe, BaitLook::Gem] {
            v.push(Item::Bait(l, [200, 120, 90]));
        }
        for l in [TackleLook::Hat, TackleLook::Vest, TackleLook::Line, TackleLook::Lure, TackleLook::Reel, TackleLook::Float] {
            v.push(Item::Tackle(l, 3));
        }
        for s in [CropShape::Round, CropShape::Long, CropShape::Leafy, CropShape::Grain] {
            v.push(Item::Crop(s, [220, 120, 40]));
        }
        v.extend([
            Item::Fish { seed: 7, rare: false },
            Item::Fish { seed: 9, rare: true },
            Item::Ingot([200, 200, 210]),
            Item::Ore([90, 200, 120]),
            Item::Dish([180, 90, 50]),
            Item::Crate,
        ]);
        v
    }

    #[test]
    fn every_item_has_geometry_at_every_turn() {
        for it in all() {
            for k in 0..8 {
                let n = tri_count(&it, k as f32 * 0.8);
                assert!(n > 4, "{it:?} at turn {k}: {n} tris");
                assert!(n < 4000, "{it:?} is too heavy for a preview: {n} tris");
            }
        }
    }

    #[test]
    fn render_draws_the_item_inside_the_stage() {
        for it in all() {
            let (w, h) = (48, 40);
            let px = render_item(&it, w, h, 0.6);
            assert_eq!(px.len(), (w * h * 3) as usize);
            // The edges are the plain panel colour; something brighter
            // than the stage sits somewhere inside.
            let corner = &px[0..3];
            assert!(corner.iter().zip(EDGE).all(|(&a, b)| (a as f32 - b).abs() <= 2.0), "{it:?} corner {corner:?}");
            let differs = px.chunks(3).filter(|p| p.iter().zip(EDGE).any(|(&a, b)| (a as f32 - b).abs() > 30.0)).count();
            assert!(differs > 20, "{it:?} drew only {differs} pixels");
        }
    }

    /// Stills of every model, for eyeballing: `cargo test --release dump_previews -- --ignored`.
    #[test]
    #[ignore]
    fn dump_previews() {
        let dir = std::path::Path::new("/tmp/fishcli-previews");
        std::fs::create_dir_all(dir).unwrap();
        for (i, it) in all().iter().enumerate() {
            let t = std::time::Instant::now();
            let (w, h) = (240, 216);
            let px = render_item(it, w, h, 0.6);
            eprintln!("{i:02} {it:?}: {:.2} ms", t.elapsed().as_secs_f64() * 1000.0);
            let mut f = format!("P6 {w} {h} 255\n").into_bytes();
            f.extend(px);
            std::fs::write(dir.join(format!("{i:02}.ppm")), f).unwrap();
        }
    }
}
