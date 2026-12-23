//! The mining close-up: a boulder with its ore vein, lit by the player's
//! lantern in the dark, the pickaxe swinging into it, sparks, chips,
//! cracks, chunks breaking away, and the nugget popping out. Software
//! rendered into an RGBA buffer for the kitty panel (see `kitty::Panel`).
//!
//! The rock is a relief over the face plane (z = Z0 - h): its static half
//! (shape, fracture faces, strata, vein, nuggets) is cached per size and
//! seed. A worker bakes the lit, damaged rock (pits, cracks, exposed ore)
//! into an HDR layer once per landed blow; each frame only composites
//! that layer (flicker, shake, impact flash) under the moving parts.
//! Pickaxe, chunks and nugget are meshes through a small z-buffered
//! triangle rasterizer sharing the same lights.

use crate::mine_action::{Blow, Hit, IMPACT_TICK, SWING_TICKS};
use rayon::prelude::*;
use std::sync::{Arc, Mutex};

type V3 = [f32; 3];

fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn mul(a: V3, s: f32) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
fn had(a: V3, b: V3) -> V3 {
    [a[0] * b[0], a[1] * b[1], a[2] * b[2]]
}
fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn norm(a: V3) -> V3 {
    let l = dot(a, a).sqrt().max(1e-6);
    mul(a, 1.0 / l)
}
fn lerp(a: V3, b: V3, t: f32) -> V3 {
    add(a, mul(sub(b, a), t))
}
/// Rodrigues: `v` turned `ang` about unit `k`.
fn rot(v: V3, k: V3, ang: f32) -> V3 {
    let (s, c) = ang.sin_cos();
    add(add(mul(v, c), mul(cross(k, v), s)), mul(k, dot(k, v) * (1.0 - c)))
}
/// x^n for the specular lobe, cheaply: (1 - n(1-x)/4)^4.
fn spow(x: f32, n: f32) -> f32 {
    let t = (1.0 - n * (1.0 - x) * 0.25).max(0.0);
    let t2 = t * t;
    t2 * t2
}
fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn hash(a: i32, b: i32, s: u32) -> u32 {
    let mut h = (a as u32).wrapping_mul(0x8DA6_B343) ^ (b as u32).wrapping_mul(0xD816_3841) ^ s.wrapping_mul(0xCB1A_B31F);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297A_2D39);
    h ^ (h >> 15)
}
fn hf(a: i32, b: i32, s: u32) -> f32 {
    (hash(a, b, s) >> 8) as f32 / (1u32 << 24) as f32
}
fn vnoise(x: f32, y: f32, s: u32) -> f32 {
    let (xi, yi) = (x.floor() as i32, y.floor() as i32);
    let (fx, fy) = (x - xi as f32, y - yi as f32);
    let (ux, uy) = (fx * fx * (3.0 - 2.0 * fx), fy * fy * (3.0 - 2.0 * fy));
    let a = hf(xi, yi, s);
    let b = hf(xi + 1, yi, s);
    let c = hf(xi, yi + 1, s);
    let d = hf(xi + 1, yi + 1, s);
    a + (b - a) * ux + (c - a) * uy + (a - b - c + d) * ux * uy
}
fn fbm(x: f32, y: f32, s: u32, oct: u32) -> f32 {
    let (mut a, mut f, mut t, mut n) = (0.5, 1.0, 0.0, 0.0);
    for o in 0..oct {
        t += a * vnoise(x * f, y * f, s.wrapping_add(o * 97));
        n += a;
        a *= 0.5;
        f *= 2.03;
    }
    t / n
}

/// Voronoi: nearest and second distances, nearest cell key and centre,
/// second cell key.
struct Cell {
    f1: f32,
    f2: f32,
    id: u16,
    id2: u16,
    c: (f32, f32),
}
fn cell_key(ix: i32, iy: i32) -> u16 {
    ((((ix + 32) & 63) << 6) | ((iy + 32) & 63)) as u16
}
fn voronoi(x: f32, y: f32, sc: f32, s: u32) -> Cell {
    let (gx, gy) = (x / sc, y / sc);
    let (xi, yi) = (gx.floor() as i32, gy.floor() as i32);
    let mut best = Cell { f1: 9.0, f2: 9.0, id: 0, id2: 0, c: (0.0, 0.0) };
    for j in -1..=1 {
        for i in -1..=1 {
            let (cx, cy) = (xi + i, yi + j);
            let px = cx as f32 + 0.15 + 0.7 * hf(cx, cy, s);
            let py = cy as f32 + 0.15 + 0.7 * hf(cx, cy, s ^ 0x55);
            let d = ((px - gx).powi(2) + (py - gy).powi(2)).sqrt();
            if d < best.f1 {
                best.f2 = best.f1;
                best.id2 = best.id;
                best.f1 = d;
                best.id = cell_key(cx, cy);
                best.c = (px * sc, py * sc);
            } else if d < best.f2 {
                best.f2 = d;
                best.id2 = cell_key(cx, cy);
            }
        }
    }
    best.f1 *= sc;
    best.f2 *= sc;
    best
}

/// Face plane depth and the scene's fixed geometry, in world units
/// (camera at the origin looking down +z, y up).
const Z0: f32 = 10.0;
const ZB: f32 = 15.0;
const FLOOR: f32 = -3.3;
const DOME: f32 = 3.4;
/// Pick spike length from head centre to tip.
const SPIKE: f32 = 1.15;

/// Everything the picture shows, copied out of the game state.
#[derive(Clone)]
pub struct Scene {
    pub seed: u32,
    /// Ore colour, sRGB 0..255.
    pub ore: (u8, u8, u8),
    pub gem: bool,
    pub pick_tier: u32,
    pub t: u32,
    pub marker: f32,
    pub crack: f32,
    pub window: f32,
    pub core: f32,
    pub blows: Vec<Blow>,
    pub done_at: Option<u32>,
    /// Colour of a gem a perfect strike knocked loose.
    pub bonus_gem: Option<(u8, u8, u8)>,
    pub bonus_ore: bool,
}

impl Scene {
    pub fn key(&self) -> u64 {
        let mut k = (self.seed as u64) << 32 | self.t as u64;
        k ^= (self.marker.to_bits() as u64) << 17;
        k ^= (self.crack.to_bits() as u64) << 7;
        k ^= (self.blows.len() as u64) << 51;
        k ^= self.done_at.map_or(0, |d| d as u64 + 1) << 40;
        k
    }
}

fn srgb(c: (u8, u8, u8)) -> V3 {
    let f = |v: u8| (v as f32 / 255.0).powf(2.2);
    [f(c.0), f(c.1), f(c.2)]
}

/// A fracture face: a plane through (x, y) at height h with slope
/// (gx, gy) that shears the dome off where it is lower.
#[derive(Clone, Copy, Default)]
struct Cut {
    x: f32,
    y: f32,
    h: f32,
    gx: f32,
    gy: f32,
}

const NCUT: usize = 18;

/// Boulder shape: half-extents and centre height on the face plane.
#[derive(Clone, Copy)]
struct Shape {
    rx: f32,
    ry: f32,
    cy: f32,
    /// Half-width of the gauge (and of the vein's struck span).
    g: f32,
    ph: [f32; 4],
    vy0: f32,
    seed: u32,
    cuts: [Cut; NCUT],
    /// Seams: direction and offset.
    seams: [(f32, f32); 3],
    /// Strata tilt.
    strata: f32,
}

fn smin(a: f32, b: f32, k: f32) -> f32 {
    let h = (k - (a - b).abs()).max(0.0) / k;
    a.min(b) - h * h * k * 0.25
}

impl Shape {
    fn new(seed: u32, half_w: f32) -> Self {
        let rx = (half_w * 0.86).min(5.0);
        let r = |k: u32| hf(k as i32, 7, seed) * std::f32::consts::TAU;
        let mut s = Shape {
            rx,
            ry: 3.45,
            cy: -0.1,
            g: rx * 0.74,
            ph: [r(1), r(2), r(3), r(4)],
            vy0: 0.25 + (hf(9, 9, seed) - 0.5) * 0.6,
            seed,
            cuts: [Cut::default(); NCUT],
            seams: [(0.0, 0.0); 3],
            strata: (hf(3, 42, seed) - 0.5) * 0.8,
        };
        // Fracture faces of all sizes: a deeper cut shears a wider face.
        for i in 0..NCUT {
            let r = |k: i32| hf(i as i32, 20 + k, seed);
            let rr = r(0).sqrt() * 0.92;
            let a = r(1) * std::f32::consts::TAU;
            let (x, y) = (rr * a.cos() * s.rx, s.cy + rr * a.sin() * s.ry);
            let e = 0.05;
            let d = s.dome(x, y).1;
            let gx = ((s.dome(x + e, y).1 - s.dome(x - e, y).1) / (2.0 * e)).clamp(-1.5, 1.5);
            let gy = ((s.dome(x, y + e).1 - s.dome(x, y - e).1) / (2.0 * e)).clamp(-1.5, 1.5);
            let flat = 0.35 + 0.5 * r(2);
            let depth = 0.05 + 0.55 * r(3) * r(3);
            s.cuts[i] = Cut {
                x,
                y,
                h: d - depth,
                gx: gx * flat + (r(4) - 0.5) * 0.5,
                gy: gy * flat + (r(5) - 0.5) * 0.5,
            };
        }
        for j in 0..3 {
            s.seams[j] = (hf(j as i32, 40, seed) * std::f32::consts::PI, (hf(j as i32, 41, seed) - 0.5) * 4.0);
        }
        s
    }
    /// Vein centreline height at x.
    fn vy(&self, x: f32) -> f32 {
        self.vy0 + 0.55 * (0.55 * x + self.ph[0]).sin() + 0.2 * (1.6 * x + self.ph[1]).sin()
    }
    /// Vein half-width at x before any is exposed.
    fn vw(&self, x: f32) -> f32 {
        0.34 * (0.7 + 0.6 * vnoise(x * 0.9 + 3.0, 1.0, self.seed))
    }
    /// Outline radius scale at angle a.
    fn rim(&self, a: f32) -> f32 {
        1.0 + 0.06 * (3.0 * a + self.ph[2]).sin() + 0.045 * (5.0 * a + self.ph[3]).sin() + 0.025 * (9.0 * a).sin()
    }
    /// (q, dome height): q < 1 inside the boulder.
    fn dome(&self, x: f32, y: f32) -> (f32, f32) {
        let ex = x / self.rx;
        let ey = (y - self.cy) / self.ry;
        let a = ey.atan2(ex);
        let q = (ex * ex + ey * ey) / self.rim(a).powi(2);
        (q, DOME * (1.0 - q).max(0.0).powf(0.42))
    }
    fn gx(&self, m: f32) -> f32 {
        -self.g + 2.0 * self.g * m
    }
}

