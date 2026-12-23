//! Mines layout: a planned mine rather than noise.
//!
//! The plane is cut into `REGION`-square regions. Each region has one hub
//! (a cavern, a timbered junction, a crystal grotto, a cavern with a pool,
//! an abandoned miners' camp or a shaft foot) and owns a link to its east
//! and its south neighbour's hub, so the whole plane is one network. Links
//! are haulage galleries (rails, timber sets), winding natural crawls, or
//! galleries that fell in. Side drifts run blind into an ore face. Every
//! exit anchor and the crypt hall are tied to the nearest hub.
//!
//! Every link, drift and exit is laid along a centre line, a *lane*. Lanes
//! are always walkable (no water, rubble, dripstone or curio lands on
//! one), so every hub, exit and the crypt hall are connected by
//! construction. Anything that blocks is placed off the lanes, and a
//! dripstone only where its whole ring of eight neighbours is open.
//!
//! A region is built in a window `M` cells wider than itself from the
//! plans of its 3x3 neighbourhood, so features crossing an edge agree on
//! both sides, then cached. See docs/context/mines.md.

use crate::world::{hash2, Tile};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// Side of a region, in tiles.
pub const REGION: i32 = 32;
/// Margin of the build window round a region.
const M: i32 = 5;
const W: i32 = REGION + 2 * M;

/// What part of the mine a cell belongs to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Feature {
    /// Solid rock (also a filled pocket nothing could reach).
    #[default]
    Rock,
    /// Haulage gallery: 3 wide, rails, timber sets.
    Gallery,
    /// Blind side drift off a hub, ending at an ore face.
    Drift,
    /// Natural winding crawl between hubs.
    Crawl,
    /// A gallery that fell in: rubble either side of a clear lane.
    Collapse,
    /// Big natural cavern.
    Cavern,
    /// Timbered junction chamber where galleries meet.
    Junction,
    /// Crystal grotto: walls thick with gems.
    Grotto,
    /// Abandoned miners' camp.
    Camp,
    /// Underground pool (water in a cavern), and the cavern round it.
    Pool,
    /// A stream channel feeding a pool.
    Stream,
    /// Shaft column at a shaft foot (blocking; cage, ladder, winch).
    Shaft,
    /// The pocket round a way back up.
    Exit,
    /// The crypt hall round the two crypts near (0, 0).
    Crypt,
    /// The flooded lakebed zone.
    Lake,
}

/// Kinds of hub, for the facets that dress them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HubKind {
    Cavern,
    Junction,
    Grotto,
    Pool,
    Camp,
    Shaft,
}

/// A region's hub.
#[derive(Clone, Copy, Debug)]
pub struct Hub {
    pub x: i32,
    pub y: i32,
    pub kind: HubKind,
    /// Blob radius, or half the larger side of a room.
    pub r: i32,
}

// Cell flags.
const F_TIMBER: u8 = 1;
const F_ALONG_X: u8 = 2;
const F_LANE: u8 = 4;
const F_WATER: u8 = 8;
const F_FACE: u8 = 16;
/// Middle of a niche on a railed gallery's north or west side: a cart
/// stands there on a spur (blocking; props lay the spur).
const F_SIDING: u8 = 32;
/// A camp's kit stands here (blocking; `CAMP_KIT`).
const F_KIT: u8 = 64;

/// Where a camp's kit stands, off its hub centre: the table first, then
/// a tool rack and stores (`mine_props` dresses them).
pub const CAMP_KIT: [(i32, i32); 3] = [(-2, -2), (2, -2), (2, 1)];

#[derive(Clone, Copy)]
struct Cell {
    feat: Feature,
    tile: Tile,
    rail: u8,
    flags: u8,
}

const ROCK_CELL: Cell = Cell { feat: Feature::Rock, tile: Tile::CaveWall, rail: 0, flags: 0 };

struct Region {
    cells: Vec<Cell>,
}

/// Crypt hall: open floor round both crypts (`mines_crypt_at`), so a lane
/// that runs into a crypt wall can always go round it.
const CRYPT_HALL: (i32, i32, i32, i32) = (-8, -6, 26, 6);

fn in_crypt_hall(x: i32, y: i32) -> bool {
    let (x0, y0, x1, y1) = CRYPT_HALL;
    (x0..=x1).contains(&x) && (y0..=y1).contains(&y)
}

fn h(x: i32, y: i32, seed: u32, salt: u32) -> u32 {
    hash2(x, y, seed.wrapping_add(salt))
}

