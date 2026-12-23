//! Life and ambience underground: bats, glow-worms, crickets, blind
//! fish, fungi and their spores, drips, trickles, mist, falling grit,
//! moving air and the faceless. See `docs/context/mine-life.md`.
//!
//! Same contract as `fauna`: where a thing lives is a pure function of
//! the tile and the seed, found once per tile window; how it moves is a
//! function of the clock. The one piece of state is which bat roosts the
//! player has disturbed, in `FLUSH`.
//!
//! Everything is a few pixels at the render's resolution, written into
//! the framebuffer with a depth test. Anything said to sit on rock is
//! placed by reading the depth buffer back (`on_rock`), so it sticks to
//! whatever the rock pass built rather than to a guess at its shape.

use super::{h2, r01, Cam, Target, TAU, V3};
use crate::mines::{self, Feature};
use crate::world::Tile;
use std::cell::RefCell;
use std::collections::HashMap;

pub(super) mod gate;

/// A tile across, in render pixels, at the default zoom.
const TPX: f32 = super::TILE_PX / super::RES_DIV as f32;

/// What the renderer hands over.
pub(super) struct Env<'a> {
    pub cam: &'a Cam,
    pub player: (i32, i32),
    /// Where the player visually is, local tile coordinates.
    pub eye: (f32, f32),
    /// The player is mid-step.
    pub walking: bool,
    pub radius: i32,
    pub seed: u32,
    /// Ticks, 20 a second.
    pub phase: f64,
    pub tiles: &'a [Tile],
    pub at: &'a dyn Fn(i32, i32) -> usize,
    /// Live surface height at a local point, water included.
    pub ground: &'a dyn Fn(f32, f32) -> f32,
    /// What the scene's light does to a surface facing the camera.
    pub light: [f32; 3],
    /// Faceless figures, world tiles.
    pub faceless: &'a [(i32, i32)],
    /// A timber set stands over this world tile: grit sifts off it when
    /// the player walks under (`mine_props::Window::timbered`).
    pub support: &'a dyn Fn(i32, i32) -> bool,
}

// ---- sites ------------------------------------------------------------

/// A visible face of a wall cell: south (+z) or east (+x). The camera
/// sees no other.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Face {
    S,
    E,
}

#[derive(Clone, Copy, Debug)]
struct OnWall {
    wx: i32,
    wy: i32,
    face: Face,
}

#[derive(Default)]
struct Sites {
    key: Option<((i32, i32), i32, u32)>,
    roosts: Vec<OnWall>,
    /// Faces near water, and how damp: 0..1.
    glow: Vec<(OnWall, f32)>,
    drips: Vec<OnWall>,
    trickles: Vec<OnWall>,
    pools: Vec<(i32, i32)>,
    fungi: Vec<(i32, i32)>,
    crickets: Vec<(i32, i32)>,
    /// Faces far enough off to hear a pebble go.
    falls: Vec<OnWall>,
}

thread_local! {
    static SITES: RefCell<Sites> = RefCell::new(Sites::default());
    /// Roost -> tick the flock last saw the player near.
    static FLUSH: RefCell<HashMap<(i32, i32), f64>> = RefCell::new(HashMap::new());
}

fn solid(t: Tile) -> bool {
    matches!(t, Tile::CaveWall | Tile::OreRock | Tile::Stalactite)
}

fn floor(t: Tile) -> bool {
    matches!(t, Tile::CaveFloor | Tile::Pebble | Tile::MineExit)
}

fn open(t: Tile) -> bool {
    floor(t) || matches!(t, Tile::Rock | Tile::Stalagmite | Tile::MineralWater)
}

impl Env<'_> {
    fn tile(&self, dx: i32, dy: i32) -> Option<Tile> {
        (dx.abs() <= self.radius && dy.abs() <= self.radius).then(|| self.tiles[(self.at)(dx, dy)])
    }

    /// Distance in tiles from the player's eye to a local point.
    fn from_eye(&self, x: f32, z: f32) -> f32 {
        ((x - self.eye.0).powi(2) + (z - self.eye.1).powi(2)).sqrt()
    }

    fn plan(&self) {
        let key = (self.player, self.radius, self.seed);
        SITES.with(|c| {
            let mut s = c.borrow_mut();
            if s.key == Some(key) {
                return;
            }
            let mut n = Sites { key: Some(key), ..Sites::default() };
            let r = self.radius - 1;
            // Distance to water, capped, by a small chamfer pass: only
            // "is it damp here" is asked of it.
            let span = (2 * r + 1) as usize;
            let idx = |dx: i32, dy: i32| ((dy + r) as usize) * span + (dx + r) as usize;
            let mut wet = vec![9u8; span * span];
            for dy in -r..=r {
                for dx in -r..=r {
                    if self.tile(dx, dy) == Some(Tile::MineralWater) {
                        wet[idx(dx, dy)] = 0;
                    }
                }
            }
            for _ in 0..2 {
                for dy in -r..=r {
                    for dx in -r..=r {
                        let mut v = wet[idx(dx, dy)];
                        for (ox, oy) in [(-1, 0), (0, -1), (-1, -1), (1, -1)] {
                            let (ax, ay) = (dx + ox, dy + oy);
                            if ax.abs() <= r && ay.abs() <= r {
                                v = v.min(wet[idx(ax, ay)].saturating_add(1));
                            }
                        }
                        wet[idx(dx, dy)] = v;
                    }
                }
                for dy in (-r..=r).rev() {
                    for dx in (-r..=r).rev() {
                        let mut v = wet[idx(dx, dy)];
                        for (ox, oy) in [(1, 0), (0, 1), (1, 1), (-1, 1)] {
                            let (ax, ay) = (dx + ox, dy + oy);
                            if ax.abs() <= r && ay.abs() <= r {
                                v = v.min(wet[idx(ax, ay)].saturating_add(1));
                            }
                        }
                        wet[idx(dx, dy)] = v;
                    }
                }
            }
            for dy in -r..=r {
                for dx in -r..=r {
                    let Some(tl) = self.tile(dx, dy) else { continue };
                    let (wx, wy) = (self.player.0 + dx, self.player.1 + dy);
                    let damp = 1.0 - (wet[idx(dx, dy)] as f32 / 5.0).min(1.0);
                    let hq = |s: u32| r01(wx, wy, s);
                    if tl == Tile::MineralWater {
                        // Pools and streams all have life; the flooded
                        // lakebed only here and there.
                        if mines::feature_at(wx, wy, self.seed) != Feature::Lake || hq(0x3F03) < 0.25 {
                            n.pools.push((wx, wy));
                        }
                        continue;
                    }
                    if floor(tl) {
                        // Grottos and pool caverns are damp all through.
                        let damp = match mines::feature_at(wx, wy, self.seed) {
                            Feature::Grotto | Feature::Pool | Feature::Stream => damp.max(0.5),
                            _ => damp,
                        };
                        let by_wall = [(-1, 0), (1, 0), (0, -1), (0, 1)]
                            .iter()
                            .any(|&(ox, oy)| self.tile(dx + ox, dy + oy).is_some_and(solid));
                        if by_wall && hq(0x3F01) < 0.05 + 0.20 * damp {
                            n.fungi.push((wx, wy));
                        } else if by_wall && hq(0x3F02) < 0.07 {
                            n.crickets.push((wx, wy));
                        }
                        continue;
                    }
                    if !solid(tl) {
                        continue;
                    }
                    for (face, (ox, oy)) in [(Face::S, (0, 1)), (Face::E, (1, 0))] {
                        if !self.tile(dx + ox, dy + oy).is_some_and(open) {
                            continue;
                        }
                        let w = OnWall { wx, wy, face };
                        let salt = if face == Face::S { 0 } else { 0x80 };
                        // What the face looks onto: bats want a high
                        // cavern roof, glow-worms a damp grotto or pool.
                        let (roost, damp) = match mines::feature_at(wx + ox, wy + oy, self.seed) {
                            Feature::Cavern | Feature::Lake => (0.07, damp),
                            Feature::Pool => (0.07, damp.max(0.3)),
                            Feature::Grotto => (0.04, damp.max(0.6)),
                            Feature::Stream => (0.02, damp.max(0.5)),
                            Feature::Gallery | Feature::Drift | Feature::Crawl | Feature::Collapse => (0.025, damp),
                            _ => (0.035, damp),
                        };
                        let wet_below = self.tile(dx + ox, dy + oy) == Some(Tile::MineralWater);
                        if damp > 0.0 && hq(0x3F10 ^ salt) < 0.25 + 0.65 * damp {
                            n.glow.push((w, damp));
                        }
                        if hq(0x3F11 ^ salt) < roost {
                            n.roosts.push(w);
                        }
                        if hq(0x3F12 ^ salt) < 0.06 + 0.25 * damp {
                            n.drips.push(w);
                        }
                        if wet_below && hq(0x3F13 ^ salt) < 0.45 {
                            n.trickles.push(w);
                        }
                        if dx.abs() + dy.abs() >= 5 && hq(0x3F14 ^ salt) < 0.3 {
                            n.falls.push(w);
                        }
                    }
                }
            }
            *s = n;
        });
    }
}

