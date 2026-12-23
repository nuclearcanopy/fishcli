//! The map screen: explored ground as a lit 3D relief under a perspective
//! orbit camera. See docs/context/relief-map.md.

use super::{biome_ground, r01, takes_biome, tile_look, Surf, HEIGHT_UNIT, V3};
use crate::world::{Dimension, Tile, World};
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// Tiles per sample at each zoom level.
pub const ZOOMS: [i32; 5] = [1, 2, 4, 8, 16];
pub const ZOOM_DEFAULT: u8 = 1;
/// Samples per side of the meshed window.
pub const GRID: i32 = 112;
pub const PITCH_MIN: f32 = 0.35;
pub const PITCH_MAX: f32 = 1.45;
pub const PITCH_DEFAULT: f32 = 0.95;
/// tan of half the vertical field of view (20 degrees).
const FOV_TAN: f32 = 0.364;
/// Open ground and the fog sheet, in tile height units.
const LAND_H: f32 = 0.6;
/// Foot of the diorama's side walls, in tile height units.
const BASE_H: f32 = -1.6;
const SKY_TOP: [f32; 3] = [0.10, 0.12, 0.17];
const SKY_LOW: [f32; 3] = [0.03, 0.04, 0.06];
const HAZE: [f32; 3] = [0.07, 0.08, 0.11];

/// The map camera: what it looks at, how far out, from where.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MapCam {
    /// World tile the eye orbits, x and row.
    pub focus: (f32, f32),
    /// Index into `ZOOMS`.
    pub zoom: u8,
    /// Radians round the vertical; 0 has north at the top.
    pub yaw: f32,
    /// Radians above the horizon.
    pub pitch: f32,
}

impl MapCam {
    pub fn at(p: (i32, i32)) -> Self {
        Self {
            focus: (p.0 as f32 + 0.5, p.1 as f32 + 0.5),
            zoom: ZOOM_DEFAULT,
            yaw: 0.0,
            pitch: PITCH_DEFAULT,
        }
    }

    /// Tiles per sample.
    pub fn step(&self) -> i32 {
        ZOOMS[(self.zoom as usize).min(ZOOMS.len() - 1)]
    }

    /// Move by screen-relative steps: `right` across, `fwd` away from the eye.
    pub fn pan(&mut self, right: f32, fwd: f32) {
        let d = self.step() as f32 * 8.0;
        let (s, c) = self.yaw.sin_cos();
        self.focus.0 += (c * right - s * fwd) * d;
        self.focus.1 += (-s * right - c * fwd) * d;
    }

    /// Positive zooms in (fewer tiles per sample).
    pub fn zoom_by(&mut self, d: i32) {
        self.zoom = (self.zoom as i32 - d).clamp(0, ZOOMS.len() as i32 - 1) as u8;
    }

    pub fn rotate(&mut self, d: f32) {
        self.yaw = (self.yaw + d).rem_euclid(std::f32::consts::TAU);
    }

    pub fn tilt(&mut self, d: f32) {
        self.pitch = (self.pitch + d).clamp(PITCH_MIN, PITCH_MAX);
    }

    /// Keep the focus inside `b`, tiles `(x0, y0, x1, y1)` inclusive.
    pub fn clamp_to(&mut self, b: (i32, i32, i32, i32)) {
        if b.0 <= b.2 && b.1 <= b.3 {
            self.focus.0 = self.focus.0.clamp(b.0 as f32, b.2 as f32 + 1.0);
            self.focus.1 = self.focus.1.clamp(b.1 as f32, b.3 as f32 + 1.0);
        }
    }

    /// World units of height per tile height unit at this zoom: relief is
    /// exaggerated as the view widens, or mountains flatten to nothing.
    fn exag(&self) -> f32 {
        HEIGHT_UNIT * 1.5 * (self.step() as f32).sqrt()
    }

    /// Grid index of the window's north-west sample.
    fn origin(&self) -> (i32, i32) {
        let s = self.step() as f32;
        ((self.focus.0 / s).floor() as i32 - GRID / 2, (self.focus.1 / s).floor() as i32 - GRID / 2)
    }
}