/// The hub of region (rx, ry).
pub fn hub(rx: i32, ry: i32, seed: u32) -> Hub {
    let k = h(rx, ry, seed, 0x41B0_0001);
    let x = rx * REGION + 8 + (k % 17) as i32;
    let y = ry * REGION + 8 + ((k >> 8) % 17) as i32;
    let roll = (k >> 16) % 100;
    let kind = match roll {
        0..=33 => HubKind::Cavern,
        34..=55 => HubKind::Junction,
        56..=65 => HubKind::Grotto,
        66..=79 => HubKind::Pool,
        80..=87 => HubKind::Camp,
        _ => HubKind::Shaft,
    };
    let r = match kind {
        HubKind::Cavern => 5 + ((k >> 24) % 5) as i32,
        HubKind::Pool => 6 + ((k >> 24) % 4) as i32,
        HubKind::Grotto => 4 + ((k >> 24) % 3) as i32,
        HubKind::Junction => 3 + ((k >> 24) % 3) as i32,
        HubKind::Camp => 4,
        HubKind::Shaft => 3,
    };
    Hub { x, y, kind, r }
}

/// Hubs of every region within `r` tiles of (x, y).
#[allow(dead_code)] // for the render facets
pub fn hubs_near(x: i32, y: i32, r: i32, seed: u32) -> Vec<Hub> {
    let (a0, a1) = ((x - r).div_euclid(REGION) - 1, (x + r).div_euclid(REGION) + 1);
    let (b0, b1) = ((y - r).div_euclid(REGION) - 1, (y + r).div_euclid(REGION) + 1);
    let mut v = Vec::new();
    for ry in b0..=b1 {
        for rx in a0..=a1 {
            let hb = hub(rx, ry, seed);
            if (hb.x - x).abs() <= r + hb.r && (hb.y - y).abs() <= r + hb.r {
                v.push(hb);
            }
        }
    }
    v
}

#[derive(Clone, Copy, PartialEq)]
enum LinkKind {
    Gallery,
    Crawl,
    Collapse,
}

fn link_kind(k: u32) -> LinkKind {
    match k % 100 {
        0..=54 => LinkKind::Gallery,
        55..=84 => LinkKind::Crawl,
        _ => LinkKind::Collapse,
    }
}

/// Axis-aligned route a -> b through a corner or a jog: haulage is
/// driven straight.
fn straight_path(a: (i32, i32), b: (i32, i32), k: u32) -> Vec<(i32, i32)> {
    let mut way = vec![a];
    match k % 3 {
        0 => way.push((b.0, a.1)),
        1 => way.push((a.0, b.1)),
        _ => {
            if (b.0 - a.0).abs() >= (b.1 - a.1).abs() {
                let m = a.0 + (b.0 - a.0) * (3 + (k >> 4) as i32 % 4) / 10;
                way.push((m, a.1));
                way.push((m, b.1));
            } else {
                let m = a.1 + (b.1 - a.1) * (3 + (k >> 4) as i32 % 4) / 10;
                way.push((a.0, m));
                way.push((b.0, m));
            }
        }
    }
    way.push(b);
    let mut p = vec![a];
    for w in way.windows(2) {
        let (mut c, t) = (w[0], w[1]);
        while c != t {
            if c.0 != t.0 {
                c.0 += (t.0 - c.0).signum();
            } else {
                c.1 += (t.1 - c.1).signum();
            }
            if p.last() != Some(&c) {
                p.push(c);
            }
        }
    }
    p
}

/// Monotone staircase a -> b with noisy steps: a natural fissure.
fn crawl_path(a: (i32, i32), b: (i32, i32), k: u32) -> Vec<(i32, i32)> {
    let mut p = vec![a];
    let mut c = a;
    let mut i = 0u32;
    while c != b {
        let (dx, dy) = (b.0 - c.0, b.1 - c.1);
        let fx = dx.abs() as f32 / (dx.abs() + dy.abs()) as f32;
        // Runs: the same axis tends to repeat, so the crawl meanders.
        let n = (hash2(i as i32 / 3, k as i32, 0x0C2A_3011) % 1000) as f32 / 1000.0;
        let go_x = dy == 0 || (dx != 0 && n < fx);
        if go_x {
            c.0 += dx.signum();
        } else {
            c.1 += dy.signum();
        }
        p.push(c);
        i += 1;
    }
    p
}

/// Direction bit from a to its 4-neighbour b.
fn dir_bit(a: (i32, i32), b: (i32, i32)) -> u8 {
    match (b.0 - a.0, b.1 - a.1) {
        (0, -1) => 1,
        (1, 0) => 2,
        (0, 1) => 4,
        _ => 8,
    }
}

struct Win {
    x0: i32,
    y0: i32,
    c: Vec<Cell>,
}