/// The boulder and the focal length for a picture `w` x `h`.
fn frame(w: i32, h: i32, seed: u32) -> (Shape, f32) {
    let f = h as f32 * 0.95;
    let half_w = (w as f32 * 0.5) / f * Z0;
    (Shape::new(seed, half_w), f)
}

/// The relief at a face point before any damage: height, the fracture
/// face it lies on (255: none) and how much of a seam runs there.
fn height(s: &Shape, x: f32, y: f32) -> (f32, u8, f32) {
    let (_q, dome) = s.dome(x, y);
    let taper = (dome / DOME).sqrt();
    let mut hb = dome + 0.3 * fbm(x * 0.8, y * 0.8, s.seed ^ 0x71, 3) * taper;
    let floor = dome - 0.7;
    let mut facet = 255u8;
    for (i, c) in s.cuts.iter().enumerate() {
        let hp = c.h + c.gx * (x - c.x) + c.gy * (y - c.y);
        if hp < hb {
            facet = i as u8;
        }
        hb = smin(hb, hp, 0.12);
    }
    let hb = hb.max(floor);
    // A few long, soft seams that come and go, not a net of cells.
    let mut seam = 0.0f32;
    for (j, &(a, off)) in s.seams.iter().enumerate() {
        let v = x * a.cos() + y * a.sin() + 0.8 * (fbm(x * 0.45, y * 0.45, s.seed ^ (0x90 + j as u32), 2) - 0.5) - off;
        let along = fbm((x * a.sin() - y * a.cos()) * 0.6, j as f32 * 3.0, s.seed ^ 0x95, 2);
        seam = seam.max((1.0 - smooth(0.0, 0.05, v.abs())) * smooth(0.45, 0.62, along));
    }
    let grain = 0.07 * fbm(x * 3.1, y * 3.1, s.seed ^ 0x77, 3) + 0.018 * vnoise(x * 13.0, y * 13.0, s.seed);
    (hb - 0.06 * seam * taper + grain * taper.sqrt(), facet, seam)
}

/// What a pixel of the rock relief holds.
#[derive(Clone, Copy, Default)]
struct Px {
    /// 0 back wall, 1 floor, 2 rock.
    mat: u8,
    /// Rock coverage at the silhouette, 0..1.
    cov: f32,
    h: f32,
    alb: V3,
    seam: f32,
    /// Distance off the vein's centre over its width.
    dv: f32,
    /// Nugget bump 0..1 and its colour variance.
    nug: f32,
    nv: f32,
    /// Back-wall or floor depth.
    z: f32,
}

struct Base {
    key: (i32, i32, u32, bool),
    shape: Shape,
    f: f32,
    px: Vec<Px>,
    /// Undamaged relief and back wall under the steady lights at full
    /// flicker, occlusion applied.
    lit: Vec<V3>,
}

static BASE: Mutex<Option<Arc<Base>>> = Mutex::new(None);

fn base(w: i32, h: i32, seed: u32, gem: bool) -> Arc<Base> {
    let key = (w, h, seed, gem);
    if let Some(b) = BASE.lock().ok().and_then(|g| g.clone()) {
        if b.key == key {
            return b;
        }
    }
    let b = Arc::new(build_base(w, h, seed, gem));
    if let Ok(mut g) = BASE.lock() {
        *g = Some(b.clone());
    }
    b
}

fn build_base(w: i32, h: i32, seed: u32, gem: bool) -> Base {
    let (shape, f) = frame(w, h, seed);
    let (cx, cy) = (w as f32 * 0.5, h as f32 * 0.47);
    let nug_sc = if gem { 0.34 } else { 0.3 };
    let px: Vec<Px> = (0..h)
        .into_par_iter()
        .flat_map_iter(|py| {
            (0..w).map(move |pxx| {
                let x = (pxx as f32 + 0.5 - cx) / f * Z0;
                let y = -(py as f32 + 0.5 - cy) / f * Z0;
                let (q, _) = shape.dome(x, y);
                let mut p = Px::default();
                // Floor, else back wall.
                let fz = if y < 0.0 { FLOOR / (y / Z0) } else { f32::MAX };
                if fz < ZB {
                    p.mat = 1;
                    p.z = fz;
                    let (wx, wz) = (x / Z0 * fz, fz);
                    let g = fbm(wx * 2.2, wz * 2.2, seed ^ 0x31, 4);
                    let pebble = voronoi(wx, wz * 1.0, 0.35, seed ^ 0x99);
                    let peb = smooth(0.02, 0.06, pebble.f2 - pebble.f1) * 0.5;
                    let v = 0.55 + 0.5 * g + 0.25 * peb * hf(pebble.id as i32, 5, seed);
                    p.alb = mul([0.10, 0.085, 0.07], v);
                    p.h = 0.08 * peb;
                } else {
                    p.mat = 0;
                    p.z = ZB;
                    let (wx, wy) = (x * ZB / Z0, y * ZB / Z0);
                    let strata = (wy * 1.3 + 0.8 * fbm(wx * 0.3, wy * 0.3, seed ^ 3, 3)).sin() * 0.5 + 0.5;
                    let g = fbm(wx * 0.9, wy * 0.9, seed ^ 0x45, 4);
                    p.alb = mul(lerp([0.05, 0.055, 0.065], [0.08, 0.08, 0.085], strata), 0.6 + 0.8 * g);
                    p.h = 0.6 * g;
                }
                // Rock, with a soft silhouette.
                let edge_w = 0.03;
                if q < 1.0 + edge_w {
                    let (hh, facet, seam) = height(&shape, x, y);
                    p.cov = 1.0 - smooth(1.0 - edge_w, 1.0 + edge_w, q);
                    p.mat = 2;
                    p.h = hh;
                    p.seam = seam;
                    let tone = if facet == 255 { 1.0 } else { 0.9 + 0.2 * hf(facet as i32, 4, seed) };
                    // Strata: broad bands, warped, with thin pale layers.
                    let sa = shape.strata;
                    let sb = (x * sa.sin() + y * sa.cos()) * 1.5 + 1.3 * fbm(x * 0.35, y * 0.35, seed ^ 0x12, 3);
                    let band = 0.5 + 0.5 * (sb * std::f32::consts::PI).sin();
                    let thin = smooth(0.9, 0.98, 0.5 + 0.5 * (sb * 3.0 * std::f32::consts::PI + 1.0).sin());
                    let fine = fbm(x * 4.0, y * 4.0, seed ^ 0x13, 3);
                    let fleck = if hf(pxx, py, seed ^ 0xF1) > 0.985 { 1.8 } else { 1.0 };
                    let rock = lerp([0.10, 0.095, 0.09], [0.19, 0.16, 0.13], band);
                    let rock = lerp(rock, [0.27, 0.25, 0.22], thin * 0.6);
                    // The rim turns away into the dark.
                    let rim = 0.3 + 0.7 * smooth(0.0, 0.12, 1.0 - q);
                    p.alb = mul(rock, tone * fleck * (0.8 + 0.4 * fine) * (1.0 - 0.45 * seam) * rim);
                    let wv = shape.vw(x);
                    let dv = (y - shape.vy(x)).abs() / wv;
                    // The vein thins out towards the rock's edge.
                    p.dv = dv / (1.0 - q).max(0.05).sqrt().min(1.0);
                    let wn = 0.25 * fbm(x * 2.0, y * 2.0, seed ^ 0xA0, 2);
                    let n = voronoi(x + 7.0 + wn, y + wn, nug_sc, seed ^ 0xABC);
                    let keep = hf(n.id as i32, 11, seed) > 0.35;
                    p.nug = if keep { (1.0 - n.f1 / (nug_sc * 0.7)).max(0.0) } else { 0.0 };
                    p.nv = hf(n.id as i32, 9, seed);
                }
                p
            })
        })
        .collect();
    let du = Z0 / f;
    let lights = lights_at(1.0);
    let lit: Vec<V3> = (0..(w * h) as usize)
        .into_par_iter()
        .map(|i| {
            let p = &px[i];
            let (pxx, py) = ((i as i32 % w) as f32, (i as i32 / w) as f32);
            let x = (pxx + 0.5 - cx) * du;
            let y = -(py + 0.5 - cy) * du;
            if p.mat != 2 {
                return bg(&lights, x, y, p);
            }
            let at = |dx: i32, dy: i32| {
                let (qx, qy) = ((i as i32 % w + dx).clamp(0, w - 1), (i as i32 / w + dy).clamp(0, h - 1));
                let q = &px[(qy * w + qx) as usize];
                if q.mat == 2 { q.h * q.cov } else { 0.0 }
            };
            let nn = norm([-(at(1, 0) - at(-1, 0)) / (2.0 * du), (at(0, 1) - at(0, -1)) / (2.0 * du), -1.0]);
            let z = Z0 - p.h;
            let m = Mat { alb: p.alb, spec: 0.08, shin: 14.0, metal: false, emit: [0.0; 3] };
            mul(shade(&lights, [x * z / Z0, y * z / Z0, z], nn, &m), 1.0 - 0.4 * p.seam)
        })
        .collect();
    Base { key: (w, h, seed, gem), shape, f, px, lit }
}

// ---- lights and shading ------------------------------------------------

struct Lights {
    lantern: (V3, V3),
    flash: Option<(V3, V3)>,
    glow: Option<(V3, V3)>,
    rim_d: V3,
    rim_c: V3,
    amb: V3,
}

#[derive(Clone, Copy)]
struct Mat {
    alb: V3,
    spec: f32,
    shin: f32,
    metal: bool,
    emit: V3,
}

/// The steady lights: the player's lantern (scaled by its flicker), a
/// cold rim from behind the rock, a little ambient.
fn lights_at(flick: f32) -> Lights {
    Lights {
        lantern: ([-3.4, -1.6, 5.0], mul([1.0, 0.62, 0.32], 7.0 * flick)),
        flash: None,
        glow: None,
        rim_d: norm([0.75, 0.45, 0.6]),
        rim_c: [0.05, 0.09, 0.17],
        amb: [0.012, 0.014, 0.022],
    }
}