// ---- pixels -----------------------------------------------------------

#[inline]
fn put(t: &mut Target, x: i32, y: i32, d: f32, c: [f32; 3]) {
    if x < 0 || y < 0 || x >= t.w || y >= t.h {
        return;
    }
    let i = (y * t.w + x) as usize;
    if d < t.depth[i] {
        t.depth[i] = d;
        t.col[i] = c;
    }
}

#[inline]
fn mix(t: &mut Target, x: i32, y: i32, d: f32, c: [f32; 3], a: f32) {
    if x < 0 || y < 0 || x >= t.w || y >= t.h || a <= 0.0 {
        return;
    }
    let i = (y * t.w + x) as usize;
    if d <= t.depth[i] {
        let p = &mut t.col[i];
        for k in 0..3 {
            p[k] += (c[k] - p[k]) * a.min(1.0);
        }
    }
}

/// Light added rather than blended: what a glow does to what is under
/// it. Depth-tested, not depth-writing.
#[inline]
fn add(t: &mut Target, x: i32, y: i32, d: f32, c: [f32; 3], a: f32) {
    if x < 0 || y < 0 || x >= t.w || y >= t.h || a <= 0.0 {
        return;
    }
    let i = (y * t.w + x) as usize;
    if d <= t.depth[i] {
        let p = &mut t.col[i];
        for k in 0..3 {
            p[k] = (p[k] + c[k] * a).min(1.6);
        }
    }
}

/// A soft round glow of radius `r` pixels, falling off as a square.
fn bloom(t: &mut Target, sx: f32, sy: f32, d: f32, r: f32, c: [f32; 3], a: f32) {
    let ri = r.ceil() as i32;
    let (x0, y0) = (sx.round() as i32, sy.round() as i32);
    for oy in -ri..=ri {
        for ox in -ri..=ri {
            let q = ((ox * ox + oy * oy) as f32).sqrt() / r;
            if q < 1.0 {
                add(t, x0 + ox, y0 + oy, d, c, a * (1.0 - q) * (1.0 - q));
            }
        }
    }
}

/// A soft blended blob: mist, a puff of grit.
fn haze(t: &mut Target, sx: f32, sy: f32, d: f32, rx: f32, ry: f32, c: [f32; 3], a: f32) {
    let (ix, iy) = (rx.ceil() as i32, ry.ceil() as i32);
    let (x0, y0) = (sx.round() as i32, sy.round() as i32);
    for oy in -iy..=iy {
        for ox in -ix..=ix {
            let q = (ox as f32 / rx).powi(2) + (oy as f32 / ry).powi(2);
            if q < 1.0 {
                mix(t, x0 + ox, y0 + oy, d, c, a * (1.0 - q));
            }
        }
    }
}

/// An ellipse outline on the ground: a splash ring.
fn ring(t: &mut Target, cam: &Cam, x: f32, y: f32, z: f32, r: f32, c: [f32; 3], a: f32) {
    let n = ((r * 60.0) as usize).clamp(8, 40);
    for k in 0..n {
        let ang = TAU * k as f32 / n as f32;
        let (sx, sy, d) = cam.project(V3::new(x + ang.cos() * r, y, z + ang.sin() * r));
        mix(t, sx.round() as i32, sy.round() as i32, d - 0.02, c, a);
    }
}

fn lit(c: [f32; 3], l: [f32; 3]) -> [f32; 3] {
    [c[0] * l[0], c[1] * l[1], c[2] * l[2]]
}

/// Depth the frame holds at a pixel, or None off screen.
fn depth_at(t: &Target, sx: f32, sy: f32) -> Option<f32> {
    let (x, y) = (sx.floor() as i32, sy.floor() as i32);
    (x >= 0 && y >= 0 && x < t.w && y < t.h).then(|| t.depth[(y * t.w + x) as usize])
}

/// A point said to lie on rock, checked against what the rock pass
/// actually drew there. Returns the screen point and a depth just in
/// front of the surface, or None when the pixel shows something nearer
/// (hidden) or farther (no rock here after all).
fn on_rock(t: &Target, cam: &Cam, p: V3, tol: f32) -> Option<(f32, f32, f32)> {
    let (sx, sy, d) = cam.project(p);
    let z = depth_at(t, sx, sy)?;
    ((z - d).abs() < tol).then_some((sx, sy, z - 0.02))
}

// ---- the pass ---------------------------------------------------------

/// Draw the life of the mines into the finished props.
pub(super) fn draw(env: &Env, t: &mut Target, out: &mut super::mine_light::LightSet) {
    #[cfg(test)]
    if OFF.with(std::cell::Cell::get) {
        return;
    }
    #[cfg(test)]
    let t0 = std::time::Instant::now();
    env.plan();
    #[cfg(test)]
    GLOW_HITS.with(|h| h.set(0));
    SITES.with(|c| {
        let s = c.borrow();
        let p = Pass { env, ph: env.phase as f32, tops: RefCell::new(HashMap::new()), feet: RefCell::new(HashMap::new()), glows: RefCell::new(Vec::new()) };
        p.glow_worms(t, &s);
        p.fungi(t, &s);
        p.trickles(t, &s);
        p.pools(t, &s);
        p.drips(t, &s);
        p.crickets(t, &s);
        p.roosts(t, &s);
        p.pebbles(t, &s);
        p.grit(t);
        p.faceless(t);
        p.air(t);
        p.lights(out);
    });
    #[cfg(test)]
    PASS_US.with(|c| c.set(t0.elapsed().as_secs_f64() * 1e6));
}

