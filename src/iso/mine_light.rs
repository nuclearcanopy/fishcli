//! Mines lighting: the dark, the torches and lanterns, the player's lamp,
//! and the frame's emissive lights. See docs/context/mine-lighting.md.

use super::{r01, h2, smoothab, Cam, Light, Mesh, Site, PX, V3, WRIGHT};
use crate::mines::{self, Feature};
use crate::world::Tile;
use std::collections::HashMap;
use std::f32::consts::TAU;
use std::sync::Arc;

// ---- the dark ---------------------------------------------------------

/// Sky (void) colour underground.
pub(super) const VOID: [f32; 3] = [0.004, 0.004, 0.006];
/// Ambient from above and bounced from below: cool and low.
pub(super) const AMB: [f32; 3] = [0.185, 0.198, 0.245];
pub(super) const AMB_DN: [f32; 3] = [0.085, 0.080, 0.076];
/// The most lights `Relight` keeps, nearest the player first.
pub(super) const CAP: usize = 40;
/// Pool brightness steps: finer than the surface's, for soft firelight.
pub(super) const STEPS: f32 = 32.0;

// ---- the light list ---------------------------------------------------

/// A frame's emissive lights. Every `Mesh` carries one (`Mesh::lights`),
/// so any builder can register a source where it draws it:
/// `t.lights.push(pos, rgb, radius, flicker)`. `pos` is the local world
/// point `Cam::project` takes; `radius` is in world units (capped at
/// `LIGHT_REACH`); `flicker` is the depth of the flame wobble, 0 steady.
#[derive(Default)]
pub(crate) struct LightSet {
    v: Vec<Light>,
}

impl LightSet {
    pub(crate) fn push(&mut self, pos: V3, rgb: [f32; 3], radius: f32, flicker: f32) {
        self.v.push(Light { p: pos, rgb, reach: radius, out: (0.0, 0.0), flick: flicker });
    }
    pub(super) fn add(&mut self, l: Light) {
        self.v.push(l);
    }
    pub(super) fn iter(&self) -> std::slice::Iter<'_, Light> {
        self.v.iter()
    }
    pub(super) fn clear(&mut self) {
        self.v.clear();
    }
}

/// Brightness wobble of light `l` at `wave`, phase keyed on the world so
/// it holds as the view walks. Shared with `Relight`.
pub(super) fn flicker(l: &Light, player: (i32, i32), wave: f32) -> f32 {
    let ph = r01(((l.p.x + player.0 as f32) * 8.0) as i32, ((l.p.z + player.1 as f32) * 8.0) as i32, 0x11C7) * TAU;
    1.0 + l.flick * (0.6 * (wave * 1.3 + ph).sin() + 0.4 * (wave * 3.1 + ph * 2.0).sin())
}

// ---- placement --------------------------------------------------------

/// A light fixture standing on a mine floor cell.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Fixture {
    /// Torch in a bracket on the wall to the west (`true`) or north.
    /// Those are the faces the camera sees.
    Torch { west: bool },
    /// Lantern on a timber post, where passages open out.
    Lantern,
}

const TORCH_CELL: i32 = 5;
const LANTERN_CELL: i32 = 12;

fn wall(t: Tile) -> bool {
    matches!(t, Tile::CaveWall | Tile::OreRock | Tile::Stalactite)
}

fn floor(t: Tile) -> bool {
    matches!(t, Tile::CaveFloor | Tile::Pebble)
}

fn mount<F: Fn(i32, i32) -> Tile>(tile: &F, x: i32, y: i32) -> Option<bool> {
    if !floor(tile(x, y)) {
        return None;
    }
    if wall(tile(x, y - 1)) {
        Some(false)
    } else if wall(tile(x - 1, y)) {
        Some(true)
    } else {
        None
    }
}

fn open_hub<F: Fn(i32, i32) -> Tile>(tile: &F, x: i32, y: i32) -> bool {
    if !floor(tile(x, y)) {
        return false;
    }
    let mut n = 0;
    for j in -2..=2 {
        for i in -2..=2 {
            let t = tile(x + i, y + j);
            if wall(t) && i.abs() <= 1 && j.abs() <= 1 {
                return false;
            }
            n += !wall(t) as i32;
        }
    }
    n >= 21
}

