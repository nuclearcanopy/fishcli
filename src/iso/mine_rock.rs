//! Natural cave rock and ore for the Mines: see docs/context/mine-rock.md.
//!
//! Wall cells are not boxes. Every tile corner gets one shared position
//! (pulled in at a convex corner, filleted out at a concave one, then
//! jittered) and one shared crown height, so a run of wall cells is one
//! continuous rock mass with an irregular outline. Exposed faces are a
//! small vertex grid (flared foot, bulge, recessed lip) shaded in strata
//! that fade to black with height: the ceiling is implied, never drawn.

use super::{boulder, facet, fbm, h2, jit, r01, Cam, Light, Mesh, V3, TAU, TOCAM};
use crate::world::{Dimension, Tile};
use std::sync::{Mutex, RwLock};
use std::time::Instant;

/// Cave floor height (`tile_look(CaveFloor)`).
const FLOOR: f32 = 0.52;
/// Beyond this many tiles from the player faces drop to half the rows.
const LOD_FAR: f32 = 20.0;
/// Height a front wall keeps over the sight line to the floor behind it.
const FRONT: f32 = 0.55;
/// How far behind a wall (cells each way) open ground pulls it down.
const BEHIND: i32 = 6;

pub(super) fn is_rock(t: Tile) -> bool {
    matches!(t, Tile::CaveWall | Tile::OreRock | Tile::Stalactite)
}

/// Everything a builder needs from the frame.
pub(super) struct Env<'a> {
    pub cam: &'a Cam,
    pub shade: &'a dyn Fn(V3, [f32; 3], f32) -> [f32; 3],
    pub ground: &'a dyn Fn(f32, f32) -> f32,
    /// Tile at a local cell.
    pub tile: &'a dyn Fn(i32, i32) -> Tile,
    /// Player tile: local + org = world.
    pub org: (i32, i32),
    pub seed: u32,
    pub dim: Dimension,
    /// Animation ticks (20 a second).
    pub phase: f64,
    pub occ: f32,
}

fn add(a: V3, b: V3) -> V3 {
    V3::new(a.x + b.x, a.y + b.y, a.z + b.z)
}
fn mul(a: V3, k: f32) -> V3 {
    V3::new(a.x * k, a.y * k, a.z * k)
}
fn lerp(a: V3, b: V3, t: f32) -> V3 {
    add(a, mul(b.sub(a), t))
}
fn cmul(c: [f32; 3], k: f32) -> [f32; 3] {
    [c[0] * k, c[1] * k, c[2] * k]
}
fn cmix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}
fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

// ---- vein state, fed by the app ----------------------------------------

/// Mined veins: (dim, x, y, charges used, ready-at unix secs).
static VEINS: RwLock<Vec<(Dimension, i32, i32, u8, u64)>> = RwLock::new(Vec::new());
/// Recent pick strikes: (dim, x, y, when).
static HITS: Mutex<Vec<(Dimension, i32, i32, Instant)>> = Mutex::new(Vec::new());
/// How long a strike's chips and sparks fly, seconds.
const HIT_LIFE: f32 = 0.7;

/// Replace the vein table the renderer reads (call after a mine or a load).
pub fn set_veins(v: impl Iterator<Item = (Dimension, i32, i32, u8, u64)>) {
    if let Ok(mut w) = VEINS.write() {
        w.clear();
        w.extend(v);
    }
}

/// A pick strike on the vein at world (x, y): chips and sparks fly.
pub fn strike(dim: Dimension, x: i32, y: i32) {
    if let Ok(mut h) = HITS.lock() {
        h.retain(|e| e.3.elapsed().as_secs_f32() < HIT_LIFE);
        h.push((dim, x, y, Instant::now()));
    }
}

/// Charges left at a vein, 0..=3; 0 while it rests.
fn charges_left(dim: Dimension, x: i32, y: i32) -> u8 {
    let max = crate::mining::MAX_CHARGES;
    let Ok(v) = VEINS.read() else { return max };
    match v.iter().find(|e| e.0 == dim && e.1 == x && e.2 == y) {
        None => max,
        Some(&(_, _, _, used, ready)) => {
            if used >= max {
                if crate::mining::now_secs() >= ready { max } else { 0 }
            } else {
                max - used
            }
        }
    }
}

// ---- ore looks ---------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum Habit {
    /// Metal: nuggets along a seam.
    Metal,
    /// Matte nodules (turquoise).
    Nodule,
    /// Translucent prisms.
    Crystal,
}

struct OreLook {
    habit: Habit,
    /// Body colour.
    body: [f32; 3],
    /// Second colour: patina, rust, a paler core.
    alt: [f32; 3],
    /// Emissive colour, what the halo and the light are.
    glow: [f32; 3],
    /// 0..1 strength of the glow, by value.
    power: f32,
}

fn ore_look(o: &crate::mining::OreDef) -> OreLook {
    let power = (0.35 + o.value as f32 / 500.0 * 0.65).min(1.0);
    let (habit, body, alt, glow) = match o.name {
        "copper" => (Habit::Metal, [0.78, 0.42, 0.22], [0.24, 0.62, 0.48], [1.0, 0.56, 0.30]),
        "iron" => (Habit::Metal, [0.50, 0.30, 0.22], [0.62, 0.26, 0.10], [0.95, 0.46, 0.26]),
        "silver" => (Habit::Metal, [0.84, 0.88, 0.94], [0.60, 0.64, 0.72], [0.80, 0.90, 1.0]),
        "gold" => (Habit::Metal, [1.0, 0.80, 0.26], [0.82, 0.58, 0.14], [1.0, 0.84, 0.36]),
        "turquoise" => (Habit::Nodule, [0.30, 0.76, 0.66], [0.18, 0.50, 0.46], [0.40, 0.95, 0.82]),
        _ => {
            let c = match o.color {
                ratatui::style::Color::Rgb(r, g, b) => [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0],
                _ => [0.8, 0.8, 0.9],
            };
            (Habit::Crystal, c, cmix(c, [1.0, 1.0, 1.0], 0.5), c)
        }
    };
    OreLook { habit, body, alt, glow, power }
}

/// Emissive colour and reach of a vein, for the lights pass.
pub(super) fn ore_emission(o: &crate::mining::OreDef) -> ([f32; 3], f32) {
    let l = ore_look(o);
    (cmul(l.glow, 0.55 + 0.45 * l.power), 1.4 + 1.2 * l.power)
}

// ---- the rock mass -----------------------------------------------------

#[derive(Clone, Copy)]
struct Corner {
    /// Local plan position.
    x: f32,
    z: f32,
    /// Crown height.
    top: f32,
    /// Crown height before the cutaway: what the crown is coloured by.
    full: f32,
    /// Unit plan direction toward open ground; zero inside or at a saddle.
    ox: f32,
    oz: f32,
    /// World key for hashing.
    wx: i32,
    wz: i32,
}

