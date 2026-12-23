//! Ambient wildlife: lilypads, fish under the surface, birds that flush,
//! insects, ducks, herons, frogs and rabbits.
//!
//! Where a creature lives is a pure function of world position and seed,
//! found once per tile window. How it moves is a function of the clock.
//! The one piece of state is what the player has scared off, kept in
//! `SCARED` and keyed by world tile, so a flock that has flown stays gone
//! while the window slides and comes back on its own once left alone.
//!
//! Everything is a handful of pixels at the render's resolution, so it is
//! written straight into the framebuffer with a depth test rather than
//! built as triangles: a sparrow is six pixels and a lily pad a dozen,
//! and the setup of a triangle that small costs more than its fill.

use super::{h2, r01, smoothab, tree_kind, Cam, Target, Tree, TreeSite, TAU, V3};
use crate::hydro::HTile;
use crate::world::{Biome, Tile};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

/// What the renderer hands over: the tile window and the clock.
pub(super) struct Env<'a> {
    pub cam: &'a Cam,
    pub player: (i32, i32),
    /// Where the player visually is, in local tile coordinates.
    pub eye: (f32, f32),
    pub radius: i32,
    pub seed: u32,
    pub phase: f64,
    pub hour: f32,
    pub rain: f32,
    /// How hard the air is moving: rolls the tumbleweeds.
    pub wind: f32,
    pub tiles: &'a [Tile],
    pub flow: &'a [HTile],
    /// Distance to dry land per tile, as `render_into` keeps it.
    pub dist: &'a [f32],
    /// Frozen water per tile: nothing swims or floats on it.
    pub ice: &'a [bool],
    pub at: &'a dyn Fn(i32, i32) -> usize,
    /// The tile window was rebuilt this frame.
    pub fresh: bool,
}

/// What the draw pass needs on top of `Env`, available once the props
/// are down.
pub(super) struct Look<'a> {
    /// Live surface height at a local point, water included.
    pub ground: &'a dyn Fn(f32, f32) -> f32,
    /// Multiplier the scene's lighting gives a surface facing the
    /// camera, so a crow at dusk is a dusk crow.
    pub light: [f32; 3],
    /// Bobber on the water, local, and ticks since it landed.
    pub bobber: Option<(f32, f32, f64)>,
    /// The sun's shadow, as the props throw it: where it runs, how hard
    /// it bites (zero at night) and what it does to the ground.
    pub throw: super::Throw,
    pub shadow: f32,
    pub shadow_mul: [f32; 3],
}

// ---- sites ------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Bird {
    Song,
    Crow,
    Gull,
    Pigeon,
    Heron,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Perch {
    /// Top of a tree crown.
    Tree,
    /// Ridge of a roof or the top of a wall.
    Top,
    /// One rail of a bridge; true when the deck runs east-west.
    Rail(bool),
    /// A pier's deck.
    Deck,
    /// The ground or the water itself.
    Floor,
}

#[derive(Clone, Copy)]
struct Flock {
    wx: i32,
    wy: i32,
    bird: Bird,
    perch: Perch,
    n: u8,
}

#[derive(Clone, Copy)]
pub(super) struct Pad {
    pub x: f32,
    pub z: f32,
    r: f32,
    notch: f32,
    tone: f32,
    /// 0 none, 1 white, 2 pink.
    flower: u8,
    frog: bool,
    wx: i32,
    wy: i32,
}

#[derive(Clone, Copy)]
struct RiverFish {
    x: f32,
    z: f32,
    /// Downstream unit vector.
    dx: f32,
    dz: f32,
    h: u32,
}

/// A loop of water something circles on: a shoal, or a family of ducks.
#[derive(Clone, Copy)]
struct Ring {
    x: f32,
    z: f32,
    r: f32,
    n: u8,
    h: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Fly {
    Butterfly,
    Dragonfly,
    Firefly,
    Bat,
}

#[derive(Clone, Copy)]
struct Flier {
    x: f32,
    z: f32,
    kind: Fly,
    h: u32,
}

#[derive(Clone, Copy)]
struct Rabbit {
    wx: i32,
    wy: i32,
    white: bool,
}

/// Tundra animals, each placed on a world tile like a rabbit.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Reindeer,
    Fox,
    Ptarmigan,
    Owl,
}

#[derive(Clone, Copy)]
struct Beast {
    wx: i32,
    wy: i32,
    kind: Kind,
    /// How many: a small herd, a covey, or one.
    n: u8,
    h: u32,
}

#[derive(Default)]
struct Sites {
    key: Option<((i32, i32), i32, u32)>,
    pads: Vec<Pad>,
    rfish: Vec<RiverFish>,
    shoals: Vec<Ring>,
    ducks: Vec<Ring>,
    flocks: Vec<Flock>,
    fliers: Vec<Flier>,
    rabbits: Vec<Rabbit>,
    beasts: Vec<Beast>,
    /// Where each bird of a flock sits, in world coordinates, once the
    /// depth buffer has been asked. Kept across window rebuilds: the
    /// answer only changes if the roof does.
    seats: HashMap<(i32, i32), Vec<[f32; 3]>>,
}

/// Something the player has scared off.
#[derive(Clone, Copy)]
struct Scare {
    wx: i32,
    wy: i32,
    what: u8,
    t0: f64,
    /// When the way back began, or NaN while still away.
    back: f64,
    /// Plan direction it left in.
    dir: (f32, f32),
    tree: bool,
}

const FLOCK: u8 = 0;
const FROG: u8 = 1;
const RABBIT: u8 = 2;
const BEAST: u8 = 3;

/// Ticks anything scared takes on the way back: a flock flying in from
/// out of sight, a rabbit out of its hole and home, a reindeer walking
/// back from where it stopped.
const LAND: f64 = 180.0;
/// Ticks before something scared comes back, give or take a third.
const AWAY: f64 = 900.0;
/// Ticks a frog takes to land in the water, and a rabbit to reach cover.
const HOP: f64 = 14.0;
const BOLT: f64 = 34.0;

thread_local! {
    static SITES: RefCell<Sites> = RefCell::new(Sites::default());
    /// Wind travelled, the last phase it was told, and whether it has been.
    static WIND_CLOCK: Cell<(f64, f64, bool)> = const { Cell::new((0.0, 0.0, false)) };
    #[cfg(test)]
    static TUMBLES: RefCell<Vec<(f32, f32)>> = const { RefCell::new(Vec::new()) };
    static SCARED: RefCell<Vec<Scare>> = const { RefCell::new(Vec::new()) };
}

impl Env<'_> {
    fn tile(&self, dx: i32, dy: i32) -> Tile {
        self.tiles[(self.at)(dx, dy)]
    }
    fn wet(&self, lx: f32, lz: f32) -> bool {
        self.tile(lx.floor() as i32, lz.floor() as i32) == Tile::Water
    }
    /// Plan position of a world point, local.
    fn local(&self, x: f32, z: f32) -> (f32, f32) {
        (x - self.player.0 as f32, z - self.player.1 as f32)
    }
    fn eye_world(&self) -> (f32, f32) {
        (self.player.0 as f32 + self.eye.0, self.player.1 as f32 + self.eye.1)
    }
    /// Tiles off that nothing in the air can be seen from here: past
    /// the window and the height of anything flying.
    fn far(&self) -> f32 {
        2.5 * self.radius as f32 + 20.0
    }
}

/// Lakes and ponds: open water that is neither a river nor the sea. The
/// world puts the coast at y = 5 and nothing inland reaches it.
fn still_water(t: Tile, f: &HTile, wy: i32) -> bool {
    t == Tile::Water && !f.river() && wy < 5
}

fn coastal(env: &Env, dx: i32, dy: i32) -> bool {
    let wy = env.player.1 + dy;
    if wy < -14 {
        return false;
    }
    [(0, 3), (0, 6), (3, 4), (-3, 4), (0, 10), (5, 8), (-5, 8)]
        .iter()
        .any(|&(a, b)| wy + b >= 5 && env.tile(dx + a, dy + b) == Tile::Water)
}

fn build(env: &Env, s: &mut Sites) {
    let (px, py) = env.player;
    let r = env.radius - 3;
    let seed = env.seed;
    s.pads.clear();
    s.rfish.clear();
    s.shoals.clear();
    s.ducks.clear();
    s.flocks.clear();
    s.fliers.clear();
    s.rabbits.clear();
    s.beasts.clear();
    s.seats.retain(|&(x, y), _| (x - px).abs() <= r + 8 && (y - py).abs() <= r + 8);

    // Per tile: what lives on a particular kind of ground.
    for dy in -r..=r {
        for dx in -r..=r {
            let k = (env.at)(dx, dy);
            let tl = env.tiles[k];
            let (wx, wy) = (px + dx, py + dy);
            match tl {
                Tile::Water if !env.ice[k] => {
                    let f = &env.flow[k];
                    let d = env.dist[k];
                    if f.river() {
                        let v = (f.vx * f.vx + f.vz * f.vz).sqrt();
                        if r01(wx, wy, seed ^ 0xF15A) < 0.13 && d >= 1.0 {
                            let (ux, uz) = if v > 1e-3 {
                                (f.vx / v, f.vz / v)
                            } else {
                                let a = r01(wx, wy, 0xF15B) * TAU;
                                (a.cos(), a.sin())
                            };
                            s.rfish.push(RiverFish {
                                x: wx as f32 + 0.3 + 0.4 * r01(wx, wy, 0xF15C),
                                z: wy as f32 + 0.3 + 0.4 * r01(wx, wy, 0xF15D),
                                dx: ux,
                                dz: uz,
                                h: h2(wx, wy, seed ^ 0xF15E),
                            });
                        }
                    } else if wy < 5 {
                        // Pads crowd the margins and the sheltered coves,
                        // so the chance falls off from the bank and a
                        // coarse noise bunches them into beds.
                        let marsh = f.still() || f.marsh > 90;
                        let reach = if marsh { 3.6 } else { 2.6 };
                        // Tundra water is iced along the bank: see the
                        // ground pass. Nothing floats or hawks over it.
                        if d <= reach && crate::world::cached_biome_at(wx, wy, seed) != Biome::Tundra {
                            let near = 1.0 - ((d - 1.0) / (reach - 1.0)).clamp(0.0, 1.0);
                            let bed = r01(wx.div_euclid(5), wy.div_euclid(5), seed ^ 0x11A0);
                            let p = 0.55 * near * (0.15 + 1.5 * bed) * if marsh { 1.4 } else { 1.0 };
                            if r01(wx, wy, seed ^ 0x11A1) < p {
                                let n = 1 + h2(wx, wy, 0x11A2) % 3;
                                for i in 0..n as i32 {
                                    let hk = h2(wx * 4 + i, wy, seed ^ 0x11A3);
                                    let q = |s: u32| ((hk >> s) & 0xFF) as f32 / 255.0;
                                    s.pads.push(Pad {
                                        x: wx as f32 + 0.15 + 0.7 * q(0),
                                        z: wy as f32 + 0.15 + 0.7 * q(8),
                                        r: 0.16 + 0.12 * q(16),
                                        notch: q(24) * TAU,
                                        tone: q(4),
                                        flower: match hk % 23 {
                                            0..=1 => 1,
                                            2..=3 => 2,
                                            _ => 0,
                                        },
                                        frog: hk % 29 == 7,
                                        wx,
                                        wy: wy * 4 + i,
                                    });
                                }
                            }
                            if d <= 1.5 && r01(wx, wy, seed ^ 0xD4A6) < if marsh { 0.10 } else { 0.04 } {
                                s.fliers.push(Flier {
                                    x: wx as f32 + 0.5,
                                    z: wy as f32 + 0.5,
                                    kind: Fly::Dragonfly,
                                    h: h2(wx, wy, 0xD4A7),
                                });
                            }
                        }
                    }
                }
                Tile::Flower => {
                    if r01(wx, wy, seed ^ 0xB077) < 0.30 {
                        s.fliers.push(Flier {
                            x: wx as f32 + 0.5,
                            z: wy as f32 + 0.5,
                            kind: Fly::Butterfly,
                            h: h2(wx, wy, 0xB078),
                        });
                    }
                }
                Tile::Grass if env.flow[k].marsh > 150 => {
                    if r01(wx, wy, seed ^ 0xD4A6) < 0.03 {
                        s.fliers.push(Flier {
                            x: wx as f32 + 0.5,
                            z: wy as f32 + 0.5,
                            kind: Fly::Dragonfly,
                            h: h2(wx, wy, 0xD4A7),
                        });
                    }
                }
                _ => {}
            }
        }
    }

    // Per coarse cell: groups, one at most per cell, placed on a hashed
    // tile of the cell so the grid never shows.
    let cells = |size: i32, f: &mut dyn FnMut(i32, i32)| {
        for cy in (py - r).div_euclid(size)..=(py + r).div_euclid(size) {
            for cx in (px - r).div_euclid(size)..=(px + r).div_euclid(size) {
                f(cx, cy);
            }
        }
    };
    let inside = |wx: i32, wy: i32| (wx - px).abs() <= r && (wy - py).abs() <= r;
    let pick = |cx: i32, cy: i32, size: i32, salt: u32| {
        let h = h2(cx, cy, seed ^ salt);
        (
            cx * size + (h % size as u32) as i32,
            cy * size + ((h >> 8) % size as u32) as i32,
        )
    };

    // Flocks.
    cells(6, &mut |cx, cy| {
        let hc = h2(cx, cy, seed ^ 0xB1D5);
        if hc % 100 >= 62 {
            return;
        }
        for tries in 0..6u32 {
            let (wx, wy) = pick(cx, cy, 6, 0xB1D6 + tries * 0x101);
            if !inside(wx, wy) {
                continue;
            }
            if let Some(f) = perch_at(env, wx, wy, hc >> 8) {
                s.flocks.push(f);
                break;
            }
        }
    });

    // Shoals and ducks on still water with room to circle.
    let open = |wx: i32, wy: i32, need: f32| -> Option<f32> {
        let k = (env.at)(wx - px, wy - py);
        (still_water(env.tiles[k], &env.flow[k], wy) && !env.ice[k] && env.dist[k] >= need).then_some(env.dist[k])
    };
    cells(7, &mut |cx, cy| {
        let (wx, wy) = pick(cx, cy, 7, 0x5A01);
        if !inside(wx, wy) || r01(cx, cy, seed ^ 0x5A02) > 0.45 {
            return;
        }
        if let Some(d) = open(wx, wy, 2.0) {
            let h = h2(cx, cy, seed ^ 0x5A03);
            s.shoals.push(Ring {
                x: wx as f32 + 0.5,
                z: wy as f32 + 0.5,
                r: (0.6 + 0.9 * r01(cx, cy, 0x5A04)).min(d - 1.1),
                n: 3 + (h % 3) as u8,
                h,
            });
        }
    });
    cells(13, &mut |cx, cy| {
        if r01(cx, cy, seed ^ 0xD0C2) > 0.5 {
            return;
        }
        // A few tries, or only a broad lake would ever have ducks.
        let found = (0..5u32).find_map(|k| {
            let (wx, wy) = pick(cx, cy, 13, 0xD0C1 + k * 0x77);
            inside(wx, wy).then(|| open(wx, wy, 2.0).map(|d| (wx, wy, d))).flatten()
        });
        if let Some((wx, wy, d)) = found {
            let h = h2(cx, cy, seed ^ 0xD0C3);
            s.ducks.push(Ring {
                x: wx as f32 + 0.5,
                z: wy as f32 + 0.5,
                r: (1.0 + 1.4 * r01(cx, cy, 0xD0C4)).min(d - 0.9),
                n: 1 + (h % 4) as u8,
                h,
            });
        }
    });

    // Fireflies and bats by biome; butterflies over meadow grass.
    cells(4, &mut |cx, cy| {
        let (wx, wy) = pick(cx, cy, 4, 0xF1F1);
        if !inside(wx, wy) {
            return;
        }
        let b = crate::world::cached_biome_at(wx, wy, seed);
        let k = (env.at)(wx - px, wy - py);
        let marsh = env.flow[k].marsh > 100 || env.flow[k].still();
        let p = match b {
            Biome::Swamp => 0.85,
            Biome::Forest => 0.45,
            Biome::Meadow => 0.12,
            _ => 0.0,
        } + if marsh { 0.4 } else { 0.0 };
        let h = h2(cx, cy, seed ^ 0xF1F2);
        if r01(cx, cy, seed ^ 0xF1F3) < p {
            for i in 0..1 + h % 3 {
                s.fliers.push(Flier {
                    x: wx as f32 + 0.5,
                    z: wy as f32 + 0.5,
                    kind: Fly::Firefly,
                    h: h2(cx * 4 + i as i32, cy, 0xF1F4),
                });
            }
        }
        if b == Biome::Meadow
            && env.tiles[k] == Tile::Grass
            && r01(cx, cy, seed ^ 0xB079) < 0.22
        {
            s.fliers.push(Flier {
                x: wx as f32 + 0.5,
                z: wy as f32 + 0.5,
                kind: Fly::Butterfly,
                h: h2(wx, wy, 0xB07A),
            });
        }
    });
    cells(11, &mut |cx, cy| {
        let (wx, wy) = pick(cx, cy, 11, 0xBA71);
        if !inside(wx, wy) || r01(cx, cy, seed ^ 0xBA72) > 0.35 {
            return;
        }
        let b = crate::world::cached_biome_at(wx, wy, seed);
        if matches!(b, Biome::Forest | Biome::Swamp | Biome::Meadow) {
            s.fliers.push(Flier {
                x: wx as f32 + 0.5,
                z: wy as f32 + 0.5,
                kind: Fly::Bat,
                h: h2(cx, cy, 0xBA73),
            });
        }
    });

    // Rabbits on open grass.
    cells(8, &mut |cx, cy| {
        let (wx, wy) = pick(cx, cy, 8, 0x4AB1);
        if !inside(wx, wy) || r01(cx, cy, seed ^ 0x4AB2) > 0.38 {
            return;
        }
        if !matches!(env.tile(wx - px, wy - py), Tile::Grass | Tile::Flower) {
            return;
        }
        let b = crate::world::cached_biome_at(wx, wy, seed);
        if matches!(b, Biome::Meadow | Biome::Forest | Biome::Tundra | Biome::Scrub) {
            s.rabbits.push(Rabbit { wx, wy, white: b == Biome::Tundra });
        }
    });

    // The tundra's own: reindeer in small groups, a fox, a covey of
    // ptarmigan, and a snowy owl sitting on a stone. Sparse, as the
    // open ground is.
    for (kind, size, odds, salt) in [
        (Kind::Reindeer, 19, 0.34, 0x7E01u32),
        (Kind::Fox, 15, 0.24, 0x7E02),
        (Kind::Ptarmigan, 11, 0.30, 0x7E03),
        (Kind::Owl, 15, 0.40, 0x7E04),
    ] {
        cells(size, &mut |cx, cy| {
            if r01(cx, cy, seed ^ salt) > odds {
                return;
            }
            let found = (0..5u32).find_map(|k| {
                let (wx, wy) = pick(cx, cy, size, salt + 0x100 + k * 0x35);
                if !inside(wx, wy) {
                    return None;
                }
                let tl = env.tile(wx - px, wy - py);
                let ok = match kind {
                    Kind::Owl => matches!(tl, Tile::Rock | Tile::MediumRock),
                    _ => matches!(tl, Tile::Grass | Tile::Pebble),
                };
                (ok && crate::world::cached_biome_at(wx, wy, seed) == Biome::Tundra).then_some((wx, wy))
            });
            if let Some((wx, wy)) = found {
                let h = h2(cx, cy, seed ^ salt ^ 0x55);
                let n = match kind {
                    Kind::Reindeer => 2 + h % 4,
                    Kind::Ptarmigan => 3 + h % 4,
                    _ => 1,
                } as u8;
                s.beasts.push(Beast { wx, wy, kind, n, h });
            }
        });
    }
}