/// The lowest-hash candidate of each lattice cell over `[x0, x1] x [y0, y1]`.
fn winners<F: Fn(i32, i32) -> Tile, C: Fn(&F, i32, i32) -> bool>(
    tile: &F,
    (x0, y0, x1, y1): (i32, i32, i32, i32),
    cell: i32,
    salt: u32,
    keep: impl Fn(i32, i32) -> bool,
    cand: C,
    mut put: impl FnMut(i32, i32),
) {
    for cy in y0.div_euclid(cell)..=y1.div_euclid(cell) {
        for cx in x0.div_euclid(cell)..=x1.div_euclid(cell) {
            if !keep(cx, cy) {
                continue;
            }
            let mut best: Option<(u32, i32, i32)> = None;
            for y in cy * cell..(cy + 1) * cell {
                for x in cx * cell..(cx + 1) * cell {
                    let h = h2(x, y, salt);
                    if best.is_none_or(|b| h < b.0) && cand(tile, x, y) {
                        best = Some((h, x, y));
                    }
                }
            }
            if let Some((_, x, y)) = best {
                put(x, y);
            }
        }
    }
}

/// Is this feature a hub (a room galleries open into)?
fn hub_feat(f: Feature) -> bool {
    matches!(f, Feature::Cavern | Feature::Junction | Feature::Grotto | Feature::Camp | Feature::Pool | Feature::Crypt)
}