struct Pass<'a> {
    env: &'a Env<'a>,
    ph: f32,
    /// Face heights read off the frame, see `top`.
    tops: RefCell<HashMap<(i32, i32, bool), f32>>,
    feet: RefCell<HashMap<(i32, i32, bool), f32>>,
    /// Glows that want a light of their own: position, colour, reach,
    /// and a weight (eyes outrank worms).
    glows: RefCell<Vec<(V3, [f32; 3], f32, f32)>>,
}

/// The most lights life adds to the frame. `Relight` and the murk keep
/// the nearest `mine_light::CAP` of all lights, torches included, so life
/// is kept to a handful near the eye.
const LIGHTS: usize = 10;

/// A face's height when the frame cannot say: a man's and a half.
const WALL_H: f32 = 1.55;

impl Pass<'_> {
    fn local(&self, wx: i32, wy: i32) -> (f32, f32) {
        ((wx - self.env.player.0) as f32, (wy - self.env.player.1) as f32)
    }

    /// A point on a visible face: `u` along it, `y` up from the floor in
    /// front of it, `out` proud of it.
    fn on_face(&self, w: OnWall, u: f32, y: f32, out: f32) -> V3 {
        let (x0, z0) = self.local(w.wx, w.wy);
        let (fx, fz) = match w.face {
            Face::S => (x0 + u, z0 + 1.0 + out),
            Face::E => (x0 + 1.0 + out, z0 + u),
        };
        V3::new(fx, self.foot(w) + y, fz)
    }

    /// Hand the strongest nearby glows to the frame's lights, so the murk
    /// keeps them (it fades drawn pixels, not lights) and they cast.
    fn lights(&self, out: &mut super::mine_light::LightSet) {
        let mut g = self.glows.borrow_mut();
        let eye = self.env.eye;
        let score = |p: &V3, w: f32| ((p.x - eye.0).powi(2) + (p.z - eye.1).powi(2)).sqrt() - 4.0 * w;
        g.retain(|(p, ..)| ((p.x - eye.0).powi(2) + (p.z - eye.1).powi(2)) < 7.0 * 7.0);
        g.sort_by(|a, b| score(&a.0, a.3).total_cmp(&score(&b.0, b.3)));
        for &(p, rgb, r, _) in g.iter().take(LIGHTS) {
            out.push(p, rgb, r, 0.0);
        }
    }

    /// Whether a tile can show on screen at all, by its middle at the
    /// player's height with a generous margin for walls and wings.
    fn seen(&self, t: &Target, wx: i32, wy: i32) -> bool {
        let (x, z) = self.local(wx, wy);
        let (sx, sy, _) = self.env.cam.project(V3::new(x + 0.5, 0.0, z + 0.5));
        let m = 3.0 * TPX;
        sx > -m && sy > -m && sx < t.w as f32 + m && sy < t.h as f32 + m
    }

    /// Floor height in front of a face, once per face per frame: the
    /// ground sampler is the expensive call here.
    fn foot(&self, w: OnWall) -> f32 {
        let key = (w.wx, w.wy, w.face == Face::E);
        if let Some(&g) = self.feet.borrow().get(&key) {
            return g;
        }
        let (x0, z0) = self.local(w.wx, w.wy);
        let g = match w.face {
            Face::S => (self.env.ground)(x0 + 0.5, z0 + 1.4),
            Face::E => (self.env.ground)(x0 + 1.4, z0 + 0.5),
        };
        self.feet.borrow_mut().insert(key, g);
        g
    }

    /// How high a face stands above the floor in front of it, read off
    /// the depth buffer up its middle: the rock pass decides, not us.
    fn top(&self, t: &Target, w: OnWall) -> f32 {
        let key = (w.wx, w.wy, w.face == Face::E);
        if let Some(&h) = self.tops.borrow().get(&key) {
            return h;
        }
        let mut h = None;
        let mut y = 0.25;
        while y < 4.5 {
            let hit = [0.3, 0.5, 0.7].iter().any(|&u| on_rock(t, self.env.cam, self.on_face(w, u, y, 0.0), 0.45).is_some());
            if hit {
                h = Some(y);
            } else if h.is_some() {
                break;
            }
            y += 0.15;
        }
        let h = h.unwrap_or(WALL_H);
        self.tops.borrow_mut().insert(key, h);
        h
    }

    fn hq(w: OnWall, s: u32) -> f32 {
        r01(w.wx, w.wy, s ^ if w.face == Face::S { 0 } else { 0x9E00 })
    }

    fn light(&self, floor: f32) -> [f32; 3] {
        let l = self.env.light;
        [l[0].max(floor), l[1].max(floor), l[2].max(floor)]
    }

    // ---- glow-worms ---------------------------------------------------
    //
    // Arachnocampa hang their threads from damp rock and glow a cold
    // blue-green. A speckle of single pixels, each breathing on its own
    // slow beat, thickest high on the face and over water.
    fn glow_worms(&self, t: &mut Target, s: &Sites) {
        let cam = self.env.cam;
        for &(w, damp) in &s.glow {
            if !self.seen(t, w.wx, w.wy) {
                continue;
            }
            let n = (3.0 + 9.0 * damp) as u32;
            let mut lit_face = damp < 0.5;
            for k in 0..n {
                let hk = |q: u32| Self::hq(w, 0x6100 + k * 7 + q);
                let u = 0.06 + 0.88 * hk(0);
                // High on the face, under the lip, where the roof would be.
                let y = self.top(t, w) * (0.55 + 0.42 * hk(1).sqrt());
                let Some((sx, sy, d)) = on_rock(t, cam, self.on_face(w, u, y, 0.0), 0.5) else {
                    continue;
                };
                #[cfg(test)]
                GLOW_HITS.with(|h| h.set(h.get() + 1));
                let beat = 0.55 + 0.45 * (self.ph * (0.02 + 0.03 * hk(2)) + hk(3) * TAU).sin();
                let c = if hk(4) < 0.8 { [0.30, 0.85, 0.95] } else { [0.55, 1.0, 0.75] };
                let a = beat * (0.55 + 0.45 * damp);
                add(t, sx.round() as i32, sy.round() as i32, d, c, a);
                if !lit_face {
                    lit_face = true;
                    let p = self.on_face(w, 0.5, y, 0.15);
                    self.glows.borrow_mut().push((p, [0.10, 0.34, 0.40], 1.3, 0.0));
                }
                if hk(5) < 0.35 {
                    bloom(t, sx, sy, d, 2.2, c, 0.22 * a);
                }
                // The thread below a few of them catches the light.
                if hk(6) < 0.3 {
                    for j in 1..3 {
                        add(t, sx.round() as i32, sy.round() as i32 + j, d, c, 0.12 * a / j as f32);
                    }
                }
            }
        }
    }

    // ---- fungi and spores ---------------------------------------------
    fn fungi(&self, t: &mut Target, s: &Sites) {
        let cam = self.env.cam;
        let l = self.light(0.25);
        for &(wx, wy) in &s.fungi {
            if !self.seen(t, wx, wy) {
                continue;
            }
            let (x0, z0) = self.local(wx, wy);
            let hq = |q: u32| r01(wx, wy, 0x6200 + q);
            // Tucked against the wall the site was chosen beside.
            let (bx, bz) = (x0 + 0.2 + 0.6 * hq(0), z0 + 0.15 + 0.3 * hq(1));
            let glowcol = if hq(2) < 0.6 { [0.35, 0.95, 0.70] } else { [0.55, 0.70, 1.0] };
            let n = 2 + (hq(3) * 4.0) as u32;
            for k in 0..n {
                let a = hq(10 + k) * TAU;
                let rr = 0.05 + 0.12 * hq(20 + k);
                let (x, z) = (bx + a.cos() * rr, bz + a.sin() * rr * 0.6);
                let g = (self.env.ground)(x, z);
                let tall = 0.06 + 0.10 * hq(30 + k);
                let (sx, sy, d) = cam.project(V3::new(x, g, z));
                let (tx, ty, _) = cam.project(V3::new(x, g + tall, z));
                let (ix, iy0, iy1) = (sx.round() as i32, sy.round() as i32, ty.round() as i32);
                for y in iy1..=iy0 {
                    put(t, ix, y, d - 0.05, lit([0.70, 0.66, 0.58], l));
                }
                let cap = lit([0.40, 0.32, 0.26], l);
                put(t, ix - 1, iy1, d - 0.06, cap);
                put(t, ix + 1, iy1, d - 0.06, cap);
                put(t, ix, iy1 - 1, d - 0.06, cap);
                let pulse = 0.75 + 0.25 * (self.ph * 0.03 + hq(40 + k) * TAU).sin();
                add(t, ix, iy1, d - 0.07, glowcol, 0.9 * pulse);
                bloom(t, tx, ty, d - 0.07, 3.0, glowcol, 0.16 * pulse);
            }
            let g = (self.env.ground)(bx, bz);
            self.glows.borrow_mut().push((V3::new(bx, g + 0.15, bz), glowcol.map(|c| c * 0.30), 1.0, 0.3));
            // Spores: motes lifting off the caps and drifting on the air.
            for k in 0..5u32 {
                let per = 90.0 + 60.0 * hq(50 + k);
                let f = ((self.ph / per) + hq(60 + k)).fract();
                let (ax, az) = air_dir(self.ph);
                let x = bx + ax * f * 0.9 + 0.12 * (self.ph * 0.05 + k as f32).sin();
                let z = bz + az * f * 0.9;
                let y = (self.env.ground)(bx, bz) + 0.12 + f * 0.9;
                let (sx, sy, d) = cam.project(V3::new(x, y, z));
                let a = (f * 6.0).min(1.0) * (1.0 - f) * 0.8;
                add(t, sx.round() as i32, sy.round() as i32, d - 0.1, glowcol, a);
            }
        }
    }

    // ---- water --------------------------------------------------------

    /// Water running down a face into a pool: a wet dark streak with
    /// beads of light sliding down it.
    fn trickles(&self, t: &mut Target, s: &Sites) {
        let cam = self.env.cam;
        let l = self.light(0.35);
        for &w in &s.trickles {
            if !self.seen(t, w.wx, w.wy) {
                continue;
            }
            let u = 0.2 + 0.6 * Self::hq(w, 0x6300);
            let steps = 22;
            for k in 0..steps {
                let f = k as f32 / steps as f32;
                let wob = 0.03 * (f * 9.0 + Self::hq(w, 0x6301) * 6.0).sin();
                let Some((sx, sy, d)) = on_rock(t, cam, self.on_face(w, u + wob, self.top(t, w) * (1.0 - f), 0.0), 0.5) else {
                    continue;
                };
                let (ix, iy) = (sx.round() as i32, sy.round() as i32);
                mix(t, ix, iy, d, [0.05, 0.07, 0.09], 0.35);
                let bead = ((self.ph * 0.09 - f * 3.0 + Self::hq(w, 0x6302) * 3.0).fract() * 3.0).fract();
                if bead < 0.25 {
                    add(t, ix, iy, d, lit([0.55, 0.75, 0.85], l), 0.7 * (1.0 - bead * 4.0));
                }
            }
            // Where it meets the pool, a small standing ripple.
            let p = self.on_face(w, u, 0.0, 0.18);
            let r = 0.06 + 0.10 * (self.ph * 0.05).fract();
            ring(t, cam, p.x, (self.env.ground)(p.x, p.z) + 0.01, p.z, r, lit([0.7, 0.85, 0.95], l), 0.35 * (1.0 - (self.ph * 0.05).fract()));
        }
    }

    /// Blind fish under the surface, and mist over it.
    fn pools(&self, t: &mut Target, s: &Sites) {
        let cam = self.env.cam;
        let l = self.light(0.3);
        for &(wx, wy) in &s.pools {
            if !self.seen(t, wx, wy) {
                continue;
            }
            let (x0, z0) = self.local(wx, wy);
            let hq = |q: u32| r01(wx, wy, 0x6400 + q);
            if hq(0) < 0.4 {
                // Eyeless and pink-white: no light, no need for colour.
                // A slow circle with a flick now and then.
                let sp = 0.010 + 0.008 * hq(1);
                let dir = if hq(2) < 0.5 { 1.0 } else { -1.0 };
                let flick = ((self.ph * 0.004 + hq(3)).fract() * 8.0).fract();
                let burst = if flick < 0.08 { 3.0 } else { 1.0 };
                let a = dir * (self.ph * sp * burst + hq(4) * TAU);
                let (cx, cz) = (x0 + 0.5, z0 + 0.5);
                let rr = 0.22 + 0.12 * hq(5);
                let (x, z) = (cx + a.cos() * rr, cz + a.sin() * rr);
                let (vx, vz) = (-a.sin() * dir, a.cos() * dir);
                let y = (self.env.ground)(x, z) - 0.04;
                let body = lit([0.92, 0.78, 0.78], l);
                for k in 0..4 {
                    let b = k as f32 * 0.05;
                    let (sx, sy, d) = cam.project(V3::new(x - vx * b, y, z - vz * b));
                    mix(t, sx.round() as i32, sy.round() as i32, d - 0.03, body, 0.55 - 0.1 * k as f32);
                }
                // Rising to the surface once in a while: a ring.
                let rise = ((self.ph * 0.006 + hq(6)).fract() * 5.0).fract();
                if rise < 0.2 {
                    ring(t, cam, x, y + 0.05, z, 0.04 + rise * 0.6, lit([0.8, 0.9, 1.0], l), 0.4 * (1.0 - rise * 5.0));
                }
            }
            // Mist, a soft drifting sheet a hand above the water.
            if hq(7) < 0.7 {
                let (ax, az) = air_dir(self.ph);
                let f = (self.ph * 0.0025 + hq(8)).fract();
                let (x, z) = (x0 + 0.5 + ax * (f - 0.5) * 0.8, z0 + 0.5 + az * (f - 0.5) * 0.8);
                let y = (self.env.ground)(x0 + 0.5, z0 + 0.5) + 0.18 + 0.1 * hq(9);
                let (sx, sy, d) = cam.project(V3::new(x, y, z));
                let k = TPX;
                let a = 0.10 * (f * TAU * 0.5).sin();
                haze(t, sx, sy, d - 0.2, k * 0.9, k * 0.35, lit([0.70, 0.78, 0.82], l), a);
            }
        }
    }

    /// Drops off the lip of a face: a falling bead, then a splash ring
    /// on the floor or the pool.
    fn drips(&self, t: &mut Target, s: &Sites) {
        let cam = self.env.cam;
        let l = self.light(0.35);
        for &w in &s.drips {
            if !self.seen(t, w.wx, w.wy) {
                continue;
            }
            let per = 50.0 + 110.0 * Self::hq(w, 0x6500);
            let f = (self.ph / per + Self::hq(w, 0x6501)).fract() * per;
            let u = 0.15 + 0.7 * Self::hq(w, 0x6502);
            let top = self.top(t, w) * 0.95;
            let fall = 9.0;
            let base = self.on_face(w, u, 0.0, 0.12);
            let gy = (self.env.ground)(base.x, base.z);
            // Gathering on the lip, then the fall.
            if f < fall {
                let q = f / fall;
                let y = base.y + top * (1.0 - q * q);
                let (sx, sy, d) = cam.project(V3::new(base.x, y, base.z));
                let c = lit([0.75, 0.88, 1.0], l);
                add(t, sx.round() as i32, sy.round() as i32, d - 0.05, c, 0.9);
                if q > 0.4 {
                    add(t, sx.round() as i32, sy.round() as i32 - 1, d - 0.05, c, 0.4);
                }
            } else if f < fall + 16.0 {
                let q = (f - fall) / 16.0;
                ring(t, cam, base.x, gy + 0.01, base.z, 0.03 + q * 0.22, lit([0.70, 0.82, 0.92], l), 0.55 * (1.0 - q));
                if q < 0.3 {
                    // The crown of the splash.
                    for k in 0..3 {
                        let a = k as f32 * 2.1 + Self::hq(w, 0x6503) * 6.0;
                        let (sx, sy, d) = cam.project(V3::new(base.x + a.cos() * 0.04, gy + 0.08 * (1.0 - q * 3.0), base.z + a.sin() * 0.04));
                        add(t, sx.round() as i32, sy.round() as i32, d - 0.05, lit([0.8, 0.9, 1.0], l), 0.5);
                    }
                }
            } else {
                // A bead swelling on the lip.
                let q = (f - fall - 16.0) / (per - fall - 16.0);
                if q > 0.6 {
                    let (sx, sy, d) = cam.project(V3::new(base.x, base.y + top, base.z));
                    add(t, sx.round() as i32, sy.round() as i32, d - 0.05, lit([0.75, 0.88, 1.0], l), (q - 0.6) * 1.5);
                }
            }
        }
    }

    // ---- crickets and beetles -----------------------------------------
    fn crickets(&self, t: &mut Target, s: &Sites) {
        let cam = self.env.cam;
        let l = self.light(0.3);
        for &(wx, wy) in &s.crickets {
            if !self.seen(t, wx, wy) {
                continue;
            }
            let (x0, z0) = self.local(wx, wy);
            let hq = |q: u32| r01(wx, wy, 0x6600 + q);
            let beetle = hq(0) < 0.4;
            let (mut x, mut z) = (x0 + 0.5 + 0.3 * (hq(1) - 0.5), z0 + 0.5 + 0.3 * (hq(2) - 0.5));
            let mut y = 0.0;
            if beetle {
                // Crawls back and forth along the wall foot.
                let a = self.ph * 0.004 + hq(3) * TAU;
                x += 0.3 * a.sin();
                z += 0.1 * (a * 1.7).sin();
            } else {
                // Sits, then hops; hops away from the player when close.
                let per = 60.0 + 80.0 * hq(4);
                let n = (self.ph / per + hq(5)).floor();
                let f = (self.ph / per + hq(5)).fract();
                let flee = self.env.from_eye(x, z) < 1.6;
                let hop_t = if flee { (f * 6.0).fract() } else { f };
                let seg = if flee { (n * 6.0 + (f * 6.0).floor()) as i32 } else { n as i32 };
                let ang = r01(wx ^ seg, wy, 0x6611) * TAU;
                let (ox, oz) = (ang.cos() * 0.25, ang.sin() * 0.25);
                x += ox * (seg % 2) as f32;
                z += oz * (seg % 2) as f32;
                if hop_t < 0.12 {
                    let q = hop_t / 0.12;
                    x += ox * q * if seg % 2 == 0 { 1.0 } else { -1.0 };
                    z += oz * q * if seg % 2 == 0 { 1.0 } else { -1.0 };
                    y = 0.25 * q * (1.0 - q) * 4.0 * 0.5;
                }
            }
            let g = (self.env.ground)(x, z);
            let (sx, sy, d) = cam.project(V3::new(x, g + y, z));
            let (ix, iy) = (sx.round() as i32, sy.round() as i32);
            if beetle {
                let c = lit([0.10, 0.09, 0.08], l);
                put(t, ix, iy, d - 0.05, c);
                put(t, ix + 1, iy, d - 0.05, c);
                add(t, ix, iy, d - 0.06, lit([0.4, 0.5, 0.6], l), 0.25);
            } else {
                let c = lit([0.55, 0.42, 0.28], l);
                put(t, ix, iy, d - 0.05, c);
                put(t, ix - 1, iy, d - 0.05, lit([0.40, 0.30, 0.20], l));
                // Long antennae and the hind leg's knee.
                mix(t, ix + 1, iy - 1, d - 0.05, c, 0.5);
                mix(t, ix + 2, iy - 2, d - 0.05, c, 0.3);
                mix(t, ix - 1, iy - 1, d - 0.05, c, 0.6);
            }
        }
    }

    // ---- bats ---------------------------------------------------------
    //
    // A roost is a clutch of them hanging under the lip of a face. Come
    // within a few tiles and the flock drops off and wheels round the
    // chamber; leave them alone for a while and they settle back.
    fn roosts(&self, t: &mut Target, s: &Sites) {
        const NEAR: f32 = 3.5;
        const SETTLE: f64 = 200.0;
        let cam = self.env.cam;
        let l = self.light(0.3);
        let body = lit([0.13, 0.11, 0.10], l);
        let wing = lit([0.20, 0.16, 0.15], l);
        FLUSH.with(|fl| {
            let mut fl = fl.borrow_mut();
            for &w in &s.roosts {
                if !self.seen(t, w.wx, w.wy) {
                    continue;
                }
                let wall = self.top(t, w);
                let home = self.on_face(w, 0.5, wall * 0.9, 0.04);
                let near = self.env.from_eye(home.x, home.z) < NEAR;
                let key = (w.wx * 2 + (w.face == Face::E) as i32, w.wy);
                if near {
                    fl.insert(key, self.env.phase);
                }
                let since = fl.get(&key).map(|&p| self.env.phase - p);
                // 0 hanging, 1 aloft; eased both ways.
                let aloft = match since {
                    Some(s) if s < SETTLE => 1.0,
                    Some(s) if s < SETTLE + 60.0 => 1.0 - ((s - SETTLE) / 60.0) as f32,
                    _ => 0.0,
                };
                if since.is_some_and(|s| s > SETTLE + 60.0) {
                    fl.remove(&key);
                }
                let n = 3 + (Self::hq(w, 0x6700) * 5.0) as u32;
                for k in 0..n {
                    let hk = |q: u32| Self::hq(w, 0x6710 + k * 5 + q);
                    let hang = self.on_face(w, 0.12 + 0.76 * hk(0), wall * (0.86 + 0.08 * hk(1)), 0.04);
                    if aloft <= 0.0 {
                        // Folded, upside down: two dark pixels and a
                        // twitch now and then.
                        let Some((sx, sy, d)) = on_rock(t, cam, hang, 0.6) else { continue };
                        let (ix, iy) = (sx.round() as i32, sy.round() as i32);
                        put(t, ix, iy, d, body);
                        put(t, ix, iy + 1, d, body);
                        if ((self.ph * 0.01 + hk(2) * 9.0).fract()) < 0.04 {
                            put(t, ix + 1, iy + 1, d, wing);
                        }
                        continue;
                    }
                    // Wheeling: a lumpy loop round the roost, each bat on
                    // its own radius and beat.
                    let a = self.ph * (0.05 + 0.02 * hk(3)) + hk(4) * TAU;
                    let rr = 1.2 + 1.4 * hk(2);
                    let fx = home.x + rr * a.sin() + 0.4 * (a * 2.3).sin();
                    let fz = home.z + 1.2 + rr * 0.8 * (a * 1.1).cos();
                    let fy = home.y - 0.2 + 0.5 * (a * 1.7).sin();
                    let q = aloft * aloft * (3.0 - 2.0 * aloft);
                    let p = V3::new(hang.x + (fx - hang.x) * q, hang.y + (fy - hang.y) * q, hang.z + (fz - hang.z) * q);
                    let (sx, sy, d) = cam.project(p);
                    let lift = (self.ph * 1.4 + hk(1) * TAU).sin();
                    let (x0, y0) = (sx.round() as i32, sy.round() as i32);
                    for x in -2i32..=2 {
                        let dy = (-lift * x.abs() as f32 * 0.9).round() as i32;
                        put(t, x0 + x, y0 + dy, d - 0.1, if x == 0 { body } else { wing });
                    }
                }
            }
        });
    }

    // ---- far-off rockfall ---------------------------------------------
    //
    // Every half minute or so, somewhere away from the player, a few
    // pebbles come off a face and a puff of grit hangs where they land.
    fn pebbles(&self, t: &mut Target, s: &Sites) {
        if s.falls.is_empty() {
            return;
        }
        let cam = self.env.cam;
        let l = self.light(0.3);
        let per = 560.0f32;
        let ep = (self.ph / per).floor() as i32;
        let f = (self.ph / per).fract() * per;
        let w = s.falls[(h2(ep, 7, self.env.seed) as usize) % s.falls.len()];
        if f > 70.0 {
            return;
        }
        let u = 0.2 + 0.6 * r01(ep, 3, self.env.seed);
        let base = self.on_face(w, u, 0.0, 0.1);
        let wall = self.top(t, w);
        for k in 0..4 {
            let t0 = k as f32 * 4.0;
            let q = (f - t0) / 14.0;
            if !(0.0..1.6).contains(&q) {
                continue;
            }
            let (yy, out) = if q < 1.0 {
                (wall * (1.0 - q * q), 0.05 * q)
            } else {
                // One bounce off the floor.
                let b = (q - 1.0) / 0.6;
                (0.18 * 4.0 * b * (1.0 - b), 0.05 + 0.25 * b)
            };
            let p = self.on_face(w, u + 0.05 * k as f32, yy, 0.1 + out);
            let (sx, sy, d) = cam.project(p);
            put(t, sx.round() as i32, sy.round() as i32, d - 0.05, lit([0.42, 0.39, 0.36], l));
        }
        if f > 12.0 {
            let q = (f - 12.0) / 58.0;
            let (sx, sy, d) = cam.project(V3::new(base.x, base.y + 0.15 + q * 0.3, base.z));
            let k = TPX;
            haze(t, sx, sy, d - 0.1, k * (0.15 + 0.35 * q), k * (0.12 + 0.25 * q), lit([0.45, 0.42, 0.38], l), 0.35 * (1.0 - q));
        }
    }

    // ---- grit off the timbers -------------------------------------------
    fn grit(&self, t: &mut Target) {
        let e = self.env;
        let (px, py) = (e.player.0, e.player.1);
        let over = (-1..=1).flat_map(|dy| (-1..=1).map(move |dx| (dx, dy))).find(|&(dx, dy)| (e.support)(px + dx, py + dy));
        let Some(_) = over else { return };
        if !e.walking {
            return;
        }
        let cam = e.cam;
        let l = self.light(0.3);
        for k in 0..14u32 {
            let per = 18.0 + 10.0 * r01(k as i32, 1, 0x6900);
            let f = ((self.ph / per) + r01(k as i32, 2, 0x6900)).fract();
            let ang = r01(k as i32, 3, 0x6900) * TAU;
            let rr = 0.15 + 0.35 * r01(k as i32, 4, 0x6900);
            let (x, z) = (e.eye.0 + ang.cos() * rr, e.eye.1 + ang.sin() * rr);
            let g = (e.ground)(x, z);
            let y = g + 1.9 * (1.0 - f * f);
            let (sx, sy, d) = cam.project(V3::new(x, y, z));
            mix(t, sx.round() as i32, sy.round() as i32, d - 0.1, lit([0.55, 0.50, 0.44], l), 0.7);
        }
    }

    // ---- the faceless -------------------------------------------------
    //
    // Tall, robed, no face: a pale blank oval where one should be and two
    // points of cold light set in it. Drawn as a figure so they can be
    // seen at all; their behaviour is the app's.
    fn faceless(&self, t: &mut Target) {
        // Rows top to bottom: hood, the blank face with its two eyes,
        // then the robe, widening to a ragged hem.
        const FIG: [&[u8]; 13] = [
            b".hhh.",
            b"hhhhh",
            b"hfffh",
            b"hefeh",
            b"hfffh",
            b".hhh.",
            b".rrr.",
            b"rrrrk",
            b"rrrrk",
            b"rrrrk",
            b"rrrrk",
            b"rrrrk",
            b"w.r.w",
        ];
        let e = self.env;
        let cam = e.cam;
        let l = self.light(0.22);
        for &(wx, wy) in e.faceless {
            let (x0, z0) = self.local(wx, wy);
            if (x0.abs() as i32) > e.radius || (z0.abs() as i32) > e.radius {
                continue;
            }
            let (cx, cz) = (x0 + 0.5, z0 + 0.5);
            let g = (e.ground)(cx, cz);
            let (bx, by, d) = cam.project(V3::new(cx, g, cz));
            // A slow hover: they do not quite stand on the floor.
            let bob = (0.8 * (self.ph * 0.05 + r01(wx, wy, 0x6A00) * TAU).sin()).round() as i32;
            let (ix, iy0) = (bx.round() as i32 - 2, by.round() as i32 - FIG.len() as i32 - 1 + bob);
            let hood = lit([0.07, 0.06, 0.08], l);
            let robe = lit([0.10, 0.09, 0.11], l);
            let edge = lit([0.20, 0.19, 0.23], l);
            let face = lit([0.80, 0.78, 0.74], [l[0].max(0.5), l[1].max(0.5), l[2].max(0.5)]);
            let b = 0.6 + 0.4 * (self.ph * 0.04 + r01(wx, wy, 0x6A01) * TAU).sin();
            let eye = [0.55, 0.85, 1.0];
            for (j, row) in FIG.iter().enumerate() {
                for (i, &c) in row.iter().enumerate() {
                    let (x, y) = (ix + i as i32, iy0 + j as i32);
                    match c {
                        b'h' => put(t, x, y, d - 0.15, hood),
                        b'r' => put(t, x, y, d - 0.15, robe),
                        b'k' => put(t, x, y, d - 0.15, edge),
                        b'f' => put(t, x, y, d - 0.15, face),
                        b'e' => {
                            put(t, x, y, d - 0.15, [0.10, 0.14, 0.18]);
                            add(t, x, y, d - 0.16, eye, 0.9 * b);
                        }
                        b'w' => mix(t, x, y, d - 0.15, robe, 0.5),
                        _ => {}
                    }
                }
            }
            bloom(t, (ix + 2) as f32, (iy0 + 3) as f32, d - 0.16, 4.0, eye, 0.12 * b);
            // A light at the eyes: the murk keeps lights where it fades
            // pixels, so they still show at the edge of the lamp.
            self.glows.borrow_mut().push((V3::new(cx, g + 1.0, cz + 0.12), [0.22 * b, 0.40 * b, 0.55 * b], 0.9, 2.0));
            // A cold pool on the floor round the feet.
            haze(t, bx, by, d - 0.05, 6.0, 2.0, [0.10, 0.14, 0.20], 0.30);
        }
    }

    // ---- moving air ---------------------------------------------------
    //
    // Dust motes round the player, riding one slow current through the
    // chamber. Only visible near the lamp, which is where the eye is.
    fn air(&self, t: &mut Target) {
        let e = self.env;
        let cam = e.cam;
        let l = self.light(0.4);
        let (ax, az) = air_dir(self.ph);
        for k in 0..48u32 {
            let hk = |q: u32| r01(k as i32, q as i32, 0x6B00);
            let per = 260.0 + 200.0 * hk(0);
            let f = ((self.ph / per) + hk(1)).fract();
            let (ox, oz) = ((hk(2) - 0.5) * 7.0, (hk(3) - 0.5) * 7.0);
            let x = e.eye.0 + ox + ax * (f - 0.5) * 3.0 + 0.1 * (self.ph * 0.03 + k as f32).sin();
            let z = e.eye.1 + oz + az * (f - 0.5) * 3.0;
            let y = (e.ground)(x, z) + 0.3 + 1.6 * hk(4) + 0.15 * (self.ph * 0.02 + k as f32).sin();
            let near = (1.0 - e.from_eye(x, z) / 4.0).max(0.0);
            let a = near * (f * TAU * 0.5).sin() * 0.45;
            if a < 0.02 {
                continue;
            }
            let (sx, sy, d) = cam.project(V3::new(x, y, z));
            add(t, sx.round() as i32, sy.round() as i32, d - 0.1, lit([0.85, 0.78, 0.65], l), a);
        }
    }
}