/// Which birds, if any, would sit on this tile.
fn perch_at(env: &Env, wx: i32, wy: i32, h: u32) -> Option<Flock> {
    let (dx, dy) = (wx - env.player.0, wy - env.player.1);
    let k = (env.at)(dx, dy);
    let tl = env.tiles[k];
    let roll = h % 100;
    let few = |lo: u32, hi: u32| (lo + (h >> 7) % (hi - lo + 1)) as u8;
    let flock = |bird, perch, n| Some(Flock { wx, wy, bird, perch, n });
    let biome = || crate::world::cached_biome_at(wx, wy, env.seed);
    match tl {
        Tile::TreeTrunk => {
            // The same reading of the neighbourhood the tree itself
            // makes, so crows pick the snags.
            let mut site = TreeSite::default();
            for (a, b) in [(-2i32, 0i32), (2, 0), (0, -2), (0, 2), (-1, -1), (1, 1)] {
                match env.tile(dx + a, dy + b) {
                    Tile::Sand | Tile::Seabed => site.sandy = true,
                    Tile::Mountain | Tile::MountainSnow => site.cold = true,
                    Tile::Water => site.wet = true,
                    _ => {}
                }
            }
            let bm = biome();
            let r = TreeSite::read(wx, wy, env.seed, bm, true);
            (site.biome, site.berry, site.stand, site.trunk) = (r.biome, r.berry, r.stand, r.trunk);
            let kind = tree_kind(wx, wy, site);
            match kind {
                Tree::Bush | Tree::Berry => None,
                Tree::Dead => flock(Bird::Crow, Perch::Tree, few(1, 3)),
                Tree::Palm => flock(Bird::Gull, Perch::Tree, few(1, 2)),
                _ if matches!(bm, Biome::Desert | Biome::Scrub | Biome::Rocky) || roll < 18 => {
                    flock(Bird::Crow, Perch::Tree, few(1, 2))
                }
                _ => flock(Bird::Song, Perch::Tree, few(3, 6)),
            }
        }
        Tile::Wall | Tile::LandmarkWall | Tile::Roof => {
            if coastal(env, dx, dy) && roll < 70 {
                flock(Bird::Gull, Perch::Top, few(1, 3))
            } else if roll < 45 {
                flock(Bird::Pigeon, Perch::Top, few(2, 5))
            } else if roll < 75 {
                flock(Bird::Crow, Perch::Top, few(1, 2))
            } else {
                flock(Bird::Song, Perch::Top, few(2, 4))
            }
        }
        Tile::Dock => {
            let f = &env.flow[k];
            if f.deck() {
                let ew = f.bridge & crate::hydro::BRIDGE_EW != 0;
                if roll < 35 {
                    flock(Bird::Crow, Perch::Rail(ew), few(1, 2))
                } else {
                    flock(Bird::Song, Perch::Rail(ew), few(2, 4))
                }
            } else {
                flock(Bird::Gull, Perch::Deck, few(2, 4))
            }
        }
        Tile::Sand if wy >= 2 && coastal(env, dx, dy) => flock(Bird::Gull, Perch::Floor, few(2, 5)),
        Tile::Grass | Tile::Sand | Tile::Pebble => {
            let bm = biome();
            if matches!(bm, Biome::Scrub | Biome::Desert | Biome::Rocky) && roll < 20 {
                flock(Bird::Crow, Perch::Floor, few(1, 2))
            } else {
                None
            }
        }
        Tile::Water if roll < 30 && env.dist[k] <= 1.0 && wy < 5 && !env.ice[k] => {
            // Wading depth: right at the bank, where the shallows are.
            let bm = biome();
            if matches!(bm, Biome::Desert | Biome::Tundra) {
                None
            } else {
                flock(Bird::Heron, Perch::Floor, 1)
            }
        }
        _ => None,
    }
}

// ---- the scare --------------------------------------------------------

/// How close the player gets before each bird goes.
fn nerve(b: Bird) -> f32 {
    match b {
        Bird::Song => 3.0,
        Bird::Pigeon => 2.6,
        Bird::Gull => 2.4,
        Bird::Crow => 3.6,
        Bird::Heron => 4.5,
    }
}

fn away(wx: i32, wy: i32) -> f64 {
    AWAY * (0.7 + 0.6 * r01(wx, wy, 0xA3A7) as f64)
}

/// Decide what the player has scared this frame and how far the trees
/// they left are still swaying. Returns `(wx, wy, shake)` per tree.
pub(super) fn plan(env: &Env) -> Vec<(i32, i32, (f32, f32))> {
    SITES.with(|c| {
        let mut s = c.borrow_mut();
        let key = Some((env.player, env.radius, env.seed));
        if env.fresh || s.key != key {
            let (rabbits, beasts, flocks) = (s.rabbits.clone(), s.beasts.clone(), s.flocks.clone());
            build(env, &mut s);
            s.key = key;
            // Whatever is off running or flying from a home the window
            // has just left is still out there, maybe in sight: kept
            // until its scare is over.
            SCARED.with(|sc| {
                let sc = sc.borrow();
                let out = |wx: i32, wy: i32, what: u8| sc.iter().any(|e| e.wx == wx && e.wy == wy && e.what == what);
                for r in rabbits {
                    if out(r.wx, r.wy, RABBIT) && !s.rabbits.iter().any(|q| (q.wx, q.wy) == (r.wx, r.wy)) {
                        s.rabbits.push(r);
                    }
                }
                for b in beasts {
                    if out(b.wx, b.wy, BEAST) && !s.beasts.iter().any(|q| (q.wx, q.wy) == (b.wx, b.wy)) {
                        s.beasts.push(b);
                    }
                }
                for f in flocks {
                    if out(f.wx, f.wy, FLOCK) && !s.flocks.iter().any(|q| (q.wx, q.wy) == (f.wx, f.wy)) {
                        s.flocks.push(f);
                    }
                }
            });
        }
        let (ex, ez) = env.eye_world();
        let phase = env.phase;
        // Far enough that a scared animal standing off from its home,
        // or flying back to it, is out of sight too when it is let go.
        let r = env.radius as f32 + 20.0;
        SCARED.with(|sc| {
            let mut sc = sc.borrow_mut();
            sc.retain_mut(|e| {
                let (cx, cz) = (e.wx as f32 + 0.5, e.wy as f32 + 0.5);
                let d = ((cx - ex).powi(2) + (cz - ez).powi(2)).sqrt();
                if phase < e.t0 - 1.0 || d > r {
                    return false;
                }
                if e.back.is_nan() {
                    // Back once the coast is clear, not while the
                    // player still stands there.
                    if phase - e.t0 > away(e.wx, e.wy) && d > 6.0 {
                        e.back = phase;
                    }
                    true
                } else {
                    phase - e.back < LAND
                }
            });
            let scared = |sc: &Vec<Scare>, wx, wy, what| {
                sc.iter().any(|e| e.wx == wx && e.wy == wy && e.what == what)
            };
            let flee = |sc: &mut Vec<Scare>, wx: i32, wy: i32, what: u8, reach: f32, tree: bool| {
                let (cx, cz) = (wx as f32 + 0.5, wy as f32 + 0.5);
                let (ox, oz) = (cx - ex, cz - ez);
                let d = (ox * ox + oz * oz).sqrt();
                if d >= reach || scared(sc, wx, wy, what) {
                    return;
                }
                // Away from the player, give or take, and never straight
                // at the camera: from it a bird leaving reads as a bird
                // standing still.
                let base = if d > 0.05 { oz.atan2(ox) } else { r01(wx, wy, 0xD1E0) * TAU };
                let a = base + (r01(wx, wy, 0xD1E1) - 0.5) * 1.1;
                sc.push(Scare {
                    wx,
                    wy,
                    what,
                    t0: phase,
                    back: f64::NAN,
                    dir: (a.cos(), a.sin()),
                    tree,
                });
            };
            for f in &s.flocks {
                flee(&mut sc, f.wx, f.wy, FLOCK, nerve(f.bird), f.perch == Perch::Tree);
            }
            for p in s.pads.iter().filter(|p| p.frog) {
                flee(&mut sc, p.wx, p.wy, FROG, 2.4, false);
            }
            for rb in &s.rabbits {
                flee(&mut sc, rb.wx, rb.wy, RABBIT, 3.8, false);
            }
            for b in &s.beasts {
                let reach = match b.kind {
                    Kind::Reindeer => 5.5,
                    Kind::Fox => 4.5,
                    Kind::Ptarmigan => 2.8,
                    Kind::Owl => 4.0,
                };
                flee(&mut sc, b.wx, b.wy, BEAST, reach, false);
            }
            sc.iter()
                .filter(|e| e.tree && e.what == FLOCK && phase - e.t0 < 50.0)
                .map(|e| {
                    let dt = (phase - e.t0) as f32;
                    let a = 0.22 * (-dt / 14.0).exp() * (dt * 0.75).sin();
                    (e.wx, e.wy, (e.dir.0 * a, e.dir.1 * a))
                })
                .collect()
        })
    })
}