/// Every fixture in a window, keyed on world cell, from the mine's layout
/// (`crate::mines`): a lantern at each hub (two in a big one), off the
/// track and the lanes; torches at gallery mouths and on every other
/// timber set; then wall torches on a `TORCH_CELL` lattice for what is
/// left (crawls, cavern walls). Torches keep 4 apart, lanterns 8.
pub(super) fn plan<F: Fn(i32, i32) -> Tile>(tile: &F, seed: u32, win: (i32, i32, i32, i32)) -> HashMap<(i32, i32), Fixture> {
    // Margin so spacing near the window edge sees its neighbours.
    let (x0, y0, x1, y1) = (win.0 - LANTERN_CELL, win.1 - LANTERN_CELL, win.2 + LANTERN_CELL, win.3 + LANTERN_CELL);
    let rail = |x: i32, y: i32| mines::rail_at(x, y, seed).is_some();
    let lane = |x: i32, y: i32| mines::lane_at(x, y, seed);
    let mut m = HashMap::new();
    // Lanterns.
    let (cx, cy) = ((x0 + x1) / 2, (y0 + y1) / 2);
    let mut lanterns: Vec<(i32, i32)> = Vec::new();
    let mut hubs = mines::hubs_near(cx, cy, (x1 - x0).max(y1 - y0) / 2, seed);
    hubs.sort_by_key(|h| (h.x, h.y));
    for hb in hubs {
        let mut c: Vec<(u32, i32, i32)> = Vec::new();
        let reach = (hb.r - 1).max(2);
        for y in hb.y - reach..=hb.y + reach {
            for x in hb.x - reach..=hb.x + reach {
                if x < x0 || y < y0 || x > x1 || y > y1 || rail(x, y) || lane(x, y) || !open_hub(tile, x, y) {
                    continue;
                }
                // Near the middle, a step off it, so the light falls on the
                // meeting of the ways.
                let d = (x - hb.x).abs() + (y - hb.y).abs();
                let by_track = [(0, -1), (1, 0), (0, 1), (-1, 0)].iter().any(|&(i, j)| rail(x + i, y + j));
                c.push(((d - 2).unsigned_abs() * 64 + by_track as u32 * 256 + h2(x, y, 0x1A48) % 64, x, y));
            }
        }
        c.sort();
        let n = if hb.r >= 6 { 2 } else { 1 };
        let mut put = 0;
        for &(_, x, y) in &c {
            if put < n && lanterns.iter().all(|k| (k.0 - x).abs().max((k.1 - y).abs()) >= 8) {
                lanterns.push((x, y));
                put += 1;
            }
        }
    }
    for &p in &lanterns {
        m.insert(p, Fixture::Lantern);
    }
    // Torches: mouths first, then timber sets in order along the way.
    let mut mouths = Vec::new();
    let mut sets = Vec::new();
    for y in y0..=y1 {
        for x in x0..=x1 {
            let f = mines::feature_at(x, y, seed);
            if !matches!(f, Feature::Gallery | Feature::Drift | Feature::Crawl) {
                continue;
            }
            if lane(x, y) && [(0, -1), (1, 0), (0, 1), (-1, 0)].iter().any(|&(dx, dy)| lane(x + dx, y + dy) && hub_feat(mines::feature_at(x + dx, y + dy, seed))) {
                let best = (-1..=1)
                    .flat_map(|j| (-1..=1).map(move |i| (x + i, y + j)))
                    .filter(|&(a, b)| !rail(a, b) && mount(tile, a, b).is_some())
                    .min_by_key(|&(a, b)| h2(a, b, 0x70C5));
                mouths.extend(best);
            }
            if f != Feature::Crawl {
                if let Some(along_x) = mines::timber_at(x, y, seed) {
                    // The wall the set's post stands against: north or west.
                    let (sx, sy) = if along_x { (0, -1) } else { (-1, 0) };
                    let (mut a, mut b) = (x, y);
                    for _ in 0..2 {
                        if floor(tile(a + sx, b + sy)) {
                            (a, b) = (a + sx, b + sy);
                        }
                    }
                    if mount(tile, a, b) == Some(!along_x) && !rail(a, b) {
                        sets.push((a, b));
                    }
                }
            }
        }
    }
    mouths.sort_by_key(|&(x, y)| h2(x, y, 0x70C4));
    sets.sort_by_key(|&(x, y)| (x + y, x));
    let mut torches: Vec<(i32, i32)> = Vec::new();
    let keep = |p: (i32, i32), gap: i32, torches: &mut Vec<(i32, i32)>| {
        if !m.contains_key(&p) && torches.iter().all(|k| (k.0 - p.0).abs().max((k.1 - p.1).abs()) >= gap) {
            torches.push(p);
        }
    };
    for p in mouths.into_iter().chain(sets) {
        keep(p, 4, &mut torches);
    }
    // The rest of the mine: one wall torch per lattice cell, lowest hash.
    let mut v = Vec::new();
    winners(tile, (x0, y0, x1, y1), TORCH_CELL, 0x70C4, |_, _| true, |t, x, y| mount(t, x, y).is_some() && !rail(x, y), |x, y| v.push((x, y)));
    v.sort_by_key(|&(x, y)| h2(x, y, 0x70C4));
    for p in v {
        keep(p, 5, &mut torches);
    }
    for p in torches {
        if let Some(west) = mount(tile, p.0, p.1) {
            m.insert(p, Fixture::Torch { west });
        }
    }
    m
}

type Plan = Arc<HashMap<(i32, i32), Fixture>>;

thread_local! {
    static PLAN: std::cell::RefCell<Option<Plan>> = const { std::cell::RefCell::new(None) };
}

/// `plan`, kept per thread until the tile window is rebuilt (`fresh`).
pub(super) fn planned<F: Fn(i32, i32) -> Tile>(fresh: bool, tile: &F, seed: u32, win: (i32, i32, i32, i32)) -> Arc<HashMap<(i32, i32), Fixture>> {
    PLAN.with(|c| {
        let mut c = c.borrow_mut();
        match c.as_ref() {
            Some(p) if !fresh => p.clone(),
            _ => {
                let p = Arc::new(plan(tile, seed, win));
                *c = Some(p.clone());
                p
            }
        }
    })
}

// ---- models -----------------------------------------------------------

const TORCH_RGB: [f32; 3] = [1.15, 0.62, 0.26];
const LANTERN_RGB: [f32; 3] = [1.05, 0.78, 0.42];
const CARRY_RGB: [f32; 3] = [1.20, 1.00, 0.70];
const IRON: [f32; 3] = [0.16, 0.15, 0.15];
const TIMBER: [f32; 3] = [0.30, 0.21, 0.13];