/// Highest rock may stand at local plan (x, z) and still leave the player
/// in view: the line of sight from the camera to the player's feet rises
/// 0.674 per unit of plan toward the camera. Rock off that line is free,
/// so this is a cutaway that follows the player.
fn cap(x: f32, z: f32) -> f32 {
    let (px, pz) = (x - 0.5, z - 0.5);
    let s = (px + pz) * std::f32::consts::FRAC_1_SQRT_2;
    let lat = (px - pz).abs() * std::f32::consts::FRAC_1_SQRT_2;
    if s < -0.3 {
        return f32::MAX;
    }
    FLOOR + 0.02 + 0.674 * s.max(0.0) + (lat - 1.2).max(0.0) * 1.3
}

/// Terrain height under a Mines tile that this module builds on: the
/// floor, so rock and dripstone stand on it instead of on a mound.
pub(super) fn flat_under(t: Tile) -> bool {
    is_rock(t) || t == Tile::Stalagmite
}

/// The shared corner at local integer (cx, cz).
fn corner(e: &Env, cx: i32, cz: i32) -> Corner {
    let (wx, wz) = (cx + e.org.0, cz + e.org.1);
    let mut n = 0;
    let (mut sx, mut sz) = (0.0f32, 0.0f32);
    for (i, (a, b)) in [(-1, -1), (0, -1), (-1, 0), (0, 0)].into_iter().enumerate() {
        if is_rock((e.tile)(cx + a, cz + b)) {
            n += 1;
            sx += if i % 2 == 0 { -0.5 } else { 0.5 };
            sz += if i < 2 { -0.5 } else { 0.5 };
        }
    }
    // Round the outline: a convex corner pulls into its one rock cell,
    // a concave one fillets out into its one open cell.
    let k = match n {
        1 => 0.62,
        3 => -0.44,
        _ => 0.0,
    };
    let jit = if (1..=3).contains(&n) { 0.34 } else { 0.5 };
    // Never into the player's own cell: rock there hides his feet.
    let k = if (0..=1).contains(&cx) && (0..=1).contains(&cz) && k < 0.0 { 0.0 } else { k };
    let jit = if (0..=1).contains(&cx) && (0..=1).contains(&cz) { 0.0 } else { jit };
    let x = cx as f32 + sx * k + (r01(wx, wz, 0x3C01) - 0.5) * jit;
    let z = cz as f32 + sz * k + (r01(wx, wz, 0x3C02) - 0.5) * jit;
    let l = (sx * sx + sz * sz).sqrt();
    let (ox, oz) = if (1..=3).contains(&n) && l > 1e-3 { (-sx / l, -sz / l) } else { (0.0, 0.0) };
    // Crown: by how much rock surrounds the corner, so a spur is a low
    // shoulder, an edge leans back, and the mass rises out of view.
    let mut solid = 0;
    for a in -2..2 {
        for b in -2..2 {
            solid += is_rock((e.tile)(cx + a, cz + b)) as i32;
        }
    }
    let f = solid as f32 / 16.0;
    let (fx, fz) = (wx as f32, wz as f32);
    let top = FLOOR
        + 0.9
        + 2.5 * smooth(0.25, 0.95, f)
        + 0.6 * fbm(fx * 0.19, fz * 0.19, 0x3C03, 2)
        + 0.45 * r01(wx, wz, 0x3C04)
        + if n == 4 { 0.4 * fbm(fx * 0.37, fz * 0.37, 0x3C05, 2) } else { 0.0 };
    let full = top;
    // Front walls: with open ground close behind (away from the eye) rock
    // stands only so high that the floor there, and a figure or a cart on
    // it, still shows. Galleries read along their length, not just round
    // the player.
    let mut front = f32::MAX;
    'behind: for d in 0..BEHIND * 2 - 1 {
        for i in (d - BEHIND + 1).max(0)..=d.min(BEHIND - 1) {
            if !is_rock((e.tile)(cx - 1 - i, cz - 1 - (d - i))) {
                front = FLOOR + FRONT + 0.674 * (1 + d) as f32 * std::f32::consts::FRAC_1_SQRT_2;
                break 'behind;
            }
        }
    }
    let top = top.min(front).min(cap(x, z).max(FLOOR + 0.08));
    Corner { x, z, top, full, ox, oz, wx, wz }
}

/// Rock colour at height `y` and world plan point: strata bands that warp
/// with the mass, fading to black toward the implied ceiling.
fn rock_col(y: f32, fx: f32, fz: f32) -> [f32; 3] {
    const BANDS: [[f32; 3]; 4] = [[0.42, 0.35, 0.28], [0.34, 0.32, 0.33], [0.27, 0.23, 0.20], [0.45, 0.40, 0.33]];
    let warp = fbm(fx * 0.13, fz * 0.13, 0x3C10, 2) * 2.2 + (fx * 0.05 + fz * 0.03).sin() * 0.4;
    let b = (y * 3.4 + warp).floor() as i32;
    let c = BANDS[b.rem_euclid(4) as usize];
    let fade = 1.0 - 0.82 * smooth(1.3, 3.8, y);
    cmul(c, fade)
}

/// How damp the rock is near world tile (wx, wz): water within two tiles.
fn damp(e: &Env, lx: i32, lz: i32) -> f32 {
    let mut d: f32 = 0.0;
    for a in -2..=2 {
        for b in -2..=2 {
            if (e.tile)(lx + a, lz + b) == Tile::MineralWater {
                d = d.max(if a.abs().max(b.abs()) <= 1 { 1.0 } else { 0.55 });
            }
        }
    }
    d
}

/// One exposed face: corner columns at A and B, plan normal `n`.
struct Face {
    g: Vec<Vec<V3>>,
    n: (f32, f32),
}

impl Face {
    /// A point on the face, `u` along 0..1, `v` up 0..1 (bilinear over the grid).
    fn at(&self, u: f32, v: f32) -> V3 {
        let rows = self.g.len() - 1;
        let fr = (v.clamp(0.0, 0.999) * rows as f32).min(rows as f32 - 0.001);
        let r = fr as usize;
        let tv = fr - r as f32;
        let cols = self.g[0].len() - 1;
        let fc = u.clamp(0.0, 0.999) * cols as f32;
        let c = fc as usize;
        let tu = fc - c as f32;
        let lo = lerp(self.g[r][c], self.g[r][c + 1], tu);
        let hi = lerp(self.g[r + 1][c], self.g[r + 1][c + 1], tu);
        lerp(lo, hi, tv)
    }
    fn out(&self) -> V3 {
        V3::new(self.n.0, 0.0, self.n.1)
    }
}