// ---- pixels -----------------------------------------------------------

#[inline]
fn put(t: &mut Target, x: i32, y: i32, d: f32, c: [f32; 3]) {
    if x < 0 || y < 0 || x >= t.w || y >= t.h {
        return;
    }
    let f = FADE.with(Cell::get);
    if f < 1.0 {
        return blend(t, x, y, d, c, f);
    }
    let i = (y * t.w + x) as usize;
    if d < t.depth[i] {
        WROTE.with(|w| w.borrow_mut().push(i as u32));
        t.depth[i] = d;
        t.col[i] = c;
    }
}

#[inline]
fn mix(t: &mut Target, x: i32, y: i32, d: f32, c: [f32; 3], a: f32) {
    blend(t, x, y, d, c, a * FADE.with(Cell::get));
}

/// Draw whatever `f` draws at `a` of its strength: how something comes
/// and goes with the hour rather than blinking on or off.
fn faded(a: f32, f: impl FnOnce()) {
    FADE.with(|c| c.set(a.clamp(0.0, 1.0)));
    f();
    FADE.with(|c| c.set(1.0));
}

#[inline]
fn blend(t: &mut Target, x: i32, y: i32, d: f32, c: [f32; 3], a: f32) {
    if x < 0 || y < 0 || x >= t.w || y >= t.h || a <= 0.0 {
        return;
    }
    let i = (y * t.w + x) as usize;
    if d <= t.depth[i] {
        let p = &mut t.col[i];
        for k in 0..3 {
            p[k] += (c[k] - p[k]) * a;
        }
    }
}

fn lit(c: [f32; 3], l: [f32; 3]) -> [f32; 3] {
    [c[0] * l[0], c[1] * l[1], c[2] * l[2]]
}

/// A tiny bitmap, rows top to bottom, anchored at `(ax, ay)` and drawn
/// facing right, or mirrored. `pal` maps a byte to a colour; `.` is
/// clear.
fn sprite(
    t: &mut Target,
    sx: f32,
    sy: f32,
    d: f32,
    rows: &[&[u8]],
    anchor: (i32, i32),
    left: bool,
    pal: &dyn Fn(u8) -> [f32; 3],
) {
    let (x0, y0) = (sx.round() as i32, sy.round() as i32);
    for (j, row) in rows.iter().enumerate() {
        for (i, &ch) in row.iter().enumerate() {
            if ch == b'.' {
                continue;
            }
            let ox = i as i32 - anchor.0;
            let x = if left { x0 - ox } else { x0 + ox };
            put(t, x, y0 + j as i32 - anchor.1, d, pal(ch));
        }
    }
}

/// Spread wings: a bar of pixels whose tips rise and fall with `lift`
/// in -1..1, which is all a bird twenty tiles off is.
#[allow(clippy::too_many_arguments)]
fn wings(t: &mut Target, sx: f32, sy: f32, d: f32, half: i32, lift: f32, wing: [f32; 3], tip: [f32; 3], body: [f32; 3]) {
    let (x0, y0) = (sx.round() as i32, sy.round() as i32);
    for x in -half..=half {
        let dy = (-lift * x.abs() as f32 * 1.7 / half as f32).round() as i32;
        let c = match x.abs() {
            0 => body,
            a if a == half => tip,
            _ => wing,
        };
        put(t, x0 + x, y0 + dy, d, c);
    }
}

/// Size of a horizontal circle of radius one on screen: (across, down).
fn plan_px(cam: &Cam) -> (f32, f32) {
    let kx = (cam.rx.x * cam.rx.x + cam.rx.z * cam.rx.z).sqrt();
    let ky = (cam.ry.x * cam.ry.x + cam.ry.z * cam.ry.z).sqrt();
    (kx, ky)
}

/// Height of the first solid surface below `hi` at a local plan point,
/// read back out of the depth buffer: a roof ridge, the top of a wall,
/// the crown of a tree. None when it is off screen or nothing is there.
fn probe(t: &Target, cam: &Cam, x: f32, z: f32, lo: f32, hi: f32) -> Option<f32> {
    probe_seen(t, cam, x, z, lo, hi).ok().flatten()
}

/// `probe`, telling apart a column with nothing on it (`Ok(None)`) from
/// one the screen does not show enough of to say (`Err`). A column cut
/// by the top edge is read from the edge down, so a seat on screen is
/// found as soon as it is on screen.
fn probe_seen(t: &Target, cam: &Cam, x: f32, z: f32, lo: f32, mut hi: f32) -> Result<Option<f32>, ()> {
    let clear = |y: f32| -> Option<bool> {
        let (sx, sy, d) = cam.project(V3::new(x, y, z));
        let (ix, iy) = (sx.floor() as i32, sy.floor() as i32);
        if ix < 0 || iy < 0 || ix >= t.w || iy >= t.h {
            return None;
        }
        Some(d < t.depth[(iy * t.w + ix) as usize] - 0.03)
    };
    let step = 0.12;
    let mut cut = false;
    let top = loop {
        match clear(hi) {
            Some(c) => break c,
            None if hi - step > lo => {
                hi -= step;
                cut = true;
            }
            None => return Err(()),
        }
    };
    // Solid at the edge: the surface is above it, off screen.
    if !top {
        return if cut { Err(()) } else { Ok(None) };
    }
    let mut y = hi;
    while y > lo {
        let n = y - step;
        if !clear(n).ok_or(())? {
            let (mut a, mut b) = (n, y);
            for _ in 0..5 {
                let m = 0.5 * (a + b);
                if clear(m).ok_or(())? {
                    b = m;
                } else {
                    a = m;
                }
            }
            // Only if what stopped the column is the surface itself. A
            // nearer roof or crown passing in front also stops it, and
            // a bird seated there would sit behind that, out of sight.
            let (sx, sy, d) = cam.project(V3::new(x, a, z));
            let i = (sy.floor() as i32 * t.w + sx.floor() as i32) as usize;
            let flush = t.depth.get(i).is_some_and(|&g| g > d - 0.35);
            return Ok((b >= lo && flush).then_some(b));
        }
        y = n;
    }
    Ok(None)
}

// ---- tumbleweeds ------------------------------------------------------
//
// Lanes run downwind, `TW_LANE` tiles apart. Each lane holds a couple of
// weeds that repeat every `TW_LOOP` tiles along it, so the window always
// holds whichever copies are near and nothing is stored. Where one is is
// a function of the wind clock alone: distance rolled, with a snag in
// each cycle where the distance stops growing.

const TW_LANE: f32 = 10.0;
const TW_LOOP: f32 = 110.0;
const TW_SALT: u32 = 0x7B3E;

/// Tiles a tick the wind rolls a weed: nothing in a light air.
fn wind_rate(w: f32) -> f64 {
    0.15 * smoothab(0.05, 0.5, w) as f64
}

/// Distance the wind has blown, in tiles, summed over the ticks it has
/// blown: a gust that eases must not drag the weeds back.
fn wind_clock(phase: f64, wind: f32) -> f64 {
    WIND_CLOCK.with(|c| {
        let (w, last, ok) = c.get();
        let dp = phase - last;
        let rate = wind_rate(wind);
        let n = if ok && (0.0..=400.0).contains(&dp) { w + rate * dp } else { rate * phase };
        c.set((n, phase, true));
        n
    })
}

/// How much a weed likes the ground at a plan point: none off the
/// window or on anything a weed could not roll over.
fn tw_ground(env: &Env, x: f32, z: f32) -> f32 {
    let (dx, dy) = (x.floor() as i32 - env.player.0, z.floor() as i32 - env.player.1);
    let r = env.radius - 3;
    if dx.abs() > r || dy.abs() > r {
        return 0.0;
    }
    if !matches!(env.tile(dx, dy), Tile::Sand | Tile::Grass | Tile::Pebble | Tile::Flower | Tile::Path) {
        return 0.0;
    }
    match crate::world::cached_biome_at(x.floor() as i32, z.floor() as i32, env.seed) {
        Biome::Desert => 1.3,
        Biome::Scrub => 0.35,
        _ => 0.0,
    }
}

impl Pass<'_> {
    fn tumbleweeds(&self, t: &mut Target, clock: f64) {
        let e = self.env;
        let (wdx, wdz) = super::SWELL_DIR;
        let (pdx, pdz) = (-wdz, wdx);
        let r = (e.radius - 4) as f32;
        let rr = r * 1.45;
        let (cx, cz) = (e.player.0 as f32 + 0.5, e.player.1 as f32 + 0.5);
        let (up, vp) = (cx * wdx + cz * wdz, cx * pdx + cz * pdz);
        let (ex, ez) = e.eye_world();
        let calm = smoothab(0.05, 0.15, e.wind);
        let l = self.look.light;
        let dim = ((l[0] + l[1] + l[2]) / 3.0).clamp(0.0, 1.0);
        #[cfg(test)]
        TUMBLES.with(|c| c.borrow_mut().clear());
        for j in ((vp - rr) / TW_LANE).floor() as i32..=((vp + rr) / TW_LANE).floor() as i32 {
            for k in 0..2 {
                let rn = |n: u32| r01(j, k, e.seed ^ TW_SALT ^ n.wrapping_mul(0x9E37));
                if rn(0) > 0.55 {
                    continue;
                }
                let v0 = (j as f32 + 0.1 + 0.8 * rn(1)) * TW_LANE;
                let u0 = rn(2) * TW_LOOP;
                let q = rn(3);
                let cyc = 16.0 + 12.0 * rn(4) as f64;
                let snag = 1.5 + 2.5 * rn(5) as f64;
                let size = 0.85 + 0.3 * rn(8);
                // Distance rolled: speed 1 but for a slow start, then a
                // dead stop at the snag, until the wind has blown it free.
                let wm = clock + cyc * rn(6) as f64;
                let kc = (wm / cyc).floor();
                let m = wm - kc * cyc;
                let run = cyc - snag;
                let f = if m < 1.5 { m * m / 3.0 } else { m.min(run) - 0.75 };
                let s = kc * (run - 0.75) + f;
                let moving = if m < run { ((run - m) / 0.5).min(1.0) as f32 } else { 0.0 };
                let uu = (u0 as f64 + s).rem_euclid(TW_LOOP as f64) as f32;
                let wob = 0.9 * (s * 0.13 + rn(7) as f64 * TAU as f64).sin() as f32;
                let (n0, n1) = (((up - rr - uu) / TW_LOOP).ceil() as i32, ((up + rr - uu) / TW_LOOP).floor() as i32);
                for n in n0..=n1 {
                    let u = uu + n as f32 * TW_LOOP;
                    let v = v0 + wob;
                    let (mut x, mut z) = (u * wdx + v * pdx, u * wdz + v * pdz);
                    // Open ground under it and ahead of it, in desert or
                    // (for some) scrub; thinning out as it nears a
                    // cactus, rock or water, and as it leaves the sand.
                    let g = |a: f32| tw_ground(e, x + wdx * a, z + wdz * a);
                    let (g0, ga, gb, gc) = (g(0.0), g(0.7), g(1.4), g(-0.6));
                    if g0 <= 0.0 {
                        continue;
                    }
                    let open = |a: f32| if a > 0.0 { 1.0 } else { 0.0 };
                    let block = open(ga) * (0.5 + 0.5 * open(gb));
                    let alpha = (((g0 * 2.0 + ga + gc) / 4.0 - q) * 3.0).clamp(0.0, 1.0) * block;
                    if alpha <= 0.02 {
                        continue;
                    }
                    #[cfg(test)]
                    if alpha > 0.5 {
                        TUMBLES.with(|c| c.borrow_mut().push((x, z)));
                    }
                    let hop = 1.7 * size as f64;
                    let hp = ((s / hop).fract()) as f32;
                    let ci = (s / hop).floor() as i32;
                    let amp = 0.14 + 0.24 * r01(ci, j * 2 + k, e.seed ^ 0x7B3F);
                    let mut lift = if hp < 0.55 { amp * (hp / 0.55 * std::f32::consts::PI).sin() * moving * calm } else { 0.0 };
                    let mut ang = (s * 2.4) as f32;
                    if m >= run {
                        ang += 0.12 * (e.phase as f32 * 0.4 + j as f32).sin() * calm;
                    }
                    // Bumped aside by whoever walks into it.
                    let (bx, bz) = (x - ex, z - ez);
                    let bd = (bx * bx + bz * bz).sqrt();
                    if bd < 1.0 && bd > 1e-3 {
                        let p = 1.0 - bd;
                        x += bx / bd * p * 0.9;
                        z += bz / bd * p * 0.9;
                        lift += 0.2 * p;
                        ang += 3.0 * p;
                    }
                    let (lx, lz) = e.local(x, z);
                    let rw = 0.34 * size;
                    let gy = (self.look.ground)(lx, lz);
                    let (sx, sy, d) = self.proj(lx, gy + rw + lift, lz);
                    let (shx, shy, gd) = self.proj(lx, gy, lz);
                    if off(t, sx, sy, 12.0) {
                        continue;
                    }
                    let rp = (rw * self.kp.0).max(2.6);
                    // Shadow: a soft ellipse on the ground, fainter aloft.
                    let sa = 0.55 * (0.4 + 0.6 * dim) * (1.0 - (lift * 2.0).min(0.6)) * alpha;
                    let (srx, sry) = (rp * 1.2, rp * 0.6);
                    for iy in (-sry.ceil() as i32 - 1)..=(sry.ceil() as i32 + 1) {
                        for ix in (-srx.ceil() as i32)..=(srx.ceil() as i32) {
                            let q2 = (ix as f32 / srx).powi(2) + (iy as f32 / sry).powi(2);
                            if q2 < 1.0 {
                                mix(t, shx.round() as i32 + ix, shy.round() as i32 + iy, gd - 0.25, [0.05, 0.03, 0.02], sa * ((1.0 - q2) * 2.0).min(1.0));
                            }
                        }
                    }
                    let (x0, y0) = (sx.round() as i32, sy.round() as i32);
                    let ri = rp.ceil() as i32;
                    for iy in -ri..=ri {
                        for ix in -ri..=ri {
                            let (rx, ry) = (ix as f32 / rp, iy as f32 / rp);
                            let rho = (rx * rx + ry * ry).sqrt();
                            if rho > 1.0 {
                                continue;
                            }
                            let a = ry.atan2(rx) - ang;
                            let s1 = (a * 3.0 + rho * 4.5).sin();
                            let s2 = (a * 5.0 - rho * 7.0 + 1.3).sin();
                            let rim = rho > 0.7 && (a * 7.0).sin() > 0.15;
                            if !(s1 > -0.15 || s2 > 0.35 || rim) {
                                continue;
                            }
                            if alpha < 1.0 && (h2(x0 + ix, y0 + iy, 0x7B40) & 0xFF) as f32 / 255.0 > alpha {
                                continue;
                            }
                            let tone = 0.78 + 0.22 * s1.max(s2) - 0.1 * ry;
                            let c = [0.36 * tone, 0.24 * tone, 0.12 * tone];
                            put(t, x0 + ix, y0 + iy, d - 0.06, lit(c, l));
                        }
                    }
                }
            }
        }
    }
}