impl<SH, G> Site<'_, SH, G>
where
    SH: Fn(V3, [f32; 3], f32) -> [f32; 3],
    G: Fn(f32, f32) -> f32,
{
    /// Register an emissive light at a model point: the `LightSet::push`
    /// of a builder working in model space.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit(&self, t: &mut Mesh, x: f32, y: f32, z: f32, rgb: [f32; 3], radius: f32, flicker: f32) {
        t.lights.push(self.v(x, y, z), rgb, radius, flicker);
    }

    /// A licking flame at `(x, y, z)`, `h` tall: an outer tongue and a
    /// hot core, blended, swaying with `wave`.
    fn tongue(&self, gl: &mut Mesh, x: f32, y: f32, z: f32, h: f32, ph: f32) {
        let w = self.wave;
        let lick = 1.0 + 0.18 * (w * 1.9 + ph).sin() + 0.10 * (w * 4.3 + ph * 1.7).sin();
        let sway = 0.025 * (w * 1.3 + ph * 0.7).sin();
        let (bx, bz) = (WRIGHT.x, WRIGHT.z);
        for (hw, hh, col, a) in [(0.07f32, h * lick, [1.0, 0.46, 0.10], 0.70), (0.035, h * 0.55 * lick, [1.0, 0.90, 0.55], 0.95)] {
            let hw = hw.max(PX * 0.5);
            gl.tri_blend(
                self.p(x - bx * hw, y, z - bz * hw),
                self.p(x + bx * hw, y, z + bz * hw),
                self.p(x + sway, y + hh, z + sway),
                col,
                a,
                false,
            );
            gl.tri_blend(
                self.p(x - bx * hw, y, z - bz * hw),
                self.p(x + bx * hw, y, z + bz * hw),
                self.p(x, y - hw * 0.8, z),
                col,
                a,
                false,
            );
        }
    }

    /// A fixture on this site's cell.
    pub(super) fn fixture(&self, t: &mut Mesh, gl: &mut Mesh, f: Fixture) {
        let ph = r01(self.wx, self.wy, 0xF1A3) * TAU;
        match f {
            Fixture::Torch { west } => {
                // Along the wall: `a` across the face, `o` out of it.
                let at = |o: f32, y: f32, a: f32| if west { [-0.5 + o, y, a] } else { [a, y, -0.5 + o] };
                let y = 0.92;
                let lo = |o: f32, y: f32, a: f32, o1: f32, y1: f32, a1: f32| {
                    let (p, q) = (at(o, y, a), at(o1, y1, a1));
                    [p[0].min(q[0]), p[1].min(q[1]), p[2].min(q[2])]
                };
                let hi = |o: f32, y: f32, a: f32, o1: f32, y1: f32, a1: f32| {
                    let (p, q) = (at(o, y, a), at(o1, y1, a1));
                    [p[0].max(q[0]), p[1].max(q[1]), p[2].max(q[2])]
                };
                // Wall plate, the cup ring and the stave.
                self.bx(t, lo(0.0, y - 0.16, -0.05, 0.035, y + 0.02, 0.05), hi(0.0, y - 0.16, -0.05, 0.035, y + 0.02, 0.05), IRON);
                self.limb(t, at(0.03, y - 0.10, 0.0), at(0.15, y + 0.10, 0.0), 0.9, TIMBER);
                self.bx(t, lo(0.11, y + 0.04, -0.035, 0.19, y + 0.10, 0.035), hi(0.11, y + 0.04, -0.035, 0.19, y + 0.10, 0.035), IRON);
                let f = at(0.155, y + 0.11, 0.0);
                self.tongue(gl, f[0], f[1], f[2], 0.30, ph);
                self.glow(gl, f[0], f[1] + 0.07, f[2], 0.16, [1.0, 0.55, 0.18], 0.22);
                let l = at(0.30, y + 0.18, 0.0);
                self.emit(t, l[0], l[1], l[2], TORCH_RGB, 4.2, 0.22);
            }
            Fixture::Lantern => {
                // Post on the north-west corner, arm out toward the eye.
                let (px, pz) = (-0.30, -0.30);
                let top = 1.40;
                self.bx(t, [px - 0.05, 0.0, pz - 0.05], [px + 0.05, top, pz + 0.05], TIMBER);
                self.bx(t, [px - 0.04, top - 0.08, pz - 0.04], [px + 0.30, top, pz + 0.04], TIMBER);
                // Chain, then the lantern: cap, glass, base.
                let (lx, lz) = (px + 0.25, pz);
                let ly = top - 0.32;
                self.limb(t, [lx, top - 0.08, lz], [lx, ly + 0.14, lz], 0.5, IRON);
                self.bx(t, [lx - 0.06, ly + 0.10, lz - 0.06], [lx + 0.06, ly + 0.14, lz + 0.06], IRON);
                self.bx(t, [lx - 0.05, ly - 0.06, lz - 0.05], [lx + 0.05, ly + 0.10, lz + 0.05], [1.0, 0.86, 0.52]);
                self.bx(t, [lx - 0.06, ly - 0.09, lz - 0.06], [lx + 0.06, ly - 0.06, lz + 0.06], IRON);
                self.glow(gl, lx, ly + 0.02, lz + 0.06, 0.05, [1.0, 0.96, 0.75], 0.9);
                self.glow(gl, lx, ly + 0.02, lz + 0.06, 0.20, [1.0, 0.70, 0.30], 0.18);
                self.emit(t, lx, ly, lz + 0.1, LANTERN_RGB, 4.5, 0.05);
            }
        }
    }

    /// The lantern the player carries at his side, and its light.
    /// `off` is the walk slide, `face` the way he faces.
    pub(super) fn carried(&self, t: &mut Mesh, gl: &mut Mesh, off: (f32, f32), face: (f32, f32)) {
        // At the hip on the side nearer the eye, swinging with the walk.
        let side = if face.0 - face.1 > 0.0 { 1.0 } else { -1.0 };
        let (rx, rz) = (-face.1 * side, face.0 * side);
        let sw = 0.02 * (self.wave * 0.9).sin();
        let (lx, lz) = (off.0 + rx * 0.20 + face.0 * 0.04 + sw, off.1 + rz * 0.20 + face.1 * 0.04);
        let g = (self.ground)(self.cx + off.0, self.cz + off.1) - self.gy;
        let ly = g + 0.42;
        self.bx(t, [lx - 0.035, ly + 0.07, lz - 0.035], [lx + 0.035, ly + 0.095, lz + 0.035], IRON);
        self.bx(t, [lx - 0.03, ly - 0.03, lz - 0.03], [lx + 0.03, ly + 0.07, lz + 0.03], [1.0, 0.88, 0.55]);
        self.glow(gl, lx, ly + 0.02, lz, 0.16, [1.0, 0.72, 0.34], 0.20);
        self.emit(t, lx, ly + 0.35, lz, CARRY_RGB, 4.5, 0.05);
    }
}