impl Win {
    fn idx(&self, x: i32, y: i32) -> Option<usize> {
        let (i, j) = (x - self.x0, y - self.y0);
        ((0..W).contains(&i) && (0..W).contains(&j)).then(|| (j * W + i) as usize)
    }
    fn get(&self, x: i32, y: i32) -> Option<&Cell> {
        self.idx(x, y).map(|i| &self.c[i])
    }
    fn at(&mut self, x: i32, y: i32) -> Option<&mut Cell> {
        self.idx(x, y).map(move |i| &mut self.c[i])
    }
    /// Open a rock cell as `f`; an open one keeps its feature.
    fn open(&mut self, x: i32, y: i32, f: Feature) {
        if let Some(c) = self.at(x, y) {
            if c.feat == Feature::Rock {
                c.feat = f;
            }
        }
    }
    fn set(&mut self, x: i32, y: i32, f: Feature) {
        if let Some(c) = self.at(x, y) {
            c.feat = f;
        }
    }
    fn flag(&mut self, x: i32, y: i32, fl: u8) {
        if let Some(c) = self.at(x, y) {
            c.flags |= fl;
        }
    }
    /// Does the box (x0..=x1, y0..=y1) touch the window?
    fn touches(&self, x0: i32, y0: i32, x1: i32, y1: i32) -> bool {
        x1 >= self.x0 && y1 >= self.y0 && x0 < self.x0 + W && y0 < self.y0 + W
    }
}

/// Blob radius of a hub at angle `a`.
fn blob_r(hb: &Hub, a: f32, seed: u32) -> f32 {
    let k = h(hb.x, hb.y, seed, 0x41B0_0002);
    let p1 = (k % 628) as f32 / 100.0;
    let p2 = ((k >> 10) % 628) as f32 / 100.0;
    hb.r as f32 * (1.0 + 0.24 * (3.0 * a + p1).sin() + 0.14 * (5.0 * a + p2).sin())
}

fn in_blob(hb: &Hub, x: i32, y: i32, seed: u32, scale: f32) -> bool {
    let (dx, dy) = ((x - hb.x) as f32, (y - hb.y) as f32);
    let d = (dx * dx + dy * dy).sqrt();
    let jit = (h(x, y, seed, 0x41B0_0003) % 100) as f32 / 100.0 * 0.8 - 0.4;
    d + jit < blob_r(hb, dy.atan2(dx), seed) * scale
}

/// Where a pool hub's water sits: off centre, so the hub's lanes meet on
/// dry floor.
fn pool_of(hb: &Hub, seed: u32) -> ((i32, i32), f32, (i32, i32)) {
    let k = h(hb.x, hb.y, seed, 0x41B0_0004);
    let a = (k % 628) as f32 / 100.0;
    let (s, c) = a.sin_cos();
    let rr = hb.r as f32;
    let at = (hb.x + (c * rr * 0.45).round() as i32, hb.y + (s * rr * 0.45).round() as i32);
    let out = (hb.x + (c * (rr + 5.0)).round() as i32, hb.y + (s * (rr + 5.0)).round() as i32);
    (at, rr * 0.42, out)
}

/// The shaft column at a shaft foot: 2x2, north-west of the hub centre.
fn shaft_cells(hb: &Hub) -> [(i32, i32); 4] {
    let (x, y) = (hb.x - 2, hb.y - 2);
    [(x, y), (x + 1, y), (x, y + 1), (x + 1, y + 1)]
}

fn room_half(hb: &Hub, seed: u32) -> (i32, i32) {
    match hb.kind {
        HubKind::Camp => (4, 3),
        HubKind::Shaft => (3, 3),
        _ => {
            let k = h(hb.x, hb.y, seed, 0x41B0_0005);
            (hb.r + (k % 2) as i32, (hb.r - 1 + ((k >> 4) % 2) as i32).max(2))
        }
    }
}