/// Tiles covered by the explored coarse cells, for `MapCam::clamp_to`.
pub fn seen_bounds(seen: &HashSet<(i32, i32)>) -> Option<(i32, i32, i32, i32)> {
    let (cw, ch) = (crate::app::MAP_CELL_W, crate::app::MAP_CELL_H);
    let mut it = seen.iter();
    let &(x, y) = it.next()?;
    let mut b = (x, y, x, y);
    for &(x, y) in it {
        b = (b.0.min(x), b.1.min(y), b.2.max(x), b.3.max(y));
    }
    Some((b.0 * cw, b.1 * ch, b.2 * cw + cw - 1, b.3 * ch + ch - 1))
}

/// Order-free fingerprint of an explored set; changes when it grows.
pub fn seen_key(seen: &HashSet<(i32, i32)>) -> u64 {
    let mut acc = seen.len() as u64;
    for &(x, y) in seen {
        let mut k = (x as u32 as u64) << 32 | y as u32 as u64;
        k ^= k >> 33;
        k = k.wrapping_mul(0xFF51_AFD7_ED55_8CCD);
        k ^= k >> 33;
        acc = acc.wrapping_add(k);
    }
    acc
}

/// One relief sample.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sample {
    /// Tile height units, unscaled.
    pub h: f32,
    pub col: [f32; 3],
    pub seen: bool,
    pub water: bool,
}

/// The relief at one tile. Unexplored ground is a flat fog sheet that
/// says nothing of what lies under it.
pub fn sample(world: &World, seen: &HashSet<(i32, i32)>, x: i32, y: i32) -> Sample {
    if seen.contains(&crate::app::coarse_cell(x, y)) {
        terrain(world, x, y)
    } else {
        fog(x, y)
    }
}

fn fog(x: i32, y: i32) -> Sample {
    let v = 0.075 + 0.03 * r01(x.div_euclid(12), y.div_euclid(12), 0xF06);
    Sample { h: LAND_H, col: [v, v * 1.06, v * 1.22], seen: false, water: false }
}

/// The ground itself, explored or not. `World::get` dominates the map's
/// cost, so these are what `Cache` keeps.
fn terrain(world: &World, x: i32, y: i32) -> Sample {
    let t = world.get(x, y);
    let (mut h, mut col, sf) = tile_look(t);
    if takes_biome(sf) && world.dim == Dimension::Surface {
        col = biome_ground(world.biome(x, y));
    }
    let water = sf == Surf::Water && t != Tile::Lava;
    match t {
        Tile::Mountain | Tile::MountainSnow => {
            h = crate::world::mountain_elev(x, y, world.seed).unwrap_or(h);
            let k = (h / crate::world::MOUNTAIN_PEAK).clamp(0.0, 1.0);
            col = if t == Tile::MountainSnow { [0.78, 0.80, 0.85] } else { super::mix3([0.36, 0.34, 0.33], [0.52, 0.51, 0.53], k) };
        }
        Tile::TreeTrunk | Tile::TreeCanopy => {
            h += 0.7;
            col = [col[0] * 0.62, col[1] * 0.78, col[2] * 0.58];
        }
        Tile::Path => col = [0.56, 0.49, 0.37],
        Tile::Dock => {
            h = 0.3;
            col = [0.42, 0.30, 0.18];
        }
        _ => {}
    }
    let water = water && t != Tile::Dock;
    if water {
        h = 0.08;
        col = match t {
            Tile::DeepWater => [0.09, 0.19, 0.36],
            Tile::Water => [0.14, 0.28, 0.47],
            _ => col,
        };
    }
    Sample { h, col, seen: true, water }
}

/// What the render thread is asked to draw over the world frame.
#[derive(Clone)]
pub struct Req {
    pub cam: MapCam,
    /// Pixel rect inside the frame: x, y, w, h.
    pub rect: (i32, i32, i32, i32),
    pub seen: Arc<HashSet<(i32, i32)>>,
    pub seen_key: u64,
    pub player: (i32, i32),
    pub camp: Option<(i32, i32)>,
    /// Discovered spots in this dimension.
    pub finds: Arc<Vec<(i32, i32)>>,
}