// ---- the murk and the flares -------------------------------------------

/// A screen-space spot of additive light: a flame's halo or a dust mote.
struct Flare {
    sx: f32,
    sy: f32,
    sd: f32,
    r: f32,
    rgb: [f32; 3],
}

/// Underground post: the ambient dies with distance from the player into
/// a cool murk, lit pixels keep what the lights added, and every flame
/// gets a halo and a few motes drifting in its light.
pub(super) struct Murk {
    cam: Cam,
    is: f32,
    rxh: V3,
    ryh: V3,
    /// The player's feet, local world.
    me: V3,
    flares: Vec<Flare>,
    /// Per row band of `BAND` rows, the flares that touch it.
    bins: Vec<Vec<u16>>,
}

const BAND: usize = 8;
/// Ambient falloff, in tiles from the player.
const NEAR: f32 = 4.5;
const FAR: f32 = 22.0;
/// What the ambient keeps at `FAR`.
const FLOOR: f32 = 0.45;
const FOG: [f32; 3] = [0.010, 0.013, 0.020];
const MOTES: u32 = 7;
/// How much ambient a rock top loses against the floor.
const TOPS: f32 = 0.35;

impl Murk {
    pub(super) fn new<'a>(cam: &Cam, lh: i32, lights: impl Iterator<Item = &'a Light>, me: V3, player: (i32, i32), wave: f32) -> Self {
        let s = (cam.rx.x * cam.rx.x + cam.rx.z * cam.rx.z).sqrt();
        let is = 1.0 / s;
        let rxh = V3::new(cam.rx.x * is, cam.rx.y * is, cam.rx.z * is);
        let ryh = V3::new(cam.ry.x * is, cam.ry.y * is, cam.ry.z * is);
        // The same nearest `CAP` that `Relight` keeps.
        let o = cam.origin;
        let mut ls: Vec<&Light> = lights.collect();
        ls.sort_by(|a, b| ((a.p.x - o.x).powi(2) + (a.p.z - o.z).powi(2)).total_cmp(&((b.p.x - o.x).powi(2) + (b.p.z - o.z).powi(2))));
        ls.truncate(CAP);
        let mut flares = Vec::new();
        for l in ls.into_iter().filter(|l| l.out == (0.0, 0.0)) {
            let (sx, sy, sd) = cam.project(l.p);
            if sy < -40.0 || sy > lh as f32 + 40.0 {
                continue;
            }
            let fl = flicker(l, player, wave);
            let k = (l.reach / 4.5).min(1.0);
            flares.push(Flare { sx, sy, sd, r: 0.55 * s * k, rgb: l.rgb.map(|c| c * 0.30 * fl) });
            if l.flick < 0.03 {
                continue;
            }
            // Motes: rise slowly through the light, wander, and twinkle.
            let seed = h2(((l.p.x + player.0 as f32) * 4.0) as i32, ((l.p.z + player.1 as f32) * 4.0) as i32, 0xD057);
            for m in 0..MOTES {
                let r = |k: u32| r01(seed as i32, m as i32, k);
                let rise = (r(1) + wave * 0.004 * (0.6 + r(2))).fract();
                let a = r(3) * TAU + wave * 0.01 * (r(4) - 0.5);
                let rad = 0.25 + 0.9 * r(5);
                let p = V3::new(l.p.x + a.cos() * rad, l.p.y - 0.7 + rise * 1.4, l.p.z + a.sin() * rad);
                let (mx, my, md) = cam.project(p);
                let tw = 0.5 + 0.5 * (wave * (0.2 + 0.3 * r(6)) + r(7) * TAU).sin();
                let fade = (rise * (1.0 - rise) * 4.0) * (1.0 - rad / 1.3) * tw;
                if fade > 0.05 {
                    flares.push(Flare { sx: mx, sy: my, sd: md, r: 0.9, rgb: l.rgb.map(|c| c * 0.55 * fade) });
                }
            }
        }
        let mut bins = vec![Vec::new(); (lh.max(1) as usize).div_ceil(BAND)];
        for (k, f) in flares.iter().enumerate() {
            let y0 = ((f.sy - f.r).floor().max(0.0) as usize) / BAND;
            let y1 = ((f.sy + f.r).ceil().max(0.0) as usize / BAND).min(bins.len().saturating_sub(1));
            if f.sy + f.r < 0.0 {
                continue;
            }
            for b in &mut bins[y0.min(y1)..=y1] {
                b.push(k as u16);
            }
        }
        Self { cam: *cam, is, rxh, ryh, me, flares, bins }
    }

    /// What row `y` needs: its share of the world reconstruction and the
    /// flares that cross it, with their column spans.
    pub(super) fn row(&self, y: usize) -> MurkRow {
        let fy = y as f32 + 0.5;
        let pb = (self.cam.cy - fy) * self.is;
        let mut hits = Vec::new();
        for &k in &self.bins[(y / BAND).min(self.bins.len() - 1)] {
            let f = &self.flares[k as usize];
            let dy = fy - f.sy;
            let h2 = f.r * f.r - dy * dy;
            if h2 > 0.0 {
                let h = h2.sqrt();
                hits.push(((f.sx - h).floor().max(0.0) as usize, (f.sx + h).ceil().max(0.0) as usize, k));
            }
        }
        MurkRow {
            fy,
            wx: self.cam.origin.x + self.ryh.x * pb,
            wz: self.cam.origin.z + self.ryh.z * pb,
            wy: self.cam.origin.y + self.ryh.y * pb - self.me.y,
            hits,
        }
    }

    /// One pixel of row `r`: `base` as rasterised, `lit` after
    /// `Relight`, `d` its depth.
    #[inline]
    pub(super) fn px(&self, r: &MurkRow, x: usize, base: [f32; 3], lit: [f32; 3], d: f32) -> [f32; 3] {
        let fx = x as f32 + 0.5;
        let mut c = if d.is_finite() {
            let pa = (fx - self.cam.cx) * self.is;
            let rz = self.cam.rz;
            let wx = r.wx + self.rxh.x * pa + rz.x * d - self.me.x;
            let wz = r.wz + self.rxh.z * pa + rz.z * d - self.me.z;
            // Height over the player's floor: rock tops sink back so
            // the floor reads as the way through.
            let wy = r.wy + self.rxh.y * pa + rz.y * d;
            let r = (wx * wx + wz * wz).sqrt();
            let f = (1.0 - (1.0 - FLOOR) * smoothab(NEAR, FAR, r)) * (1.0 - TOPS * smoothab(0.9, 1.5, wy));
            let fog = 0.55 * smoothab(NEAR, FAR * 1.4, r);
            let mut o = [0.0; 3];
            for k in 0..3 {
                let amb = base[k] * f;
                o[k] = amb + (FOG[k] - amb) * fog + (lit[k] - base[k]).max(0.0) * (1.0 - 0.35 * fog);
            }
            o
        } else {
            FOG
        };
        for &(x0, x1, k) in &r.hits {
            if x < x0 || x > x1 {
                continue;
            }
            let f = &self.flares[k as usize];
            let (dx, dy) = (fx - f.sx, r.fy - f.sy);
            let q = (dx * dx + dy * dy) / (f.r * f.r);
            if q >= 1.0 || d < f.sd - 0.4 {
                continue;
            }
            let g = (1.0 - q) * (1.0 - q);
            for (c, f) in c.iter_mut().zip(f.rgb) {
                *c += f * g;
            }
        }
        c
    }
}