fn point(p: V3, n: V3, v: V3, lp: V3, lc: V3, m: &Mat, k: f32) -> V3 {
    let ld = sub(lp, p);
    let d2 = dot(ld, ld);
    let l = mul(ld, 1.0 / d2.sqrt().max(1e-4));
    let ndl = dot(n, l).max(0.0);
    let att = 1.0 / (1.0 + d2 * k);
    let mut c = mul(had(m.alb, lc), ndl * att);
    if m.spec > 0.12 && ndl > 0.0 {
        let hv = norm(add(l, v));
        let s = spow(dot(n, hv).max(0.0), m.shin) * m.spec * att;
        let sc = if m.metal { had(lc, add(mul(m.alb, 1.4), [0.08; 3])) } else { lc };
        c = add(c, mul(sc, s));
    }
    c
}

fn shade(l: &Lights, p: V3, n: V3, m: &Mat) -> V3 {
    let v = norm(mul(p, -1.0));
    let mut c = mul(had(l.amb, m.alb), 0.6 + 0.4 * n[1].max(0.0));
    c = add(c, point(p, n, v, l.lantern.0, l.lantern.1, m, 0.14));
    if let Some((fp, fc)) = l.flash {
        c = add(c, point(p, n, v, fp, fc, m, 0.9));
    }
    if let Some((gp, gc)) = l.glow {
        c = add(c, point(p, n, v, gp, gc, m, 1.2));
    }
    let r = dot(n, l.rim_d).max(0.0);
    c = add(c, mul(had(m.alb, l.rim_c), r));
    if m.spec > 0.12 {
        let hv = norm(add(l.rim_d, v));
        c = add(c, mul(l.rim_c, spow(dot(n, hv).max(0.0), m.shin) * m.spec * 0.6));
    }
    add(c, m.emit)
}

// ---- rasterizer ---------------------------------------------------------

struct Tgt<'a> {
    w: i32,
    h: i32,
    col: &'a mut [V3],
    z: &'a mut [f32],
    cx: f32,
    cy: f32,
    f: f32,
    /// Light at the corners and blend (big, dull surfaces like the handle).
    gouraud: bool,
}

impl Tgt<'_> {
    fn proj(&self, p: V3) -> (f32, f32) {
        (self.cx + self.f * p[0] / p[2], self.cy - self.f * p[1] / p[2])
    }

    /// One triangle, per-pixel lit; `alpha` < 1 blends without writing
    /// depth (motion ghosts).
    #[allow(clippy::too_many_arguments)]
    fn tri(&mut self, p: [V3; 3], n: [V3; 3], m: &Mat, l: &Lights, alpha: f32) {
        if p.iter().any(|v| v[2] < 0.4) {
            return;
        }
        let s: Vec<(f32, f32)> = p.iter().map(|v| self.proj(*v)).collect();
        let area = (s[1].0 - s[0].0) * (s[2].1 - s[0].1) - (s[2].0 - s[0].0) * (s[1].1 - s[0].1);
        if area.abs() < 1e-3 {
            return;
        }
        let x0 = s.iter().map(|v| v.0).fold(f32::MAX, f32::min).floor().max(0.0) as i32;
        let x1 = s.iter().map(|v| v.0).fold(f32::MIN, f32::max).ceil().min(self.w as f32 - 1.0) as i32;
        let y0 = s.iter().map(|v| v.1).fold(f32::MAX, f32::min).floor().max(0.0) as i32;
        let y1 = s.iter().map(|v| v.1).fold(f32::MIN, f32::max).ceil().min(self.h as f32 - 1.0) as i32;
        let iz = [1.0 / p[0][2], 1.0 / p[1][2], 1.0 / p[2][2]];
        // A ghost is a smear: one colour for the whole triangle.
        let vc = self.gouraud.then(|| {
            let mut c = [[0.0; 3]; 3];
            for k in 0..3 {
                let mut nn = n[k];
                if dot(nn, p[k]) > 0.0 {
                    nn = mul(nn, -1.0);
                }
                c[k] = shade(l, p[k], nn, m);
            }
            c
        });
        let ghost = (alpha < 1.0).then(|| {
            let cen = mul(add(add(p[0], p[1]), p[2]), 1.0 / 3.0);
            let mut nn = norm(add(add(n[0], n[1]), n[2]));
            if dot(nn, cen) > 0.0 {
                nn = mul(nn, -1.0);
            }
            shade(l, cen, nn, m)
        });
        // A face seen from behind shows its other side.
        let fnrm = norm(cross(sub(p[1], p[0]), sub(p[2], p[0])));
        let flip = dot(fnrm, p[0]) > 0.0;
        // Each barycentric weight is linear in x along a row: clip the
        // row to where all three are >= 0 instead of scanning the bbox.
        let ea = [(s[1].1 - s[2].1) / area, (s[2].1 - s[0].1) / area, (s[0].1 - s[1].1) / area];
        let pr = [(1, 2), (2, 0), (0, 1)];
        for y in y0..=y1 {
            let fy = y as f32 + 0.5;
            let (mut lo, mut hi) = (x0 as f32, x1 as f32 + 1.0);
            for k in 0..3 {
                let (a, b) = pr[k];
                // Weight k at fx = 0.
                let c = (s[a].0 * (s[b].1 - fy) - s[b].0 * (s[a].1 - fy)) / area;
                if ea[k].abs() < 1e-9 {
                    if c < 0.0 {
                        hi = lo - 1.0;
                    }
                } else if ea[k] > 0.0 {
                    lo = lo.max(-c / ea[k] - 0.5);
                } else {
                    hi = hi.min(-c / ea[k] - 0.5);
                }
            }
            let xa = (lo.floor() as i32).max(x0);
            let xb = (hi.ceil() as i32).min(x1);
            for x in xa..=xb {
                let fx = x as f32 + 0.5;
                let w0 = ((s[1].0 - fx) * (s[2].1 - fy) - (s[2].0 - fx) * (s[1].1 - fy)) / area;
                let w1 = ((s[2].0 - fx) * (s[0].1 - fy) - (s[0].0 - fx) * (s[2].1 - fy)) / area;
                let w2 = 1.0 - w0 - w1;
                if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                    continue;
                }
                let izp = w0 * iz[0] + w1 * iz[1] + w2 * iz[2];
                let z = 1.0 / izp;
                let i = (y * self.w + x) as usize;
                if z >= self.z[i] {
                    continue;
                }
                if let Some(gc) = ghost {
                    self.col[i] = lerp(self.col[i], gc, alpha);
                    continue;
                }
                let (a, b, c) = (w0 * iz[0] * z, w1 * iz[1] * z, w2 * iz[2] * z);
                if let Some(vc) = vc {
                    self.col[i] = add(add(mul(vc[0], a), mul(vc[1], b)), mul(vc[2], c));
                    self.z[i] = z;
                    continue;
                }
                let pp = add(add(mul(p[0], a), mul(p[1], b)), mul(p[2], c));
                let mut nn = norm(add(add(mul(n[0], a), mul(n[1], b)), mul(n[2], c)));
                if flip && dot(nn, pp) > 0.0 {
                    nn = mul(nn, -1.0);
                }
                let col = shade(l, pp, nn, m);
                if alpha >= 1.0 {
                    self.col[i] = col;
                    self.z[i] = z;
                } else {
                    self.col[i] = lerp(self.col[i], col, alpha);
                }
            }
        }
    }

    fn flat(&mut self, p: [V3; 3], m: &Mat, l: &Lights, alpha: f32) {
        let n = norm(cross(sub(p[1], p[0]), sub(p[2], p[0])));
        self.tri(p, [n; 3], m, l, alpha);
    }

    /// Rings of equal size joined by quads; smooth normals radial from
    /// `centres`, else flat.
    fn loft(&mut self, rings: &[Vec<V3>], centres: &[V3], smooth_n: bool, m: &Mat, l: &Lights, alpha: f32) {
        for r in 0..rings.len() - 1 {
            let (a, b) = (&rings[r], &rings[r + 1]);
            let k = a.len();
            for i in 0..k {
                let j = (i + 1) % k;
                let q = [a[i], a[j], b[j], b[i]];
                if smooth_n {
                    let nq = [
                        norm(sub(a[i], centres[r])),
                        norm(sub(a[j], centres[r])),
                        norm(sub(b[j], centres[r + 1])),
                        norm(sub(b[i], centres[r + 1])),
                    ];
                    self.tri([q[0], q[1], q[2]], [nq[0], nq[1], nq[2]], m, l, alpha);
                    self.tri([q[0], q[2], q[3]], [nq[0], nq[2], nq[3]], m, l, alpha);
                } else {
                    self.flat([q[0], q[1], q[2]], m, l, alpha);
                    self.flat([q[0], q[2], q[3]], m, l, alpha);
                }
            }
        }
        for (r, c) in [(&rings[0], centres[0]), (&rings[rings.len() - 1], centres[centres.len() - 1])] {
            for i in 0..r.len() {
                self.flat([c, r[i], r[(i + 1) % r.len()]], m, l, alpha);
            }
        }
    }

    /// Additive soft dot.
    fn glow(&mut self, x: f32, y: f32, r: f32, c: V3) {
        let rr = r * 2.5;
        let (x0, x1) = ((x - rr).floor().max(0.0) as i32, (x + rr).ceil().min(self.w as f32 - 1.0) as i32);
        let (y0, y1) = ((y - rr).floor().max(0.0) as i32, (y + rr).ceil().min(self.h as f32 - 1.0) as i32);
        for py in y0..=y1 {
            for px in x0..=x1 {
                let d2 = ((px as f32 + 0.5 - x).powi(2) + (py as f32 + 0.5 - y).powi(2)) / (r * r);
                let k = (-d2).exp();
                if k > 0.004 {
                    let i = (py * self.w + px) as usize;
                    self.col[i] = add(self.col[i], mul(c, k));
                }
            }
        }
    }

    /// Additive anti-aliased line, `wd` px wide.
    fn line(&mut self, a: (f32, f32), b: (f32, f32), wd: f32, ca: V3, cb: V3) {
        let rr = wd * 0.5 + 1.0;
        let (x0, x1) = ((a.0.min(b.0) - rr).floor().max(0.0) as i32, (a.0.max(b.0) + rr).ceil().min(self.w as f32 - 1.0) as i32);
        let (y0, y1) = ((a.1.min(b.1) - rr).floor().max(0.0) as i32, (a.1.max(b.1) + rr).ceil().min(self.h as f32 - 1.0) as i32);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let ll = (dx * dx + dy * dy).max(1e-4);
        for py in y0..=y1 {
            for px in x0..=x1 {
                let (fx, fy) = (px as f32 + 0.5, py as f32 + 0.5);
                let t = (((fx - a.0) * dx + (fy - a.1) * dy) / ll).clamp(0.0, 1.0);
                let d = ((a.0 + dx * t - fx).powi(2) + (a.1 + dy * t - fy).powi(2)).sqrt();
                let k = (wd * 0.5 + 0.5 - d).clamp(0.0, 1.0);
                if k > 0.0 {
                    let i = (py * self.w + px) as usize;
                    self.col[i] = add(self.col[i], mul(lerp(ca, cb, t), k));
                }
            }
        }
    }
}