impl Req {
    /// For the frame fingerprint.
    pub fn key(&self) -> u64 {
        let c = &self.cam;
        let mut k = self.seen_key ^ (self.rect.0 as u64) << 1 ^ (self.rect.1 as u64) << 17 ^ (self.rect.2 as u64) << 33 ^ (self.rect.3 as u64) << 49;
        for v in [c.focus.0, c.focus.1, c.yaw, c.pitch, c.zoom as f32, self.player.0 as f32, self.player.1 as f32] {
            k = (k ^ v.to_bits() as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        }
        k ^ self.camp.map_or(0, |c| (c.0 as u64) << 20 ^ c.1 as u64) ^ self.finds.len() as u64
    }
}

/// The perspective eye of a `MapCam` over a `w` x `h` pixel view.
pub struct Eye {
    eye: V3,
    r: V3,
    u: V3,
    f: V3,
    focal: f32,
    cx: f32,
    cy: f32,
    /// Distance to the focus, for the haze.
    dist: f32,
}

impl Eye {
    pub fn new(cam: &MapCam, w: i32, h: i32) -> Self {
        let span = (GRID * cam.step()) as f32;
        let dist = span * 1.1;
        let t = V3::new(cam.focus.0, LAND_H * cam.exag(), cam.focus.1);
        let (sy, cy) = cam.yaw.sin_cos();
        let (sp, cp) = cam.pitch.sin_cos();
        let back = V3::new(sy * cp, sp, cy * cp);
        let eye = V3::new(t.x + back.x * dist, t.y + back.y * dist, t.z + back.z * dist);
        let f = V3::new(-back.x, -back.y, -back.z);
        let r = f.cross(V3::new(0.0, 1.0, 0.0)).norm();
        let u = r.cross(f);
        Self { eye, r, u, f, focal: h as f32 * 0.5 / FOV_TAN, cx: w as f32 * 0.5, cy: h as f32 * 0.5, dist }
    }