fn build_face(e: &Env, a: &Corner, b: &Corner, n: (f32, f32), near: bool) -> Face {
    let ts: &[f32] = if near { &[0.0, 0.3, 0.64, 1.0] } else { &[0.0, 0.5, 1.0] };
    // Outward offset of each row: flared foot, bulge, recessed lip, crown.
    let offs = |c: &Corner, t: f32| -> f32 {
        let r = r01(c.wx, c.wz, 0x3C20 + (t * 8.0) as u32);
        if t == 0.0 {
            0.22 + 0.22 * r
        } else if t >= 1.0 {
            0.0
        } else if t < 0.5 {
            0.03 + 0.12 * r
        } else {
            -0.10 + 0.10 * r
        }
    };
    let col = |c: &Corner, t: f32| -> V3 {
        let (ox, oz) = if c.ox == 0.0 && c.oz == 0.0 { (0.0, 0.0) } else { (c.ox, c.oz) };
        let o = offs(c, t);
        let (px, pz) = (c.x + ox * o, c.z + oz * o);
        let foot = (e.ground)(px, pz) - 0.08;
        let y = if t >= 1.0 {
            c.top
        } else if t == 0.0 {
            foot
        } else {
            let wob = (r01(c.wx, c.wz, 0x3C28 + (t * 8.0) as u32) - 0.5) * 0.16;
            foot + (c.top - foot) * (t + wob * (1.0 - t))
        };
        V3::new(px, y, pz)
    };
    let (ek0, ek1) = (a.wx + b.wx, a.wz + b.wz);
    let mut g = Vec::with_capacity(ts.len());
    for (ri, &t) in ts.iter().enumerate() {
        let pa = col(a, t);
        let pb = col(b, t);
        let mut row = vec![pa];
        let inner = if near { 2 } else { 1 };
        for j in 0..inner {
            let jk = ek0 * 3 + j;
            let at = (j as f32 + 0.6 + 0.8 * r01(jk, ek1, 0x3C30)) / (inner as f32 + 1.0);
            let mut m = lerp(pa, pb, at.clamp(0.15, 0.85));
            if t > 0.0 && t < 1.0 {
                let bulge = -0.08 + 0.30 * r01(jk + ri as i32 * 7, ek1, 0x3C31);
                m = add(m, V3::new(n.0 * bulge, (r01(jk, ek1 + ri as i32, 0x3C32) - 0.5) * 0.18, n.1 * bulge));
            } else if t >= 1.0 {
                // A broken crown, not a ruled edge.
                m.y += (r01(jk, ek1, 0x3C33) - 0.5) * 0.4;
                m.y = m.y.min(cap(m.x, m.z).max(FLOOR + 0.08));
            } else {
                let fl = 0.08 + 0.22 * r01(jk, ek1, 0x3C34);
                m.x += n.0 * fl;
                m.z += n.1 * fl;
                m.y = (e.ground)(m.x, m.z) - 0.08;
            }
            row.push(m);
        }
        row.push(pb);
        g.push(row);
    }
    Face { g, n }
}

/// Draw a face's facets. `wet` 0..1 greens the foot and adds sheen.
fn draw_face(e: &Env, t: &mut Mesh, f: &Face, wet: f32, ek: (i32, i32)) {
    for r in 0..f.g.len() - 1 {
        for c in 0..f.g[r].len() - 1 {
            let q = [f.g[r][c], f.g[r][c + 1], f.g[r + 1][c + 1], f.g[r + 1][c]];
            for (k, tri) in [[q[0], q[1], q[2]], [q[0], q[2], q[3]]].into_iter().enumerate() {
                let cy = (tri[0].y + tri[1].y + tri[2].y) / 3.0;
                let cx = (tri[0].x + tri[1].x + tri[2].x) / 3.0 + e.org.0 as f32;
                let cz = (tri[0].z + tri[1].z + tri[2].z) / 3.0 + e.org.1 as f32;
                let mut col = rock_col(cy, cx, cz);
                let key = (ek.0 * 5 + c as i32 * 2 + k as i32, ek.1 * 5 + r as i32);
                col = jit(col, key.0, key.1, 0x3C40, 0.10);
                let low = 1.0 - smooth(FLOOR + 0.2, FLOOR + 1.6, cy);
                if wet > 0.0 {
                    // Moss low and in the damp, sheen above it.
                    let moss = wet * low * (0.4 + 0.6 * fbm(cx * 0.9, cz * 0.9 + cy, 0x3C41, 2));
                    col = cmix(col, [0.17, 0.27, 0.12], (moss * 1.2).min(0.85));
                    col = [col[0] * 0.85 + 0.02 * wet, col[1] * 0.85 + 0.03 * wet, col[2] * 0.85 + 0.05 * wet];
                } else if r01(key.0, key.1, 0x3C42) < 0.06 && cy < FLOOR + 2.0 {
                    // Lichen.
                    col = cmix(col, [0.46, 0.47, 0.30], 0.45);
                }
                let nrm = tri[1].sub(tri[0]).cross(tri[2].sub(tri[0])).norm();
                let mut lit = (e.shade)(if nrm.dot(V3::new(f.n.0, 0.0, f.n.1)) < 0.0 { mul(nrm, -1.0) } else { nrm }, col, e.occ);
                if wet > 0.0 {
                    // Wet rock catches the light where it faces the eye.
                    let s = wet * 0.10 * smooth(0.5, 1.0, nrm.dot(TOCAM).abs()) * (1.0 - smooth(2.0, 3.0, cy));
                    lit = [lit[0] + s * 0.8, lit[1] + s * 0.9, lit[2] + s];
                }
                let p = tri.map(|v| e.cam.project(v));
                t.tri(p[0], p[1], p[2], lit);
            }
        }
    }
}

/// A thin dark crack across a face.
fn crack(e: &Env, t: &mut Mesh, f: &Face, s: (i32, i32)) {
    let mut u = 0.15 + 0.7 * r01(s.0, s.1, 0x3C50);
    let mut v = 0.25 + 0.5 * r01(s.0, s.1, 0x3C51);
    let col = [0.04, 0.035, 0.03];
    for k in 0..4 {
        let du = (r01(s.0 + k, s.1, 0x3C52) - 0.5) * 0.22;
        let dv = 0.10 + 0.08 * r01(s.0, s.1 + k, 0x3C53);
        let (a, b) = (f.at(u, v), f.at(u + du, v + dv));
        let w = 0.022 * (1.0 - k as f32 * 0.2);
        let o = V3::new(-f.n.1 * w, 0.0, f.n.0 * w);
        let q = [add(a, o), add(b, o), b.sub(o), a.sub(o)].map(|p| e.cam.project(add(p, mul(f.out(), 0.012))));
        t.quad_bias(q, (e.shade)(f.out(), col, e.occ), -0.03);
        u += du;
        v += dv;
        if v > 0.9 {
            break;
        }
    }
}