/// Crack depth buffer: AA polyline strokes, max-combined.
fn stroke(buf: &mut [f32], w: i32, h: i32, a: (f32, f32), b: (f32, f32), wd: f32, v: f32) {
    let rr = wd * 0.5 + 1.0;
    let (x0, x1) = ((a.0.min(b.0) - rr).floor().max(0.0) as i32, (a.0.max(b.0) + rr).ceil().min(w as f32 - 1.0) as i32);
    let (y0, y1) = ((a.1.min(b.1) - rr).floor().max(0.0) as i32, (a.1.max(b.1) + rr).ceil().min(h as f32 - 1.0) as i32);
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let ll = (dx * dx + dy * dy).max(1e-4);
    for py in y0..=y1 {
        for px in x0..=x1 {
            let (fx, fy) = (px as f32 + 0.5, py as f32 + 0.5);
            let t = (((fx - a.0) * dx + (fy - a.1) * dy) / ll).clamp(0.0, 1.0);
            let d = ((a.0 + dx * t - fx).powi(2) + (a.1 + dy * t - fy).powi(2)).sqrt();
            let k = (wd * 0.5 + 0.5 - d).clamp(0.0, 1.0) * v;
            let i = (py * w + px) as usize;
            if k > buf[i] {
                buf[i] = k;
            }
        }
    }
}

/// Pickaxe head metal by tier: iron, copper, steel, silver, gold.
fn head_metal(tier: u32) -> V3 {
    match tier {
        0 | 1 => [0.22, 0.22, 0.24],
        2 => [0.62, 0.30, 0.17],
        3 => [0.32, 0.33, 0.36],
        4 => [0.62, 0.64, 0.68],
        _ => [0.80, 0.58, 0.20],
    }
}

/// Where a blow lands on the face (world), at gauge position `m`.
fn target(s: &Shape, m: f32) -> V3 {
    let x = s.gx(m);
    let y = s.vy(x);
    let (hh, _, _) = height(s, x, y);
    face3(x, y, hh + 0.05)
}

/// The 3D point of the relief at face coords (x, y), raised `hh`.
fn face3(x: f32, y: f32, hh: f32) -> V3 {
    let z = Z0 - hh;
    [x * z / Z0, y * z / Z0, z]
}

/// Swing angle (radians up from the strike) `since` ticks after a blow,
/// with the fraction of a tick `sub` for the ghosts.
fn swing_angle(since: Option<f32>, hit: Option<Hit>, t: f32) -> f32 {
    let raised = RAISED + 0.03 * (t * 0.25).sin();
    let Some(s) = since else { return raised };
    let imp = IMPACT_TICK as f32;
    if s < imp {
        // Falling and gathering speed: the head's weight.
        let u = (s + 1.0) / (imp + 1.0);
        raised * (1.0 - u * u)
    } else if s < imp + 1.0 {
        0.0
    } else {
        let bounce = if hit == Some(Hit::Jar) { 0.32 } else { 0.1 };
        let u = ((s - imp - 1.0) / (SWING_TICKS as f32 - imp - 1.0)).clamp(0.0, 1.0);
        let e = 1.0 - (1.0 - u).powi(3);
        bounce + (raised - bounce) * e
    }
}

/// The pickaxe at swing angle `ang`, struck at `tgt`, drawn into `tg`.
/// The pickaxe's frame for a strike at `tgt`: shoulder pivot, swing
/// axis and raise sign, head centre, handle, motion and side directions.
struct PickFrame {
    s: V3,
    /// Raise: axis and full angle from the strike to the raised pose.
    axis: V3,
    full: f32,
    c: V3,
    u: V3,
    mv: V3,
    side: V3,
}

/// `swing_angle` of the fully raised pickaxe.
const RAISED: f32 = 1.05;

fn pick_frame(tgt: V3) -> PickFrame {
    let s = [tgt[0] * 0.2 + 2.1, -2.2, 1.0];
    let d0 = norm(sub(tgt, s));
    // The head moves into the rock across the handle, away from camera.
    let side0 = norm(cross(d0, [0.0, 1.0, 0.0]));
    let mut mv = norm(cross(side0, d0));
    if mv[1] > 0.0 {
        mv = mul(mv, -1.0);
    }
    let c = sub(tgt, mul(mv, SPIKE));
    let u = norm(sub(c, s));
    let mv = norm(sub(mv, mul(u, dot(mv, u))));
    let side = norm(cross(u, mv));
    // Raised: the head up near the top of the frame, over the shoulder.
    let r = [1.2 + 0.3 * tgt[0], 1.0, 4.0];
    let (di, dr) = (norm(sub(c, s)), norm(sub(r, s)));
    let axis = norm(cross(di, dr));
    let full = dot(di, dr).clamp(-1.0, 1.0).acos();
    PickFrame { s, axis, full, c, u, mv, side }
}

impl PickFrame {
    fn at(&self, p: V3, ang: f32) -> V3 {
        add(self.s, rot(sub(p, self.s), self.axis, ang / RAISED * self.full))
    }
}

fn draw_pick(tg: &mut Tgt, l: &Lights, tgt: V3, ang: f32, tier: u32, alpha: f32) {
    let pf = pick_frame(tgt);
    let PickFrame { s, c, u, mv, side, .. } = pf;
    let tf = |p: V3| pf.at(p, ang);
    let spike = SPIKE;

    // Handle: ash with a leather grip.
    let wood = Mat { alb: [0.42, 0.25, 0.12], spec: 0.15, shin: 12.0, metal: false, emit: [0.0; 3] };
    let leather = Mat { alb: [0.14, 0.07, 0.04], spec: 0.1, shin: 8.0, metal: false, emit: [0.0; 3] };
    let ring = |cen: V3, r: f32| -> Vec<V3> {
        (0..8)
            .map(|k| {
                let a = k as f32 / 8.0 * std::f32::consts::TAU;
                tf(add(cen, add(mul(mv, r * a.cos()), mul(side, r * a.sin()))))
            })
            .collect()
    };
    let len = dot(sub(c, s), u);
    let stops = [0.0, 0.18, 0.2, 0.45, 0.7, 1.0, 1.04];
    let rad = [0.13, 0.13, 0.11, 0.1, 0.095, 0.09, 0.09];
    let pts: Vec<V3> = stops.iter().map(|k| add(s, mul(u, len * k + 0.12 * (*k > 0.99) as u8 as f32))).collect();
    let rings: Vec<Vec<V3>> = pts.iter().zip(rad).map(|(p, r)| ring(*p, r)).collect();
    let cens: Vec<V3> = pts.iter().map(|p| tf(*p)).collect();
    tg.gouraud = true;
    tg.loft(&rings[0..2], &cens[0..2], true, &leather, l, alpha);
    tg.loft(&rings[2..], &cens[2..], true, &wood, l, alpha);
    tg.gouraud = false;

    // Head: a forged bar, rectangular in section. Forward a pointed
    // beak curving down toward the handle; back a flat adze blade, wide
    // across and thin, so it reads as a pick from any side.
    let metal = Mat { alb: head_metal(tier), spec: 1.4, shin: 48.0, metal: true, emit: [0.0; 3] };
    let back = 0.8;
    let n = 12;
    let mut hr = Vec::new();
    let mut hc = Vec::new();
    for i in 0..=n {
        let k = -back + (spike + back) * i as f32 / n as f32;
        let curve = if k > 0.0 { 0.28 * (k / spike).powi(2) } else { 0.14 * (k / back).powi(2) };
        let cen = add(add(c, mul(mv, k)), mul(u, -curve));
        let (tw, th) = if k >= 0.0 {
            let t = (1.0 - k / spike).max(0.0).powf(0.75);
            (0.15 * t + 0.012, 0.18 * t + 0.012)
        } else {
            let t = -k / back;
            (0.15 + 0.2 * t * t, 0.18 * (1.0 - 0.85 * t) + 0.012)
        };
        let corner = |a: f32, b: f32| tf(add(cen, add(mul(side, a * tw), mul(u, b * th))));
        hr.push(vec![corner(1.0, 1.0), corner(-1.0, 1.0), corner(-1.0, -1.0), corner(1.0, -1.0)]);
        hc.push(tf(cen));
    }
    tg.loft(&hr, &hc, false, &metal, l, alpha);
    // The eye: a block round the handle where the head seats.
    let eye = |k: f32| {
        let cen = add(c, mul(u, k));
        let corner = |a: f32, b: f32| tf(add(cen, add(mul(side, a * 0.17), mul(mv, b * 0.24))));
        vec![corner(1.0, 1.0), corner(-1.0, 1.0), corner(-1.0, -1.0), corner(1.0, -1.0)]
    };
    let ec = [tf(add(c, mul(u, -0.3))), tf(add(c, mul(u, 0.26)))];
    tg.loft(&[eye(-0.3), eye(0.26)], &ec, false, &metal, l, alpha);
}

/// A rough rock lump: an icosahedron with jittered radii.
fn draw_lump(tg: &mut Tgt, l: &Lights, at: V3, r: f32, spin: (V3, f32), seed: u32, m: &Mat) {
    let g = 1.618;
    let base = [
        [-1.0, g, 0.0], [1.0, g, 0.0], [-1.0, -g, 0.0], [1.0, -g, 0.0],
        [0.0, -1.0, g], [0.0, 1.0, g], [0.0, -1.0, -g], [0.0, 1.0, -g],
        [g, 0.0, -1.0], [g, 0.0, 1.0], [-g, 0.0, -1.0], [-g, 0.0, 1.0],
    ];
    let v: Vec<V3> = base
        .iter()
        .enumerate()
        .map(|(i, d)| {
            let k = r * (0.65 + 0.6 * hf(i as i32, 3, seed)) / 1.902;
            // Squashed a little: broken rock is flatter than round.
            let d = [d[0], d[1] * 0.75, d[2]];
            add(at, rot(mul(d, k), spin.0, spin.1))
        })
        .collect();
    for (a, b, c) in ICO_F {
        tg.flat([v[a], v[b], v[c]], m, l, 1.0);
    }
}