/// Where the tumbleweeds drawn last frame were, in world tiles.
#[cfg(test)]
pub(super) fn tumbles_now() -> Vec<(f32, f32)> {
    TUMBLES.with(|c| c.borrow().clone())
}

// ---- drawing ----------------------------------------------------------

/// Draw everything alive. Call once the props are down, so the depth
/// buffer can say where a roof is.
pub(super) fn draw(env: &Env, t: &mut Target, look: &Look) {
    #[cfg(test)]
    SEEN.with(|c| *c.borrow_mut() = (t.w, t.h, Vec::new()));
    #[cfg(test)]
    CAST.with(|c| c.borrow_mut().clear());
    #[cfg(test)]
    ALOFT.with(|c| c.borrow_mut().clear());
    WROTE.with(|w| w.borrow_mut().clear());
    SITES.with(|c| {
        let mut s = c.borrow_mut();
        SCARED.with(|sc| {
            let sc = sc.borrow();
            let pass = Pass { env, look, sc: &sc, kp: plan_px(env.cam), sh: RefCell::new(super::Mesh::default()) };
            pass.water(t, &s);
            pass.pads(t, &s);
            pass.ducks(t, &s);
            pass.flocks(t, &mut s);
            pass.rabbits(t, &s);
            pass.beasts(t, &s);
            pass.tumbleweeds(t, wind_clock(env.phase, env.wind));
            pass.fliers(t, &s);
            pass.skein(t);
            pass.shade(t);
        })
    })
}

struct Pass<'a> {
    env: &'a Env<'a>,
    look: &'a Look<'a>,
    sc: &'a [Scare],
    kp: (f32, f32),
    /// The animals' shadows, laid once they are all drawn.
    sh: RefCell<super::Mesh>,
}

/// Off-screen test with a margin, in render pixels.
fn off(t: &Target, sx: f32, sy: f32, m: f32) -> bool {
    sx < -m || sy < -m || sx > t.w as f32 + m || sy > t.h as f32 + m
}