pub(super) struct MurkRow {
    fy: f32,
    wx: f32,
    wz: f32,
    wy: f32,
    hits: Vec<(usize, usize, u16)>,
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use super::{plan, Fixture};
    use crate::world::{Dimension, Tile, World};

    fn mines() -> World {
        let mut w = World::new(0xDEAD_BEEF);
        w.dim = Dimension::Mines;
        w
    }

    /// A floor cell with a mix of rock and passage round it.
    fn spot(w: &World, near: (i32, i32)) -> (i32, i32) {
        let wall = |x, y| matches!(w.get(x, y), Tile::CaveWall | Tile::OreRock | Tile::Stalactite);
        (0..60i32)
            .flat_map(|r| (-r..=r).flat_map(move |i| [(near.0 + i, near.1 - r), (near.0 + i, near.1 + r), (near.0 - r, near.1 + i), (near.0 + r, near.1 + i)]))
            .find(|&(x, y)| {
                w.get(x, y) == Tile::CaveFloor
                    && (0..=3).all(|j| (0..=3).all(|i| !wall(x + i, y + j)))
                    && {
                    let n = (-4..=4).flat_map(|j| (-4..=4).map(move |i| (i, j))).filter(|&(i, j)| wall(x + i, y + j)).count();
                    (28..=45).contains(&n)
                }
            })
            .expect("a mixed patch of mine")
    }