/// The nugget (round lumpy metal) or crystal (gem), spinning.
fn draw_nugget(tg: &mut Tgt, l: &Lights, at: V3, r: f32, spin: f32, gem: bool, col: V3, seed: u32) {
    let ax = norm([0.3, 1.0, 0.2]);
    if gem {
        let m = Mat { alb: col, spec: 2.2, shin: 90.0, metal: false, emit: mul(col, 0.55) };
        let k = 6;
        let top = add(at, rot([0.0, r * 1.5, 0.0], ax, spin * 0.3));
        let bot = add(at, rot([0.0, -r * 1.1, 0.0], ax, spin * 0.3));
        let ring: Vec<V3> = (0..k)
            .map(|i| {
                let a = i as f32 / k as f32 * std::f32::consts::TAU + spin;
                add(at, rot([r * a.cos(), 0.0, r * a.sin()], ax, spin * 0.3))
            })
            .collect();
        for i in 0..k {
            let j = (i + 1) % k;
            tg.flat([top, ring[i], ring[j]], &m, l, 1.0);
            tg.flat([bot, ring[j], ring[i]], &m, l, 1.0);
        }
    } else {
        let m = Mat { alb: col, spec: 1.8, shin: 40.0, metal: true, emit: mul(col, 0.06) };
        let lumpy = |d: V3| {
            let k = 0.8 + 0.18 * (3.1 * d[0] + 1.7 * d[1] + seed as f32).sin() + 0.12 * (5.3 * d[1] - 2.9 * d[2]).sin();
            add(at, rot(mul(d, r * k), ax, spin))
        };
        for t in icosphere() {
            let p = [lumpy(t[0]), lumpy(t[1]), lumpy(t[2])];
            let n = [rot(t[0], ax, spin), rot(t[1], ax, spin), rot(t[2], ax, spin)];
            tg.tri(p, n, &m, l, 1.0);
        }
    }
}

/// Unit sphere, icosahedron split once: 80 triangles.
fn icosphere() -> &'static [[V3; 3]] {
    static S: std::sync::OnceLock<Vec<[V3; 3]>> = std::sync::OnceLock::new();
    S.get_or_init(|| {
        let g = 1.618;
        let v = [
            [-1.0, g, 0.0], [1.0, g, 0.0], [-1.0, -g, 0.0], [1.0, -g, 0.0],
            [0.0, -1.0, g], [0.0, 1.0, g], [0.0, -1.0, -g], [0.0, 1.0, -g],
            [g, 0.0, -1.0], [g, 0.0, 1.0], [-g, 0.0, -1.0], [-g, 0.0, 1.0],
        ]
        .map(norm);
        let mut out = Vec::new();
        for (a, b, c) in ICO_F {
            let (a, b, c) = (v[a], v[b], v[c]);
            let (ab, bc, ca) = (norm(add(a, b)), norm(add(b, c)), norm(add(c, a)));
            out.extend([[a, ab, ca], [b, bc, ab], [c, ca, bc], [ab, bc, ca]]);
        }
        out
    })
}

const ICO_F: [(usize, usize, usize); 20] = [
    (0, 11, 5), (0, 5, 1), (0, 1, 7), (0, 7, 10), (0, 10, 11), (1, 5, 9), (5, 11, 4), (11, 10, 2), (10, 7, 6), (7, 1, 8),
    (3, 9, 4), (3, 4, 2), (3, 2, 6), (3, 6, 8), (3, 8, 9), (4, 9, 5), (2, 4, 11), (6, 2, 10), (8, 6, 7), (9, 8, 1),
];

/// Pits where chunks broke away, in order: face (x, y), radius and the
/// tick the blow that broke it was struck. Each sits by its blow.
fn craters(s: &Shape, blows: &[Blow]) -> Vec<(f32, f32, f32, u32)> {
    let mut out = Vec::new();
    for bl in blows {
        let tx = s.gx(bl.at);
        let ty = s.vy(tx);
        while (out.len() as u32) < bl.chunks {
            let k = out.len() as i32;
            let a = hf(k, 50, s.seed) * std::f32::consts::TAU;
            let d = 0.15 + 0.35 * hf(k, 51, s.seed);
            out.push((tx + a.cos() * d, ty + a.sin() * d * 0.6, 0.5 + 0.3 * hf(k, 52, s.seed), bl.tick));
        }
    }
    out
}

/// Crack polylines from one landed blow: (a, b) in face units and a
/// strength, deepened by `deep` (0..1).
fn cracks(s: &Shape, bl: &Blow, idx: usize, deep: f32) -> Vec<((f32, f32), (f32, f32), f32)> {
    let mut out = Vec::new();
    let x = s.gx(bl.at);
    let y = s.vy(x);
    let sd = s.seed ^ (idx as u32).wrapping_mul(0x9E37);
    let (arms, segs) = match bl.hit {
        Hit::Perfect => (5, 9),
        Hit::Good => (4, 7),
        Hit::Jar => (2, 2),
    };
    let segs = segs + (deep * 5.0) as i32;
    for a in 0..arms {
        let mut ang = a as f32 / arms as f32 * std::f32::consts::TAU + hf(a, 1, sd) * 1.2;
        let (mut px, mut py) = (x, y);
        for k in 0..segs {
            ang += (hf(a, k + 10, sd) - 0.5) * 1.1;
            let st = 0.17 * (0.7 + 0.6 * hf(a, k + 40, sd));
            let (nx, ny) = (px + ang.cos() * st, py + ang.sin() * st);
            let v = (1.0 - k as f32 / (segs as f32 + 1.0)).max(0.15);
            out.push(((px, py), (nx, ny), if bl.hit == Hit::Jar { 0.35 * v } else { v }));
            // A side branch now and then.
            if k > 1 && hf(a, k + 70, sd) > 0.72 {
                let ba = ang + (hf(a, k + 90, sd) - 0.5) * 2.4;
                let (bx, by) = (px + ba.cos() * st * 1.3, py + ba.sin() * st * 1.3);
                out.push(((px, py), (bx, by), v * 0.6));
            }
            px = nx;
            py = ny;
        }
    }
    out
}

/// Phase times of the last `draw`, ms (stills print them).
pub static PROF: Mutex<Vec<(&'static str, f32)>> = Mutex::new(Vec::new());
/// Milliseconds the last bake took.
pub static BAKE_MS: Mutex<f32> = Mutex::new(0.0);

fn lap(t0: &mut std::time::Instant, name: &'static str, v: &mut Vec<(&'static str, f32)>) {
    v.push((name, t0.elapsed().as_secs_f32() * 1000.0));
    *t0 = std::time::Instant::now();
}

/// What a baked layer depends on: the rock and the blows that landed.
#[derive(Clone, Copy, PartialEq, Debug)]
struct LayerKey {
    w: i32,
    h: i32,
    seed: u32,
    gem: bool,
    ore: (u8, u8, u8),
    landed: usize,
}

impl LayerKey {
    fn same_rock(&self, o: &LayerKey) -> bool {
        (self.w, self.h, self.seed, self.gem, self.ore) == (o.w, o.h, o.seed, o.gem, o.ore)
    }
}

/// The lit, damaged rock and back wall at full flicker, and its depth.
struct Layer {
    key: LayerKey,
    col: Vec<V3>,
    z: Vec<f32>,
}

#[derive(Clone)]
struct BakeJob {
    key: LayerKey,
    blows: Vec<Blow>,
}

impl BakeJob {
    fn of(sc: &Scene, w: i32, h: i32) -> Self {
        let blows: Vec<Blow> = sc.blows.iter().copied().filter(|b| sc.t >= b.tick + IMPACT_TICK).collect();
        let key = LayerKey { w, h, seed: sc.seed, gem: sc.gem, ore: sc.ore, landed: blows.len() };
        BakeJob { key, blows }
    }
}

struct Slot {
    layer: Option<Arc<Layer>>,
    busy: bool,
}

static SLOT: Mutex<Slot> = Mutex::new(Slot { layer: None, busy: false });

/// The layer for `job` if baked; else start baking it on a worker and
/// hand back the last layer of the same rock (or none, the first time).
fn layer_for(job: BakeJob) -> Option<Arc<Layer>> {
    let Ok(mut g) = SLOT.lock() else { return None };
    if let Some(l) = g.layer.as_ref().filter(|l| l.key == job.key) {
        return Some(l.clone());
    }
    let last = g.layer.as_ref().filter(|l| l.key.same_rock(&job.key)).cloned();
    if !g.busy {
        g.busy = true;
        bake_pool().spawn(move || {
            let l = Arc::new(bake(&job));
            if let Ok(mut g) = SLOT.lock() {
                g.layer = Some(l);
                g.busy = false;
            }
        });
    }
    last
}

/// Its own threads, so a bake never queues ahead of the frame's work
/// on the global pool.
fn bake_pool() -> &'static rayon::ThreadPool {
    static POOL: std::sync::OnceLock<rayon::ThreadPool> = std::sync::OnceLock::new();
    POOL.get_or_init(|| {
        let n = std::thread::available_parallelism().map_or(2, |n| n.get());
        rayon::ThreadPoolBuilder::new().num_threads((n / 2).max(1)).thread_name(|i| format!("mine-bake-{i}")).build().expect("bake pool")
    })
}

/// A worker is baking a layer.
#[cfg(test)]
pub fn baking() -> bool {
    SLOT.lock().map(|g| g.busy).unwrap_or(false)
}

/// Bake the layer for this scene now, on this thread (stills, tests).
#[cfg(test)]
pub fn settle(sc: &Scene, w: i32, h: i32) {
    let l = Arc::new(bake(&BakeJob::of(sc, w, h)));
    if let Ok(mut g) = SLOT.lock() {
        g.layer = Some(l);
    }
}