fn carve_hub(w: &mut Win, hb: &Hub, seed: u32) {
    let rr = hb.r + 3;
    if !w.touches(hb.x - rr, hb.y - rr, hb.x + rr, hb.y + rr) {
        return;
    }
    match hb.kind {
        HubKind::Cavern | HubKind::Grotto | HubKind::Pool => {
            let f = match hb.kind {
                HubKind::Grotto => Feature::Grotto,
                HubKind::Pool => Feature::Pool,
                _ => Feature::Cavern,
            };
            for y in hb.y - rr..=hb.y + rr {
                for x in hb.x - rr..=hb.x + rr {
                    if in_blob(hb, x, y, seed, 1.0) {
                        w.open(x, y, f);
                    }
                }
            }
            if hb.kind == HubKind::Pool {
                let (pc, pr, out) = pool_of(hb, seed);
                let pool = Hub { x: pc.0, y: pc.1, kind: HubKind::Pool, r: pr.max(2.0) as i32 };
                for y in pc.1 - pool.r - 2..=pc.1 + pool.r + 2 {
                    for x in pc.0 - pool.r - 2..=pc.0 + pool.r + 2 {
                        if in_blob(&pool, x, y, seed ^ 0x55, 1.0) {
                            w.open(x, y, Feature::Pool);
                            w.flag(x, y, F_WATER);
                        }
                    }
                }
                // A stream runs in out of the rock.
                for (x, y) in crawl_path(out, pc, h(hb.x, hb.y, seed, 0x41B0_0006)) {
                    w.open(x, y, Feature::Stream);
                    if let Some(c) = w.at(x, y) {
                        if matches!(c.feat, Feature::Stream | Feature::Pool | Feature::Cavern) {
                            c.flags |= F_WATER;
                            if c.feat == Feature::Cavern {
                                c.feat = Feature::Stream;
                            }
                        }
                    }
                }
            }
        }
        HubKind::Junction | HubKind::Camp | HubKind::Shaft => {
            let f = match hb.kind {
                HubKind::Camp => Feature::Camp,
                _ => Feature::Junction,
            };
            let (hw, hh) = room_half(hb, seed);
            for y in hb.y - hh..=hb.y + hh {
                for x in hb.x - hw..=hb.x + hw {
                    w.open(x, y, f);
                }
            }
            if hb.kind == HubKind::Shaft {
                for (x, y) in shaft_cells(hb) {
                    w.set(x, y, Feature::Shaft);
                }
            }
        }
    }
}

/// Lay a path: open its cells as `f`, mark the lane, rails and timber.
fn lay(w: &mut Win, p: &[(i32, i32)], f: Feature, wide: bool, rails: Option<(usize, usize)>, timber: bool, seed: u32) {
    let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    for &(x, y) in p {
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
    }
    if !w.touches(x0 - 2, y0 - 2, x1 + 2, y1 + 2) {
        return;
    }
    for (i, &(x, y)) in p.iter().enumerate() {
        if wide {
            for dy in -1..=1 {
                for dx in -1..=1 {
                    w.open(x + dx, y + dy, f);
                }
            }
        } else {
            w.open(x, y, f);
            // A crawl is two wide, now and then a pocket wider.
            let k = h(x, y, seed, 0x41B0_0007);
            let side = if k % 2 == 0 { (1, 0) } else { (0, 1) };
            w.open(x + side.0, y + side.1, f);
            if k % 7 == 0 {
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        w.open(x + dx, y + dy, f);
                    }
                }
            }
        }
        // Now and then a gallery widens into a niche to one side: room
        // for a cart, a tool rack or a lamp.
        if matches!(f, Feature::Gallery | Feature::Drift) && i % 11 == 5 && i + 1 < p.len() && i > 0 {
            let k = h(x, y, seed, 0x41B0_0010);
            if k % 2 == 0 {
                let (dx, dy) = (p[i + 1].0 - p[i - 1].0, p[i + 1].1 - p[i - 1].1);
                if dx == 0 || dy == 0 {
                    let s = if (k >> 1) % 2 == 0 { 1 } else { -1 };
                    let (px, py) = (dy.signum() * s, dx.signum() * s);
                    for a in -1..=1 {
                        w.open(x + px * 2 + dx.signum() * a, y + py * 2 + dy.signum() * a, f);
                    }
                    // On the side the camera sees, a railed gallery parks
                    // a cart in its niche.
                    if rails.is_some_and(|(a, b)| (a..b).contains(&i)) && px + py < 0 {
                        w.flag(x + px * 2, y + py * 2, F_SIDING);
                    }
                }
            }
        }
        w.flag(x, y, F_LANE);
        let prev = if i > 0 { Some(p[i - 1]) } else { None };
        let next = p.get(i + 1).copied();
        if let Some((a, b)) = rails {
            if (a..b).contains(&i) {
                let mut bits = 0;
                if let Some(q) = prev.filter(|_| i > a) {
                    bits |= dir_bit((x, y), q);
                }
                if let Some(q) = next.filter(|_| i + 1 < b) {
                    bits |= dir_bit((x, y), q);
                }
                if let Some(c) = w.at(x, y) {
                    c.rail |= bits;
                }
            }
        }
        // A timber set every third step on a straight run.
        if timber && i % 3 == 1 {
            if let (Some(a), Some(b)) = (prev, next) {
                if a.0 == b.0 || a.1 == b.1 {
                    let along_x = a.1 == b.1;
                    if let Some(c) = w.at(x, y) {
                        if matches!(c.feat, Feature::Gallery | Feature::Drift) {
                            c.flags |= F_TIMBER | if along_x { F_ALONG_X } else { 0 };
                        }
                    }
                }
            }
        }
    }
}