    /// World point to (screen x, screen y, 1/depth), or `None` behind the eye.
    fn project(&self, p: V3) -> Option<(f32, f32, f32)> {
        let d = p.sub(self.eye);
        let vz = d.dot(self.f);
        if vz < 0.5 {
            return None;
        }
        let iz = 1.0 / vz;
        Some((self.cx + self.focal * d.dot(self.r) * iz, self.cy - self.focal * d.dot(self.u) * iz, iz))
    }
}

/// Where a label for something at tile `(x, y)` goes in a `w` x `h`
/// pixel view: over the ground the relief has there, `lift` tiles up.
pub fn label_px(cam: &MapCam, w: i32, h: i32, world: &World, seen: &HashSet<(i32, i32)>, (x, y): (i32, i32), lift: f32) -> Option<(f32, f32)> {
    let s = cam.step();
    let (gx, gy) = (x.div_euclid(s), y.div_euclid(s));
    let g = sample(world, seen, gx * s, gy * s);
    let p = V3::new((gx * s) as f32 + 0.5, g.h * cam.exag() + lift * s as f32, (gy * s) as f32 + 0.5);
    Eye::new(cam, w, h).project(p).map(|(x, y, _)| (x, y))
}

/// Tile height of a town marker's roof peak over its ground, in samples.
pub const TOWN_LIFT: f32 = 3.4;

/// Terrain samples kept per zoom level, and the last window meshed.
#[derive(Default)]
pub struct Cache {
    key: Option<(Dimension, u32)>,
    levels: HashMap<i32, HashMap<(i32, i32), Sample>>,
    mesh: Option<Mesh>,
}

/// A meshed window: (GRID + 1)^2 lit vertices.
pub struct Mesh {
    key: ((i32, i32), i32, u64),
    pos: Vec<V3>,
    col: Vec<[f32; 3]>,
    seen: Vec<bool>,
}

impl Mesh {
    pub fn len(&self) -> usize {
        self.pos.len()
    }
    pub fn seen_count(&self) -> usize {
        self.seen.iter().filter(|s| **s).count()
    }
}

impl Cache {
    /// The meshed window for `cam`. Terrain is sampled once per zoom level
    /// and kept across exploration; only newly explored samples cost.
    pub fn mesh(&mut self, world: &World, seen: &HashSet<(i32, i32)>, key: u64, cam: &MapCam) -> &Mesh {
        let k = (world.dim, world.seed);
        if self.key != Some(k) {
            self.key = Some(k);
            self.levels.clear();
            self.mesh = None;
        }
        let step = cam.step();
        let o = cam.origin();
        if self.mesh.as_ref().is_some_and(|m| m.key == (o, step, key)) {
            return self.mesh.as_ref().unwrap();
        }
        let n = GRID + 1;
        let level = self.levels.entry(step).or_default();
        if level.len() > 16 * (n * n) as usize {
            level.clear();
        }
        let lit = |g: &(i32, i32)| seen.contains(&crate::app::coarse_cell(g.0 * step, g.1 * step));
        let want: Vec<(i32, i32)> = (0..n)
            .flat_map(|j| (0..n).map(move |i| (o.0 + i, o.1 + j)))
            .filter(|g| lit(g) && !level.contains_key(g))
            .collect();
        let got: Vec<Sample> = want.par_iter().map(|&(gx, gy)| terrain(world, gx * step, gy * step)).collect();
        level.extend(want.into_iter().zip(got));
        let grid: Vec<Sample> = (0..n)
            .flat_map(|j| (0..n).map(move |i| (o.0 + i, o.1 + j)))
            .map(|g| if lit(&g) { level[&g] } else { fog(g.0 * step, g.1 * step) })
            .collect();
        let ex = cam.exag();
        let sf = step as f32;
        let at = |i: i32, j: i32| grid[(j.clamp(0, n - 1) * n + i.clamp(0, n - 1)) as usize].h * ex;
        let sun = V3::new(-0.45, 0.75, -0.50).norm();
        let mut m = Mesh { key: (o, step, key), pos: Vec::with_capacity(grid.len()), col: Vec::with_capacity(grid.len()), seen: Vec::with_capacity(grid.len()) };
        for j in 0..n {
            for i in 0..n {
                let s = grid[(j * n + i) as usize];
                let y = s.h * ex;
                m.pos.push(V3::new(((o.0 + i) * step) as f32 + 0.5, y, ((o.1 + j) * step) as f32 + 0.5));
                let nrm = V3::new(-(at(i + 1, j) - at(i - 1, j)) / (2.0 * sf), 1.0, -(at(i, j + 1) - at(i, j - 1)) / (2.0 * sf)).norm();
                let lit = if !s.seen {
                    1.0
                } else if s.water {
                    0.95 + 0.1 * r01(o.0 + i, o.1 + j, 0x3A7)
                } else {
                    0.42 + 0.78 * nrm.dot(sun).max(0.0)
                };
                m.col.push(s.col.map(|c| c * lit));
                m.seen.push(s.seen);
            }
        }
        self.mesh = Some(m);
        self.mesh.as_ref().unwrap()
    }
}

/// Draw the relief for `req` into the RGBA frame `px` (`fw` x `fh`).
pub fn draw(px: &mut [u8], fw: i32, fh: i32, world: &World, req: &Req, cache: &mut Cache) {
    let (rx, ry) = (req.rect.0.max(0), req.rect.1.max(0));
    let rw = (req.rect.0 + req.rect.2).min(fw) - rx;
    let rh = (req.rect.1 + req.rect.3).min(fh) - ry;
    if rw <= 0 || rh <= 0 || px.len() < (fw * fh * 4) as usize {
        return;
    }
    let cam = req.cam;
    let eye = Eye::new(&cam, rw, rh);
    // Everything is gathered, then filled in parallel row bands.
    let mut out: Vec<[Pv; 3]> = Vec::with_capacity((GRID * GRID * 2 + GRID * 8) as usize);

    let mesh = cache.mesh(world, &req.seen, req.seen_key, &cam);
    let n = GRID + 1;
    let haze = |c: [f32; 3], iz: f32| {
        let t = ((1.0 / iz - eye.dist * 0.7) / (eye.dist * 1.2)).clamp(0.0, 0.45);
        super::mix3(c, HAZE, t)
    };
    let pv: Vec<Option<Pv>> = mesh
        .pos
        .iter()
        .zip(&mesh.col)
        .map(|(&p, &c)| eye.project(p).map(|(x, y, iz)| Pv { x, y, iz, c: haze(c, iz) }))
        .collect();
    for j in 0..GRID {
        for i in 0..GRID {
            let k = (j * n + i) as usize;
            let (a, b, c, d) = (pv[k], pv[k + 1], pv[k + n as usize], pv[k + n as usize + 1]);
            if let (Some(a), Some(b), Some(c), Some(d)) = (a, b, c, d) {
                out.push([a, b, d]);
                out.push([a, d, c]);
            }
        }
    }
    // The diorama's sides, down to a common foot.
    let ex = cam.exag();
    let edges: Vec<(usize, usize, f32)> = (0..GRID)
        .flat_map(|t| {
            [
                ((t) as usize, (t + 1) as usize, 0.55),
                ((GRID * n + t) as usize, (GRID * n + t + 1) as usize, 0.40),
                ((t * n) as usize, ((t + 1) * n) as usize, 0.48),
                ((t * n + GRID) as usize, ((t + 1) * n + GRID) as usize, 0.36),
            ]
        })
        .collect();
    for (a, b, lit) in edges {
        let foot = |k: usize| V3::new(mesh.pos[k].x, BASE_H * ex, mesh.pos[k].z);
        let wall = |k: usize| if mesh.seen[k] { [0.30, 0.24, 0.18] } else { [0.10, 0.11, 0.13] }.map(|c| c * lit);
        let pts = [(mesh.pos[a], wall(a)), (mesh.pos[b], wall(b)), (foot(b), wall(b)), (foot(a), wall(a))];
        let q: Vec<Option<Pv>> = pts.iter().map(|&(p, c)| eye.project(p).map(|(x, y, iz)| Pv { x, y, iz, c })).collect();
        if let (Some(a), Some(b), Some(c), Some(d)) = (q[0], q[1], q[2], q[3]) {
            out.push([a, b, c]);
            out.push([a, c, d]);
        }
    }

    // Markers stand on the meshed ground at their nearest sample.
    let step = cam.step();
    let o = cam.origin();
    let ground = |(x, y): (i32, i32)| -> Option<(V3, bool)> {
        let (i, j) = (x.div_euclid(step) - o.0, y.div_euclid(step) - o.1);
        if !(0..n).contains(&i) || !(0..n).contains(&j) {
            return None;
        }
        let k = (j * n + i) as usize;
        Some((mesh.pos[k], mesh.seen[k]))
    };
    let sz = step as f32;
    let mut tris: Vec<Tri> = Vec::new();
    if world.dim == Dimension::Surface {
        let span = GRID * step;
        let (x0, y0) = (o.0 * step, o.1 * step);
        let mut towns: Vec<(i32, i32)> = crate::world::villages_in_rect(x0, y0, x0 + span, y0 + span, world.seed).iter().map(|v| (v.ax, v.ay)).collect();
        towns.push(home_centre());
        for t in towns {
            if let Some((g, true)) = ground(t) {
                block(&mut tris, g, 1.1 * sz, 1.6 * sz, [0.80, 0.76, 0.66]);
                spire(&mut tris, V3::new(g.x, g.y + 1.6 * sz, g.z), 1.4 * sz, 1.8 * sz, [0.62, 0.22, 0.16]);
            }
        }
    }
    for &f in req.finds.iter() {
        if let Some((g, true)) = ground(f) {
            let r = 0.6 * sz;
            spire(&mut tris, V3::new(g.x, g.y + 1.2 * sz, g.z), r, -1.2 * sz, [0.85, 0.68, 0.20]);
            spire(&mut tris, V3::new(g.x, g.y + 1.2 * sz, g.z), r, 1.2 * sz, [0.95, 0.80, 0.30]);
        }
    }
    if let Some((g, _)) = req.camp.and_then(ground) {
        spire(&mut tris, g, 1.3 * sz, 1.8 * sz, [0.85, 0.48, 0.18]);
    }
    if let Some((g, _)) = ground(req.player) {
        block(&mut tris, g, 0.45 * sz, 3.6 * sz, [0.92, 0.88, 0.80]);
        spire(&mut tris, V3::new(g.x, g.y + 3.6 * sz, g.z), 1.0 * sz, -1.4 * sz, [0.95, 0.25, 0.18]);
        spire(&mut tris, V3::new(g.x, g.y + 3.6 * sz, g.z), 1.0 * sz, 1.0 * sz, [1.0, 0.35, 0.25]);
    }
    let sun = V3::new(-0.45, 0.75, -0.50).norm();
    for t in tris {
        let nrm = t.p[1].sub(t.p[0]).cross(t.p[2].sub(t.p[0])).norm();
        let lit = 0.5 + 0.55 * nrm.dot(sun).abs();
        let c = t.c.map(|c| c * lit);
        let q: Vec<Option<Pv>> = t.p.iter().map(|&p| eye.project(p).map(|(x, y, iz)| Pv { x, y, iz, c })).collect();
        if let (Some(a), Some(b), Some(c)) = (q[0], q[1], q[2]) {
            out.push([a, b, c]);
        }
    }
    const BAND: i32 = 24;
    let rows = &mut px[(ry * fw * 4) as usize..((ry + rh) * fw * 4) as usize];
    rows.par_chunks_mut((BAND * fw * 4) as usize).enumerate().for_each(|(k, band)| {
        let b0 = k as i32 * BAND;
        let b1 = (b0 + BAND).min(rh);
        let mut depth = vec![0.0f32; ((b1 - b0) * rw) as usize];
        let mut ras = Ras { px: band, fw, rx, rw, rh, b0, b1, depth: &mut depth };
        ras.sky();
        for t in &out {
            ras.tri(t[0], t[1], t[2]);
        }
    });
}

/// Middle of the home village, where its label goes.
pub fn home_centre() -> (i32, i32) {
    (0, (crate::world::HOME_Y0 + crate::world::HOME_Y1) / 2)
}

struct Tri {
    p: [V3; 3],
    c: [f32; 3],
}

/// A square post of half-width `r` and height `h` standing on `g`.
fn block(out: &mut Vec<Tri>, g: V3, r: f32, h: f32, c: [f32; 3]) {
    let at = |dx: f32, y: f32, dz: f32| V3::new(g.x + dx, g.y + y, g.z + dz);
    let corners = [(-r, -r), (r, -r), (r, r), (-r, r)];
    for e in 0..4 {
        let (a, b) = (corners[e], corners[(e + 1) % 4]);
        let (p0, p1, p2, p3) = (at(a.0, 0.0, a.1), at(b.0, 0.0, b.1), at(b.0, h, b.1), at(a.0, h, a.1));
        out.push(Tri { p: [p0, p1, p2], c });
        out.push(Tri { p: [p0, p2, p3], c });
    }
    let top = corners.map(|(x, z)| at(x, h, z));
    out.push(Tri { p: [top[0], top[1], top[2]], c });
    out.push(Tri { p: [top[0], top[2], top[3]], c });
}

/// A four-sided pyramid on base centre `g`, apex `h` up (down if negative).
fn spire(out: &mut Vec<Tri>, g: V3, r: f32, h: f32, c: [f32; 3]) {
    let apex = V3::new(g.x, g.y + h, g.z);
    let corners = [(-r, -r), (r, -r), (r, r), (-r, r)].map(|(x, z)| V3::new(g.x + x, g.y, g.z + z));
    for e in 0..4 {
        out.push(Tri { p: [corners[e], corners[(e + 1) % 4], apex], c });
    }
}

#[derive(Clone, Copy)]
struct Pv {
    x: f32,
    y: f32,
    iz: f32,
    c: [f32; 3],
}

/// Display encoding, as the world renderer's.
fn lut() -> &'static [u8; 1024] {
    static L: std::sync::OnceLock<[u8; 1024]> = std::sync::OnceLock::new();
    L.get_or_init(|| std::array::from_fn(|i| ((i as f32 / 1023.0).powf(1.0 / 1.9) * 255.0) as u8))
}