fn bake(job: &BakeJob) -> Layer {
    let t0 = std::time::Instant::now();
    let LayerKey { w, h, seed, gem, ore, .. } = job.key;
    let b = base(w, h, seed, gem);
    let ore = srgb(ore);
    let n = (w * h) as usize;
    let f = b.f;
    let (cx, cy) = (w as f32 * 0.5, h as f32 * 0.47);
    let du = Z0 / f;
    let lights = lights_at(1.0);
    let frac = job.blows.last().map_or(0.0, |b| b.frac);
    let pits = craters(&b.shape, &job.blows);
    let mut ck = vec![0.0f32; n];
    let to_px = |p: (f32, f32)| (cx + p.0 / du, cy - p.1 / du);
    let crack_w = (h as f32 / 150.0).max(1.4);
    let mut good_i = 0;
    for (i, bl) in job.blows.iter().enumerate() {
        if bl.hit != Hit::Jar {
            good_i += 1;
        }
        let deep = (frac - good_i as f32 * 0.1).clamp(0.0, 1.0);
        for (a, bb, v) in cracks(&b.shape, bl, i, deep) {
            stroke(&mut ck, w, h, to_px(a), to_px(bb), crack_w * (0.6 + 0.8 * v), v);
        }
    }
    // The vein shows wider as the face comes away.
    let wm = 1.0 + 0.8 * frac;
    let pit_at = |x: f32, y: f32| -> f32 {
        let mut k = 0.0f32;
        for &(px, py, r, _) in &pits {
            let r = r * (0.85 + 0.3 * vnoise(x * 3.0, y * 3.0, seed ^ 0x77));
            let d = ((x - px).powi(2) + (y - py).powi(2)).sqrt() / r;
            k = k.max(smooth(1.0, 0.65, d) * (1.0 - 0.4 * d * d));
        }
        k
    };

    // Pass 1: the damaged relief and per-pixel material.
    let mut hf_ = vec![0.0f32; n];
    let mut ore_k = vec![0.0f32; n];
    let mut pit = vec![0.0f32; n];
    hf_.par_chunks_mut(w as usize)
        .zip(ore_k.par_chunks_mut(w as usize))
        .zip(pit.par_chunks_mut(w as usize))
        .enumerate()
        .for_each(|(py, ((row, ok), pk))| {
            for px in 0..w as usize {
                let i = py * w as usize + px;
                let p = &b.px[i];
                let mut hh = p.h;
                if p.mat == 2 {
                    let x = (px as f32 + 0.5 - cx) * du;
                    let y = -(py as f32 + 0.5 - cy) * du;
                    let k = if pits.is_empty() { 0.0 } else { pit_at(x, y) };
                    pk[px] = k;
                    hh -= 0.8 * k;
                    let wv = wm + 0.9 * k;
                    let thr = wv * (0.25 + 0.9 * p.nug);
                    let o = smooth(thr + 0.1, thr - 0.1, p.dv) * smooth(0.0, 0.15, p.nug);
                    if o > 0.0 {
                        let bump = if gem { 0.3 * p.nug } else { 0.09 * (p.nug * (2.0 - p.nug)).sqrt() };
                        hh += o * bump;
                    }
                    ok[px] = o;
                    hh -= 0.22 * ck[i];
                    hh *= p.cov;
                }
                row[px] = hh;
            }
        });

    // Pass 2: normals off the relief, lit.
    let mut col = vec![[0.0f32; 3]; n];
    let mut zb = vec![f32::MAX; n];
    col.par_chunks_mut(w as usize)
        .zip(zb.par_chunks_mut(w as usize))
        .enumerate()
        .for_each(|(py, (crow, zrow))| {
            for px in 0..w as usize {
                let j = py * w as usize + px;
                let p = &b.px[j];
                let crk = ck[j];
                let pk = pit[j];
                let calm = p.mat != 2 || (p.cov >= 1.0 && pk == 0.0 && crk == 0.0 && p.dv > 1.9 * wm);
                if calm {
                    crow[px] = b.lit[j];
                    zrow[px] = if p.mat == 2 { Z0 - hf_[j] } else { p.z };
                    continue;
                }
                let hl = hf_[py * w as usize + px.saturating_sub(1)];
                let hr = hf_[py * w as usize + (px + 1).min(w as usize - 1)];
                let hu = hf_[py.saturating_sub(1) * w as usize + px];
                let hd = hf_[(py + 1).min(h as usize - 1) * w as usize + px];
                let x = (px as f32 + 0.5 - cx) * du;
                let y = -(py as f32 + 0.5 - cy) * du;
                let hh = hf_[j];
                let z = Z0 - hh;
                let pp = [x * z / Z0, y * z / Z0, z];
                let nn = norm([-(hr - hl) / (2.0 * du), (hd - hu) / (2.0 * du), -1.0]);
                let k = ore_k[j];
                // Fresh break in a pit: paler, warmer stone.
                let mut alb = lerp(p.alb, had(add(p.alb, [0.08, 0.065, 0.05]), [1.3, 1.2, 1.1]), smooth(0.0, 0.3, pk));
                // Quartz matrix round the vein.
                let mx = smooth(1.9 * wm, 1.2 * wm, p.dv) * (1.0 - k);
                alb = lerp(alb, add([0.30, 0.29, 0.27], mul(ore, 0.15)), mx * 0.7);
                let mut m = Mat { alb, spec: 0.08 + 0.25 * mx, shin: 14.0, metal: false, emit: [0.0; 3] };
                if k > 0.0 {
                    let oc = mul(ore, 0.5 + 0.35 * p.nv);
                    m.alb = lerp(m.alb, oc, k);
                    m.spec += (if gem { 1.6 } else { 1.3 } - m.spec) * k;
                    m.shin = if gem { 70.0 } else { 30.0 };
                    m.metal = !gem;
                    m.emit = mul(ore, k * if gem { 0.22 } else { 0.025 });
                }
                let mut c = shade(&lights, pp, nn, &m);
                if crk > 0.0 {
                    // Cracks: dark, but near ore light leaks out.
                    let leak = mul(ore, crk * (if gem { 0.5 } else { 0.12 }) * (1.0 - p.dv / 3.0).max(0.0));
                    c = add(mul(c, 1.0 - 0.85 * crk), leak);
                }
                c = mul(c, 1.0 - 0.4 * p.seam);
                if p.cov < 1.0 {
                    let wall = bg(&lights, x, y, p);
                    c = lerp(wall, c, p.cov);
                }
                crow[px] = c;
                zrow[px] = if p.cov > 0.5 { z } else { p.z };
            }
        });
    if let Ok(mut g) = BAKE_MS.lock() {
        *g = t0.elapsed().as_secs_f32() * 1000.0;
    }
    Layer { key: job.key, col, z: zb }
}

thread_local! {
    /// The composite's HDR and depth buffers, kept between frames.
    static COMP: std::cell::RefCell<(Vec<V3>, Vec<f32>)> = const { std::cell::RefCell::new((Vec::new(), Vec::new())) };
}

/// Brighten what a point light at `lp` would reach: the baked colour
/// scaled up by the light's falloff, within the radius where it shows.
#[allow(clippy::too_many_arguments)]
fn relight(col: &mut [V3], z: &[f32], w: i32, h: i32, cx: f32, cy: f32, f: f32, lp: V3, lc: V3, k: f32) {
    if lp[2] < 0.5 {
        return;
    }
    let reach = ((1.0 / 0.04 - 1.0) / k).sqrt();
    let rp = reach / lp[2] * f;
    let (sx, sy) = (cx + f * lp[0] / lp[2], cy - f * lp[1] / lp[2]);
    let (x0, x1) = ((sx - rp).max(0.0) as i32, (sx + rp).min(w as f32 - 1.0) as i32);
    let (y0, y1) = ((sy - rp).max(0.0) as i32, (sy + rp).min(h as f32 - 1.0) as i32);
    if x1 < x0 || y1 < y0 {
        return;
    }
    let wu = w as usize;
    let rows = &mut col[y0 as usize * wu..(y1 as usize + 1) * wu];
    rows.par_chunks_mut(wu).enumerate().for_each(|(r, cr)| {
        let py = y0 + r as i32;
        for px in x0..=x1 {
            let i = (py * w + px) as usize;
            let zz = z[i].min(ZB);
            let p = [(px as f32 + 0.5 - cx) / f * zz, -(py as f32 + 0.5 - cy) / f * zz, zz];
            let d = sub(p, lp);
            let att = 1.0 / (1.0 + dot(d, d) * k);
            if att > 0.04 {
                let c = &mut cr[px as usize];
                *c = add(*c, mul(had(*c, lc), att));
            }
        }
    });
}