fn link(w: &mut Win, a: &Hub, b: &Hub, k: u32, seed: u32) {
    let kind = link_kind(k);
    let (pa, pb) = ((a.x, a.y), (b.x, b.y));
    match kind {
        LinkKind::Crawl => {
            let p = crawl_path(pa, pb, k);
            lay(w, &p, Feature::Crawl, false, None, false, seed);
        }
        LinkKind::Gallery => {
            let p = straight_path(pa, pb, k);
            // Two in three galleries still carry track; the rest are
            // older workings stripped of it.
            let rails = ((k >> 12) % 3 != 0).then_some((0, p.len()));
            lay(w, &p, Feature::Gallery, true, rails, true, seed);
        }
        LinkKind::Collapse => {
            let p = straight_path(pa, pb, k);
            let n = p.len();
            let (c0, c1) = (n / 3, (n / 3 + 5 + (k >> 8) as usize % 6).min(n));
            // The fall first, so the rest of the gallery does not claim it.
            lay(w, &p[c0..c1], Feature::Collapse, true, None, false, seed);
            lay(w, &p[..c0.max(1)], Feature::Gallery, true, Some((0, c0)), true, seed);
            lay(w, &p[c1.saturating_sub(1)..], Feature::Gallery, true, Some((1, n - c1 + 1)), true, seed);
        }
    }
}

/// Drifts off a hub: 1..=2 blind headings, each ending at an ore face.
fn drifts(hb: &Hub, seed: u32) -> Vec<Vec<(i32, i32)>> {
    let k = h(hb.x, hb.y, seed, 0x41B0_0008);
    let n = 1 + (k % 2) as usize;
    (0..n)
        .map(|i| {
            let kk = h(hb.x + i as i32 * 7, hb.y, seed, 0x41B0_0009);
            let dirs = [(0, -1), (1, 0), (0, 1), (-1, 0)];
            let d = dirs[(kk % 4) as usize];
            let len = 8 + (kk >> 4) as i32 % 8;
            let mut p = vec![(hb.x, hb.y)];
            let mut c = (hb.x, hb.y);
            let bend = (kk >> 8) % 2 == 0;
            let side = if (kk >> 9) % 2 == 0 { (d.1, d.0) } else { (-d.1, -d.0) };
            for s in 0..len {
                let step = if bend && s >= len * 2 / 3 { side } else { d };
                c = (c.0 + step.0, c.1 + step.1);
                p.push(c);
            }
            p
        })
        .collect()
}

/// Exit anchors (mine and lakebed) in region (rx, ry).
fn exits_in(rx: i32, ry: i32, seed: u32) -> Vec<(i32, i32)> {
    let mut v = Vec::new();
    for y in ry * REGION..(ry + 1) * REGION {
        for x in rx * REGION..(rx + 1) * REGION {
            if crate::world::is_mine_entrance_anchor(x, y, seed) || crate::world::is_lakebed_entrance_anchor(x, y, seed) {
                v.push((x, y));
            }
        }
    }
    v
}