impl Pass<'_> {
    fn scare(&self, wx: i32, wy: i32, what: u8) -> Option<&Scare> {
        self.sc.iter().find(|e| e.wx == wx && e.wy == wy && e.what == what)
    }

    fn proj(&self, x: f32, y: f32, z: f32) -> (f32, f32, f32) {
        self.env.cam.project(V3::new(x, y, z))
    }

    /// How far a creature on foot can go from a local point along a plan
    /// direction, up to `go`, and stay out of the water. Read against a
    /// fixed march, so it grows with `go` and then holds.
    fn dry_run(&self, x: f32, z: f32, dir: (f32, f32), go: f32) -> f32 {
        let mut s = 0.2;
        while s < go + 0.3 {
            if self.env.wet(x + dir.0 * s, z + dir.1 * s) {
                return (s - 0.3).clamp(0.0, go);
            }
            s += 0.2;
        }
        go
    }

    /// The shadow of something standing at a local point, `r` across at
    /// the foot and `tall` high, thrown as the props throw theirs: the
    /// same lozenge, sun direction, length and dusk blur, and none at
    /// night. `on` is the surface it stands on when that is not the
    /// ground: a crown, a roof, a stone.
    fn cast(&self, x: f32, z: f32, on: Option<f32>, r: f32, tall: f32, s: f32) {
        let lk = self.look;
        if lk.shadow * s < 0.02 {
            return;
        }
        let mut m = self.sh.borrow_mut();
        match on {
            Some(y) => super::footprint(&mut m, self.env.cam, &|_, _| y, lk.throw, (x, z), r, tall, r * 0.8, lk.shadow * s),
            None => super::footprint(&mut m, self.env.cam, &lk.ground, lk.throw, (x, z), r, tall, r * 0.8, lk.shadow * s),
        }
        #[cfg(test)]
        {
            let len = tall * lk.throw.reach * 0.5;
            let (mx, mz) = (x + lk.throw.dx * len, z + lk.throw.dz * len);
            let my = on.unwrap_or_else(|| (lk.ground)(mx, mz));
            let (sx, sy, _) = self.proj(mx, my, mz);
            CAST.with(|c| c.borrow_mut().push((sx, sy)));
        }
    }

    /// The shadow of something in the air at `y`: a small soft patch on
    /// the ground below, carried off along the sun by its height, so a
    /// bird is seen to be up.
    fn cast_aloft(&self, x: f32, y: f32, z: f32, r: f32, s: f32) {
        let th = self.look.throw;
        let up = (y - (self.look.ground)(x, z)).max(0.0);
        let (fx, fz) = (x + th.dx * up * th.reach, z + th.dz * up * th.reach);
        // Fainter and wider the higher it is: the sun is not a point.
        self.cast(fx, fz, None, r * (1.0 + 0.08 * up), 0.03, s / (1.0 + 0.2 * up));
    }

    /// Lay the shadows. Laid last, over the animals already drawn, so
    /// each is kept out of the shade: pushed to the front for the pass
    /// and put back, which is what a shadow on its own back or another's
    /// across it would have needed a second draw to avoid.
    fn shade(&self, t: &mut Target) {
        let m = self.sh.take();
        let mine = WROTE.with(|w| std::mem::take(&mut *w.borrow_mut()));
        #[cfg(test)]
        if NO_CAST.with(Cell::get) {
            return;
        }
        if m.v.is_empty() {
            return;
        }
        let kept: Vec<f32> = mine.iter().map(|&i| std::mem::replace(&mut t.depth[i as usize], f32::MIN)).collect();
        t.shadow(std::slice::from_ref(&m), self.look.shadow_mul);
        for (&i, d) in mine.iter().zip(kept).rev() {
            t.depth[i as usize] = d;
        }
    }

    /// Where fish and ducks are pushed to by what frightens them:
    /// the player at the bank and the float as it lands.
    fn threats(&self) -> [(f32, f32, f32); 2] {
        let e = self.env;
        let b = match self.look.bobber {
            Some((x, z, age)) => (x, z, if age < 40.0 { 2.6 } else { 1.5 }),
            None => (0.0, 0.0, 0.0),
        };
        [(e.eye.0, e.eye.1, 2.2), b]
    }

    fn shy(&self, x: &mut f32, z: &mut f32, hx: &mut f32, hz: &mut f32, scale: f32) {
        for (qx, qz, rr) in self.threats() {
            let rr = rr * scale;
            let (ox, oz) = (*x - qx, *z - qz);
            let d = (ox * ox + oz * oz).sqrt();
            if d < rr && d > 1e-3 {
                let (ux, uz) = (ox / d, oz / d);
                *x = qx + ux * rr;
                *z = qz + uz * rr;
                let w = (1.0 - d / rr).min(1.0);
                *hx += (ux - *hx) * w;
                *hz += (uz - *hz) * w;
                let l = (*hx * *hx + *hz * *hz).sqrt().max(1e-4);
                *hx /= l;
                *hz /= l;
            }
        }
    }

    /// A soft dark fish shape on the water, `len` tiles nose to tail.
    #[allow(clippy::too_many_arguments)]
    fn fish(&self, t: &mut Target, x: f32, z: f32, hx: f32, hz: f32, len: f32, alpha: f32, wig: f32) {
        let y = (self.look.ground)(x, z) + 0.05;
        let (cx, cy, d) = self.proj(x, y, z);
        if off(t, cx, cy, 8.0) {
            return;
        }
        let (fx, fy, _) = self.proj(x + hx * len * 0.5, y, z + hz * len * 0.5);
        let (ux, uy) = (fx - cx, fy - cy);
        let a = (ux * ux + uy * uy).sqrt().max(0.6);
        let (ux, uy) = (ux / a, uy / a);
        let b = (len * 0.21 * self.kp.0).max(1.3);
        let reach = (a * 1.7).ceil() as i32 + 1;
        let shade = [0.0, 0.03, 0.05];
        for py in -reach..=reach {
            for px in -reach..=reach {
                let (ox, oy) = (px as f32 + 0.5 - (cx - cx.floor()), py as f32 + 0.5 - (cy - cy.floor()));
                let s = ox * ux + oy * uy;
                let q = -ox * uy + oy * ux - wig * (-s / a).max(0.0).powi(2) * b;
                let k = if s >= -a {
                    let taper = 1.0 - 0.45 * (-s / a).max(0.0);
                    let e = (s / a).powi(2) + (q / (b * taper)).powi(2);
                    ((1.0 - e).max(0.0).sqrt() * 1.6).min(1.0)
                } else if s >= -a * 1.55 {
                    let hw = b * 1.1 * (-s - a) / (0.55 * a);
                    if q.abs() < hw { 0.55 } else { 0.0 }
                } else {
                    0.0
                };
                if k > 0.0 {
                    mix(t, cx.floor() as i32 + px, cy.floor() as i32 + py, d - 0.25, shade, alpha * k.min(1.0));
                }
            }
        }
    }

    fn ripple(&self, t: &mut Target, x: f32, z: f32, u: f32, strength: f32) {
        if !(0.0..1.0).contains(&u) {
            return;
        }
        let y = (self.look.ground)(x, z) + 0.04;
        let (cx, cy, d) = self.proj(x, y, z);
        if off(t, cx, cy, 16.0) {
            return;
        }
        let r = 0.06 + 0.42 * u.sqrt();
        let c = lit([0.86, 0.92, 0.98], self.look.light);
        t.whole().ring(cx, cy, r * self.kp.0, r * self.kp.1, d - 0.25, c, strength * (1.0 - u) * 0.55, 1.0);
    }

    /// Fish shadows in rivers and lakes, and the rings where they rise.
    fn water(&self, t: &mut Target, s: &Sites) {
        let e = self.env;
        let ph = e.phase as f32;
        for f in &s.rfish {
            let (bx, bz) = e.local(f.x, f.z);
            let (sx, sy, _) = self.proj(bx, 0.0, bz);
            if off(t, sx, sy, 40.0) {
                continue;
            }
            let hq = |k: u32| ((f.h >> k) & 0xFF) as f32 / 255.0;
            let per = 60.0 + 80.0 * hq(0);
            let cyc = ((ph / per) + hq(8)).fract();
            // Two in three hold station: a slow slide downstream, then a
            // dart back up to where they started. The rest let the
            // current carry them through and fade out as they go deep.
            let (along, alpha, wig) = if f.h % 3 != 0 {
                let a = if cyc < 0.95 { cyc / 0.95 } else { 1.0 - (cyc - 0.95) / 0.05 };
                (-0.6 + 1.2 * a, 0.72, if cyc >= 0.95 { 1.0 } else { 0.7 })
            } else {
                (-1.4 + 2.8 * cyc, 0.68 * smoothab(0.0, 0.15, cyc) * (1.0 - smoothab(0.85, 1.0, cyc)), 0.2)
            };
            let side = 0.15 * (ph * 0.12 + hq(16) * TAU).sin();
            let (mut x, mut z) = (bx + f.dx * along - f.dz * side, bz + f.dz * along + f.dx * side);
            let (mut hx, mut hz) = (-f.dx, -f.dz);
            self.shy(&mut x, &mut z, &mut hx, &mut hz, 1.0);
            if !e.wet(x, z) {
                continue;
            }
            let w = wig * (ph * if wig > 0.5 { 1.6 } else { 0.9 } + hq(24) * TAU).sin();
            self.fish(t, x, z, hx, hz, 0.62 + 0.18 * hq(4), alpha, w);
        }
        for sh in &s.shoals {
            let (cx, cz) = e.local(sh.x, sh.z);
            let (sx, sy, _) = self.proj(cx, 0.0, cz);
            if off(t, sx, sy, 50.0) {
                continue;
            }
            let hq = |k: u32| ((sh.h >> k) & 0xFF) as f32 / 255.0;
            let dir = if sh.h & 1 == 0 { 1.0 } else { -1.0 };
            let w = TAU / (140.0 + 120.0 * hq(8));
            let (ccx, ccz) = (cx + 0.6 * (ph * 0.012 + hq(16) * TAU).sin(), cz + 0.6 * (ph * 0.009 + hq(24) * TAU).cos());
            for i in 0..sh.n as i32 {
                let hi = h2(sh.h as i32, i, 0x5A05);
                let qi = |k: u32| ((hi >> k) & 0xFF) as f32 / 255.0;
                let th = dir * w * ph + i as f32 * 0.5 + qi(0) * 0.3;
                let rr = sh.r * (0.8 + 0.35 * qi(8)) + 0.06 * (ph * 0.03 + qi(16) * TAU).sin();
                let (mut x, mut z) = (ccx + rr * th.cos(), ccz + rr * th.sin());
                let (mut hx, mut hz) = (-dir * th.sin(), dir * th.cos());
                self.shy(&mut x, &mut z, &mut hx, &mut hz, 1.0);
                if !e.wet(x, z) {
                    continue;
                }
                let wg = 0.7 * (ph * 0.9 + qi(24) * TAU).sin();
                self.fish(t, x, z, hx, hz, 0.46 + 0.12 * qi(4), 0.62, wg);
            }
            // Now and then one comes up for something on the surface.
            let per = 150.0 + 220.0 * hq(4);
            let k = ((ph + hq(12) * per) / per).floor();
            if r01(sh.h as i32, k as i32, 0x5A06) < 0.6 {
                let u = ((ph + hq(12) * per) / per - k) * per / 40.0;
                let a = r01(sh.h as i32, k as i32, 0x5A07) * TAU;
                let rr = sh.r * r01(sh.h as i32, k as i32, 0x5A08);
                let (x, z) = (ccx + rr * a.cos(), ccz + rr * a.sin());
                if e.wet(x, z) {
                    self.ripple(t, x, z, u, 1.0);
                }
            }
        }
    }

    fn pads(&self, t: &mut Target, s: &Sites) {
        let e = self.env;
        let ph = e.phase as f32;
        let (kx, ky) = self.kp;
        let l = self.look.light;
        for p in &s.pads {
            let (x, z) = e.local(p.x, p.z);
            // Culled flat first: the live surface is the dear part.
            let (fx, fy, _) = self.proj(x, 0.1, z);
            if off(t, fx, fy, 12.0) {
                continue;
            }
            let y = (self.look.ground)(x, z) + 0.03;
            let (cx, cy, d) = self.proj(x, y, z);
            if off(t, cx, cy, 6.0) {
                continue;
            }
            let (rx, ry) = (p.r * kx, p.r * ky);
            let base = [0.20 + 0.08 * p.tone, 0.40 + 0.08 * p.tone, 0.15];
            let (dark, pale) = (lit([base[0] * 0.72, base[1] * 0.75, base[2] * 0.8], l), lit(base, l));
            // Pads turn slowly on the water.
            let notch = p.notch + 0.15 * (ph * 0.004 + p.tone * 9.0).sin();
            let (x0, x1) = ((cx - rx).floor() as i32, (cx + rx).ceil() as i32);
            let (y0, y1) = ((cy - ry).floor() as i32, (cy + ry).ceil() as i32);
            for py in y0..=y1 {
                for px in x0..=x1 {
                    let (u, v) = ((px as f32 + 0.5 - cx) / rx, (py as f32 + 0.5 - cy) / ry);
                    let rr = u * u + v * v;
                    if rr > 1.0 {
                        continue;
                    }
                    let a = v.atan2(u) - notch;
                    let a = (a + TAU * 1.5).rem_euclid(TAU) - std::f32::consts::PI;
                    if a.abs() < 0.32 && rr > 0.05 {
                        continue;
                    }
                    // Rim darker, and the side away from the light.
                    let c = if rr > 0.6 || u + v > 0.9 { dark } else { pale };
                    put(t, px, py, d - 0.04, c);
                }
            }
            if p.flower > 0 {
                let petal = if p.flower == 1 { [0.95, 0.93, 0.88] } else { [0.95, 0.62, 0.74] };
                let (fx, fy) = (cx.round() as i32, (cy - 1.0).round() as i32);
                for (ox, oy) in [(-1, 0), (1, 0), (0, -1)] {
                    put(t, fx + ox, fy + oy, d - 0.12, lit(petal, l));
                }
                put(t, fx, fy, d - 0.13, lit([0.95, 0.80, 0.25], l));
            }
            if p.frog {
                self.frog(t, p, x, y, z);
            }
        }
    }

    fn frog(&self, t: &mut Target, p: &Pad, x: f32, y: f32, z: f32) {
        let e = self.env;
        let l = self.look.light;
        let pal = |c: u8| match c {
            b'e' => lit([0.75, 0.70, 0.25], l),
            _ => lit([0.22, 0.44, 0.16], l),
        };
        let rows: [&[u8]; 2] = [b"e.e", b"fff"];
        // Off the pad in a hop into the water, under with a ring, and in
        // time back up on to the pad the same way. `u` is how far along
        // the hop from the pad, None for under.
        let (u, dir) = match self.scare(p.wx, p.wy, FROG) {
            None => (Some(0.0), (1.0, 0.0)),
            Some(sc) if sc.back.is_nan() => {
                let dt = e.phase - sc.t0;
                let (tx, tz) = (x + sc.dir.0 * 0.7, z + sc.dir.1 * 0.7);
                if dt >= HOP && e.wet(tx, tz) {
                    self.ripple(t, tx, tz, ((dt - HOP) / 30.0) as f32, 1.2);
                }
                ((dt < HOP).then_some((dt / HOP) as f32), sc.dir)
            }
            Some(sc) => {
                let tb = e.phase - sc.back;
                (Some((1.0 - tb / HOP).max(0.0) as f32), sc.dir)
            }
        };
        let Some(u) = u else { return };
        let (tx, tz) = (x + dir.0 * 0.7, z + dir.1 * 0.7);
        let (hx, hz) = (x + (tx - x) * u, z + (tz - z) * u);
        let hy = y + 0.01 + (1.0 - (2.0 * u - 1.0).powi(2)) * 0.35 * (u > 0.0) as i32 as f32;
        let (sx, sy, d) = self.proj(hx, hy, hz);
        seen_going(1, p.wx, p.wy, 0, sx, sy, u > 0.6);
        if u > 0.0 {
            self.cast_aloft(hx, hy, hz, 0.05, 1.0);
        } else {
            self.cast(x, z, Some(y), 0.05, 0.05, 1.0);
        }
        sprite(t, sx, sy, d - 0.15, &rows, (1, 1), u > 0.0 && dir.0 < 0.0, &pal);
    }

    fn ducks(&self, t: &mut Target, s: &Sites) {
        let e = self.env;
        let ph = e.phase as f32;
        let l = self.look.light;
        for dk in &s.ducks {
            let (cx, cz) = e.local(dk.x, dk.z);
            let (sx, sy, _) = self.proj(cx, 0.0, cz);
            if off(t, sx, sy, 60.0) {
                continue;
            }
            let hq = |k: u32| ((dk.h >> k) & 0xFF) as f32 / 255.0;
            let dir = if dk.h & 2 == 0 { 1.0 } else { -1.0 };
            let w = TAU / (1400.0 + 900.0 * hq(8));
            let drake = dk.h & 4 == 0;
            for i in 0..dk.n as i32 {
                // Mother first, the young strung out behind her.
                let th = dir * (w * ph + hq(16) * TAU) - i as f32 * 0.22 / dk.r.max(0.5);
                let rr = dk.r * (1.0 + 0.12 * (th * 2.0 + hq(24) * TAU).sin());
                let (mut x, mut z) = (cx + rr * th.cos(), cz + rr * th.sin());
                let (mut hx, mut hz) = (-dir * th.sin(), dir * th.cos());
                self.shy(&mut x, &mut z, &mut hx, &mut hz, 1.3);
                if !e.wet(x, z) {
                    continue;
                }
                let y = (self.look.ground)(x, z) + 0.02;
                let (px, py, d) = self.proj(x, y, z);
                let (qx, _, _) = self.proj(x + hx, y, z + hz);
                let left = qx < px;
                seen(4, dk.h as i32, 0, i, px, py);
                let bob = if (ph * 0.05 + i as f32).sin() > 0.7 { 1.0 } else { 0.0 };
                if i == 0 {
                    let pal = |c: u8| match c {
                        b'h' if drake => lit([0.10, 0.35, 0.18], l),
                        b'h' => lit([0.42, 0.32, 0.20], l),
                        b'k' => lit([0.90, 0.70, 0.20], l),
                        b'w' => lit([0.92, 0.90, 0.86], l),
                        b't' => lit([0.25, 0.22, 0.20], l),
                        _ if drake => lit([0.55, 0.52, 0.48], l),
                        _ => lit([0.50, 0.38, 0.24], l),
                    };
                    let rows: [&[u8]; 3] = [b"...hk", b"t..h.", b"bbbw."];
                    sprite(t, px, py - bob, d - 0.08, &rows, (2, 2), left, &pal);
                } else {
                    let pal = |c: u8| match c {
                        b'h' => lit([0.55, 0.45, 0.20], l),
                        _ => lit([0.80, 0.70, 0.35], l),
                    };
                    let rows: [&[u8]; 2] = [b".h", b"bb"];
                    sprite(t, px, py, d - 0.08, &rows, (0, 1), left, &pal);
                }
                // A wake: two pale pixels trailing off behind.
                let (wx, wy, wd) = self.proj(x - hx * 0.22, y, z - hz * 0.22);
                mix(t, wx.round() as i32 - 1, wy.round() as i32 + 1, wd - 0.05, lit([0.85, 0.9, 0.95], l), 0.35);
                mix(t, wx.round() as i32 + 1, wy.round() as i32 + 1, wd - 0.05, lit([0.85, 0.9, 0.95], l), 0.35);
            }
        }
    }

    /// Seats for a flock, worked out from the depth buffer, and whether
    /// all of them could be: a bird whose seat is off screen gets none
    /// yet (NaN) and the flock is asked again next frame. Each bird
    /// finds its own seat from its own few probes, so one coming on
    /// screen does not move another that already sits.
    fn seats(&self, t: &Target, f: &Flock) -> (Vec<[f32; 3]>, bool) {
        let e = self.env;
        let (x0, z0) = ((f.wx - e.player.0) as f32, (f.wy - e.player.1) as f32);
        let g = |x: f32, z: f32| (self.look.ground)(x, z);
        let hb = |i: i32, s: u32| r01(f.wx * 8 + i, f.wy, s);
        let n = f.n as i32;
        let mut done = true;
        // The highest hit of a few columns; NaN for none, and an off
        // screen column leaves the bird unseated for now.
        let mut best = |pts: &[(f32, f32)], lo: f32, hi: f32| -> [f32; 3] {
            let mut top: Option<(f32, f32, f32)> = None;
            for &(x, z) in pts {
                match probe_seen(t, e.cam, x, z, lo, hi) {
                    Err(()) => {
                        done = false;
                        return [0.0, f32::NAN, 0.0];
                    }
                    Ok(Some(y)) if top.is_none_or(|q| y > q.0 + 0.02) => top = Some((y, x, z)),
                    Ok(_) => {}
                }
            }
            match top {
                Some((y, x, z)) => [x + e.player.0 as f32, y, z + e.player.1 as f32],
                None => [0.0, f32::NAN, 0.0],
            }
        };
        let out = match f.perch {
            Perch::Tree => {
                // Over the trunk, where the tree puts it, and over the
                // lean, which is where its crown went.
                let cx = x0 + 0.5 + (r01(f.wx, f.wy, 0x6001) - 0.5) * 0.42;
                let cz = z0 + 0.5 + (r01(f.wx, f.wy, 0x6002) - 0.5) * 0.42;
                let la = r01(f.wx, f.wy, 0x6007) * TAU;
                let lean = 0.10 + 0.16 * r01(f.wx, f.wy, 0x6008);
                let (cx, cz) = (cx + la.cos() * lean * 0.6, cz + la.sin() * lean * 0.6);
                let gy = g(cx, cz);
                // Spread round the top of the crown, one to a sector so
                // three birds are not one blob, each on the highest of a
                // few points in its own.
                let turn = hb(0, 0x5EA9) * TAU;
                (0..n)
                    .map(|i| {
                        let a = turn + (i as f32 + 0.6 * hb(i, 0x5EA1)) / n as f32 * TAU;
                        let rr = if n == 1 { 0.05 } else { 0.10 + 0.16 * hb(i, 0x5EA2) };
                        let (bx, bz) = (cx + rr * a.cos(), cz + rr * a.sin());
                        let pts = [(bx, bz), (bx + 0.07 * (a + 1.3).cos(), bz + 0.07 * (a + 1.3).sin()), (bx + 0.07 * (a - 1.3).cos(), bz + 0.07 * (a - 1.3).sin())];
                        best(&pts, gy + 0.5, gy + 4.5)
                    })
                    .collect()
            }
            Perch::Top => {
                // Along the ridge or the coping, which runs the way the
                // building does; each bird on the highest point across
                // it at its own place along it.
                let gy = g(x0 + 0.5, z0 + 0.5);
                let solid = |dx: i32, dy: i32| matches!(e.tile(f.wx - e.player.0 + dx, f.wy - e.player.1 + dy), Tile::Wall | Tile::LandmarkWall | Tile::Roof) as i32;
                let ew = solid(-1, 0) + solid(1, 0) >= solid(0, -1) + solid(0, 1);
                let (ax, az) = if ew { (1.0, 0.0) } else { (0.0, 1.0) };
                (0..n)
                    .map(|i| {
                        let o = (i as f32 - (n - 1) as f32 * 0.5) * 0.2 + (hb(i, 0x5EA3) - 0.5) * 0.06;
                        let (bx, bz) = (x0 + 0.5 + ax * o, z0 + 0.5 + az * o);
                        let pts = [-0.3f32, -0.15, 0.0, 0.15, 0.3].map(|c| (bx + az * c, bz + ax * c));
                        best(&pts, gy + 0.3, gy + 6.0)
                    })
                    .collect()
            }
            Perch::Rail(ew) => {
                let side = if (f.wx ^ f.wy) & 1 == 0 { 0.40 } else { -0.40 };
                let gy = g(x0 + 0.5, z0 + 0.5);
                (0..n)
                    .map(|i| {
                        let o = (i as f32 - (n - 1) as f32 * 0.5) * 0.22 + (hb(i, 0x5EA4) - 0.5) * 0.06;
                        let (x, z) = if ew { (x0 + 0.5 + o, z0 + 0.5 + side) } else { (x0 + 0.5 + side, z0 + 0.5 + o) };
                        best(&[(x, z)], gy - 0.3, gy + 3.0)
                    })
                    .collect()
            }
            Perch::Deck => {
                let gy = g(x0 + 0.5, z0 + 0.5);
                (0..n)
                    .map(|i| best(&[(x0 + 0.15 + 0.7 * hb(i, 0x5EA5), z0 + 0.15 + 0.7 * hb(i, 0x5EA6))], gy - 0.3, gy + 3.0))
                    .collect()
            }
            Perch::Floor => unreachable!(),
        };
        (out, done)
    }

    fn flocks(&self, t: &mut Target, s: &mut Sites) {
        let e = self.env;
        let ph = e.phase;
        let l = self.look.light;
        let flocks = std::mem::take(&mut s.flocks);
        for f in &flocks {
            let sc = self.scare(f.wx, f.wy, FLOCK).copied();
            // Ticks into the flight, None when perched. On the way back
            // in it counts down from as far as the flock got to zero, so
            // it comes back the way it went, from out of sight.
            let flight = match sc {
                None => None,
                Some(c) if c.back.is_nan() => Some((ph - c.t0) as f32),
                Some(c) => {
                    // From just out of sight, not from however far it
                    // got, or the way in is a streak.
                    let slow = match f.bird {
                        Bird::Heron => 0.07,
                        Bird::Gull => 0.11,
                        Bird::Crow => 0.12,
                        _ => 0.15,
                    };
                    let k = (1.0 - ((ph - c.back) / LAND) as f32).max(0.0);
                    Some(((c.back - c.t0) as f32).min(flight_end(slow, e.far()) + 7.0) * k * k)
                }
            };
            let (x0, z0) = ((f.wx - e.player.0) as f32, (f.wy - e.player.1) as f32);
            if flight.is_none() {
                let (sx, sy, _) = self.proj(x0 + 0.5, 1.0, z0 + 0.5);
                if off(t, sx, sy, 40.0) {
                    continue;
                }
            }
            let seats: Vec<[f32; 3]> = if f.perch == Perch::Floor {
                (0..f.n as i32)
                    .map(|i| {
                        let (x, z) = if f.n == 1 {
                            (x0 + 0.5, z0 + 0.5)
                        } else {
                            (x0 + 0.1 + 0.8 * r01(f.wx * 8 + i, f.wy, 0x5EA7), z0 + 0.1 + 0.8 * r01(f.wx * 8 + i, f.wy, 0x5EA8))
                        };
                        [x + e.player.0 as f32, f32::NAN, z + e.player.1 as f32]
                    })
                    .collect()
            } else {
                match s.seats.get(&(f.wx, f.wy)) {
                    Some(v) => v.clone(),
                    None => {
                        let (v, done) = self.seats(t, f);
                        if done {
                            s.seats.insert((f.wx, f.wy), v.clone());
                        }
                        v
                    }
                }
            };
            let dir = sc.map(|c| c.dir).unwrap_or((1.0, 0.0));
            for (i, st) in seats.iter().enumerate() {
                let i = i as i32;
                let (mut x, mut z) = e.local(st[0], st[2]);
                let hb = |s: u32| r01(f.wx * 8 + i, f.wy, s);
                let mut y = st[1];
                if f.perch == Perch::Floor {
                    // Ground birds pace about.
                    if f.bird != Bird::Heron {
                        x += 0.14 * (ph as f32 * 0.011 + hb(0x7A01) * TAU).sin();
                        z += 0.10 * (ph as f32 * 0.009 + hb(0x7A02) * TAU).cos();
                    }
                    y = (self.look.ground)(x, z);
                }
                // No seat yet is a seat off screen: still somewhere to fly
                // from or back to.
                let seated = !y.is_nan();
                let delay = 7.0 * hb(0x7A03);
                match flight {
                    Some(u) if u - delay > 0.0 => {
                        let u = u - delay;
                        let y = if seated { y } else { (self.look.ground)(x, z) + 1.6 };
                        let a = (hb(0x7A04) - 0.5) * 0.5;
                        let (ca, sa) = (a.cos(), a.sin());
                        let (dx, dz) = (dir.0 * ca - dir.1 * sa, dir.0 * sa + dir.1 * ca);
                        let (speed, climb) = match f.bird {
                            Bird::Heron => (0.07, 0.018),
                            Bird::Gull => (0.11, 0.030),
                            Bird::Crow => (0.12, 0.034),
                            _ => (0.15, 0.040),
                        };
                        // Gone only once well out of any view.
                        if u > flight_end(speed, e.far()) {
                            continue;
                        }
                        let run = flown(speed, u);
                        let (fx, fz) = (x + dx * run, z + dz * run);
                        let fy = y + 0.6 * (1.0 - (-u / 6.0).exp()) + climb * u;
                        let (half, ..) = fly_look(f.bird, l);
                        self.cast_aloft(fx, fy, fz, half as f32 * 0.7 / self.kp.0, 1.0);
                        let (sx, sy, d) = self.proj(fx, fy, fz);
                        if off(t, sx, sy, 10.0) {
                            continue;
                        }
                        let rate = match f.bird {
                            Bird::Heron => 0.16,
                            Bird::Gull => 0.28,
                            Bird::Crow => 0.38,
                            _ => 0.75,
                        };
                        let mut lift = (ph as f32 * rate + hb(0x7A05) * TAU).sin();
                        // Gulls glide between beats.
                        if f.bird == Bird::Gull && (ph as f32 * 0.05 + hb(0x7A06) * TAU).sin() > 0.2 {
                            lift = 0.25;
                        }
                        seen(0, f.wx, f.wy, i, sx, sy);
                        let (half, wing, tip, body) = fly_look(f.bird, l);
                        // In the air over everything near it: at its own
                        // depth a bird leaving a wood flies into the wood.
                        wings(t, sx, sy, d - 3.0, half, lift, wing, tip, body);
                    }
                    _ if seated => self.perched(t, f, i, x, y, z, flight.is_some()),
                    _ => {}
                }
            }
        }
        s.flocks = flocks;
    }

    #[allow(clippy::too_many_arguments)]
    fn perched(&self, t: &mut Target, f: &Flock, i: i32, x: f32, y: f32, z: f32, alert: bool) {
        let e = self.env;
        let ph = e.phase;
        let l = self.look.light;
        let (sx, sy, d) = self.proj(x, y, z);
        if off(t, sx, sy, 8.0) {
            return;
        }
        seen(0, f.wx, f.wy, i, sx, sy);
        let (r, tall) = match f.bird {
            Bird::Song => (0.05, 0.10),
            Bird::Pigeon => (0.06, 0.12),
            Bird::Crow => (0.07, 0.15),
            Bird::Gull => (0.08, 0.16),
            Bird::Heron => (0.08, 0.70),
        };
        self.cast(x, z, (f.perch != Perch::Floor).then_some(y), r, tall, 1.0);
        let hb = |s: u32| r01(f.wx * 8 + i, f.wy, s);
        // Each bird turns about on its own clock.
        let per = 70.0 + 90.0 * hb(0x7B01) as f64;
        let slot = ((ph + hb(0x7B02) as f64 * per) / per).floor() as i32;
        let left = h2(f.wx * 8 + i, f.wy + slot * 131, 0x7B03) & 1 == 0;
        let busy = !alert && h2(f.wx * 8 + i, f.wy + slot * 131, 0x7B04) % 3 == 0;
        let hop = f.bird == Bird::Song && busy && ((ph + hb(0x7B02) as f64 * per) % per) < 5.0;
        let sy = if hop { sy - 1.0 } else { sy };
        // Well forward: a bird a few pixels wide sits on a lumpy crown or
        // a crenellated wall, and at its own depth half of it would be
        // inside the leaves.
        let d = d - match f.perch {
            Perch::Floor => 0.1,
            Perch::Tree => 0.6,
            _ => 0.45,
        };
        let song = (h2(f.wx, f.wy, 0x50E6) % 4) as usize;
        let pal = |c: u8| -> [f32; 3] {
            let base = match (f.bird, c) {
                // Four kinds of small bird, one per flock: sparrow,
                // robin, finch, tit. Brown alone vanished into the bark.
                (Bird::Song, b'b') => [[0.50, 0.36, 0.24], [0.42, 0.34, 0.26], [0.85, 0.72, 0.20], [0.30, 0.42, 0.62]][song],
                (Bird::Song, b'w') => [[0.80, 0.72, 0.58], [0.92, 0.42, 0.18], [0.95, 0.88, 0.40], [0.92, 0.85, 0.40]][song],
                (Bird::Song, b'h') => [[0.35, 0.25, 0.18], [0.36, 0.28, 0.22], [0.20, 0.18, 0.14], [0.12, 0.12, 0.16]][song],
                (Bird::Song, b'k') => [0.80, 0.62, 0.30],
                (Bird::Song, _) => [0.26, 0.20, 0.15],
                (Bird::Crow, b'k') => [0.20, 0.20, 0.22],
                (Bird::Crow, b'h') => [0.10, 0.10, 0.14],
                (Bird::Crow, _) => [0.06, 0.06, 0.08],
                (Bird::Gull, b'w') => [0.55, 0.58, 0.63],
                (Bird::Gull, b'k') => [0.92, 0.75, 0.25],
                (Bird::Gull, b'l') => [0.80, 0.55, 0.32],
                (Bird::Gull, _) => [0.93, 0.93, 0.91],
                (Bird::Pigeon, b'h') => [0.33, 0.36, 0.45],
                (Bird::Pigeon, b'w') => [0.42, 0.44, 0.50],
                (Bird::Pigeon, b'l') => [0.72, 0.42, 0.42],
                (Bird::Pigeon, _) => [0.58, 0.60, 0.66],
                (Bird::Heron, b'h') => [0.85, 0.85, 0.86],
                (Bird::Heron, b'n') => [0.78, 0.79, 0.82],
                (Bird::Heron, b'k') => [0.85, 0.70, 0.30],
                (Bird::Heron, b'w') => [0.36, 0.38, 0.44],
                (Bird::Heron, b'l') => [0.40, 0.36, 0.28],
                (Bird::Heron, b'c') => [0.10, 0.10, 0.12],
                (Bird::Heron, _) => [0.56, 0.59, 0.65],
            };
            lit(base, l)
        };
        let peck = busy && f.perch == Perch::Floor;
        match f.bird {
            Bird::Song => {
                let rows: [&[u8]; 2] = [b"..hk", b"tbw."];
                sprite(t, sx, sy, d, &rows, (1, 2), left, &pal);
            }
            Bird::Crow if peck => {
                let rows: [&[u8]; 3] = [b".....", b"tbbbh", b"..l.k"];
                sprite(t, sx, sy, d, &rows, (2, 3), left, &pal);
            }
            Bird::Crow => {
                let rows: [&[u8]; 3] = [b"...hk", b"tbbb.", b"..l.."];
                sprite(t, sx, sy, d, &rows, (2, 3), left, &pal);
            }
            Bird::Gull if peck => {
                let rows: [&[u8]; 3] = [b".....", b"wwbbh", b"..l.k"];
                sprite(t, sx, sy, d, &rows, (2, 3), left, &pal);
            }
            Bird::Gull => {
                let rows: [&[u8]; 3] = [b"...hk", b"wwbb.", b"..l.."];
                sprite(t, sx, sy, d, &rows, (2, 3), left, &pal);
            }
            Bird::Pigeon => {
                let rows: [&[u8]; 2] = [b"..h", b"wbb"];
                sprite(t, sx, sy, d, &rows, (1, 2), left, &pal);
            }
            Bird::Heron => {
                // Stands in the shallows, and now and then strikes.
                let rows: [&[u8]; 8] = if busy && ((ph + hb(0x7B02) as f64 * per) % per) < 12.0 {
                    [b".....", b".....", b".....", b".bb..", b"wbbnh", b"..l.k", b"..l..", b"..l.."]
                } else {
                    [b"..chk", b"..n..", b".n...", b".bb..", b"wbbb.", b"..l..", b"..l..", b"..l.."]
                };
                sprite(t, sx, sy, d, &rows, (2, 6), left, &pal);
            }
        }
    }

    fn rabbits(&self, t: &mut Target, s: &Sites) {
        let e = self.env;
        let ph = e.phase;
        // Out from dawn to dusk, coming and going with the light.
        let day = smoothab(5.0, 5.6, e.hour) * (1.0 - smoothab(20.9, 21.5, e.hour));
        if day <= 0.0 {
            return;
        }
        let l = self.look.light;
        for rb in &s.rabbits {
            let (x0, z0) = ((rb.wx - e.player.0) as f32 + 0.5, (rb.wy - e.player.1) as f32 + 0.5);
            let hb = |s: u32| r01(rb.wx, rb.wy, s);
            // Nibbles in one place, then a hop or two to the next.
            let per = 160.0 + 160.0 * hb(0x4AB3) as f64;
            let tt = ph + hb(0x4AB4) as f64 * per;
            let slot = (tt / per).floor() as i32;
            let spot = |k: i32| {
                (
                    x0 + 0.6 * (r01(rb.wx + k * 7, rb.wy, 0x4AB5) - 0.5),
                    z0 + 0.6 * (r01(rb.wx, rb.wy + k * 7, 0x4AB6) - 0.5),
                )
            };
            let (ax, az) = spot(slot - 1);
            let (bx, bz) = spot(slot);
            let u = ((tt - slot as f64 * per) / 10.0).min(1.0) as f32;
            let (mut x, mut z) = (ax + (bx - ax) * u, az + (bz - az) * u);
            let mut lift = if u < 1.0 { (u * std::f32::consts::PI).sin() * 0.12 } else { 0.0 };
            let mut left = bx < ax;
            let mut run = u < 1.0;
            // Rows sunk into the ground: going down its hole, or coming
            // back up out of it.
            let mut sunk = 0usize;
            if let Some(sc) = self.scare(rb.wx, rb.wy, RABBIT) {
                // A bolt to a hole short of any water, down it, and in
                // time back up and home again.
                const DIVE: f32 = 12.0;
                let bolt = BOLT as f32;
                let hole = self.dry_run(x, z, sc.dir, bolt * 0.17);
                let (go, hop, home) = if sc.back.is_nan() {
                    let dt = (ph - sc.t0) as f32;
                    if dt >= bolt + DIVE {
                        continue;
                    }
                    sunk = (((dt - bolt) / DIVE * 3.0).ceil().max(0.0) as usize).min(3);
                    ((dt * 0.17).min(hole), dt, false)
                } else {
                    let tb = (ph - sc.back) as f32;
                    let walk = LAND as f32 - 20.0 - DIVE;
                    sunk = 3 - (((tb / DIVE) * 3.0).floor().max(0.0) as usize).min(3);
                    (hole * (1.0 - ((tb - DIVE) / walk).clamp(0.0, 1.0)), tb - DIVE, true)
                };
                if go > 0.0 || sunk > 0 {
                    x += sc.dir.0 * go;
                    z += sc.dir.1 * go;
                    let moving = sunk == 0 && if home { go > 0.0 } else { hop * 0.17 < hole };
                    lift = if moving { (hop * 0.55).sin().abs() * if home { 0.12 } else { 0.18 } } else { 0.0 };
                    let (p0, _, _) = self.proj(0.0, 0.0, 0.0);
                    let (p1, _, _) = self.proj(sc.dir.0, 0.0, sc.dir.1);
                    left = (p1 < p0) != home;
                    run = moving;
                }
            }
            if e.tile(x.floor() as i32, z.floor() as i32) == Tile::Water {
                continue;
            }
            let y = (self.look.ground)(x, z) + lift;
            let (sx, sy, d) = self.proj(x, y, z);
            if off(t, sx, sy, 8.0) {
                continue;
            }
            seen_going(2, rb.wx, rb.wy, 0, sx, sy, sunk > 0 || day < 0.25);
            self.cast(x, z, None, 0.09 * (1.0 - sunk as f32 / 3.0), 0.16 + lift, day * (1.0 - sunk as f32 / 3.0));
            let fur = if rb.white { [0.88, 0.88, 0.86] } else { [0.52, 0.42, 0.30] };
            let pal = |c: u8| match c {
                b't' => lit([0.95, 0.95, 0.93], l),
                b'e' => lit([fur[0] * 0.85, fur[1] * 0.8, fur[2] * 0.8], l),
                _ => lit(fur, l),
            };
            let rows: [&[u8]; 3] = if run { [b"...e", b"tbbh", b"...."] } else { [b"..e.", b".bbh", b"tbb."] };
            faded(day, || sprite(t, sx, sy + sunk as f32, d - 0.06, &rows[..3 - sunk], (1, 3), left, &pal));
        }
    }

    /// Reindeer graze and drift, a fox trots its round, ptarmigan peck
    /// about, an owl sits. Scared, the ground animals run off and the
    /// birds go, and all of them come back as rabbits do.
    fn beasts(&self, t: &mut Target, s: &Sites) {
        let e = self.env;
        let ph = e.phase;
        let l = self.look.light;
        let hour = smoothab(4.5, 5.0, e.hour) * (1.0 - smoothab(21.5, 22.0, e.hour));
        for b in &s.beasts {
            let day = if b.kind == Kind::Owl { 1.0 } else { hour };
            if day <= 0.0 {
                continue;
            }
            let (x0, z0) = ((b.wx - e.player.0) as f32 + 0.5, (b.wy - e.player.1) as f32 + 0.5);
            // Ticks since it was scared, how long it has been coming
            // back (None while still away), and which way it went.
            let fled = self.scare(b.wx, b.wy, BEAST).map(|sc| {
                let back = (!sc.back.is_nan()).then(|| ((ph - sc.back) as f32, (sc.back - sc.t0) as f32));
                ((ph - sc.t0) as f32, back, sc.dir)
            });
            let flies = matches!(b.kind, Kind::Ptarmigan | Kind::Owl);
            for i in 0..b.n as i32 {
                let hb = |k: u32| r01(b.wx * 8 + i, b.wy, b.h ^ k);
                // Where this one of the group stands.
                let (ox, oz) = if b.n > 1 {
                    let a = hb(1) * TAU;
                    let r = if b.kind == Kind::Reindeer { 0.5 + 1.4 * hb(2) } else { 0.25 + 0.6 * hb(2) };
                    (a.cos() * r, a.sin() * r)
                } else {
                    (0.0, 0.0)
                };
                let (mut x, mut z) = (x0 + ox, z0 + oz);
                // One whose place is in the water is not there at all,
                // rather than there between whiles.
                if e.wet(x, z) {
                    continue;
                }
                let mut left = hb(3) < 0.5;
                let mut moving = false;
                let mut lift = 0.0f32;
                match b.kind {
                    Kind::Fox => {
                        // A slow loop round its ground, nose first, kept
                        // to the dry: as wide a loop as the ground allows.
                        let a = (ph as f32) * 0.0042 + hb(4) * TAU;
                        let k = if b.h % 2 == 0 { 1.0 } else { -1.0 };
                        let dry = |r: f32| (0..12).all(|j| {
                            let a = j as f32 / 12.0 * TAU;
                            !e.wet(x + a.cos() * r, z + (a * k).sin() * r * 0.7)
                        });
                        let r = [2.2, 1.6, 1.0, 0.5].into_iter().find(|&r| dry(r)).unwrap_or(0.0);
                        x += a.cos() * r;
                        z += (a * k).sin() * r * 0.7;
                        let (p0, _, _) = self.proj(x, 0.0, z);
                        let (p1, _, _) = self.proj(x - a.sin() * r, 0.0, z + (a * k).cos() * k * r * 0.7);
                        left = p1 < p0;
                        moving = true;
                    }
                    Kind::Reindeer | Kind::Ptarmigan => {
                        // Graze in one place, then a few steps on.
                        let per = 260.0 + 220.0 * hb(5) as f64;
                        let tt = ph + hb(6) as f64 * per;
                        let slot = (tt / per).floor() as i32;
                        let reach = if b.kind == Kind::Reindeer { 1.2 } else { 0.5 };
                        let spot = |k: i32| {
                            let s = (
                                reach * (r01(b.wx * 8 + i + k * 7, b.wy, 0x7E10) - 0.5),
                                reach * (r01(b.wx * 8 + i, b.wy + k * 7, 0x7E11) - 0.5),
                            );
                            // Not into the water: it stays where it is.
                            if e.wet(x + s.0, z + s.1) {
                                (0.0, 0.0)
                            } else {
                                s
                            }
                        };
                        let (a, c) = (spot(slot - 1), spot(slot));
                        let u = ((tt - slot as f64 * per) / 40.0).min(1.0) as f32;
                        x += a.0 + (c.0 - a.0) * u;
                        z += a.1 + (c.1 - a.1) * u;
                        if u < 1.0 {
                            moving = true;
                            let (p0, _, _) = self.proj(a.0, 0.0, a.1);
                            let (p1, _, _) = self.proj(c.0, 0.0, c.1);
                            left = p1 < p0;
                        }
                    }
                    Kind::Owl => {}
                }
                // The owl sits on top of its stone, as high as the
                // depth buffer says the stone is, and takes off from it.
                let gy0 = (self.look.ground)(x, z);
                let perch = if b.kind == Kind::Owl { probe(t, e.cam, x, z, gy0, gy0 + 1.6).unwrap_or(gy0 + 0.5) - gy0 } else { 0.0 };
                if let Some((dt, back, dir)) = fled {
                    let away = |toward: bool| {
                        let (p0, _, _) = self.proj(0.0, 0.0, 0.0);
                        let (p1, _, _) = self.proj(dir.0, 0.0, dir.1);
                        (p1 < p0) != toward
                    };
                    if flies {
                        // Up and away until out of all sight, and back in
                        // the same way.
                        const SPEED: f32 = 0.20;
                        let u = match back {
                            None => dt,
                            Some((tb, out)) => out.min(flight_end(SPEED, e.far())) * (1.0 - tb / LAND as f32).max(0.0).powi(2),
                        };
                        if u > flight_end(SPEED, e.far()) {
                            continue;
                        }
                        let go = flown(SPEED, u) * (0.85 + 0.3 * hb(7));
                        x += dir.0 * go;
                        z += dir.1 * go;
                        lift = (u * 0.05).min(6.0);
                        if lift > 0.0 {
                            left = away(back.is_some());
                            moving = true;
                        }
                    } else {
                        // Off at a run, slowing to a stop a way off short
                        // of any water, and in time a walk back home.
                        let (speed, gone) = match b.kind {
                            Kind::Reindeer => (0.10, 90.0),
                            _ => (0.14, 60.0),
                        };
                        let full = speed * gone * (0.85 + 0.3 * hb(7)) * 0.5;
                        let stop = self.dry_run(x, z, dir, full);
                        let (go, run) = match back {
                            None => {
                                let u = (dt / gone).min(1.0);
                                ((full * (1.0 - (1.0 - u) * (1.0 - u))).min(stop), u < 1.0 && full * (1.0 - (1.0 - u) * (1.0 - u)) < stop)
                            }
                            Some((tb, _)) => {
                                let u = (tb / (LAND as f32 - 20.0)).min(1.0);
                                (stop * (1.0 - smoothab(0.0, 1.0, u)), u < 1.0 && stop > 0.0)
                            }
                        };
                        x += dir.0 * go;
                        z += dir.1 * go;
                        if run {
                            left = away(back.is_some());
                            moving = true;
                        }
                    }
                }
                if lift == 0.0 && e.wet(x, z) {
                    continue;
                }
                let gy = (self.look.ground)(x, z);
                let seat = if lift == 0.0 { gy + perch } else { gy0 + perch };
                let (r, tall) = match b.kind {
                    Kind::Reindeer => (0.22, 0.50),
                    Kind::Fox => (0.14, 0.22),
                    Kind::Ptarmigan => (0.07, 0.10),
                    Kind::Owl => (0.08, 0.25),
                };
                if lift > 0.0 {
                    self.cast_aloft(x, seat + lift, z, r, day);
                } else {
                    self.cast(x, z, (perch > 0.0).then_some(seat), r, tall, day);
                }
                let (sx, sy, d) = self.proj(x, seat + lift, z);
                if off(t, sx, sy, 12.0) {
                    continue;
                }
                seen_going(3, b.wx, b.wy, i, sx, sy, day < 0.25);
                let step = ((ph * 0.35) as i64 + i as i64) % 2 == 0;
                match b.kind {
                    Kind::Reindeer => {
                        let pal = |c: u8| match c {
                            b'n' => lit([0.76, 0.73, 0.66], l),
                            b'h' => lit([0.33, 0.27, 0.21], l),
                            b'a' => lit([0.64, 0.56, 0.42], l),
                            b'l' => lit([0.24, 0.20, 0.17], l),
                            b't' => lit([0.86, 0.84, 0.80], l),
                            _ => lit([0.42, 0.35, 0.27], l),
                        };
                        let legs: &[u8] = if moving && step { b".l..l..l.l" } else { b".l.l...l.l" };
                        let grazing = !moving && hb(8) < 0.5;
                        let rows: [&[u8]; 7] = if grazing {
                            [b"..........", b"..........", b"..........", b".bbbbbbb..", b"tbbbbbbbna", legs, b".l.l...lhh"]
                        } else {
                            [b".......a.a", b"........a.", b"........hh", b".bbbbbbbn.", b"tbbbbbbb..", legs, legs]
                        };
                        sprite(t, sx, sy, d - 0.06, &rows, (5, 7), left, &pal);
                    }
                    Kind::Fox => {
                        let red = b.h % 3 == 0;
                        let fur = if red { [0.66, 0.36, 0.17] } else { [0.88, 0.88, 0.86] };
                        let pal = |c: u8| match c {
                            b'k' => lit([0.08, 0.07, 0.07], l),
                            b't' => lit(if red { [0.90, 0.88, 0.84] } else { [0.78, 0.78, 0.78] }, l),
                            b'l' => lit(if red { [0.20, 0.13, 0.10] } else { [0.74, 0.74, 0.72] }, l),
                            _ => lit(fur, l),
                        };
                        let legs: &[u8] = if step { b"t...l.l.." } else { b"t..l...l." };
                        let rows: [&[u8]; 3] = [b"......b..", b".tbbbbbbk", legs];
                        sprite(t, sx, sy, d - 0.06, &rows, (4, 3), left, &pal);
                    }
                    Kind::Ptarmigan => {
                        let pal = |c: u8| match c {
                            b'k' => lit([0.08, 0.08, 0.08], l),
                            _ => lit([0.92, 0.92, 0.90], l),
                        };
                        if lift > 0.0 {
                            let flap = (ph as f32 * 0.9 + i as f32).sin();
                            let c = lit([0.92, 0.92, 0.90], l);
                            wings(t, sx, sy, d - 0.06, 2, flap, c, lit([0.12, 0.12, 0.12], l), c);
                        } else {
                            let rows: [&[u8]; 2] = if moving && step { [b"...w", b"kww."] } else { [b"..w.", b"kww."] };
                            sprite(t, sx, sy, d - 0.06, &rows, (1, 2), left, &pal);
                        }
                    }
                    Kind::Owl => {
                        let pal = |c: u8| match c {
                            b'y' => lit([0.86, 0.74, 0.20], l),
                            b'd' => lit([0.46, 0.46, 0.46], l),
                            _ => lit([0.94, 0.94, 0.92], l),
                        };
                        if lift > 0.0 {
                            let flap = (ph as f32 * 0.5).sin();
                            let c = lit([0.94, 0.94, 0.92], l);
                            wings(t, sx, sy, d - 0.06, 4, flap, c, lit([0.50, 0.50, 0.50], l), c);
                        } else {
                            let look = ((ph * 0.004 + hb(9) as f64) as i64) % 3 == 0;
                            let rows: [&[u8]; 4] = if look { [b".ww.", b"wwyw", b"wdww", b".ww."] } else { [b".ww.", b"wyyw", b"wdww", b".ww."] };
                            sprite(t, sx, sy, d - 0.06, &rows, (2, 4), false, &pal);
                        }
                    }
                }
            }
        }
    }

    fn fliers(&self, t: &mut Target, s: &Sites) {
        let e = self.env;
        let ph = e.phase as f32;
        let h = e.hour;
        let day = smoothab(7.0, 8.5, h) * (1.0 - smoothab(18.0, 19.5, h)) * (1.0 - smoothab(0.2, 0.5, e.rain));
        let night = (smoothab(20.0, 21.5, h) + 1.0 - smoothab(4.0, 5.5, h)).min(1.0) * (1.0 - smoothab(0.4, 0.8, e.rain));
        let dusk = (smoothab(18.8, 19.6, h) * (1.0 - smoothab(22.0, 23.0, h))).max(smoothab(4.2, 4.8, h) * (1.0 - smoothab(5.6, 6.2, h)));
        let l = self.look.light;
        for f in &s.fliers {
            let on = match f.kind {
                Fly::Butterfly | Fly::Dragonfly => day,
                Fly::Firefly => night,
                Fly::Bat => dusk,
            };
            // A ragged edge to the hour, so they do not all appear at
            // once, and each fades in and out over its own rather than
            // blinking.
            let fa = ((on - ((f.h >> 20) & 0xFF) as f32 / 255.0) / 0.12).clamp(0.0, 1.0);
            if on < 0.05 || fa <= 0.0 {
                continue;
            }
            FADE.with(|c| c.set(fa));
            let (bx, bz) = e.local(f.x, f.z);
            let (sx0, sy0, _) = self.proj(bx, 0.0, bz);
            if off(t, sx0, sy0, 50.0) {
                continue;
            }
            let hq = |k: u32| ((f.h >> k) & 0xFF) as f32 / 255.0;
            match f.kind {
                Fly::Butterfly => {
                    let a = ph * (0.010 + 0.006 * hq(0)) + hq(8) * TAU;
                    let x = bx + 0.55 * a.sin() + 0.2 * (a * 2.3).sin();
                    let z = bz + 0.45 * (a * 1.3).cos() + 0.2 * (a * 3.1).sin();
                    let y = (self.look.ground)(x, z) + 0.25 + 0.18 * (ph * 0.09 + hq(16) * TAU).sin().abs();
                    let (sx, sy, d) = self.proj(x, y, z);
                    seen_going(5, f.x as i32, f.z as i32, f.h as i32, sx, sy, fa < 0.25);
                    self.cast_aloft(x, y, z, 0.04, fa);
                    let col = match f.h % 5 {
                        0 | 1 => [0.96, 0.95, 0.90],
                        2 => [0.96, 0.84, 0.30],
                        3 => [0.95, 0.55, 0.18],
                        _ => [0.50, 0.65, 0.98],
                    };
                    let (x0, y0) = (sx.round() as i32, sy.round() as i32);
                    if (ph * 0.9 + hq(24) * 6.0).sin() > 0.0 {
                        put(t, x0 - 1, y0, d - 0.1, col);
                        put(t, x0 + 1, y0, d - 0.1, col);
                        put(t, x0, y0, d - 0.1, lit([0.2, 0.18, 0.15], l));
                    } else {
                        put(t, x0, y0 - 1, d - 0.1, col);
                        put(t, x0, y0, d - 0.1, [col[0] * 0.7, col[1] * 0.7, col[2] * 0.7]);
                    }
                }
                Fly::Dragonfly => {
                    // Hangs in the air, then darts to the next spot.
                    let per = 26.0 + 20.0 * hq(0);
                    let tt = ph + hq(8) * per;
                    let k = (tt / per).floor() as i32;
                    let spot = |k: i32| {
                        (
                            bx + 1.2 * (r01(f.h as i32, k, 0xD4A8) - 0.5),
                            bz + 1.2 * (r01(f.h as i32, k, 0xD4A9) - 0.5),
                            0.3 + 0.25 * r01(f.h as i32, k, 0xD4AA),
                        )
                    };
                    let (a, b) = (spot(k - 1), spot(k));
                    let u = smoothab(0.0, 1.0, (tt - k as f32 * per) / 4.0);
                    let (x, z) = (a.0 + (b.0 - a.0) * u, a.1 + (b.1 - a.1) * u);
                    let y = (self.look.ground)(x, z) + a.2 + (b.2 - a.2) * u + 0.02 * (ph * 0.7).sin();
                    let (sx, sy, d) = self.proj(x, y, z);
                    seen_going(6, f.x as i32, f.z as i32, f.h as i32, sx, sy, fa < 0.25);
                    self.cast_aloft(x, y, z, 0.05, fa);
                    let (x0, y0) = (sx.round() as i32, sy.round() as i32);
                    let body = if f.h & 1 == 0 { [0.18, 0.62, 0.72] } else { [0.70, 0.28, 0.20] };
                    let left = b.0 < a.0;
                    let s = if left { -1 } else { 1 };
                    put(t, x0, y0, d - 0.1, lit(body, l));
                    put(t, x0 - s, y0, d - 0.1, lit(body, l));
                    put(t, x0 - 2 * s, y0, d - 0.1, lit([body[0] * 0.7, body[1] * 0.7, body[2] * 0.7], l));
                    let wy = if (ph * 1.7 + hq(16) * 6.0).sin() > 0.0 { -1 } else { 1 };
                    mix(t, x0, y0 + wy, d - 0.1, [0.92, 0.95, 1.0], 0.55);
                    mix(t, x0 - s, y0 + wy, d - 0.1, [0.92, 0.95, 1.0], 0.45);
                }
                Fly::Firefly => {
                    let a = ph * (0.004 + 0.003 * hq(0)) + hq(8) * TAU;
                    let x = bx + 1.1 * a.sin() + 0.3 * (a * 2.7).cos();
                    let z = bz + 0.9 * (a * 1.4).cos() + 0.3 * (a * 3.3).sin();
                    let y = (self.look.ground)(x, z) + 0.3 + 0.6 * hq(16) + 0.15 * (a * 5.0).sin();
                    // Lit for a moment every few seconds, each on its own beat.
                    let beat = ((ph / (50.0 + 40.0 * hq(24)) + hq(4)).fract() * TAU).sin().max(0.0).powi(6);
                    if beat < 0.02 {
                        continue;
                    }
                    let (sx, sy, d) = self.proj(x, y, z);
                    let (x0, y0) = (sx.round() as i32, sy.round() as i32);
                    let glow = [0.80, 1.0, 0.42];
                    mix(t, x0, y0, d - 0.1, [1.0, 1.0, 0.75], 0.95 * beat * on);
                    for (ox, oy) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                        mix(t, x0 + ox, y0 + oy, d - 0.1, glow, 0.35 * beat * on);
                    }
                }
                Fly::Bat => {
                    let a = ph * 0.035 + hq(8) * TAU;
                    let x = bx + 2.2 * a.sin() + 0.6 * (a * 3.7).sin();
                    let z = bz + 1.8 * (a * 1.3).cos() + 0.6 * (a * 2.9).cos();
                    let y = (self.look.ground)(bx, bz) + 1.8 + 0.5 * (a * 2.1).sin();
                    let (sx, sy, d) = self.proj(x, y, z);
                    seen_going(7, f.x as i32, f.z as i32, f.h as i32, sx, sy, fa < 0.25);
                    self.cast_aloft(x, y, z, 0.06, fa);
                    let c = lit([0.16, 0.13, 0.12], [l[0].max(0.35), l[1].max(0.35), l[2].max(0.35)]);
                    wings(t, sx, sy, d - 0.1, 2, (ph * 1.3 + hq(16) * TAU).sin(), c, c, c);
                }
            }
        }
        FADE.with(|c| c.set(1.0));
    }

    /// A skein passing over now and then, by day. In the world, not on
    /// the screen: each flies a fixed lane across the map at its own
    /// speed, so walking under one never changes how fast it goes.
    /// Lanes run two ways per world, `LANE` tiles apart; along each a
    /// skein every `LOOP` tiles, about half of them flown.
    fn skein(&self, t: &mut Target) {
        let e = self.env;
        let day = smoothab(7.0, 7.6, e.hour) * (1.0 - smoothab(18.4, 19.0, e.hour));
        if day <= 0.0 {
            return;
        }
        const LANE: f32 = 48.0;
        const LOOP: f64 = 900.0;
        const SPEED: f64 = 0.17;
        let seed = e.seed as i32;
        let (ex, ez) = e.eye_world();
        let reach = e.radius as f32 + 16.0;
        let l = self.look.light;
        let c = lit([0.20, 0.19, 0.18], l);
        let pale = lit([0.55, 0.52, 0.48], l);
        for fam in 0..2 {
            let a = r01(fam, seed, 0x5CE2) * TAU;
            let (dx, dz) = (a.cos(), a.sin());
            // The eye in the lane frame: along and across.
            let (ue, ve) = (ex * dx + ez * dz, -ex * dz + ez * dx);
            for j in ((ve - reach) / LANE).floor() as i32..=((ve + reach) / LANE).floor() as i32 {
                let lane = j * 2 + fam;
                let v = (j as f32 + 0.2 + 0.6 * r01(j, fam, e.seed ^ 0x5CE3)) * LANE;
                // Copy k is at base + k LOOP along the lane, for all time.
                let base = r01(j, fam, e.seed ^ 0x5CE6) as f64 * LOOP + SPEED * e.phase;
                let k0 = ((ue as f64 - reach as f64 - base) / LOOP).ceil() as i64;
                let k1 = ((ue as f64 + reach as f64 - base) / LOOP).floor() as i64;
                for k in k0..=k1 {
                    let k = k as i32;
                    if r01(lane, k, e.seed ^ 0x5CE1) > 0.5 {
                        continue;
                    }
                    let du = (base + k as f64 * LOOP - ue as f64) as f32;
                    let dv = v - ve;
                    let (cx, cz) = (ex + du * dx - dv * dz, ez + du * dz + dv * dx);
                    let n = 5 + (h2(lane, k, 0x5CE4) % 5) as i32;
                    for i in 0..n {
                        // A loose V: alternate sides, each a step further back.
                        let rank = ((i + 1) / 2) as f32;
                        let side = if i % 2 == 0 { 1.0 } else { -1.0 };
                        let (wx, wz) = (cx - dx * rank * 0.7 - dz * side * rank * 0.6, cz - dz * rank * 0.7 + dx * side * rank * 0.6);
                        let wy = 7.5 + 0.2 * r01(lane * 64 + i, k, 0x5CE5);
                        #[cfg(test)]
                        ALOFT.with(|q| q.borrow_mut().push(((lane, k, i), wx, wy, wz)));
                        let (bx, bz) = e.local(wx, wz);
                        // Faint: high up, and the sun is not a point.
                        self.cast_aloft(bx, wy, bz, 0.15, 0.35 * day);
                        let (sx, sy, d) = self.proj(bx, wy, bz);
                        if off(t, sx, sy, 6.0) {
                            continue;
                        }
                        seen_going(8, lane, k, i, sx, sy, day < 0.25);
                        let lift = (e.phase as f32 * 0.22 + i as f32 * 0.9).sin();
                        faded(day, || wings(t, sx, sy, d - 1.0, 3, lift, c, c, pale));
                    }
                }
            }
        }
    }
}