/// Stalactites hanging from a face's lip.
fn drips(e: &Env, t: &mut Mesh, f: &Face, s: (i32, i32), many: bool) {
    let n = if many { 3 + h2(s.0, s.1, 0x3C60) % 3 } else { 1 + h2(s.0, s.1, 0x3C60) % 2 };
    for k in 0..n as i32 {
        let u = (k as f32 + 0.25 + 0.5 * r01(s.0 + k, s.1, 0x3C61)) / n as f32;
        let lip = lerp(f.at(u, 1.0), f.at(u, 0.82), 0.25);
        let base = add(lip, mul(f.out(), 0.05 + 0.08 * r01(s.0, s.1 + k, 0x3C62)));
        let len = (0.25 + 0.55 * r01(s.0 + k, s.1 + k, 0x3C63)) * if many { 1.3 } else { 0.8 };
        let rad = 0.04 + 0.05 * r01(s.0 - k, s.1, 0x3C64);
        let tip = V3::new(base.x + (r01(k, s.0, 0x3C65) - 0.5) * 0.05, base.y - len, base.z);
        let ring: Vec<V3> = (0..4)
            .map(|i| {
                let a = i as f32 / 4.0 * TAU + 0.4;
                V3::new(base.x + a.cos() * rad, base.y, base.z + a.sin() * rad)
            })
            .collect();
        let col = cmul(rock_col(base.y - len * 0.5, base.x + e.org.0 as f32, base.z), 1.25);
        let col = cmix(col, [0.50, 0.46, 0.40], 0.25);
        for i in 0..4 {
            facet(t, e.cam, &[ring[i], ring[(i + 1) % 4], tip], V3::new(base.x, base.y - len * 0.3, base.z), col, e.occ, &e.shade);
        }
    }
}

/// Wall cell at local (lx, lz): the rock mass, its faces, and any ore.
#[allow(clippy::too_many_arguments)]
pub(super) fn wall(e: &Env, t: &mut Mesh, gl: &mut Mesh, lx: i32, lz: i32, tl: Tile) {
    let (wx, wz) = (lx + e.org.0, lz + e.org.1);
    let near = ((lx as f32 + 0.5).powi(2) + (lz as f32 + 0.5).powi(2)).sqrt() < LOD_FAR;
    let c00 = corner(e, lx, lz);
    let c10 = corner(e, lx + 1, lz);
    let c01 = corner(e, lx, lz + 1);
    let c11 = corner(e, lx + 1, lz + 1);

    // Crown. Lumpy and dark: the mass disappearing upward.
    let v = |c: &Corner| V3::new(c.x, c.top, c.z);
    let ring = [v(&c00), v(&c10), v(&c11), v(&c01)];
    let mid = V3::new(
        (c00.x + c10.x + c01.x + c11.x) * 0.25,
        (c00.top + c10.top + c01.top + c11.top) * 0.25 + (r01(wx, wz, 0x3C70) - 0.3) * 0.5,
        (c00.z + c10.z + c01.z + c11.z) * 0.25,
    );
    let mid = V3::new(mid.x, mid.y.min(cap(mid.x, mid.z).max(FLOOR + 0.08)), mid.z);
    let under = V3::new(mid.x, mid.y - 2.0, mid.z);
    // Coloured by the uncut height: a cut crown is the dark inside of the
    // mass, not pale strata sloping down into the notch.
    let full = [c00.full, c10.full, c11.full, c01.full];
    let fmid = full.iter().sum::<f32>() * 0.25;
    for i in 0..4 {
        let (a, b) = (ring[i], ring[(i + 1) % 4]);
        let cy = (full[i] + full[(i + 1) % 4] + fmid) / 3.0;
        let c = jit(rock_col(cy, wx as f32, wz as f32), wx * 4 + i as i32, wz, 0x3C71, 0.18);
        if near {
            facet(t, e.cam, &[a, b, mid], under, c, e.occ, &e.shade);
        } else if i < 2 {
            let (p, q) = if i == 0 { (ring[0], ring[2]) } else { (ring[2], ring[0]) };
            let r = ring[if i == 0 { 1 } else { 3 }];
            facet(t, e.cam, &[p, r, q], under, c, e.occ, &e.shade);
        }
    }

    // Camera-facing faces onto open ground.
    let open_x = !is_rock((e.tile)(lx + 1, lz));
    let open_z = !is_rock((e.tile)(lx, lz + 1));
    let wet = if open_x || open_z { damp(e, lx, lz) } else { 0.0 };
    let mut faces: Vec<Face> = Vec::new();
    if open_x {
        faces.push(build_face(e, &c10, &c11, (1.0, 0.0), near));
    }
    if open_z {
        faces.push(build_face(e, &c01, &c11, (0.0, 1.0), near));
    }
    for (i, f) in faces.iter().enumerate() {
        let ek = (wx * 2 + i as i32, wz * 2 + (f.n.1 as i32));
        draw_face(e, t, f, wet, ek);
        // Contact shade on the floor along the foot.
        let foot = &f.g[0];
        for c in 0..foot.len() - 1 {
            let (a, b) = (foot[c], foot[c + 1]);
            let o = |p: V3| {
                let (x, z) = (p.x + f.n.0 * 0.45, p.z + f.n.1 * 0.45);
                e.cam.project(V3::new(x, (e.ground)(x, z) + 0.02, z))
            };
            let lift = |p: V3| e.cam.project(V3::new(p.x, p.y + 0.1, p.z));
            let (pa, pb, qa, qb) = (lift(a), lift(b), o(a), o(b));
            gl.tri_blend(pa, pb, qb, [0.0; 3], 0.28, false);
            gl.tri_blend(pa, qb, qa, [0.0; 3], 0.28, true);
        }
        if !near {
            continue;
        }
        if r01(ek.0, ek.1, 0x3C80) < 0.45 {
            crack(e, t, f, ek);
        }
        let hang = tl == Tile::Stalactite;
        if hang || r01(ek.0, ek.1, 0x3C81) < 0.22 {
            drips(e, t, f, ek, hang);
        }
        // Rubble fallen at the foot.
        for k in 0..3 {
            if r01(ek.0 + k, ek.1, 0x3C82) < 0.45 {
                continue;
            }
            let u = 0.1 + 0.8 * r01(ek.0, ek.1 + k, 0x3C83);
            let foot = f.at(u, 0.0);
            let d = 0.05 + 0.30 * r01(ek.0 - k, ek.1, 0x3C84);
            let (px, pz) = (foot.x + f.n.0 * d, foot.z + f.n.1 * d);
            let rad = 0.05 + 0.09 * r01(ek.0, ek.1 - k, 0x3C85);
            let c = jit(rock_col(FLOOR + 0.3, px, pz), ek.0 + k, ek.1, 0x3C86, 0.15);
            boulder(t, e.cam, V3::new(px, (e.ground)(px, pz), pz), rad, rad * 0.9, 0.85, 4 + (k as usize % 2), h2(ek.0 + k, ek.1, 0x3C87), cmul(c, 1.2), e.occ, &e.shade);
        }
    }

    if tl == Tile::OreRock {
        ore(e, t, gl, &faces, (lx, lz), [ring[0], ring[1], ring[2], ring[3]], near);
    }
}