fn build(rx: i32, ry: i32, seed: u32) -> Region {
    let mut w = Win { x0: rx * REGION - M, y0: ry * REGION - M, c: vec![ROCK_CELL; (W * W) as usize] };
    let owners: Vec<(i32, i32)> = (-1..=1).flat_map(|j| (-1..=1).map(move |i| (rx + i, ry + j))).collect();
    // Hubs first, then everything laid along a lane.
    for &(ox, oy) in &owners {
        carve_hub(&mut w, &hub(ox, oy, seed), seed);
    }
    for &(ox, oy) in &owners {
        let hb = hub(ox, oy, seed);
        if hb.kind == HubKind::Camp {
            for (dx, dy) in CAMP_KIT {
                w.flag(hb.x + dx, hb.y + dy, F_KIT);
            }
        }
    }
    // Drifts before links, so a drift keeps its own feature.
    for &(ox, oy) in &owners {
        let hb = hub(ox, oy, seed);
        for p in drifts(&hb, seed) {
            lay(&mut w, &p, Feature::Drift, true, None, true, seed);
            let (ex, ey) = *p.last().unwrap();
            for dy in -2..=2 {
                for dx in -2..=2 {
                    w.flag(ex + dx, ey + dy, F_FACE);
                }
            }
        }
    }
    // Links: each region owns the one to its east and its south.
    for oy in ry - 2..=ry + 1 {
        for ox in rx - 2..=rx + 1 {
            let a = hub(ox, oy, seed);
            for (bx, by, salt) in [(ox + 1, oy, 0x41B0_000Au32), (ox, oy + 1, 0x41B0_000B)] {
                let b = hub(bx, by, seed);
                let k = h(ox, oy, seed, salt);
                link(&mut w, &a, &b, k, seed);
            }
        }
    }
    // The ways back up: a pocket round the anchor and a gallery home.
    for &(ox, oy) in &owners {
        let hb = hub(ox, oy, seed);
        for (ax, ay) in exits_in(ox, oy, seed) {
            let start = (ax, ay + 1);
            let p = straight_path(start, (hb.x, hb.y), h(ax, ay, seed, 0x41B0_000C));
            lay(&mut w, &p, Feature::Gallery, true, Some((0, p.len())), true, seed);
            for dy in -1..=1 {
                for dx in -1..=1 {
                    w.set(ax + dx, ay + dy, Feature::Exit);
                    w.flag(ax + dx, ay + dy, F_LANE);
                    if let Some(c) = w.at(ax + dx, ay + dy) {
                        c.flags &= !F_WATER;
                    }
                }
            }
        }
    }
    // The crypt hall, and a gallery from it to this quarter's hubs.
    let (cx0, cy0, cx1, cy1) = CRYPT_HALL;
    if w.touches(cx0 - REGION * 2, cy0 - REGION * 2, cx1 + REGION * 2, cy1 + REGION * 2) {
        for y in cy0..=cy1 {
            for x in cx0..=cx1 {
                w.set(x, y, Feature::Crypt);
                w.flag(x, y, F_LANE);
                if let Some(c) = w.at(x, y) {
                    c.flags &= !F_WATER;
                }
            }
        }
        let hb = hub(0, 0, seed);
        let p = straight_path((9, 6), (hb.x, hb.y), 0);
        lay(&mut w, &p, Feature::Gallery, true, Some((1, p.len())), true, seed);
    }
    finish(&mut w, seed);
    let mut cells = Vec::with_capacity((REGION * REGION) as usize);
    for y in 0..REGION {
        for x in 0..REGION {
            cells.push(w.c[((y + M) * W + x + M) as usize]);
        }
    }
    Region { cells }
}

/// Is this open feature a place where a dripstone or boulder can stand?
fn roomy(f: Feature) -> bool {
    matches!(f, Feature::Cavern | Feature::Grotto | Feature::Pool | Feature::Lake)
}