/// Which way the air is moving, as a plan unit vector. Wanders slowly.
fn air_dir(ph: f32) -> (f32, f32) {
    let a = 0.6 + 0.5 * (ph * 0.0013).sin() + 0.2 * (ph * 0.0041).sin();
    (a.cos(), a.sin())
}

#[cfg(test)]
thread_local! {
    /// How long the last pass took, microseconds.
    pub(super) static PASS_US: std::cell::Cell<f64> = const { std::cell::Cell::new(0.0) };
    /// Glow-worms that found rock to sit on, last frame.
    pub(super) static GLOW_HITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Leave the pass out, for before-and-after frames.
    static OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
pub(super) fn roosts_now() -> Vec<(i32, i32)> {
    SITES.with(|c| c.borrow().roosts.iter().map(|w| (w.wx, w.wy)).collect())
}

#[cfg(test)]
pub(super) fn sites_now() -> (usize, usize, usize, usize, usize, usize) {
    SITES.with(|c| {
        let s = c.borrow();
        (s.roosts.len(), s.glow.len(), s.drips.len(), s.pools.len(), s.fungi.len(), s.crickets.len())
    })
}

#[cfg(test)]
pub(super) fn flushed_now() -> usize {
    FLUSH.with(|f| f.borrow().len())
}

#[cfg(test)]
mod tests {
    use super::super::{render, Air, Marks};
    use crate::world::{Dimension, World};
    use std::io::Write;

    const SEED: u32 = 0xDEAD_BEEF;

    /// The nearest surface adit to the origin.
    pub(crate) fn first_adit(seed: u32) -> (i32, i32) {
        for r in 0..3000i32 {
            for i in -r..=r {
                for (x, y) in [(i, -r), (i, r), (-r, i), (r, i)] {
                    if y < 4 && crate::world::is_mine_entrance_anchor(x, y, seed) {
                        return (x, y);
                    }
                }
            }
        }
        panic!("no mine within 3000 tiles");
    }

    fn dump(name: &str, world: &World, at: (i32, i32), sun: (f32, f32, f32), hour: f32, ph: f64) {
        let (w, h) = (1200, 800);
        let c = render(world, at, w, h, sun, hour, ph, Air::wind(0.3), Marks::default());
        let dir = std::env::var("FISHCLI_DUMP").unwrap_or_else(|_| "/tmp".into());
        let mut f = std::fs::File::create(format!("{dir}/mine-{name}.ppm")).unwrap();
        write!(f, "P6\n{w} {h}\n255\n").unwrap();
        let rgb: Vec<u8> = c.px.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
        f.write_all(&rgb).unwrap();
    }

    fn frame(world: &World, at: (i32, i32), ph: f64) -> Vec<u8> {
        render(world, at, 600, 400, (1.0, 1.0, 1.0), 13.0, ph, Air::wind(0.3), Marks::default()).px
    }

    fn mines() -> World {
        let mut w = World::new(SEED);
        w.dim = Dimension::Mines;
        w
    }

    #[test]
    fn mines_have_life_and_the_surface_does_not_plan_it() {
        let _turn = super::super::tests::HEAVY.lock().unwrap_or_else(|e| e.into_inner());
        let w = mines();
        let a = first_adit(SEED);
        let _ = frame(&w, a, 40.0);
        let (roosts, glow, drips, pools, fungi, crickets) = super::sites_now();
        println!("roosts {roosts} glow {glow} drips {drips} pools {pools} fungi {fungi} crickets {crickets}");
        assert!(drips > 0 && roosts > 0, "no drips or roosts round the exit");
        assert!(fungi + crickets > 0, "nothing on the floor");
        let before = super::sites_now();
        let _ = frame(&World::new(SEED), (a.0, a.1 + 2), 40.0);
        assert_eq!(before, super::sites_now(), "surface frame touched the mine sites");
    }

    #[test]
    fn life_moves_with_the_clock() {
        let _turn = super::super::tests::HEAVY.lock().unwrap_or_else(|e| e.into_inner());
        let w = mines();
        let a = first_adit(SEED);
        let (p, q) = (frame(&w, a, 40.0), frame(&w, a, 47.0));
        let moved = p.chunks_exact(4).zip(q.chunks_exact(4)).filter(|(x, y)| x != y).count();
        assert!(moved > 30, "only {moved} pixels moved");
    }

    #[test]
    fn bats_take_off_when_the_player_comes_close() {
        let _turn = super::super::tests::HEAVY.lock().unwrap_or_else(|e| e.into_inner());
        let w = mines();
        let a = first_adit(SEED);
        let _ = frame(&w, a, 40.0);
        let roosts = super::roosts_now();
        let r = *roosts.iter().min_by_key(|r| (r.0 - a.0).abs() + (r.1 - a.1).abs()).unwrap();
        // Stand on an open cell beside it.
        let stand = [(0, 1), (1, 0), (1, 1), (0, 2), (2, 0)]
            .iter()
            .map(|&(dx, dy)| (r.0 + dx, r.1 + dy))
            .find(|&(x, y)| w.get(x, y).walkable())
            .expect("open cell by the roost");
        super::FLUSH.with(|f| f.borrow_mut().clear());
        let still = frame(&w, stand, 100.0);
        assert!(super::flushed_now() > 0, "roost by {stand:?} did not flush");
        let off = frame(&w, stand, 104.0);
        let moved = still.chunks_exact(4).zip(off.chunks_exact(4)).filter(|(x, y)| x != y).count();
        assert!(moved > 0);
    }

    #[test]
    fn the_faceless_are_seen() {
        let _turn = super::super::tests::HEAVY.lock().unwrap_or_else(|e| e.into_inner());
        let mut w = mines();
        let a = first_adit(SEED);
        let spot = [(2, 0), (-2, 0), (0, 2), (1, 1), (-1, 1)]
            .iter()
            .map(|&(dx, dy)| (a.0 + dx, a.1 + dy))
            .find(|&(x, y)| w.get(x, y).walkable())
            .unwrap();
        let bare = frame(&w, a, 40.0);
        w.faceless = std::sync::Arc::new(vec![spot]);
        let with = frame(&w, a, 40.0);
        let n = bare.chunks_exact(4).zip(with.chunks_exact(4)).filter(|(x, y)| x != y).count();
        assert!(n > 20, "faceless at {spot:?} drew {n} pixels");
    }

    /// Cost of the pass: its own time inside a frame (median of 30, the
    /// tile window warm), and the whole frame with and without it.
    #[test]
    #[ignore]
    fn life_cost() {
        let w = mines();
        let a = first_adit(SEED);
        let wet = (a.0 + 11, a.1 + 8);
        for at in [a, wet] {
            let mut pass = Vec::new();
            let mut frames = [Vec::new(), Vec::new()];
            for i in 0..30 {
                for off in [false, true] {
                    super::OFF.with(|o| o.set(off));
                    let t0 = std::time::Instant::now();
                    let _ = render(&w, at, 1600, 1000, (0.64, 0.57, 0.50), 13.0, 40.0 + i as f64, Air::wind(0.3), Marks::default());
                    frames[off as usize].push(t0.elapsed().as_secs_f64() * 1000.0);
                    if !off && i > 0 {
                        pass.push(super::PASS_US.with(|c| c.get()));
                    }
                }
            }
            let med = |v: &mut Vec<f64>| {
                v.sort_by(|a, b| a.partial_cmp(b).unwrap());
                v[v.len() / 2]
            };
            println!(
                "at {at:?} 1600x1000: pass {:.0} us; frame with {:.2} ms, without {:.2} ms",
                med(&mut pass),
                med(&mut frames[0]),
                med(&mut frames[1])
            );
        }
        super::OFF.with(|o| o.set(false));
    }

    /// Stills of the entrance by day and dusk and of the mines round its
    /// exit, to `FISHCLI_DUMP/mine-*.ppm`.
    #[test]
    #[ignore]
    fn dump_mine_life() {
        let a = first_adit(SEED);
        println!("adit at {a:?}");
        let up = World::new(SEED);
        dump("entrance-noon", &up, (a.0, a.1 + 2), (1.0, 1.0, 1.0), 13.0, 40.0);
        dump("entrance-dusk", &up, (a.0, a.1 + 2), (0.34, 0.36, 0.52), 20.5, 40.0);
        let mut down = World::new(SEED);
        down.dim = Dimension::Mines;
        // The tint `App::sync_world_light` gives the Mines.
        let lamp = (0.64, 0.57, 0.50);
        dump("exit", &down, a, lamp, 13.0, 40.0);
        dump("exit-b", &down, a, lamp, 13.0, 52.0);
        // By the pool south-west of the exit, and in among the faceless.
        dump("pool", &down, (a.0 - 9, a.1 + 9), lamp, 13.0, 40.0);
        let wet = (1..200)
            .flat_map(|r: i32| (-r..=r).flat_map(move |i| [(a.0 + i, a.1 - r), (a.0 + i, a.1 + r), (a.0 - r, a.1 + i), (a.0 + r, a.1 + i)]))
            .find(|&(x, y)| {
                down.get(x, y) == crate::world::Tile::MineralWater
                    && matches!(down.get(x, y - 1), crate::world::Tile::CaveWall | crate::world::Tile::Stalactite | crate::world::Tile::OreRock)
                    && (1..=3).all(|k| down.get(x + k, y + 2).walkable())
                    && (-3..=3).all(|k| down.get(x + k, y + 3).walkable())
            })
            .expect("a pool under a wall");
        println!("wet wall at {wet:?}");
        dump("grotto", &down, (wet.0 + 2, wet.1 + 2), lamp, 13.0, 40.0);
        let (sites, hits) = (super::sites_now(), super::GLOW_HITS.with(|h| h.get()));
        println!("sites {sites:?}, glow-worms on rock {hits}");
        down.faceless = std::sync::Arc::new(vec![(a.0 + 2, a.1 + 1), (a.0 - 2, a.1 + 3)]);
        dump("faceless", &down, (a.0, a.1 + 1), lamp, 13.0, 40.0);
    }
}