/// Paint the scene into `out` (RGBA, `w` x `h`).
pub fn draw(sc: &Scene, w: i32, h: i32, out: &mut [u8]) {
    if w < 8 || h < 8 {
        return;
    }
    let mut t0 = std::time::Instant::now();
    let mut prof = Vec::new();
    let layer = layer_for(BakeJob::of(sc, w, h));
    let (shape, f) = frame(w, h, sc.seed);
    lap(&mut t0, "layer", &mut prof);
    let n = (w * h) as usize;
    let t = sc.t as f32;
    let ore = srgb(sc.ore);
    let (cx0, cy0) = (w as f32 * 0.5, h as f32 * 0.47);
    let last = sc.blows.last();
    let since = last.map(|bl| sc.t - bl.tick);

    // Camera shake after an impact.
    let (shx, shy) = match (last, since) {
        (Some(bl), Some(s)) if (IMPACT_TICK..IMPACT_TICK + 6).contains(&s) => {
            let k = (1.0 - (s - IMPACT_TICK) as f32 / 6.0).powi(2);
            let amp = match bl.hit {
                Hit::Jar => 0.016,
                Hit::Good => 0.007,
                Hit::Perfect => 0.012,
            } * h as f32
                * k;
            ((t * 2.7).sin() * amp, (t * 3.9).cos() * amp)
        }
        _ => (0.0, 0.0),
    };
    let (cx, cy) = (cx0 + shx, cy0 + shy);
    let (ox, oy) = (shx.round() as i32, shy.round() as i32);

    // Lights: the lantern low and left, a cold rim from behind, the
    // impact flash and the freed nugget's glow.
    let flick = 0.9 + 0.05 * (t * 0.9).sin() + 0.04 * (t * 2.3 + 1.0).sin() + 0.02 * (t * 5.1).sin();
    let flash = match (last, since) {
        (Some(bl), Some(s)) if (IMPACT_TICK..IMPACT_TICK + 5).contains(&s) => {
            let k = 1.0 - (s - IMPACT_TICK) as f32 / 5.0;
            let tp = target(&shape, bl.at);
            let c = match bl.hit {
                Hit::Perfect => add([3.0, 2.4, 1.4], mul(ore, 4.0)),
                Hit::Good => [3.2, 2.0, 0.9],
                Hit::Jar => [1.6, 1.6, 1.8],
            };
            Some((sub(tp, [0.0, 0.0, 0.6]), mul(c, k * k)))
        }
        _ => None,
    };
    let td = sc.done_at.map(|d| (sc.t.saturating_sub(d)) as f32);
    let nug_at = sc.done_at.map(|_| {
        let from = last.map_or(target(&shape, 0.5), |bl| target(&shape, bl.at));
        let hover = [0.0, 0.9, 5.6];
        let k = smooth(0.0, 12.0, td.unwrap_or(0.0));
        let arc = 2.2 * (k * std::f32::consts::PI).sin();
        let bob = 0.06 * (t * 0.3).sin() * k;
        add(lerp(from, hover, k), [0.0, arc + bob, 0.0])
    });
    let glow = nug_at.map(|p| (p, mul(add(ore, [0.2; 3]), 0.8)));
    // Flicker scales the whole image in the tonemap.
    let lights = Lights { flash, glow, ..lights_at(1.0) };
    let pulse = 0.6 + 0.4 * (t * 0.45).sin();
    let gem = sc.gem;

    COMP.with(|cell| {
        let mut bufs = cell.borrow_mut();
        let (col, zb) = &mut *bufs;
        col.resize(n, [0.0; 3]);
        zb.resize(n, f32::MAX);
        // The baked rock, shaken; black until it lands.
        match &layer {
            Some(l) => {
                col.par_chunks_mut(w as usize).zip(zb.par_chunks_mut(w as usize)).enumerate().for_each(|(py, (cr, zr))| {
                    // Plain row copies; flicker is applied in the tonemap.
                    let sy = (py as i32 - oy).clamp(0, h - 1) as usize;
                    let wu = w as usize;
                    let (sc_, sz) = (&l.col[sy * wu..][..wu], &l.z[sy * wu..][..wu]);
                    let o = ox.clamp(-(w - 1), w - 1);
                    let k = o.unsigned_abs() as usize;
                    if o >= 0 {
                        cr[k..].copy_from_slice(&sc_[..wu - k]);
                        zr[k..].copy_from_slice(&sz[..wu - k]);
                        cr[..k].fill(sc_[0]);
                        zr[..k].fill(sz[0]);
                    } else {
                        cr[..wu - k].copy_from_slice(&sc_[k..]);
                        zr[..wu - k].copy_from_slice(&sz[k..]);
                        cr[wu - k..].fill(sc_[wu - 1]);
                        zr[wu - k..].fill(sz[wu - 1]);
                    }
                });
            }
            None => {
                col.iter_mut().for_each(|c| *c = [0.004, 0.004, 0.006]);
                zb.iter_mut().for_each(|z| *z = f32::MAX);
            }
        }
        lap(&mut t0, "composite", &mut prof);
        if let Some((fp, fc)) = flash {
            relight(col, zb, w, h, cx, cy, f, fp, mul(fc, 0.35), 0.9);
        }
        if let Some((gp, gc)) = glow {
            relight(col, zb, w, h, cx, cy, f, gp, mul(gc, 0.6), 1.2);
        }
        lap(&mut t0, "relight", &mut prof);
        let mut tg = Tgt { w, h, col: &mut col[..], z: &mut zb[..], cx, cy, f, gouraud: false };

        // The weak point glows on the vein.
        if sc.done_at.is_none() && layer.is_some() {
            let (wx, wy) = tg.proj(target(&shape, sc.crack));
            tg.glow(wx, wy, h as f32 * 0.022 * (0.9 + 0.3 * pulse), mul(add(mul(ore, 1.3), [0.4, 0.25, 0.1]), 0.55 * pulse));
        }

        // Rubble: chunks breaking away, then lying on the floor.
        let rock = Mat { alb: [0.2, 0.175, 0.15], spec: 0.2, shin: 10.0, metal: false, emit: [0.0; 3] };
        let landed: Vec<Blow> = sc.blows.iter().copied().filter(|b| sc.t >= b.tick + IMPACT_TICK).collect();
        for (i, c) in craters(&shape, &landed).iter().enumerate() {
            let s = (sc.t.saturating_sub(c.3 + IMPACT_TICK)) as f32 / 20.0;
            let (hh, _, _) = height(&shape, c.0, c.1);
            let p0 = face3(c.0, c.1, hh);
            let v = [(hf(i as i32, 1, sc.seed) - 0.5) * 2.0, 1.2, -1.8 - hf(i as i32, 2, sc.seed)];
            let tt = s.min(0.9);
            let mut p = add(p0, add(mul(v, tt), [0.0, -0.5 * 11.0 * tt * tt, 0.0]));
            p[1] = p[1].max(FLOOR + 0.25);
            let spin = (norm([hf(i as i32, 4, sc.seed), 1.0, 0.3]), tt * 6.0 + i as f32);
            let m = Mat { alb: had(rock.alb, [1.0 + 0.2 * hf(i as i32, 6, sc.seed); 3]), ..rock };
            draw_lump(&mut tg, &lights, p, 0.24, spin, sc.seed ^ i as u32, &m);
            // A sliver of ore in the broken piece.
            draw_lump(&mut tg, &lights, add(p, [0.12, 0.12, -0.2]), 0.1, spin, sc.seed ^ 77 ^ i as u32, &Mat { alb: ore, spec: 1.0, shin: 30.0, metal: !gem, emit: mul(ore, 0.05) });
        }

        // Chips from every recent blow.
        for (bi, bl) in sc.blows.iter().enumerate() {
            let s = sc.t as f32 - bl.tick as f32 - IMPACT_TICK as f32;
            if !(0.0..30.0).contains(&s) {
                continue;
            }
            let tp = target(&shape, bl.at);
            let k = match bl.hit {
                Hit::Perfect => 9,
                Hit::Good => 6,
                Hit::Jar => 3,
            };
            let tt = (s + 0.5) / 20.0;
            for c in 0..k {
                let r = |q: i32| hf(bi as i32 * 31 + c, q, sc.seed ^ 0xC41);
                let v = [(r(1) - 0.5) * 5.0, 1.5 + r(2) * 3.5, -1.5 - r(3) * 3.0];
                let mut p = add(tp, add(mul(v, tt), [0.0, -0.5 * 14.0 * tt * tt, 0.0]));
                p[1] = p[1].max(FLOOR + 0.05);
                let ax = norm([r(4) - 0.5, r(5) - 0.5, 0.5]);
                let m = if r(6) > 0.7 { Mat { alb: ore, spec: 1.0, shin: 30.0, metal: !gem, emit: [0.0; 3] } } else { rock };
                draw_lump(&mut tg, &lights, p, 0.03 + 0.05 * r(7), (ax, tt * 14.0), sc.seed ^ c as u32, &m);
            }
        }
        lap(&mut t0, "rubble", &mut prof);

        // The pickaxe: tracks the marker while raised, falls with a ghost.
        if sc.done_at.is_none_or(|d| sc.t < d + 8) {
            let (aim, hit) = match (last, since) {
                (Some(bl), Some(s)) if s < SWING_TICKS => (bl.at, Some(bl.hit)),
                _ => (sc.marker, None),
            };
            let sw = since.filter(|s| *s < SWING_TICKS).map(|s| s as f32);
            let tp = target(&shape, aim);
            let ang = swing_angle(sw, hit, t);
            if let Some(s) = sw.filter(|s| *s <= IMPACT_TICK as f32) {
                let a0 = swing_angle(Some(s - 0.5), hit, t);
                draw_pick(&mut tg, &lights, tp, a0, sc.pick_tier, 0.3);
            }
            draw_pick(&mut tg, &lights, tp, ang, sc.pick_tier, 1.0);
        }
        lap(&mut t0, "pick", &mut prof);

        // The freed nugget, with any bonus ore or gem.
        if let (Some(p), Some(d)) = (nug_at, td) {
            let spin = t * 0.22;
            let gl = smooth(0.0, 10.0, d);
            let (sx, sy) = tg.proj(p);
            tg.glow(sx, sy, h as f32 * 0.09 * gl, mul(add(ore, [0.15; 3]), 0.3 * gl));
            // Rays turning slowly behind it.
            for r in 0..10 {
                let a = r as f32 / 10.0 * std::f32::consts::TAU + t * 0.03;
                let len = h as f32 * (0.12 + 0.07 * hf(r, 1, sc.seed)) * gl;
                tg.line((sx, sy), (sx + a.cos() * len, sy + a.sin() * len), h as f32 * 0.006, mul(add(ore, [0.2; 3]), 0.25 * gl), [0.0; 3]);
            }
            draw_nugget(&mut tg, &lights, p, 0.42, spin, gem, ore, sc.seed);
            if sc.bonus_ore {
                draw_nugget(&mut tg, &lights, add(p, [-0.85, -0.3, 0.3]), 0.28, spin + 1.0, gem, ore, sc.seed ^ 5);
            }
            if let Some(g) = sc.bonus_gem {
                let gc = srgb(g);
                let q = add(p, [0.85, -0.25, 0.2]);
                draw_nugget(&mut tg, &lights, q, 0.24, -spin, true, gc, sc.seed ^ 9);
                let (gx, gy) = tg.proj(q);
                tg.glow(gx, gy, h as f32 * 0.05 * gl, mul(gc, 0.5 * gl));
            }
            // Sparkles round it.
            for s in 0..8 {
                let ph = (t * 0.2 + s as f32 * 0.8) % 1.0;
                let a = hf(s, 2, sc.seed) * std::f32::consts::TAU;
                let rr = h as f32 * (0.06 + 0.1 * hf(s, 3, sc.seed));
                let (qx, qy) = (sx + a.cos() * rr, sy + a.sin() * rr);
                let k = (ph * std::f32::consts::PI).sin() * gl;
                let arm = h as f32 * 0.02 * k;
                tg.line((qx - arm, qy), (qx + arm, qy), 1.2, mul([1.6, 1.5, 1.2], k), mul([1.6, 1.5, 1.2], k));
                tg.line((qx, qy - arm), (qx, qy + arm), 1.2, mul([1.6, 1.5, 1.2], k), mul([1.6, 1.5, 1.2], k));
            }
        }
        lap(&mut t0, "nugget", &mut prof);

        // Sparks and dust from recent blows.
        for (bi, bl) in sc.blows.iter().enumerate() {
            let s = sc.t as f32 - bl.tick as f32 - IMPACT_TICK as f32;
            if !(0.0..14.0).contains(&s) {
                continue;
            }
            let tp = target(&shape, bl.at);
            let (k, hot) = match bl.hit {
                Hit::Perfect => (26, add([2.4, 1.8, 0.9], mul(ore, 2.5))),
                Hit::Good => (16, [3.0, 1.7, 0.6]),
                Hit::Jar => (10, [2.2, 2.1, 2.4]),
            };
            let tt = (s + 0.5) / 20.0;
            for c in 0..k {
                let r = |q: i32| hf(bi as i32 * 61 + c, q, sc.seed ^ 0x5A);
                let life = 0.25 + 0.5 * r(9);
                if tt > life {
                    continue;
                }
                let sp = 4.0 + 7.0 * r(1);
                let dir = norm([(r(2) - 0.5) * 2.0, r(3) * 1.4 - 0.2, -0.4 - r(4)]);
                let pos = |q: f32| add(tp, add(mul(dir, sp * q), [0.0, -4.9 * q * q, 0.0]));
                let (a, bb) = (tg.proj(pos(tt)), tg.proj(pos((tt - 0.035).max(0.0))));
                let fade = 1.0 - tt / life;
                tg.line(a, bb, 1.3 + h as f32 / 400.0, mul(hot, fade * 1.4), mul(hot, fade * 0.2));
            }
            let (sx, sy) = tg.proj(tp);
            let fl = (1.0 - s / 6.0).max(0.0);
            tg.glow(sx, sy, h as f32 * 0.05, mul(hot, 0.5 * fl * fl));
            if bl.hit != Hit::Jar {
                // Dust puffs drifting out.
                for d in 0..3 {
                    let r = |q: i32| hf(bi as i32 * 17 + d, q, sc.seed ^ 0xD0);
                    let pp = add(tp, [(r(1) - 0.5) * 1.5 * tt * 3.0, 0.6 * tt, -0.8 * tt]);
                    let (dx, dy) = tg.proj(pp);
                    let a = (1.0 - s / 14.0).max(0.0) * 0.05;
                    tg.glow(dx, dy, h as f32 * (0.025 + 0.03 * tt * 3.0), mul([0.9, 0.75, 0.6], a));
                }
            }
        }
        lap(&mut t0, "sparks", &mut prof);

        // Strike gauge across the bottom, lined up with the face.
        if sc.done_at.is_none() {
            gauge(&mut tg, sc, &shape, ore, pulse);
        }
        lap(&mut t0, "gauge", &mut prof);

        // Vignette and tonemap.
        let lut = tone_lut();
        let col = &*col;
        // Vignette 1 - 0.45 (0.6 vx^2 + vy^2) splits into a column term and a row term.
        let vcol: Vec<f32> = (0..w)
            .map(|px| {
                let vx = (px as f32 / w as f32 - 0.5) * 2.0;
                0.45 * 0.6 * vx * vx
            })
            .collect();
        let wu = w as usize;
        let gain = 1.8 * 256.0 * flick;
        out.par_chunks_mut(wu * 4).zip(col.par_chunks(wu)).enumerate().for_each(|(py, (row, cr))| {
            let vy = (py as f32 / h as f32 - 0.5) * 2.0;
            let base = 1.0 - 0.45 * vy * vy;
            for ((o, c), vc) in row.chunks_exact_mut(4).zip(cr).zip(&vcol) {
                let vg = (base - vc).max(0.0) * gain;
                let q = |v: f32| lut[((v * vg).max(0.0) as usize).min(4095)];
                o.copy_from_slice(&[q(c[0]), q(c[1]), q(c[2]), 255]);
            }
        });
        lap(&mut t0, "tone", &mut prof);
    });
    if let Ok(mut g) = PROF.lock() {
        *g = prof;
    }
}