/// A screen-space glow disc in `gl`: concentric rings, alpha-over.
fn halo(e: &Env, gl: &mut Mesh, c: V3, rad: f32, col: [f32; 3], alpha: f32) {
    if alpha <= 0.004 {
        return;
    }
    let (sx, sy, sd) = e.cam.project(c);
    let s = (e.cam.rx.x * e.cam.rx.x + e.cam.rx.z * e.cam.rx.z).sqrt();
    // Just proud of the vein, so a figure in front still covers it.
    let d = sd - 0.3;
    for ring in 0..3 {
        let r = rad * s * [1.0, 0.62, 0.32][ring];
        let a = alpha * [0.35, 0.45, 0.6][ring];
        let n = 10;
        for k in 0..n {
            let a0 = k as f32 / n as f32 * TAU;
            let a1 = (k + 1) as f32 / n as f32 * TAU;
            gl.tri_blend(
                (sx, sy, d),
                (sx + a0.cos() * r, sy + a0.sin() * r * 0.85, d),
                (sx + a1.cos() * r, sy + a1.sin() * r * 0.85, d),
                col,
                a,
                k > 0,
            );
        }
    }
}

/// The vein: deposits on the camera-facing faces, or on the crown when
/// the open side faces away; glow by value with a pulse; chips when struck.
fn ore(e: &Env, t: &mut Mesh, gl: &mut Mesh, faces: &[Face], (lx, lz): (i32, i32), crown: [V3; 4], near: bool) {
    let (wx, wz) = (lx + e.org.0, lz + e.org.1);
    let def = crate::mining::ore_at_vein(wx, wz, e.dim, e.seed);
    let look = ore_look(def);
    let left = charges_left(e.dim, wx, wz);
    let full = left as f32 / crate::mining::MAX_CHARGES as f32;
    let pulse = 0.78 + 0.22 * ((e.phase as f32 / 20.0) * TAU / (2.6 + 1.2 * r01(wx, wz, 0x3C90)) + r01(wx, wz, 0x3C91) * TAU).sin();

    // Where the vein sits: a point and an outward direction per site.
    let mut sites: Vec<(Box<dyn Fn(f32, f32) -> V3 + '_>, V3, (i32, i32))> = Vec::new();
    for (i, f) in faces.iter().enumerate() {
        sites.push((Box::new(move |u, v| f.at(u, v)), f.out(), (wx * 3 + i as i32, wz * 3)));
    }
    if sites.is_empty() {
        // Open side faces away: crystals out of the crown's edge toward it.
        let mut d = (0.0f32, 0.0f32);
        for (a, b) in [(-1, 0), (0, -1), (1, 0), (0, 1)] {
            if !is_rock((e.tile)(lx + a, lz + b)) {
                d.0 += a as f32;
                d.1 += b as f32;
            }
        }
        let l = (d.0 * d.0 + d.1 * d.1).sqrt().max(1e-3);
        let dir = V3::new(d.0 / l, 0.9, d.1 / l).norm();
        let c = mul(add(add(crown[0], crown[1]), add(crown[2], crown[3])), 0.25);
        let edge = add(c, V3::new(dir.x * 0.25, 0.0, dir.z * 0.25));
        sites.push((
            Box::new(move |u, v| V3::new(edge.x + (u - 0.5) * 0.5 * -dir.z, edge.y + (v - 0.5) * 0.1, edge.z + (u - 0.5) * 0.5 * dir.x)),
            dir,
            (wx * 3 + 2, wz * 3),
        ));
    }

    for (at, out, s) in &sites {
        let v0 = 0.22 + 0.30 * r01(s.0, s.1, 0x3CA0);
        let slope = (r01(s.0, s.1, 0x3CA1) - 0.5) * 0.5;
        let seam = |u: f32| (u, v0 + slope * (u - 0.5) + 0.05 * (u * 9.0 + s.0 as f32).sin());
        let count = if near { 5 } else { 3 };
        let show = ((count as f32) * (0.35 + 0.65 * full)).round() as i32;

        // The seam itself, a darker streak in the rock.
        if near {
            for k in 0..4 {
                let (u0, v0) = seam(0.08 + k as f32 * 0.21);
                let (u1, v1) = seam(0.08 + (k + 1) as f32 * 0.21);
                let (a, b) = (at(u0, v0), at(u1, v1));
                let w = V3::new(0.0, 0.06, 0.0);
                let q = [add(a, w), add(b, w), b.sub(w), a.sub(w)].map(|p| e.cam.project(add(p, mul(*out, 0.015))));
                let c = if full > 0.0 { cmul(look.alt, 0.55) } else { [0.12, 0.11, 0.10] };
                t.quad_bias(q, (e.shade)(*out, c, e.occ), -0.02);
                if look.habit == Habit::Metal && def.name == "iron" && r01(s.0 + k, s.1, 0x3CA2) < 0.6 {
                    // Rust bleeding down the face.
                    let drop = 0.12 + 0.2 * r01(s.0, s.1 + k, 0x3CA3);
                    let (bt, bb) = (at(u0 + 0.05, v0), at(u0 + 0.05, (v0 - drop).max(0.02)));
                    let w = V3::new(-out.z * 0.018, 0.0, out.x * 0.018);
                    let q = [add(bt, w), bt.sub(w), bb.sub(w), add(bb, w)].map(|p| e.cam.project(add(p, mul(*out, 0.012))));
                    t.quad_bias(q, (e.shade)(*out, [0.36, 0.15, 0.07], e.occ), -0.025);
                }
            }
        }

        if full == 0.0 {
            // Worked out: pale fresh-broken scars where the ore was.
            for k in 0..3 {
                let (u, v) = seam(0.2 + 0.3 * k as f32);
                let c = at(u, v);
                let r = 0.07 + 0.05 * r01(s.0 + k, s.1, 0x3CB0);
                let pts: Vec<V3> = (0..5)
                    .map(|i| {
                        let a = i as f32 / 5.0 * TAU;
                        let rr = r * (0.6 + 0.5 * r01(s.0 + k * 5 + i, s.1, 0x3CB1));
                        let side = V3::new(-out.z, 0.0, out.x);
                        add(add(c, mul(side, a.cos() * rr)), add(V3::new(0.0, a.sin() * rr, 0.0), mul(*out, 0.03)))
                    })
                    .collect();
                let pale = jit([0.55, 0.52, 0.48], s.0 + k, s.1, 0x3CB2, 0.1);
                let col = (e.shade)(*out, pale, e.occ);
                let pp: Vec<_> = pts.iter().map(|p| e.cam.project(*p)).collect();
                for i in 1..4 {
                    t.quad_bias([pp[0], pp[i], pp[i + 1], pp[i + 1]], col, -0.03);
                }
            }
        }

        for k in 0..show {
            let u = (k as f32 + 0.5) / count as f32 + (r01(s.0 + k, s.1, 0x3CC0) - 0.5) * 0.12;
            let (u, v) = seam(u);
            let v = v + (r01(s.0, s.1 + k, 0x3CC1) - 0.5) * 0.14;
            let p = at(u, v);
            let hs = h2(s.0 * 11 + k, s.1, 0x3CC2);
            match look.habit {
                Habit::Metal => {
                    let rad = 0.11 + 0.07 * r01(s.0 + k, s.1, 0x3CC3);
                    let c = if def.name == "copper" && hs % 3 == 0 { look.alt } else { look.body };
                    let c = jit(c, s.0 + k, s.1, 0x3CC4, 0.12);
                    let foot = add(p, V3::new(0.0, -rad * 0.6, 0.0));
                    let foot = add(foot, mul(*out, rad * 0.3));
                    // Metal is lifted above the lambert: it catches the light.
                    let shine = |n: V3, c: [f32; 3], o: f32| {
                        let l = (e.shade)(n, c, o);
                        let sp = smooth(0.6, 0.95, n.dot(TOCAM)) * 0.35;
                        [l[0] + sp * c[0], l[1] + sp * c[1], l[2] + sp * c[2]]
                    };
                    boulder(t, e.cam, foot, rad, rad * 1.2, 0.9, 4 + (hs % 2) as usize, hs, c, e.occ, &shine);
                    if matches!(def.name, "gold" | "silver") && full > 0.0 {
                        // A glint.
                        let gp = add(foot, V3::new(0.0, rad * 1.1, 0.0));
                        let a = 0.5 * pulse * smooth(0.3, 1.0, ((e.phase as f32 * 0.21 + hs as f32 * 0.001).sin() + 1.0) * 0.5);
                        halo(e, gl, gp, 0.07, [1.0, 0.98, 0.9], a);
                    }
                }
                Habit::Nodule => {
                    let rad = 0.12 + 0.06 * r01(s.0 + k, s.1, 0x3CC3);
                    let c = jit(if hs % 3 == 0 { look.alt } else { look.body }, s.0 + k, s.1, 0x3CC4, 0.10);
                    let foot = add(add(p, V3::new(0.0, -rad * 0.5, 0.0)), mul(*out, rad * 0.3));
                    boulder(t, e.cam, foot, rad, rad * 1.1, 0.15, 5, hs, c, e.occ, &e.shade);
                }
                Habit::Crystal => {
                    let side = V3::new(-out.z, 0.0, out.x);
                    let fan = (r01(s.0 + k, s.1, 0x3CC5) - 0.5) * 1.1;
                    let axis = add(add(*out, mul(side, fan)), V3::new(0.0, 0.35 + 0.5 * r01(s.0, s.1 + k, 0x3CC6), 0.0)).norm();
                    let len = 0.36 + 0.32 * r01(s.0 - k, s.1, 0x3CC7);
                    let rad = 0.07 + 0.04 * r01(s.0, s.1 - k, 0x3CC8);
                    prism(e, t, add(p, mul(*out, -0.02)), axis, len, rad, &look, hs);
                }
            }
        }

        // Self-lit glow, until the lights pass carries it; and a light
        // registered for it so a dark ambient picks it up.
        if full > 0.0 {
            let (u, v) = seam(0.5);
            let c = add(at(u, v), mul(*out, 0.18));
            let k = full * look.power * pulse;
            halo(e, gl, c, 0.55 + 0.40 * look.power, look.glow, 0.42 * k);
            let (rgb, reach) = ore_emission(def);
            t.light(Light { p: c, rgb: cmul(rgb, k), reach, out: (0.0, 0.0), flick: 0.0 });
        }
    }

    // Pick strikes: chips and sparks.
    let hits: Vec<f32> = HITS
        .lock()
        .map(|h| h.iter().filter(|x| x.0 == e.dim && x.1 == wx && x.2 == wz).map(|x| x.3.elapsed().as_secs_f32()).filter(|a| *a < HIT_LIFE).collect())
        .unwrap_or_default();
    for (hi, age) in hits.into_iter().enumerate() {
        // From the face toward the player, who stands at local (0.5, 0.5).
        let (cx, cz) = (lx as f32 + 0.5, lz as f32 + 0.5);
        let (tx, tz) = (0.5 - cx, 0.5 - cz);
        let l = (tx * tx + tz * tz).sqrt().max(1e-3);
        let (nx, nz) = (tx / l, tz / l);
        let o = V3::new(cx + nx * 0.5, FLOOR + 0.45, cz + nz * 0.5);
        if age < 0.15 {
            halo(e, gl, o, 0.5, [1.0, 0.92, 0.7], 0.9 * (1.0 - age / 0.15));
        }
        let seed = (wx * 31 + hi as i32, wz * 17 + (age * 0.0) as i32);
        for k in 0..10 {
            let a = (r01(seed.0 + k, seed.1, 0x3CD0) - 0.5) * 2.2;
            let sp = 1.6 + 1.6 * r01(seed.0, seed.1 + k, 0x3CD1);
            let up = 1.2 + 2.0 * r01(seed.0 - k, seed.1, 0x3CD2);
            let (dx, dz) = (nx * a.cos() - nz * a.sin(), nz * a.cos() + nx * a.sin());
            let pos = |tt: f32| V3::new(o.x + dx * sp * tt, o.y + up * tt - 4.9 * tt * tt, o.z + dz * sp * tt);
            let p = pos(age);
            if k < 6 {
                // A chip of rock or ore.
                let r = 0.06 + 0.03 * r01(seed.0 + k, seed.1, 0x3CD3);
                let col = (e.shade)(V3::new(0.0, 1.0, 0.0), if k % 2 == 0 { look.body } else { [0.40, 0.36, 0.32] }, e.occ);
                let sp_ = [p, add(p, V3::new(r, r * 0.6, 0.0)), add(p, V3::new(0.0, -r * 0.5, r))].map(|v| e.cam.project(v));
                t.tri(sp_[0], sp_[1], sp_[2], col);
            } else {
                // A spark: a short streak along its path, fading.
                let q = pos((age - 0.06).max(0.0));
                let fade = (1.0 - age / HIT_LIFE).powf(0.6);
                let (a, b) = (e.cam.project(q), e.cam.project(p));
                let w = 1.2;
                gl.tri_blend((a.0 - w, a.1, a.2 - 1.0), (b.0, b.1 - w, b.2 - 1.0), (b.0 + w, b.1 + w, b.2 - 1.0), [1.0, 0.85, 0.45], fade, false);
            }
        }
    }
}

/// A crystal: a hexagonal prism with a pointed tip, self-lit.
#[allow(clippy::too_many_arguments)]
fn prism(e: &Env, t: &mut Mesh, base: V3, axis: V3, len: f32, rad: f32, look: &OreLook, hs: u32) {
    let ref_ = if axis.y.abs() < 0.9 { V3::new(0.0, 1.0, 0.0) } else { V3::new(1.0, 0.0, 0.0) };
    let u = axis.cross(ref_).norm();
    let w = axis.cross(u).norm();
    let n = 6;
    let ring = |at: V3, r: f32| -> Vec<V3> {
        (0..n)
            .map(|i| {
                let a = i as f32 / n as f32 * TAU + (hs % 7) as f32 * 0.3;
                add(at, add(mul(u, a.cos() * r), mul(w, a.sin() * r)))
            })
            .collect()
    };
    let lo = ring(base, rad);
    let hi = ring(add(base, mul(axis, len * 0.72)), rad * 0.92);
    let tip = add(base, mul(axis, len));
    let ctr = add(base, mul(axis, len * 0.4));
    // Emissive: some of the colour is its own, not the light's.
    let glow = |nrm: V3, c: [f32; 3], o: f32| {
        let l = (e.shade)(nrm, c, o);
        let rim = smooth(0.7, 1.0, nrm.dot(TOCAM)) * 0.25;
        [l[0] * 0.55 + c[0] * (0.42 + rim), l[1] * 0.55 + c[1] * (0.42 + rim), l[2] * 0.55 + c[2] * (0.42 + rim)]
    };
    for i in 0..n {
        let j = (i + 1) % n;
        let c = if i % 2 == 0 { look.body } else { look.alt };
        facet(t, e.cam, &[lo[i], lo[j], hi[j], hi[i]], ctr, c, e.occ, &glow);
        facet(t, e.cam, &[hi[i], hi[j], tip], ctr, cmix(look.alt, [1.0, 1.0, 1.0], 0.3), e.occ, &glow);
    }
}

// ---- the floor ---------------------------------------------------------

/// Floor dressing for an open cave cell: gravel, puddles, flowstone at
/// wall feet. Returns nothing; draws into `t` (and `gl` for sheen).
pub(super) fn floor(e: &Env, t: &mut Mesh, gl: &mut Mesh, lx: i32, lz: i32, tl: Tile) {
    let (wx, wz) = (lx + e.org.0, lz + e.org.1);
    let near = ((lx as f32 + 0.5).powi(2) + (lz as f32 + 0.5).powi(2)).sqrt() < LOD_FAR;
    let (x0, z0) = (lx as f32, lz as f32);
    let (fx, fz) = (wx as f32, wz as f32);

    // Puddles in the dips of a damp field.
    let damp_f = fbm(fx * 0.21, fz * 0.21, 0x3E01, 2);
    let wall_near = [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().any(|&(a, b)| is_rock((e.tile)(lx + a, lz + b)));
    if tl == Tile::CaveFloor && damp_f > 0.5 && r01(wx, wz, 0x3E02) < 0.03 && lx * lx + lz * lz > 1 {
        let (cx, cz) = (x0 + 0.3 + 0.4 * r01(wx, wz, 0x3E03), z0 + 0.3 + 0.4 * r01(wx, wz, 0x3E04));
        let r = 0.34 + 0.24 * r01(wx, wz, 0x3E05);
        let y = (e.ground)(cx, cz) + 0.03;
        let n = 8;
        let pts: Vec<V3> = (0..n)
            .map(|i| {
                let a = i as f32 / n as f32 * TAU;
                let rr = r * (0.7 + 0.45 * r01(wx * 9 + i, wz, 0x3E06));
                V3::new(cx + a.cos() * rr, y, cz + a.sin() * rr * 0.85)
            })
            .collect();
        // A soaked rim of darker ground, then the water, sunk a hair
        // below so the ground's own rises cut its shore.
        let rim = (e.shade)(V3::new(0.0, 1.0, 0.0), [0.17, 0.14, 0.11], e.occ);
        let water = (e.shade)(V3::new(0.0, 1.0, 0.0), [0.15, 0.19, 0.22], e.occ);
        let c = e.cam.project(V3::new(cx, y, cz));
        let wide: Vec<_> = pts.iter().map(|p| e.cam.project(V3::new(cx + (p.x - cx) * 1.22, y - 0.012, cz + (p.z - cz) * 1.22))).collect();
        let pp: Vec<_> = pts.iter().map(|p| e.cam.project(*p)).collect();
        let cl = e.cam.project(V3::new(cx, y - 0.012, cz));
        for i in 0..n as usize {
            t.tri(cl, wide[i], wide[(i + 1) % n as usize], rim);
            t.tri(c, pp[i], pp[(i + 1) % n as usize], water);
        }
        // Sheen: the cave's light caught on the still surface.
        let sh = V3::new(cx - r * 0.2, y + 0.005, cz - r * 0.3);
        let (sx, sy, sd) = e.cam.project(sh);
        let s = (e.cam.rx.x * e.cam.rx.x + e.cam.rx.z * e.cam.rx.z).sqrt();
        let (a, b) = (r * s * 0.45, r * s * 0.08);
        gl.tri_blend((sx - a, sy, sd - 0.02), (sx, sy - b, sd - 0.02), (sx + a, sy, sd - 0.02), [0.80, 0.76, 0.68], 0.35, false);
        gl.tri_blend((sx - a, sy, sd - 0.02), (sx + a, sy, sd - 0.02), (sx, sy + b, sd - 0.02), [0.80, 0.76, 0.68], 0.35, true);
        return;
    }

    if !near {
        return;
    }
    // Gravel: a scatter of tiny chips, thicker by the walls.
    let count = if wall_near { 5 } else { 2 } + if tl == Tile::Pebble { 4 } else { 0 };
    for k in 0..count {
        if r01(wx * 13 + k, wz, 0x3E10) < 0.25 {
            continue;
        }
        let (px, pz) = (x0 + r01(wx, wz * 13 + k, 0x3E11), z0 + r01(wx * 7 + k, wz * 3, 0x3E12));
        let y = (e.ground)(px, pz) + 0.01;
        let r = 0.03 + 0.03 * r01(wx + k, wz - k, 0x3E13);
        let a = r01(wx - k, wz + k, 0x3E14) * TAU;
        let tone = if h2(wx * 13 + k, wz, 0x3E16) % 3 == 0 { [0.50, 0.46, 0.42] } else { [0.78, 0.68, 0.54] };
        let c = jit(tone, wx * 13 + k, wz, 0x3E15, 0.15);
        let lit = (e.shade)(V3::new(0.2, 0.9, 0.2).norm(), c, e.occ);
        let p = |da: f32, rr: f32, h: f32| e.cam.project(V3::new(px + (a + da).cos() * rr, y + h, pz + (a + da).sin() * rr));
        t.tri(p(0.0, r, 0.0), p(2.1, r * 0.8, 0.0), p(4.2, r * 0.9, r * 0.6), lit);
    }
    // A loose rock or two by the walls.
    if wall_near && r01(wx, wz, 0x3E20) < 0.35 {
        let (px, pz) = (x0 + 0.2 + 0.6 * r01(wx, wz, 0x3E21), z0 + 0.2 + 0.6 * r01(wx, wz, 0x3E22));
        let rad = 0.08 + 0.10 * r01(wx, wz, 0x3E23);
        let c = jit([0.38, 0.33, 0.28], wx, wz, 0x3E24, 0.15);
        boulder(t, e.cam, V3::new(px, (e.ground)(px, pz), pz), rad, rad * 0.8, 0.7, 5, h2(wx, wz, 0x3E25), c, e.occ, &e.shade);
    }
}

/// A dripstone column cluster with a flowstone skirt.
pub(super) fn stalagmite(e: &Env, t: &mut Mesh, lx: i32, lz: i32) {
    let (wx, wz) = (lx + e.org.0, lz + e.org.1);
    let cx = lx as f32 + 0.5 + (r01(wx, wz, 0x3F01) - 0.5) * 0.3;
    let cz = lz as f32 + 0.5 + (r01(wx, wz, 0x3F02) - 0.5) * 0.3;
    let gy = (e.ground)(cx, cz);
    let cream = jit([0.70, 0.67, 0.62], wx, wz, 0x3F03, 0.08);
    // Flowstone: a low rounded pour around the foot.
    boulder(t, e.cam, V3::new(cx, gy - 0.03, cz), 0.42, 0.20, 0.05, 8, h2(wx, wz, 0x3F04), cmul(cream, 0.80), e.occ, &e.shade);
    let gy = gy + 0.06;
    let n = 1 + h2(wx, wz, 0x3F05) % 3;
    for k in 0..n as i32 {
        let (ox, oz) = if k == 0 {
            (0.0, 0.0)
        } else {
            let a = r01(wx + k, wz, 0x3F06) * TAU;
            (a.cos() * 0.22, a.sin() * 0.22)
        };
        let tall = if k == 0 { 0.9 + 0.7 * r01(wx, wz, 0x3F07) } else { 0.3 + 0.35 * r01(wx, wz + k, 0x3F08) };
        let rad = if k == 0 { 0.26 + 0.08 * r01(wx, wz, 0x3F09) } else { 0.12 };
        spire(e, t, V3::new(cx + ox, gy, cz + oz), tall, rad, cream, h2(wx + k, wz, 0x3F0A));
    }
}

/// A tapering, slightly kinked dripstone: three bands of five sides.
fn spire(e: &Env, t: &mut Mesh, foot: V3, tall: f32, rad: f32, col: [f32; 3], seed: u32) {
    let n = 5;
    let lv = [0.0, 0.35, 0.72];
    let rs = [1.0, 0.68, 0.34];
    let ring = |li: usize| -> Vec<V3> {
        let kx = (((seed >> (li * 3)) & 7) as f32 / 7.0 - 0.5) * rad * 0.6;
        let kz = (((seed >> (li * 3 + 9)) & 7) as f32 / 7.0 - 0.5) * rad * 0.6;
        (0..n)
            .map(|i| {
                let a = i as f32 / n as f32 * TAU + (seed % 5) as f32;
                V3::new(foot.x + kx + a.cos() * rad * rs[li], foot.y + tall * lv[li] - if li == 0 { 0.05 } else { 0.0 }, foot.z + kz + a.sin() * rad * rs[li])
            })
            .collect()
    };
    let rings: Vec<Vec<V3>> = (0..3).map(ring).collect();
    let tip = V3::new(foot.x, foot.y + tall, foot.z);
    let ctr = V3::new(foot.x, foot.y + tall * 0.4, foot.z);
    for li in 0..3 {
        for i in 0..n {
            let j = (i + 1) % n;
            let c = cmix(col, cmul(col, 1.15), li as f32 * 0.4);
            if li < 2 {
                facet(t, e.cam, &[rings[li][i], rings[li][j], rings[li + 1][j], rings[li + 1][i]], ctr, c, e.occ, &e.shade);
            } else {
                facet(t, e.cam, &[rings[li][i], rings[li][j], tip], ctr, c, e.occ, &e.shade);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::world::{Dimension, Tile, World};

    /// A struck copper vein mid-swing and a worked-out silver one, to
    /// `FISHCLI_DUMP/strike.ppm` and `spent.ppm` (crops round the player).
    #[test]
    #[ignore]
    fn dump_strike() {
        let mut w = World::new(0xDEAD_BEEF);
        w.dim = Dimension::Mines;
        let dir = std::env::var("FISHCLI_DUMP").unwrap_or_else(|_| "/tmp".into());
        let (cw, ch) = (1500, 1000);
        let shot = |name: &str, me: (i32, i32)| {
            let c = crate::iso::render(&w, me, cw, ch, (1.0, 1.0, 1.0), 13.0, 40.0, crate::iso::Air::wind(0.3), Default::default());
            let (x0, y0, ww, hh) = (cw / 2 - 200, ch / 2 - 170, 400, 260);
            let mut out = format!("P6\n{ww} {hh}\n255\n").into_bytes();
            for y in y0..y0 + hh {
                for x in x0..x0 + ww {
                    let i = ((y * cw + x) * 4) as usize;
                    out.extend_from_slice(&c.px[i..i + 3]);
                }
            }
            std::fs::write(format!("{dir}/{name}.ppm"), out).unwrap();
        };
        super::set_veins([(Dimension::Mines, 33, 17, 3u8, u64::MAX)].into_iter());
        shot("spent", (34, 17));
        super::set_veins(std::iter::empty());
        shot("full", (34, 17));
        super::strike(Dimension::Mines, 46, 39);
        std::thread::sleep(std::time::Duration::from_millis(60));
        shot("strike", (47, 39));
        std::thread::sleep(std::time::Duration::from_millis(200));
        shot("strike2", (47, 39));
    }

    /// Ore veins near `FISHCLI_AT=x,y` in the Mines, for aiming stills.
    #[test]
    #[ignore]
    fn find_ores() {
        let mut w = World::new(0xDEAD_BEEF);
        w.dim = Dimension::Mines;
        let at: Vec<i32> = std::env::var("FISHCLI_AT").unwrap_or_else(|_| "40,30".into()).split(',').map(|t| t.parse().unwrap()).collect();
        for y in at[1] - 3..=at[1] + 3 {
            let row: Vec<String> = (at[0] - 3..=at[0] + 3).map(|x| format!("{:?}", w.get(x, y)).chars().take(6).collect()).collect();
            println!("{y}: {}", row.join(" "));
        }
        for y in at[1] - 40..=at[1] + 40 {
            for x in at[0] - 40..=at[0] + 40 {
                if w.get(x, y) == Tile::Stalagmite && (x - at[0]).abs() < 4 && (y - at[1]).abs() < 4 {
                    println!("stalagmite {x},{y}");
                }
                if w.get(x, y) == Tile::OreRock {
                    let o = crate::mining::ore_at_vein(x, y, Dimension::Mines, w.seed);
                    let fx = !super::is_rock(w.get(x + 1, y));
                    let fz = !super::is_rock(w.get(x, y + 1));
                    println!("{x},{y} {} faces x:{fx} z:{fz}", o.name);
                }
            }
        }
    }
}