    fn ppm(path: &str, w: i32, h: i32, px: &[u8]) {
        let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
        for p in px.chunks_exact(4) {
            out.extend_from_slice(&p[..3]);
        }
        std::fs::write(path, out).unwrap();
    }

    /// Stills of a mine gallery: `FISHCLI_DUMP/mine-light-<k>.ppm`.
    #[test]
    #[ignore]
    fn dump_mine_light() {
        let dir = std::env::var("FISHCLI_DUMP").unwrap_or_else(|_| "/tmp".into());
        let w = mines();
        let (sw, sh) = (1500, 1000);
        for (k, near) in [(0, (40, 30)), (1, (-60, 80)), (2, (120, -50))] {
            let me = spot(&w, near);
            println!("mine-light-{k} at {me:?}");
            let c = render(&w, me, sw, sh, (1.0, 1.0, 1.0), 13.0, 40.0 + k as f64 * 3.0, Air::wind(0.2), Marks::default());
            ppm(&format!("{dir}/mine-light-{k}.ppm"), sw, sh, &c.px);
        }
    }

    /// ASCII plan of the fixtures round `FISHCLI_AT=x,y`: `T` torch, `L`
    /// lantern, `B`/`b` blocking/visual prop, `=` rail, `+` timber set,
    /// `#` wall, `~` water.
    #[test]
    #[ignore]
    fn dump_fixtures() {
        let w = mines();
        let at: Vec<i32> = std::env::var("FISHCLI_AT").unwrap_or_else(|_| "0,0".into()).split(',').map(|t| t.trim().parse().unwrap()).collect();
        let tile = |x, y| w.get_cached(x, y);
        let p = plan(&tile, w.seed, (at[0] - 30, at[1] - 20, at[0] + 30, at[1] + 20));
        for y in at[1] - 20..=at[1] + 20 {
            let row: String = (at[0] - 30..=at[0] + 30)
                .map(|x| match p.get(&(x, y)) {
                    Some(Fixture::Lantern) => 'L',
                    Some(Fixture::Torch { .. }) => 'T',
                    None if (x, y) == (at[0], at[1]) => '@',
                    None if let Some(i) = super::super::mine_props::cell_at(&w, x, y).and_then(|c| c.item) => if i.blocks() { 'B' } else { 'b' },
                    None if crate::mines::rail_at(x, y, w.seed).is_some() => '=',
                    None if crate::mines::timber_at(x, y, w.seed).is_some() => '+',
                    None => match w.get(x, y) {
                        Tile::CaveWall | Tile::OreRock | Tile::Stalactite => '#',
                        Tile::MineralWater => '~',
                        Tile::Rock | Tile::Stalagmite => 'o',
                        _ => '.',
                    },
                })
                .collect();
            println!("{row}");
        }
    }