/// Back wall or floor, lit.
fn bg(l: &Lights, x: f32, y: f32, p: &Px) -> V3 {
    let z = p.z;
    let pp = [x * z / Z0, y * z / Z0, z];
    let n = if p.mat == 1 { norm([0.0, 1.0, -0.15 - p.h]) } else { norm([(p.h - 0.6) * 0.5, 0.15, -1.0]) };
    let m = Mat { alb: p.alb, spec: 0.05, shin: 8.0, metal: false, emit: [0.0; 3] };
    let mut c = shade(l, pp, n, &m);
    if p.mat == 1 {
        // Contact shadow under the boulder.
        let k = smooth(1.2, 0.0, (z - Z0).abs()) * smooth(3.0, 0.5, x.abs() * z / Z0 / 1.5);
        c = mul(c, 1.0 - 0.6 * k);
    }
    mul(c, fog(z))
}

/// Darkness swallowing the far cave.
fn fog(z: f32) -> f32 {
    (-(z - 7.0).max(0.0) * 0.2).exp()
}

fn gauge(tg: &mut Tgt, sc: &Scene, shape: &Shape, ore: V3, pulse: f32) {
    let h = tg.h as f32;
    let y = h * 0.935;
    let th = (h * 0.022).max(3.0);
    let gx = |m: f32| tg.cx + shape.gx(m) / Z0 * tg.f;
    let (x0, x1) = (gx(0.0), gx(1.0));
    let (w0, w1) = (gx(sc.crack - sc.window), gx(sc.crack + sc.window));
    let (c0, c1) = (gx(sc.crack - sc.core), gx(sc.crack + sc.core));
    let mx = gx(sc.marker);
    let swinging = sc.blows.last().is_some_and(|bl| sc.t - bl.tick < SWING_TICKS);
    let yi0 = (y - th).floor().max(0.0) as i32;
    let yi1 = (y + th).ceil().min(h - 1.0) as i32;
    for py in yi0..=yi1 {
        let fy = py as f32 + 0.5;
        let dy = ((fy - y).abs() / th).min(1.0);
        for px in (x0 - th).floor().max(0.0) as i32..=((x1 + th).ceil() as i32).min(tg.w - 1) {
            let fx = px as f32 + 0.5;
            // Rounded-end capsule.
            let ex = if fx < x0 { (x0 - fx) / th } else if fx > x1 { (fx - x1) / th } else { 0.0 };
            let d = (ex * ex + dy * dy).sqrt();
            if d > 1.0 {
                continue;
            }
            let edge = smooth(1.0, 0.8, d);
            let i = (py * tg.w + px) as usize;
            let trough = mul([0.015, 0.014, 0.02], 1.0);
            let mut c = lerp(tg.col[i], trough, 0.85 * edge);
            if d > 0.78 {
                c = add(c, mul([0.18, 0.16, 0.12], edge * (1.0 - (d - 0.89).abs() / 0.11).max(0.0)));
            }
            if fx >= w0 && fx <= w1 && d < 0.75 {
                let k = 1.0 - ((fx - (w0 + w1) * 0.5).abs() / ((w1 - w0) * 0.5)).powi(4);
                c = add(c, mul(add(mul(ore, 1.4), [0.12, 0.08, 0.03]), k * (0.55 + 0.35 * pulse)));
            }
            if fx >= c0 && fx <= c1 && d < 0.75 {
                c = add(c, [1.1, 0.95, 0.6]);
            }
            tg.col[i] = c;
        }
    }
    let mk = if swinging { [0.6, 0.55, 0.5] } else { [2.4, 2.2, 1.8] };
    tg.line((mx, y - th * 1.9), (mx, y + th * 1.9), (h / 160.0).max(1.6), mk, mk);
    tg.glow(mx, y, th * 1.2, mul(mk, 0.25));
}

fn tone_lut() -> &'static [u8; 4096] {
    static L: std::sync::OnceLock<[u8; 4096]> = std::sync::OnceLock::new();
    L.get_or_init(|| {
        let mut l = [0u8; 4096];
        for (i, v) in l.iter_mut().enumerate() {
            let x = i as f32 / 256.0;
            // Filmic-ish shoulder, then display gamma.
            let y = x * (1.0 + x / 9.0) / (1.0 + x);
            *v = (y.clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0 + 0.5) as u8;
        }
        l
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scene() -> Scene {
        Scene {
            seed: 7,
            ore: (220, 130, 90),
            gem: false,
            pick_tier: 1,
            t: 40,
            marker: 0.3,
            crack: 0.6,
            window: 0.08,
            core: 0.024,
            blows: vec![Blow { hit: Hit::Good, at: 0.4, tick: 30, chunks: 2, frac: 0.4 }],
            done_at: None,
            bonus_gem: None,
            bonus_ore: false,
        }
    }

    #[test]
    fn mine_art_paints_something_lit() {
        let (w, h) = (160, 120);
        let mut px = vec![0u8; (w * h * 4) as usize];
        settle(&scene(), w, h);
        draw(&scene(), w, h, &mut px);
        let lit = px.chunks(4).filter(|p| p[0] as u32 + p[1] as u32 + p[2] as u32 > 120).count();
        assert!(lit > 200, "{lit}");
        assert!(px.chunks(4).all(|p| p[3] == 255));
    }

    #[test]
    fn mine_art_pick_head_is_on_screen() {
        let (w, h) = (750.0f32, 672.0f32);
        let (shape, f) = frame(750, 672, 7);
        for m in [0.0, 0.5, 1.0] {
            let tgt = target(&shape, m);
            let pf = pick_frame(tgt);
            for ang in [0.0, 0.6, 1.05] {
                let p = pf.at(pf.c, ang);
                let (x, y) = (w * 0.5 + f * p[0] / p[2], h * 0.47 - f * p[1] / p[2]);
                println!("m {m} ang {ang}: head {p:?} -> ({x:.0}, {y:.0})");
                // Fully raised it may leave over the top edge.
                let top = if ang > 1.0 { -0.25 * h } else { 0.0 };
                assert!(p[2] > 0.5 && (0.0..w).contains(&x) && (top..h).contains(&y), "m {m} ang {ang}: {p:?} ({x}, {y})");
            }
        }
    }

    #[test]
    fn mine_art_key_moves_with_the_marker() {
        let a = scene();
        let mut b = scene();
        b.marker = 0.31;
        assert_ne!(a.key(), b.key());
    }
}