#[inline]
fn enc(c: f32) -> u8 {
    lut()[(c.clamp(0.0, 1.0) * 1023.0) as usize]
}

/// A z-buffered Gouraud triangle filler over rect rows `b0..b1`; `px`
/// starts at the frame row of `b0`.
struct Ras<'a> {
    px: &'a mut [u8],
    fw: i32,
    rx: i32,
    rw: i32,
    rh: i32,
    b0: i32,
    b1: i32,
    depth: &'a mut [f32],
}

impl Ras<'_> {
    fn sky(&mut self) {
        for y in self.b0..self.b1 {
            let c = super::mix3(SKY_TOP, SKY_LOW, y as f32 / self.rh.max(1) as f32).map(enc);
            let row = ((y - self.b0) * self.fw + self.rx) as usize * 4;
            for p in self.px[row..row + self.rw as usize * 4].chunks_exact_mut(4) {
                p.copy_from_slice(&[c[0], c[1], c[2], 255]);
            }
        }
    }

    fn tri(&mut self, a: Pv, b: Pv, c: Pv) {
        let area = (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
        if area.abs() < 1e-4 {
            return;
        }
        let x0 = a.x.min(b.x).min(c.x).floor().max(0.0) as i32;
        let x1 = (a.x.max(b.x).max(c.x).ceil() as i32).min(self.rw - 1);
        let y0 = (a.y.min(b.y).min(c.y).floor() as i32).max(self.b0);
        let y1 = (a.y.max(b.y).max(c.y).ceil() as i32).min(self.b1 - 1);
        if x0 > x1 || y0 > y1 {
            return;
        }
        let inv = 1.0 / area;
        // Barycentric weights of b and c, linear in screen space.
        let wb = |x: f32, y: f32| ((x - a.x) * (c.y - a.y) - (y - a.y) * (c.x - a.x)) * inv;
        let wc = |x: f32, y: f32| ((b.x - a.x) * (y - a.y) - (b.y - a.y) * (x - a.x)) * inv;
        let (dbx, dcx) = ((c.y - a.y) * inv, -(b.y - a.y) * inv);
        const E: f32 = -1e-4;
        for y in y0..=y1 {
            let py = y as f32 + 0.5;
            let fx = x0 as f32 + 0.5;
            let (mut u, mut v) = (wb(fx, py), wc(fx, py));
            let drow = ((y - self.b0) * self.rw) as usize;
            let prow = ((y - self.b0) * self.fw + self.rx) as usize;
            for x in x0..=x1 {
                let w = 1.0 - u - v;
                if u >= E && v >= E && w >= E {
                    let iz = a.iz * w + b.iz * u + c.iz * v;
                    let di = drow + x as usize;
                    if iz > self.depth[di] {
                        self.depth[di] = iz;
                        let p = (prow + x as usize) * 4;
                        for ch in 0..3 {
                            self.px[p + ch] = enc(a.c[ch] * w + b.c[ch] * u + c.c[ch] * v);
                        }
                        self.px[p + 3] = 255;
                    }
                }
                u += dbx;
                v += dcx;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen_square(r: i32) -> HashSet<(i32, i32)> {
        let mut s = HashSet::new();
        for y in -r..=r {
            for x in -r..=r {
                s.insert((x, y));
            }
        }
        s
    }

    #[test]
    fn sampler_respects_the_explored_mask() {
        let world = World::new(0xC0FFEE);
        let seen = seen_square(4);
        let inside = sample(&world, &seen, 3, 3);
        assert!(inside.seen);
        let far = (crate::app::MAP_CELL_W * 50, crate::app::MAP_CELL_H * 50);
        let out = sample(&world, &seen, far.0, far.1);
        assert!(!out.seen && !out.water);
        assert_eq!(out.h, LAND_H, "fog must not leak the relief under it");
        // Unexplored samples are the same whatever the world holds there.
        let other = World::new(7);
        assert_eq!(sample(&other, &seen, far.0, far.1), out);
    }

    #[test]
    fn mesh_is_non_empty_and_cached() {
        let world = World::new(0xC0FFEE);
        let seen = seen_square(6);
        let key = seen_key(&seen);
        let cam = MapCam::at((0, 0));
        let mut cache = Cache::default();
        let m = cache.mesh(&world, &seen, key, &cam);
        assert_eq!(m.len(), ((GRID + 1) * (GRID + 1)) as usize);
        assert!(m.seen_count() > 0);
        let sampled = cache.levels[&cam.step()].len();
        // A rotation reuses the mesh; a pan only samples the new edge.
        let mut c2 = cam;
        c2.rotate(1.0);
        cache.mesh(&world, &seen, key, &c2);
        assert_eq!(cache.levels[&cam.step()].len(), sampled);
        c2.yaw = 0.0;
        c2.pan(1.0, 0.0);
        cache.mesh(&world, &seen, key, &c2);
        let grown = cache.levels[&cam.step()].len() - sampled;
        assert!(grown <= ((GRID + 1) * 8 + 8) as usize, "{grown}");
        // Exploring more invalidates.
        let before = cache.mesh(&world, &seen, key, &c2).seen_count();
        let kept = cache.levels[&cam.step()].len();
        let more = seen_square(7);
        let after = cache.mesh(&world, &more, seen_key(&more), &c2).seen_count();
        assert!(after > before, "exploring must rebuild the mesh");
        assert!(cache.levels[&cam.step()].len() >= kept, "and keep the terrain sampled");
    }

    #[test]
    fn camera_controls_clamp() {
        let mut c = MapCam::at((10, 10));
        for _ in 0..20 {
            c.zoom_by(1);
        }
        assert_eq!(c.step(), ZOOMS[0]);
        for _ in 0..20 {
            c.zoom_by(-1);
        }
        assert_eq!(c.step(), *ZOOMS.last().unwrap());
        c.tilt(10.0);
        assert_eq!(c.pitch, PITCH_MAX);
        c.tilt(-10.0);
        assert_eq!(c.pitch, PITCH_MIN);
        c.rotate(-0.5);
        assert!((0.0..std::f32::consts::TAU).contains(&c.yaw));
        for _ in 0..100 {
            c.pan(1.0, 1.0);
        }
        c.clamp_to((-40, -20, 40, 20));
        assert!(c.focus.0 <= 41.0 && c.focus.1 <= 21.0 && c.focus.0 >= -40.0);
        // Forward at yaw 0 is north.
        let mut n = MapCam::at((0, 0));
        n.pan(0.0, 1.0);
        assert!(n.focus.1 < 0.0 && (n.focus.0 - 0.5).abs() < 1e-3);
    }

    #[test]
    fn draws_relief_over_the_rect_only() {
        let world = World::new(0xC0FFEE);
        let seen = Arc::new(seen_square(10));
        let (w, h) = (320, 200);
        let mut px = vec![0u8; (w * h * 4) as usize];
        let req = Req {
            cam: MapCam::at((0, 0)),
            rect: (20, 10, 280, 180),
            seen_key: seen_key(&seen),
            seen,
            player: (0, 0),
            camp: None,
            finds: Arc::new(vec![]),
        };
        draw(&mut px, w, h, &world, &req, &mut Cache::default());
        assert_eq!(&px[0..4], &[0, 0, 0, 0], "outside the rect is untouched");
        let mid = ((110 * w + 160) * 4) as usize;
        assert_eq!(px[mid + 3], 255);
    }

    /// `cargo test --release relief_timing -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn relief_timing() {
        let world = World::new(0xC0FFEE);
        let seen = Arc::new(seen_square(40));
        let (w, h) = (1600, 900);
        let mut px = vec![0u8; (w * h * 4) as usize];
        let mut req = Req {
            cam: MapCam::at((0, -20)),
            rect: (0, 0, w, h),
            seen_key: seen_key(&seen),
            seen,
            player: (0, -20),
            camp: Some((10, -10)),
            finds: Arc::new(vec![(30, 5)]),
        };
        let mut cache = Cache::default();
        let t = std::time::Instant::now();
        let _ = sample(&world, &req.seen, 0, 0);
        let init = t.elapsed();
        let t = std::time::Instant::now();
        draw(&mut px, w, h, &world, &req, &mut cache);
        let cold = t.elapsed();
        let t = std::time::Instant::now();
        req.cam.zoom_by(-1);
        draw(&mut px, w, h, &world, &req, &mut cache);
        let zoom = t.elapsed();
        req.cam.zoom_by(1);
        println!("relief: world init {init:?}, new zoom level {zoom:?}");
        let mut warm = std::time::Duration::ZERO;
        for k in 0..10 {
            req.cam.rotate(0.1 * k as f32);
            let t = std::time::Instant::now();
            draw(&mut px, w, h, &world, &req, &mut cache);
            warm += t.elapsed();
        }
        println!("relief {w}x{h}: cold {:?}, warm avg {:?}", cold, warm / 10);
        if let Ok(f) = std::fs::File::create("/tmp/fishcli-relief.png") {
            let mut e = png::Encoder::new(std::io::BufWriter::new(f), w as u32, h as u32);
            e.set_color(png::ColorType::Rgba);
            e.set_depth(png::BitDepth::Eight);
            let _ = e.write_header().and_then(|mut wr| wr.write_image_data(&px));
        }
    }
}