    /// Mean frame time in the Mines, after warm-up. Run in release with
    /// `--ignored --nocapture bench_mine_light`.
    #[test]
    #[ignore]
    fn bench_mine_light() {
        let w = mines();
        let (sw, sh) = (2560, 1600);
        let me = (34, 18);
        let mut px = vec![0u8; (sw * sh * 4) as usize];
        let mut total = 0.0;
        let n = 40;
        for i in 0..n + 10 {
            let t0 = std::time::Instant::now();
            render_into(&mut px, &w, me, sw, sh, (1.0, 1.0, 1.0), 13.0, i as f64 * 0.37, Air::wind(0.2), Marks::default());
            if i >= 10 {
                total += t0.elapsed().as_secs_f64() * 1000.0;
            }
        }
        println!("mines {sw}x{sh}: {:.2} ms/frame over {n}", total / n as f64);
        // Walking east, a tile every four frames: the plan is redone on
        // every step.
        let mut total = 0.0;
        for i in 0..n {
            let slide = (-((i % 4) as f32) / 4.0 + 1.0, 0.0);
            let marks = Marks { slide, ..Marks::default() };
            let t0 = std::time::Instant::now();
            render_into(&mut px, &w, (me.0 + i / 4, me.1), sw, sh, (1.0, 1.0, 1.0), 13.0, i as f64 * 0.37, Air::wind(0.2), marks);
            total += t0.elapsed().as_secs_f64() * 1000.0;
        }
        println!("mines {sw}x{sh} walking: {:.2} ms/frame over {n}", total / n as f64);
        let t0 = std::time::Instant::now();
        let tile = |x, y| w.get_cached(x, y);
        let p = plan(&tile, w.seed, (me.0 - 60, me.1 - 60, me.0 + 60, me.1 + 60));
        println!("plan 121x121: {:.2} ms, {} fixtures", t0.elapsed().as_secs_f64() * 1000.0, p.len());
    }
}