/// Water, rubble, dripstone, the reach flood, then tiles.
fn finish(w: &mut Win, seed: u32) {
    let n = (W * W) as usize;
    let xy = |i: usize| (w.x0 + i as i32 % W, w.y0 + i as i32 / W);
    // The lakebed zone floods everything that is not a lane.
    for i in 0..n {
        let (x, y) = xy(i);
        let c = &mut w.c[i];
        if c.flags & F_LANE != 0 {
            c.flags &= !F_WATER;
            continue;
        }
        if crate::world::lakebed_region(x, y, seed) && c.feat != Feature::Exit {
            c.flags |= F_WATER;
            if c.feat == Feature::Rock || roomy(c.feat) {
                c.feat = Feature::Lake;
            }
        }
    }
    // Blocking: rubble in falls, the shaft column, isolated dripstone.
    let mut block = vec![false; n];
    let cand = |w: &Win, x: i32, y: i32| -> bool {
        let Some(c) = w.get(x, y) else { return false };
        let k = h(x, y, seed, 0x41B0_000D) % 100;
        let chance = match c.feat {
            Feature::Cavern | Feature::Pool => 7,
            // More of the camp's kit: crates, barrels (`mine_props`).
            Feature::Camp => 8,
            Feature::Grotto => 12,
            Feature::Lake => 3,
            _ => 0,
        };
        c.flags & F_LANE == 0 && k < chance
    };
    for i in 0..n {
        let (x, y) = xy(i);
        let c = w.c[i];
        if c.flags & F_LANE != 0 {
            continue;
        }
        block[i] = match c.feat {
            Feature::Collapse => h(x, y, seed, 0x41B0_000E) % 4 != 0,
            Feature::Shaft => true,
            _ => false,
        };
    }
    // A siding cart: only in a niche walled in behind, so it seals nothing.
    for i in 0..n {
        let (x, y) = xy(i);
        let c = w.c[i];
        if c.flags & F_SIDING == 0 || c.flags & F_LANE != 0 || c.feat != Feature::Gallery {
            continue;
        }
        let rock = |dx: i32, dy: i32| w.get(x + dx, y + dy).is_some_and(|o| o.feat == Feature::Rock);
        let open = |dx: i32, dy: i32| w.get(x + dx, y + dy).is_some_and(|o| o.feat != Feature::Rock && o.flags & F_WATER == 0);
        // Walled to the north (west), open to the south (east) and both ends.
        let ok = |(bx, by): (i32, i32)| {
            let (sx, sy) = (by.abs(), bx.abs());
            (-1..=1).all(|a| rock(bx + sx * a, by + sy * a)) && open(-bx, -by) && open(sx, sy) && open(-sx, -sy)
        };
        if ok((0, -1)) || ok((-1, 0)) {
            block[i] = true;
        }
    }
    // The camp's kit, where its whole ring is open camp floor.
    for i in 0..n {
        let (x, y) = xy(i);
        let c = w.c[i];
        if c.flags & F_KIT == 0 || c.flags & (F_LANE | F_WATER) != 0 || c.feat != Feature::Camp {
            continue;
        }
        block[i] = (-1..=1).all(|dy| (-1..=1).all(|dx| w.get(x + dx, y + dy).is_some_and(|o| o.feat == Feature::Camp && o.flags & F_WATER == 0)));
    }
    for i in 0..n {
        let (x, y) = xy(i);
        if block[i] || !cand(w, x, y) {
            continue;
        }
        let ring = (-1..=1).all(|dy| {
            (-1..=1).all(|dx| {
                if dx == 0 && dy == 0 {
                    return true;
                }
                let Some(j) = w.idx(x + dx, y + dy) else { return false };
                let o = w.c[j];
                let lake = o.feat == Feature::Lake && w.c[i].feat == Feature::Lake;
                o.feat != Feature::Rock && (o.flags & F_WATER == 0 || lake) && !block[j] && !cand(w, x + dx, y + dy)
            })
        });
        if ring {
            block[i] = true;
        }
    }
    let walk = |w: &Win, block: &[bool], j: usize| {
        let c = w.c[j];
        c.feat != Feature::Rock && c.flags & F_WATER == 0 && !block[j]
    };
    // Reach: flood from the lanes over walkable cells.
    let mut reach = vec![false; n];
    let mut q: Vec<usize> = (0..n).filter(|&i| w.c[i].flags & F_LANE != 0 && walk(w, &block, i)).collect();
    for &i in &q {
        reach[i] = true;
    }
    while let Some(i) = q.pop() {
        let (x, y) = xy(i);
        for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            if let Some(j) = w.idx(x + dx, y + dy) {
                if !reach[j] && walk(w, &block, j) {
                    reach[j] = true;
                    q.push(j);
                }
            }
        }
    }
    // Tiles.
    for i in 0..n {
        let (x, y) = xy(i);
        let c = w.c[i];
        let k = h(x, y, seed, 0x41B0_000F) % 1000;
        let tile = if c.feat == Feature::Rock || (walk(w, &block, i) && !reach[i]) {
            // A pocket nothing reaches is filled back in.
            let mut next_to = None;
            for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                if let Some(j) = w.idx(x + dx, y + dy) {
                    if reach[j] {
                        next_to = Some(w.c[j].feat);
                    }
                }
            }
            match next_to {
                None => Tile::CaveWall,
                Some(f) => {
                    let ore = if c.flags & F_FACE != 0 {
                        850
                    } else if f == Feature::Grotto {
                        420
                    } else if seam(x, y, seed) {
                        620
                    } else {
                        25
                    };
                    if k < ore {
                        Tile::OreRock
                    } else if roomy(f) && k > 920 {
                        Tile::Stalactite
                    } else {
                        Tile::CaveWall
                    }
                }
            }
        } else if c.flags & F_WATER != 0 {
            Tile::MineralWater
        } else if block[i] {
            match c.feat {
                Feature::Collapse | Feature::Shaft => Tile::Rock,
                Feature::Cavern | Feature::Pool if k % 3 == 0 => Tile::Rock,
                Feature::Camp | Feature::Gallery => Tile::Rock,
                _ => Tile::Stalagmite,
            }
        } else if c.flags & F_LANE == 0 && c.rail == 0 && k < 45 && !matches!(c.feat, Feature::Crypt | Feature::Exit) {
            Tile::Pebble
        } else {
            Tile::CaveFloor
        };
        let filled = tile == Tile::CaveWall && c.feat != Feature::Rock;
        let cell = &mut w.c[i];
        cell.tile = tile;
        if filled || matches!(tile, Tile::OreRock | Tile::Stalactite) {
            cell.feat = Feature::Rock;
            cell.rail = 0;
            cell.flags &= !(F_TIMBER | F_ALONG_X);
        }
    }
}

/// Ore seams: two families of thin warped bands through the rock, so ore
/// shows along a wall in runs rather than as confetti.
fn seam(x: i32, y: i32, seed: u32) -> bool {
    let (fx, fy) = (x as f32, y as f32);
    let p = (seed % 1000) as f32 * 0.01;
    let a = (0.23 * fx + 0.13 * fy + 1.6 * (0.07 * fy - 0.05 * fx + p).sin() + p).sin();
    let b = (0.09 * fx - 0.21 * fy + 1.3 * (0.06 * fx + 0.04 * fy + 2.0 * p).sin() + 3.0 * p).sin();
    a.abs() < 0.13 || b.abs() < 0.10
}