/// Plan distance a bird `u` ticks into a flight has gone at `speed`: a
/// laboured start, then faster the further out it gets, so it is soon
/// far off rather than hanging about the edge of the view.
fn flown(speed: f32, u: f32) -> f32 {
    speed * u * (u / 12.0).min(1.0) + speed * u * u / 100.0
}

/// Ticks into a flight at which `flown` reaches `far`.
fn flight_end(speed: f32, far: f32) -> f32 {
    let a = speed / 100.0;
    ((speed * speed + 4.0 * a * far).sqrt() - speed) / (2.0 * a)
}

fn fly_look(b: Bird, l: [f32; 3]) -> (i32, [f32; 3], [f32; 3], [f32; 3]) {
    let (half, w, tip, body) = match b {
        Bird::Song => (2, [0.24, 0.19, 0.15], [0.16, 0.13, 0.11], [0.30, 0.24, 0.18]),
        Bird::Crow => (3, [0.07, 0.07, 0.09], [0.05, 0.05, 0.06], [0.10, 0.10, 0.13]),
        Bird::Gull => (3, [0.90, 0.90, 0.90], [0.20, 0.20, 0.22], [0.95, 0.95, 0.93]),
        Bird::Pigeon => (2, [0.50, 0.52, 0.58], [0.30, 0.31, 0.36], [0.45, 0.47, 0.55]),
        Bird::Heron => (4, [0.55, 0.58, 0.64], [0.30, 0.31, 0.36], [0.80, 0.80, 0.82]),
    };
    (half, lit(w, l), lit(tip, l), lit(body, l))
}