// ---- cache ------------------------------------------------------------

type Key = (u32, i32, i32);
static CACHE: Mutex<Option<HashMap<Key, Arc<Region>>>> = Mutex::new(None);
const CACHE_MAX: usize = 192;

thread_local! {
    static LAST: std::cell::RefCell<Vec<(Key, Arc<Region>)>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn region(rx: i32, ry: i32, seed: u32) -> Arc<Region> {
    let key = (seed, rx, ry);
    if let Some(r) = LAST.with(|l| l.borrow().iter().find(|e| e.0 == key).map(|e| e.1.clone())) {
        return r;
    }
    let hit = CACHE.lock().unwrap().as_ref().and_then(|m| m.get(&key).cloned());
    let r = match hit {
        Some(r) => r,
        None => {
            let r = Arc::new(build(rx, ry, seed));
            let mut g = CACHE.lock().unwrap();
            let m = g.get_or_insert_with(HashMap::new);
            if m.len() >= CACHE_MAX {
                m.clear();
            }
            m.entry(key).or_insert(r).clone()
        }
    };
    LAST.with(|l| {
        let mut l = l.borrow_mut();
        if l.len() >= 6 {
            l.remove(0);
        }
        l.push((key, r.clone()));
    });
    r
}

fn cell(x: i32, y: i32, seed: u32) -> Cell {
    let (rx, ry) = (x.div_euclid(REGION), y.div_euclid(REGION));
    let r = region(rx, ry, seed);
    r.cells[(y.rem_euclid(REGION) * REGION + x.rem_euclid(REGION)) as usize]
}

// ---- queries ----------------------------------------------------------

/// The mines tile at (x, y), before the crypt, the exits and curios
/// (`World::mines_get` lays those over it).
pub fn tile_at(x: i32, y: i32, seed: u32) -> Tile {
    cell(x, y, seed).tile
}

/// What part of the mine (x, y) is in.
pub fn feature_at(x: i32, y: i32, seed: u32) -> Feature {
    if in_crypt_hall(x, y) {
        return Feature::Crypt;
    }
    cell(x, y, seed).feat
}

/// Rail connections on a haulage centre line: 1 N (-y), 2 E (+x), 4 S
/// (+y), 8 W (-x). A lone end has one bit.
pub fn rail_at(x: i32, y: i32, seed: u32) -> Option<u8> {
    // A gallery run through the crypt hall stops at the crypt walls.
    let wall = |x: i32, y: i32| crate::world::mines_crypt_at(x, y).is_some_and(|t| t != Tile::CaveFloor && t != Tile::LandmarkDoor);
    if wall(x, y) {
        return None;
    }
    let mut r = cell(x, y, seed).rail;
    if in_crypt_hall(x, y) {
        for (bit, dx, dy) in [(1u8, 0, -1), (2, 1, 0), (4, 0, 1), (8, -1, 0)] {
            if r & bit != 0 && wall(x + dx, y + dy) {
                r &= !bit;
            }
        }
    }
    (r != 0).then_some(r)
}

/// A timber set (two posts and a cap) stands here; `true` when the
/// gallery runs along x, so the posts are on its north and south walls.
pub fn timber_at(x: i32, y: i32, seed: u32) -> Option<bool> {
    let c = cell(x, y, seed);
    (c.flags & F_TIMBER != 0).then_some(c.flags & F_ALONG_X != 0)
}

/// A centre line every route keeps clear (nothing may be placed on it).
pub fn lane_at(x: i32, y: i32, seed: u32) -> bool {
    cell(x, y, seed).flags & F_LANE != 0
}

/// May a curio stand here? Only off the lanes in open rooms, with all
/// eight neighbours open floor, so a curio can never seal a niche.
pub fn curio_room(x: i32, y: i32, seed: u32) -> bool {
    let c = cell(x, y, seed);
    c.flags & F_LANE == 0
        && matches!(c.feat, Feature::Cavern | Feature::Pool | Feature::Grotto | Feature::Camp | Feature::Junction)
        && (-1..=1).all(|dy| (-1..=1).all(|dx| tile_at(x + dx, y + dy, seed).walkable()))
}

/// A wall cell facing a crystal grotto: its ore is a gem
/// (`mining::ore_at_vein`).
pub fn grotto_wall(x: i32, y: i32, seed: u32) -> bool {
    [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().any(|(dx, dy)| feature_at(x + dx, y + dy, seed) == Feature::Grotto)
}

#[cfg(test)]
mod tests;