/// One animal drawn this frame: (what, world key, member) and where on
/// the render target, for the tests that follow a walk frame by frame.
#[cfg(test)]
pub(super) type Seen = ((u8, i32, i32, i32), f32, f32, bool);

thread_local! {
    /// Pixels the animals have drawn this frame, kept out of the shadows.
    static WROTE: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
    /// Strength the pixel writers draw at: see `faded`.
    static FADE: Cell<f32> = const { Cell::new(1.0) };
}

/// Every skein bird this frame, in world coordinates, by (lane, copy,
/// place in the V), whether on screen or not.
#[cfg(test)]
pub(super) fn aloft_now() -> Vec<((i32, i32, i32), f32, f32, f32)> {
    ALOFT.with(|c| c.borrow().clone())
}

/// Where each shadow cast this frame was centred, on the render target.
#[cfg(test)]
pub(super) fn casts_now() -> Vec<(f32, f32)> {
    CAST.with(|c| c.borrow().clone())
}

#[cfg(test)]
thread_local! {
    static CAST: RefCell<Vec<(f32, f32)>> = const { RefCell::new(Vec::new()) };
    static ALOFT: RefCell<Vec<((i32, i32, i32), f32, f32, f32)>> = const { RefCell::new(Vec::new()) };
    /// Leave the animals' shadows out, to compare with them in.
    pub(super) static NO_CAST: Cell<bool> = const { Cell::new(false) };
    static SEEN: RefCell<(i32, i32, Vec<Seen>)> = const { RefCell::new((0, 0, Vec::new())) };
}

/// Note that an animal was drawn at a screen point.
fn seen(what: u8, a: i32, b: i32, i: i32, sx: f32, sy: f32) {
    seen_going(what, a, b, i, sx, sy, false);
}

/// `seen`, for one in the middle of a way in or out that can be watched:
/// going to ground, diving, fading with the hour. It may be gone by the
/// next frame, or have just come.
#[allow(unused_variables)]
fn seen_going(what: u8, a: i32, b: i32, i: i32, sx: f32, sy: f32, going: bool) {
    #[cfg(test)]
    SEEN.with(|c| c.borrow_mut().2.push(((what, a, b, i), sx, sy, going)));
}

/// Target size and every animal drawn in the last frame.
#[cfg(test)]
pub(super) fn seen_now() -> (i32, i32, Vec<Seen>) {
    SEEN.with(|c| c.borrow().clone())
}

/// Every pad in the current window, in world coordinates, for tests.
#[cfg(test)]
pub(super) fn pads_now() -> Vec<(f32, f32)> {
    SITES.with(|c| c.borrow().pads.iter().map(|p| (p.x, p.z)).collect())
}

/// Tundra animals in the window: where each group is placed and what.
#[cfg(test)]
pub(super) fn beasts_now() -> Vec<(i32, i32, u8)> {
    SITES.with(|c| c.borrow().beasts.iter().map(|b| (b.wx, b.wy, b.kind as u8)).collect())
}

/// Flocks in the window and whether each is currently scared off.
#[cfg(test)]
pub(super) fn flocks_now() -> Vec<(i32, i32, Bird, bool)> {
    SITES.with(|c| {
        SCARED.with(|sc| {
            let sc = sc.borrow();
            c.borrow()
                .flocks
                .iter()
                .map(|f| (f.wx, f.wy, f.bird, sc.iter().any(|e| e.wx == f.wx && e.wy == f.wy && e.what == FLOCK)))
                .collect()
        })
    })
}
