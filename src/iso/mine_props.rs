//! Mine props: track, timbering and the kit of a worked mine.
//!
//! Placement is a pure function of the seed and the mine's tiles, planned
//! a chunk at a time and cached (`plan_chunk`). Anything big enough to be
//! in the way (a cart, a table, a winze) only stands on a cell that
//! already blocks, a floor `Rock`, and takes the boulder's place. All
//! else is visual-only on walkable floor and hugs a north or west wall,
//! the two the camera sees. See docs/context/mine-props.md.

use super::*;
use crate::mines::{self, Feature};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

pub(crate) const N: u8 = 1;
pub(crate) const E: u8 = 2;
pub(crate) const S: u8 = 4;
pub(crate) const W: u8 = 8;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Item {
    // Blockers: only on a floor `Rock`.
    /// `load` is 0 empty, else a `mining::ORES` index + 1.
    Cart { load: u8 },
    TippedCart { load: u8 },
    BuriedCart,
    Crates,
    Barrels,
    OrePile { ore: u8 },
    Wheelbarrow,
    Table,
    ToolRack,
    Winze,
    Headframe,
    Platform,
    /// A shaft column cell under the headframe (drawn by it).
    ShaftFoot,
    // Visual-only, on walkable floor against the `side` wall.
    Ladder,
    Tools,
    Sign,
    Chalk,
    Cobweb,
    Mushrooms,
    Rope,
    Bucket,
    Sack,
    Barrel,
    Crate,
    Bones,
    Sledge,
    /// Spare sleepers and a rail length, by the track. Free-standing.
    Sleepers,
    /// The ladder up the shaft the player came down: the exit cell.
    ExitShaft,
}

impl Item {
    pub(crate) fn blocks(self) -> bool {
        use Item::*;
        matches!(
            self,
            Cart { .. }
                | TippedCart { .. }
                | BuriedCart
                | Crates
                | Barrels
                | OrePile { .. }
                | Wheelbarrow
                | Table
                | ToolRack
                | Winze
                | Headframe
                | Platform
                | ShaftFoot
        )
    }
}

/// A timber set across a gallery, stored on its north (or west) cell.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Support {
    /// True: the set spans north-south, so the gallery runs east-west.
    pub ns: bool,
    /// Cells across, 1..=3.
    pub span: u8,
    pub sag: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) struct Cell {
    /// Track connections, `N | E | S | W`.
    pub rail: u8,
    /// Sides the track ends at, each with a buffer stop.
    pub stop: u8,
    /// A crossing with its points lever.
    pub switch: bool,
    pub support: Option<Support>,
    pub item: Option<Item>,
    /// Wall a wall-side item backs on: `N` or `W`.
    pub side: u8,
}

impl Cell {
    pub(crate) fn is_empty(&self) -> bool {
        self.rail == 0 && self.support.is_none() && self.item.is_none()
    }
}

// ---- tiles and layout ---------------------------------------------------

const CH: i32 = 16;
const MARGIN: i32 = 9;

/// A chunk's window of tiles and of the mine's layout (`crate::mines`):
/// features, lanes, the track after merging, the timber sets.
struct Grid {
    x0: i32,
    y0: i32,
    w: i32,
    t: Vec<Tile>,
    f: Vec<Feature>,
    lane: Vec<bool>,
    rail: Vec<u8>,
    /// Timber sets, each on its north (west) cell.
    sup: Vec<Option<Support>>,
}

const DIRS: [(u8, i32, i32, u8); 4] = [(N, 0, -1, S), (E, 1, 0, W), (S, 0, 1, N), (W, -1, 0, E)];

impl Grid {
    fn new(get: &dyn Fn(i32, i32) -> Tile, seed: u32, x0: i32, y0: i32, w: i32) -> Self {
        let n = (w * w) as usize;
        let mut g = Grid { x0, y0, w, t: Vec::with_capacity(n), f: Vec::with_capacity(n), lane: Vec::with_capacity(n), rail: vec![0; n], sup: vec![None; n] };
        for y in y0..y0 + w {
            for x in x0..x0 + w {
                g.t.push(get(x, y));
                g.f.push(mines::feature_at(x, y, seed));
                g.lane.push(mines::lane_at(x, y, seed));
            }
        }
        g.tracks(seed);
        g.timber(seed);
        g
    }
    fn idx(&self, x: i32, y: i32) -> Option<usize> {
        let (lx, ly) = (x - self.x0, y - self.y0);
        (lx >= 0 && ly >= 0 && lx < self.w && ly < self.w).then(|| (ly * self.w + lx) as usize)
    }
    fn xy(&self, i: usize) -> (i32, i32) {
        (self.x0 + i as i32 % self.w, self.y0 + i as i32 / self.w)
    }
    fn at(&self, x: i32, y: i32) -> Tile {
        self.idx(x, y).map_or(Tile::CaveWall, |i| self.t[i])
    }
    fn feat(&self, x: i32, y: i32) -> Feature {
        self.idx(x, y).map_or(Feature::Rock, |i| self.f[i])
    }
    fn lane(&self, x: i32, y: i32) -> bool {
        self.idx(x, y).is_some_and(|i| self.lane[i])
    }
    fn rail(&self, x: i32, y: i32) -> u8 {
        self.idx(x, y).map_or(0, |i| self.rail[i])
    }
    /// May props stand here at all: off the crypts and the exit pockets.
    fn free(&self, x: i32, y: i32) -> bool {
        !crypt_near(x, y) && !near_exit(self, x, y, 2)
    }

    /// Track from `mines::rail_at`, kept off the exit pockets and the
    /// crypts. Where two runs lie side by side (1..=3 apart) the south
    /// (east) one is dropped and its ends join the kept one, so a wide
    /// working carries one track; a cart in a siding gets its spur.
    fn tracks(&mut self, seed: u32) {
        let n = self.t.len();
        let get = |r: &[u8], g: &Grid, x: i32, y: i32| g.idx(x, y).map_or(0, |i| r[i]);
        let mut r = vec![0u8; n];
        for (i, v) in r.iter_mut().enumerate() {
            let (x, y) = self.xy(i);
            if bed(self.t[i]) && self.free(x, y) {
                *v = mines::rail_at(x, y, seed).unwrap_or(0);
            }
        }
        // Bits pair up across every cut.
        let src = r.clone();
        for (i, v) in r.iter_mut().enumerate() {
            let (x, y) = self.xy(i);
            for (bit, dx, dy, back) in DIRS {
                if *v & bit != 0 && get(&src, self, x + dx, y + dy) & back == 0 {
                    *v &= !bit;
                }
            }
        }
        // Side by side: a segment with a twin 1..=3 cells north (west).
        let mut out = r.clone();
        let mut lost = vec![(0u8, 0i32); n];
        for i in 0..n {
            let (x, y) = self.xy(i);
            for (bit, back, (dx, dy), (tx, ty)) in [(E, W, (1, 0), (0, -1)), (S, N, (0, 1), (-1, 0))] {
                if r[i] & bit == 0 {
                    continue;
                }
                let Some(d) = (1..=3).find(|&d| get(&r, self, x + tx * d, y + ty * d) & bit != 0) else { continue };
                let Some(j) = self.idx(x + dx, y + dy) else { continue };
                out[i] &= !bit;
                out[j] &= !back;
                lost[i] = (lost[i].0 | bit, d);
                lost[j] = (lost[j].0 | back, d);
            }
        }
        // A run cut short joins the kept line across.
        for i in 0..n {
            let (bits, d) = lost[i];
            if bits == 0 || out[i] == 0 {
                continue;
            }
            let (x, y) = self.xy(i);
            let (tx, ty, up, down) = if bits & (E | W) != 0 { (0, -1, N, S) } else { (-1, 0, W, E) };
            let path: Vec<usize> = (0..=d).filter_map(|k| self.idx(x + tx * k, y + ty * k)).collect();
            if path.len() as i32 != d + 1 || path.iter().any(|&j| !bed(self.t[j])) {
                continue;
            }
            for (k, &j) in path.iter().enumerate() {
                out[j] |= if k == 0 { up } else if k as i32 == d { down } else { up | down };
            }
        }
        // Siding spurs: a cart on a niche's floor rock, the line two off.
        for i in 0..n {
            let (x, y) = self.xy(i);
            if self.t[i] != Tile::Rock || self.f[i] != Feature::Gallery || !self.free(x, y) {
                continue;
            }
            for (to, from, dx, dy, along) in [(S, N, 0, 1, E | W), (E, W, 1, 0, N | S)] {
                let (Some(a), Some(b)) = (self.idx(x + dx, y + dy), self.idx(x + 2 * dx, y + 2 * dy)) else { continue };
                if out[b] & along != 0 && out[a] == 0 && floor(self.t[a]) {
                    out[i] |= to;
                    out[a] |= to | from;
                    out[b] |= from;
                    break;
                }
            }
        }
        self.rail = out;
    }

    /// Timber sets from `mines::timber_at`, across galleries and drifts
    /// from wall to wall.
    fn timber(&mut self, seed: u32) {
        for i in 0..self.t.len() {
            let (x, y) = self.xy(i);
            if !matches!(self.f[i], Feature::Gallery | Feature::Drift) || !self.free(x, y) {
                continue;
            }
            let Some(along_x) = mines::timber_at(x, y, seed) else { continue };
            let (sx, sy) = if along_x { (0, 1) } else { (1, 0) };
            let reach = |s: i32| (1..=2).take_while(|&k| bed(self.at(x + sx * s * k, y + sy * s * k))).count() as i32;
            let (a, b) = (reach(-1), reach(1));
            if !wall(self.at(x - sx * (a + 1), y - sy * (a + 1))) || !wall(self.at(x + sx * (b + 1), y + sy * (b + 1))) {
                continue;
            }
            let (tx, ty) = (x - sx * a, y - sy * a);
            if let Some(j) = self.idx(tx, ty) {
                self.sup[j] = Some(Support { ns: along_x, span: (a + b + 1) as u8, sag: roll(tx, ty, seed, 0x5A6) < 0.18 });
            }
        }
    }
}

fn floor(t: Tile) -> bool {
    matches!(t, Tile::CaveFloor | Tile::Pebble)
}

/// Floor a track can be laid over: open floor and loose rock.
fn bed(t: Tile) -> bool {
    floor(t) || t == Tile::Rock
}

fn wall(t: Tile) -> bool {
    matches!(t, Tile::CaveWall | Tile::Stalactite | Tile::OreRock)
}

/// A wall a prop may back on to: not an ore face.
fn bare_wall(t: Tile) -> bool {
    matches!(t, Tile::CaveWall | Tile::Stalactite)
}

/// Keep clear of the two crypts (`world::mines_crypt_at`).
fn crypt_near(x: i32, y: i32) -> bool {
    ((-7..=7).contains(&x) && (-5..=5).contains(&y)) || ((17..=27).contains(&x) && (-4..=4).contains(&y))
}

fn near_exit(g: &Grid, x: i32, y: i32, r: i32) -> bool {
    (-r..=r).any(|dy| (-r..=r).any(|dx| g.at(x + dx, y + dy) == Tile::MineExit))
}

fn roll(x: i32, y: i32, seed: u32, salt: u32) -> f32 {
    r01(x, y, seed ^ salt.wrapping_mul(0x9E37_79B9))
}

/// What the layout says about one cell.
#[derive(Clone, Copy)]
struct Layout {
    feat: Feature,
    /// A hub: cavern, junction, grotto, camp, pool.
    room: bool,
    /// Floor walled on three sides.
    dead_end: bool,
    /// A gallery's or drift's niche, or the blind end of a drift.
    alcove: bool,
}

fn layout(g: &Grid, x: i32, y: i32) -> Layout {
    let feat = g.feat(x, y);
    let t = g.at(x, y);
    let walls4 = [(0, -1), (1, 0), (0, 1), (-1, 0)].iter().filter(|(a, b)| wall(g.at(x + a, y + b))).count();
    let walls8 = (-1..=1).flat_map(|b| (-1..=1).map(move |a| (a, b))).filter(|&(a, b)| wall(g.at(x + a, y + b))).count();
    let off_lane = !(-1..=1).any(|b| (-1..=1).any(|a| g.lane(x + a, y + b)));
    let alcove = matches!(feat, Feature::Gallery | Feature::Drift) && (off_lane || (feat == Feature::Drift && walls8 >= 5));
    Layout {
        feat,
        room: matches!(feat, Feature::Cavern | Feature::Junction | Feature::Grotto | Feature::Camp | Feature::Pool),
        dead_end: floor(t) && walls4 == 3,
        alcove,
    }
}

// ---- placement --------------------------------------------------------

fn ore_of(x: i32, y: i32, seed: u32) -> u8 {
    let o = crate::mining::ore_at_vein(x, y, Dimension::Mines, seed);
    crate::mining::ORES.iter().position(|d| d.name == o.name).unwrap_or(0) as u8
}

fn pick<T: Copy>(r: f32, table: &[(T, f32)]) -> Option<T> {
    let mut acc = 0.0;
    for &(v, w) in table {
        acc += w;
        if r < acc {
            return Some(v);
        }
    }
    None
}

/// One cell's props. Pure in the grid and the seed.
fn plan_cell(g: &Grid, x: i32, y: i32, seed: u32) -> Cell {
    let mut c = place(g, x, y, seed);
    if c.item.is_none() {
        c.side = 0;
    }
    c
}

fn place(g: &Grid, x: i32, y: i32, seed: u32) -> Cell {
    use Item::*;
    let t = g.at(x, y);
    let mut c = Cell::default();
    if t == Tile::MineExit {
        c.item = Some(ExitShaft);
        return c;
    }
    if !bed(t) || !g.free(x, y) {
        return c;
    }
    let l = layout(g, x, y);
    c.rail = g.rail(x, y);
    let h = c.rail & (E | W);
    if h == E || h == W {
        c.stop |= if h == E { W } else { E };
    }
    let v = c.rail & (N | S);
    if v == N || v == S {
        c.stop |= if v == N { S } else { N };
    }
    // A lone bit each way is a bend; three or four is a set of points.
    if c.rail.count_ones() == 2 && h != 0 && v != 0 {
        c.stop = 0;
    }
    c.switch = c.rail.count_ones() >= 3;
    if let Some(s) = g.idx(x, y).and_then(|i| g.sup[i]) {
        if c.rail == 0 || s.span >= 2 {
            c.support = Some(s);
        }
    }
    let r = roll(x, y, seed, 0x17E);
    // The camera looks from the south-east: a wall there hides the cell.
    let seen = !wall(g.at(x, y + 1)) && !wall(g.at(x + 1, y)) && !wall(g.at(x + 1, y + 1));
    // A dead end whose mouth faces the camera.
    let pocket = wall(g.at(x, y - 1)) && wall(g.at(x - 1, y)) && (wall(g.at(x, y + 1)) != wall(g.at(x + 1, y)));
    if t == Tile::Rock {
        let load = ore_of(x, y, seed) + 1;
        // The shaft column: one headframe over all four cells, on the
        // south-east one, the cell the camera sees.
        if l.feat == Feature::Shaft {
            let last = g.feat(x + 1, y) != Feature::Shaft && g.feat(x, y + 1) != Feature::Shaft;
            c.item = Some(if last { Headframe } else { ShaftFoot });
            return c;
        }
        if c.rail != 0 {
            c.item = pick(r, &[(Cart { load }, 0.5), (Cart { load: 0 }, 0.35), (TippedCart { load }, 0.15)]);
            return c;
        }
        if !seen && !pocket {
            return c;
        }
        let backed = bare_wall(g.at(x, y - 1)) || bare_wall(g.at(x - 1, y));
        c.item = match l.feat {
            Feature::Camp => {
                // The kit's set places first, then whatever else by hash.
                let k = mines::hubs_near(x, y, 4, seed)
                    .into_iter()
                    .filter(|h| h.kind == mines::HubKind::Camp)
                    .find_map(|h| mines::CAMP_KIT.iter().position(|&(dx, dy)| (h.x + dx, h.y + dy) == (x, y)));
                match k {
                    Some(0) => Some(Table),
                    Some(1) => Some(ToolRack),
                    _ => pick(r, &[(Crates, 0.3), (Barrels, 0.3), (Wheelbarrow, 0.2), (OrePile { ore: load - 1 }, 0.2)]),
                }
            }
            // Mostly rubble; now and then what it fell on.
            Feature::Collapse => pick(r, &[(BuriedCart, 0.10), (TippedCart { load }, 0.05)]),
            _ if pocket => pick(r, &[(BuriedCart, 0.30), (Crates, 0.15), (OrePile { ore: load - 1 }, 0.15)]),
            // Natural caverns keep most of their boulders.
            _ if l.room => pick(r, &[(Winze, 0.07), (OrePile { ore: load - 1 }, 0.08), (Crates, 0.05), (Barrels, 0.04), (Wheelbarrow, 0.04)]),
            _ if backed => pick(r, &[(Platform, 0.08), (OrePile { ore: load - 1 }, 0.08), (Crates, 0.06), (ToolRack, 0.05)]),
            _ => pick(r, &[(OrePile { ore: load - 1 }, 0.08), (Wheelbarrow, 0.05), (Crates, 0.05)]),
        };
        return c;
    }
    // Walkable floor: wall-side and visual-only, never on the track, a
    // timber cell or a lane.
    if c.rail != 0 || c.support.is_some() {
        return c;
    }
    let lane = g.lane(x, y);
    let wn = bare_wall(g.at(x, y - 1));
    let ww = bare_wall(g.at(x - 1, y));
    if l.dead_end && pocket && !lane && r < 0.45 {
        c.item = Some(Bones);
        c.side = N;
        return c;
    }
    if !seen || lane {
        return c;
    }
    if wn && ww && r < 0.30 {
        c.item = Some(Cobweb);
        c.side = N;
        return c;
    }
    if !wn && !ww {
        // Out in the open: only the platelayers' leavings by the track.
        let by_track = [(0, -1), (1, 0), (0, 1), (-1, 0)].iter().any(|(a, b)| g.rail(x + a, y + b) != 0);
        if by_track && r < 0.06 {
            c.item = pick(roll(x, y, seed, 0x2B8), &[(Sleepers, 0.4), (Rope, 0.2), (Bucket, 0.2), (Sack, 0.2)]);
        }
        return c;
    }
    c.side = if wn && (!ww || roll(x, y, seed, 0x51D) < 0.5) { N } else { W };
    let r2 = roll(x, y, seed, 0x2B7);
    // Niches and drift ends: the working face's kit.
    if l.alcove {
        if r < 0.55 {
            c.item = pick(r2, &[(Tools, 0.22), (Sledge, 0.12), (Bucket, 0.12), (Chalk, 0.12), (Barrel, 0.12), (Crate, 0.12), (Ladder, 0.08), (Sack, 0.10)]);
        }
        return c;
    }
    if l.feat == Feature::Camp {
        if r < 0.5 {
            c.item = pick(r2, &[(Sack, 0.22), (Barrel, 0.18), (Crate, 0.18), (Bucket, 0.12), (Rope, 0.10), (Tools, 0.10), (Sign, 0.10)]);
        }
        return c;
    }
    // Busier near the track's ends and points, and in big rooms.
    let mut busy = if l.room { 0.10 } else { 0.05 };
    'scan: for dy in -2..=2 {
        for dx in -2..=2 {
            let o = g.rail(x + dx, y + dy);
            if o.count_ones() == 1 || o.count_ones() >= 3 {
                busy += 0.12;
                break 'scan;
            }
        }
    }
    if r >= busy {
        return c;
    }
    c.item = pick(
        r2,
        &[
            (Ladder, 0.08),
            (Tools, 0.13),
            (Sign, 0.06),
            (Chalk, 0.07),
            (Mushrooms, 0.09),
            (Rope, 0.08),
            (Bucket, 0.08),
            (Sack, 0.09),
            (Barrel, 0.10),
            (Crate, 0.11),
            (Sledge, 0.06),
            (Bones, 0.05),
        ],
    );
    c
}

/// Plan the chunk `(cx, cy)`, cell `(x, y)` at `[(y - cy*CH) * CH + x - cx*CH]`.
pub(crate) fn plan_chunk(get: &dyn Fn(i32, i32) -> Tile, seed: u32, cx: i32, cy: i32) -> Vec<Cell> {
    let (x0, y0) = (cx * CH, cy * CH);
    let g = Grid::new(get, seed, x0 - MARGIN, y0 - MARGIN, CH + 2 * MARGIN);
    let mut out = Vec::with_capacity((CH * CH) as usize);
    for y in y0..y0 + CH {
        for x in x0..x0 + CH {
            out.push(plan_cell(&g, x, y, seed));
        }
    }
    out
}

type Chunks = HashMap<(i32, i32, u32), Arc<Vec<Cell>>>;
static CACHE: Mutex<Option<Chunks>> = Mutex::new(None);

fn chunk(world: &World, cx: i32, cy: i32) -> Arc<Vec<Cell>> {
    let key = (cx, cy, world.seed);
    if let Some(c) = CACHE.lock().unwrap().as_ref().and_then(|m| m.get(&key)) {
        return c.clone();
    }
    let c = Arc::new(plan_chunk(&|x, y| world.get(x, y), world.seed, cx, cy));
    let mut g = CACHE.lock().unwrap();
    let m = g.get_or_insert_with(HashMap::new);
    if m.len() > 512 {
        m.clear();
    }
    m.insert(key, c.clone());
    c
}

/// The cell's props, or `None` off the Mines or on a bare cell.
#[cfg(test)]
pub(crate) fn cell_at(world: &World, x: i32, y: i32) -> Option<Cell> {
    if world.dim != Dimension::Mines {
        return None;
    }
    let c = chunk(world, x.div_euclid(CH), y.div_euclid(CH))[(y.rem_euclid(CH) * CH + x.rem_euclid(CH)) as usize];
    (!c.is_empty()).then_some(c)
}

#[cfg(test)]
pub(crate) static OFF: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The chunks under one frame, taken once so the object pass reads them
/// without the lock.
pub(super) struct Window {
    cx0: i32,
    cy0: i32,
    nx: i32,
    ny: i32,
    c: Vec<Arc<Vec<Cell>>>,
}

impl Window {
    pub(super) fn new(world: &World, player: (i32, i32), reach: i32) -> Self {
        #[cfg(test)]
        let off = OFF.load(std::sync::atomic::Ordering::Relaxed);
        #[cfg(not(test))]
        let off = false;
        if world.dim != Dimension::Mines || off {
            return Window { cx0: 0, cy0: 0, nx: 0, ny: 0, c: Vec::new() };
        }
        let cx0 = (player.0 - reach).div_euclid(CH);
        let cy0 = (player.1 - reach).div_euclid(CH);
        let nx = (player.0 + reach).div_euclid(CH) - cx0 + 1;
        let ny = (player.1 + reach).div_euclid(CH) - cy0 + 1;
        let mut c = Vec::with_capacity((nx * ny) as usize);
        for j in 0..ny {
            for i in 0..nx {
                c.push(chunk(world, cx0 + i, cy0 + j));
            }
        }
        Window { cx0, cy0, nx, ny, c }
    }

    /// A timber set stands over (x, y): any cell its cap spans.
    pub(super) fn timbered(&self, x: i32, y: i32) -> bool {
        (0..5).any(|k| {
            let n = self.get(x, y - k).and_then(|c| c.support).is_some_and(|s| s.ns && s.span as i32 > k);
            n || self.get(x - k, y).and_then(|c| c.support).is_some_and(|s| !s.ns && s.span as i32 > k)
        })
    }

    pub(super) fn get(&self, x: i32, y: i32) -> Option<Cell> {
        let (i, j) = (x.div_euclid(CH) - self.cx0, y.div_euclid(CH) - self.cy0);
        if i < 0 || j < 0 || i >= self.nx || j >= self.ny {
            return None;
        }
        let c = self.c[(j * self.nx + i) as usize][(y.rem_euclid(CH) * CH + x.rem_euclid(CH)) as usize];
        (!c.is_empty()).then_some(c)
    }
}

// ---- models -----------------------------------------------------------

const TIMBER: [f32; 3] = [0.46, 0.32, 0.19];
const OLDWOOD: [f32; 3] = [0.34, 0.25, 0.17];
const PLANK: [f32; 3] = [0.60, 0.45, 0.28];
const IRON: [f32; 3] = [0.30, 0.29, 0.30];
const STEEL: [f32; 3] = [0.52, 0.52, 0.54];
const RUST: [f32; 3] = [0.58, 0.31, 0.17];
const ROPE: [f32; 3] = [0.74, 0.64, 0.44];
const BURLAP: [f32; 3] = [0.64, 0.54, 0.38];
const SPOIL: [f32; 3] = [0.38, 0.35, 0.33];
const BONE: [f32; 3] = [0.86, 0.82, 0.70];
const DARK: [f32; 3] = [0.03, 0.025, 0.02];

fn ore_rgb(i: u8) -> [f32; 3] {
    match crate::mining::ORES.get(i as usize).map(|o| o.color) {
        Some(ratatui::style::Color::Rgb(r, g, b)) => [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0],
        _ => [0.5, 0.5, 0.52],
    }
}

fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn mul(a: [f32; 3], s: f32) -> [f32; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn unit(a: [f32; 3]) -> [f32; 3] {
    let l = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt().max(1e-6);
    mul(a, 1.0 / l)
}
fn v3(a: [f32; 3]) -> V3 {
    V3::new(a[0], a[1], a[2])
}

/// A local frame: origin and three axes, all in model space.
#[derive(Clone, Copy)]
struct Fr {
    o: [f32; 3],
    ax: [[f32; 3]; 3],
}

impl Fr {
    fn up(o: [f32; 3]) -> Self {
        Fr { o, ax: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]] }
    }
    /// Turned `a` radians about the vertical.
    fn yaw(o: [f32; 3], a: f32) -> Self {
        let (s, c) = a.sin_cos();
        Fr { o, ax: [[c, 0.0, -s], [0.0, 1.0, 0.0], [s, 0.0, c]] }
    }
    /// Rolled `a` radians about its own x axis.
    fn roll(self, a: f32) -> Self {
        let (s, c) = a.sin_cos();
        let [x, y, z] = self.ax;
        Fr { o: self.o, ax: [x, add(mul(y, c), mul(z, s)), add(mul(z, c), mul(y, -s))] }
    }
    /// Pitched `a` radians about its own z axis.
    fn pitch(self, a: f32) -> Self {
        let (s, c) = a.sin_cos();
        let [x, y, z] = self.ax;
        Fr { o: self.o, ax: [add(mul(x, c), mul(y, s)), add(mul(y, c), mul(x, -s)), z] }
    }
    fn at(&self, p: [f32; 3]) -> [f32; 3] {
        add(self.o, add(mul(self.ax[0], p[0]), add(mul(self.ax[1], p[1]), mul(self.ax[2], p[2]))))
    }
}

impl<SH, G> Site<'_, SH, G>
where
    SH: Fn(V3, [f32; 3], f32) -> [f32; 3],
    G: Fn(f32, f32) -> f32,
{
    /// Oriented box: centre and half extents in frame `f`.
    fn m_box(&self, t: &mut Mesh, f: &Fr, c: [f32; 3], h: [f32; 3], col: [f32; 3]) {
        for i in 0..3 {
            let (j, k) = ((i + 1) % 3, (i + 2) % 3);
            for s in [-1.0f32, 1.0] {
                let mut e = [0.0; 3];
                e[i] = s * h[i];
                let q = [(1.0, 1.0), (1.0, -1.0), (-1.0, -1.0), (-1.0, 1.0)].map(|(a, b): (f32, f32)| {
                    let mut p = add(c, e);
                    p[j] += a * h[j];
                    p[k] += b * h[k];
                    f.at(p)
                });
                let n = mul(f.ax[i], s);
                let lit = if n[1] > 0.5 { mul(col, 1.08) } else { col };
                self.face(t, q, v3(n), lit, true);
            }
        }
    }

    /// Round pole between two model points.
    fn m_pole(&self, t: &mut Mesh, a: [f32; 3], b: [f32; 3], r: f32, col: [f32; 3]) {
        self.pole(t, a, b, r, r, col);
    }

    /// Flat polygon disc in the plane of `u`, `v`, camera side only.
    #[allow(clippy::too_many_arguments)]
    fn m_ring(&self, t: &mut Mesh, c: [f32; 3], u: [f32; 3], v: [f32; 3], r: f32, n: usize, col: [f32; 3]) {
        let nrm = v3(unit(cross(u, v)));
        let nrm = if self.rn(nrm).dot(TOCAM) < 0.0 { V3::new(-nrm.x, -nrm.y, -nrm.z) } else { nrm };
        let rgb = (self.shade)(self.rn(nrm), col, self.occ);
        let ctr = self.p(c[0], c[1], c[2]);
        let pt = |k: usize| {
            let a = TAU * k as f32 / n as f32;
            let q = add(c, add(mul(u, a.cos() * r), mul(v, a.sin() * r)));
            self.p(q[0], q[1], q[2])
        };
        for k in 0..n {
            t.tri(ctr, pt(k), pt(k + 1), rgb);
        }
    }

    /// Tapered tub: a cart body or a barrow tray. Bottom half-extents
    /// `b`, top `tp`, depth `d`, in frame `f`; open top shows `inner`.
    #[allow(clippy::too_many_arguments)]
    fn m_tub(&self, t: &mut Mesh, f: &Fr, b: (f32, f32), tp: (f32, f32), d: f32, col: [f32; 3], inner: [f32; 3]) {
        let lo = |x: f32, z: f32| f.at([x * b.0, 0.0, z * b.1]);
        let hi = |x: f32, z: f32| f.at([x * tp.0, d, z * tp.1]);
        let ctr = f.at([0.0, d * 0.5, 0.0]);
        for (a, c) in [((1.0, 1.0), (1.0, -1.0)), ((1.0, -1.0), (-1.0, -1.0)), ((-1.0, -1.0), (-1.0, 1.0)), ((-1.0, 1.0), (1.0, 1.0))] {
            let q = [lo(a.0, a.1), lo(c.0, c.1), hi(c.0, c.1), hi(a.0, a.1)];
            let mut n = unit(cross(add(q[1], mul(q[0], -1.0)), add(q[3], mul(q[0], -1.0))));
            let mid = mul(add(add(q[0], q[1]), add(q[2], q[3])), 0.25);
            if (0..3).map(|i| n[i] * (mid[i] - ctr[i])).sum::<f32>() < 0.0 {
                n = mul(n, -1.0);
            }
            self.face(t, q, v3(n), col, true);
            // The far walls' inside shows over the rim.
            let n_in = mul(n, -1.0);
            if self.rn(v3(n_in)).dot(TOCAM) > 0.0 {
                self.face(t, q, v3(n_in), mul(col, 0.55), false);
            }
        }
        let fl = [lo(1.0, 1.0), lo(1.0, -1.0), lo(-1.0, -1.0), lo(-1.0, 1.0)].map(|p| add(p, mul(f.ax[1], 0.02)));
        self.face(t, fl, v3(f.ax[1]), inner, false);
        // Rim: a flat iron band round the lip.
        let band = mul(IRON, 1.1);
        for (a, c) in [((1.0, 1.0), (1.0, -1.0)), ((-1.0, -1.0), (-1.0, 1.0))] {
            let (p, q) = (hi(a.0, a.1), hi(c.0, c.1));
            self.m_pole(t, p, q, 0.028, band);
        }
        for (a, c) in [((1.0, -1.0), (-1.0, -1.0)), ((-1.0, 1.0), (1.0, 1.0))] {
            self.m_pole(t, hi(a.0, a.1), hi(c.0, c.1), 0.028, band);
        }
    }

    fn m_stone(&self, t: &mut Mesh, p: [f32; 3], rad: f32, tall: f32, col: [f32; 3], salt: u32) {
        boulder(t, self.cam, self.v(p[0], p[1], p[2]), rad, tall, 0.55, 5, h2(self.wx, self.wy, salt), col, self.occ, self.shade);
    }

    /// A lumpy heap of ore and gangue on a point.
    fn m_heap(&self, t: &mut Mesh, c: [f32; 3], rad: f32, ore: [f32; 3], n: u32) {
        for k in 0..n {
            let a = TAU * (k as f32 / n as f32 + self.r(0x300 + k));
            let rr = rad * (0.25 + 0.7 * self.r(0x320 + k));
            let rise = (1.0 - rr / rad) * rad * 0.9;
            let col = if k % 3 == 1 { SPOIL } else { jit(ore, self.wx + k as i32, self.wy, 0x330, 0.10) };
            self.m_stone(t, [c[0] + a.cos() * rr, c[1] + rise, c[2] + a.sin() * rr], rad * 0.42, rad * 0.5, col, 0x340 + k);
        }
    }

    fn m_wheel(&self, t: &mut Mesh, c: [f32; 3], u: [f32; 3], v: [f32; 3], r: f32) {
        self.m_ring(t, c, u, v, r, if self.detail { 8 } else { 6 }, IRON);
        let n = unit(cross(u, v));
        let n = if self.rn(v3(n)).dot(TOCAM) < 0.0 { mul(n, -1.0) } else { n };
        self.m_ring(t, add(c, mul(n, 0.012)), u, v, r * 0.35, 5, STEEL);
    }

    fn m_barrel(&self, t: &mut Mesh, f: &Fr, x: f32, z: f32, tall: f32, salt: u32) {
        let wood = jit(TIMBER, self.wx, self.wy + salt as i32, 0x400, 0.12);
        let a = f.at([x, 0.0, z]);
        let m = f.at([x, tall * 0.5, z]);
        let b = f.at([x, tall, z]);
        self.pole(t, a, m, 0.13, 0.16, wood);
        self.pole(t, m, b, 0.16, 0.13, wood);
        for y in [0.12, 0.88] {
            let p = f.at([x, tall * y, z]);
            self.pole(t, add(p, mul(f.ax[1], -0.02)), add(p, mul(f.ax[1], 0.02)), 0.155, 0.155, IRON);
        }
        self.m_ring(t, b, f.ax[0], f.ax[2], 0.13, 7, mul(wood, 1.15));
    }

    fn m_crate(&self, t: &mut Mesh, f: &Fr, c: [f32; 3], h: f32, salt: u32) {
        let wood = jit(PLANK, self.wx + salt as i32, self.wy, 0x410, 0.12);
        self.m_box(t, f, [c[0], c[1] + h, c[2]], [h, h, h], wood);
        let edge = mul(wood, 0.62);
        // Battens on the two faces the camera sees.
        for s in [-1.0f32, 1.0] {
            self.m_box(t, f, [c[0] + s * (h - 0.025), c[1] + h, c[2] + h + 0.01], [0.025, h, 0.012], edge);
            self.m_box(t, f, [c[0] + h + 0.01, c[1] + h, c[2] + s * (h - 0.025)], [0.012, h, 0.025], edge);
        }
        let df = Fr { o: f.at([c[0], c[1] + h, c[2] + h + 0.012]), ax: f.ax }.pitch((1.0f32).atan2(1.0));
        self.m_box(t, &df, [0.0, 0.0, 0.0], [h * 1.30, 0.022, 0.01], edge);
    }

    /// A long-handled tool leaning from `foot` to `top`.
    fn m_tool(&self, t: &mut Mesh, foot: [f32; 3], top: [f32; 3], kind: u8) {
        let handle = jit(PLANK, self.wx, self.wy + kind as i32, 0x420, 0.10);
        self.m_pole(t, foot, top, 0.026, handle);
        let d = unit(add(top, mul(foot, -1.0)));
        let side = unit(cross(d, [0.0, 0.0, 1.0]));
        let side = if side[0].abs() + side[1].abs() < 0.1 { [1.0, 0.0, 0.0] } else { side };
        let nrm = unit(cross(side, d));
        let f = |o| Fr { o, ax: [side, d, nrm] };
        match kind {
            // Pick: a curved head across the top.
            0 => {
                let o = add(top, mul(d, -0.02));
                let fr = f(o);
                self.m_box(t, &fr.pitch(0.18), [0.09, -0.012, 0.0], [0.10, 0.026, 0.026], STEEL);
                self.m_box(t, &fr.pitch(-0.18), [-0.09, -0.012, 0.0], [0.10, 0.026, 0.026], STEEL);
            }
            // Shovel: blade at the foot.
            1 => {
                let fr = f(add(foot, mul(d, 0.10)));
                self.m_box(t, &fr, [0.0, 0.0, 0.0], [0.085, 0.11, 0.012], STEEL);
            }
            // Sledgehammer: a block head at the top.
            _ => {
                let fr = f(top);
                self.m_box(t, &fr, [0.0, 0.0, 0.0], [0.035, 0.08, 0.045], IRON);
            }
        }
    }

    fn m_ladder(&self, t: &mut Mesh, foot: [f32; 3], top: [f32; 3], half: f32, rungs: u32) {
        let wood = jit(TIMBER, self.wx, self.wy, 0x430, 0.10);
        let d = add(top, mul(foot, -1.0));
        let side = unit(cross(d, [0.0, 1.0, 0.0]));
        let side = if side[0].abs() + side[2].abs() < 0.1 { [1.0, 0.0, 0.0] } else { side };
        for s in [-1.0f32, 1.0] {
            self.m_pole(t, add(foot, mul(side, s * half)), add(top, mul(side, s * half)), 0.034, wood);
        }
        for k in 1..=rungs {
            let p = add(foot, mul(d, k as f32 / (rungs + 1) as f32));
            self.m_pole(t, add(p, mul(side, -half)), add(p, mul(side, half)), 0.022, mul(wood, 0.9));
        }
    }

    // ---- track and timbering --------------------------------------

    fn m_rails(&self, t: &mut Mesh, c: &Cell) {
        let sleeper = jit(OLDWOOD, self.wx, self.wy, 0x500, 0.12);
        let rail = [0.62, 0.60, 0.58];
        for ns in [false, true] {
            let (lo_b, hi_b) = if ns { (N, S) } else { (W, E) };
            if c.rail & (lo_b | hi_b) == 0 {
                continue;
            }
            let a = if c.rail & lo_b != 0 { -0.5 } else { -0.3 };
            let b = if c.rail & hi_b != 0 { 0.5 } else { 0.3 };
            // Model point at `along` the track and `off` across it.
            let m = |along: f32, off: f32| if ns { (off, along) } else { (along, off) };
            let gy = |along: f32, off: f32| {
                let (x, z) = m(along, off);
                self.g(x, z)
            };
            let slp: &[f32] = if self.detail { &[-0.33, 0.0, 0.33] } else { &[0.0] };
            for &s in slp {
                if s < a - 0.01 || s > b + 0.01 {
                    continue;
                }
                let y = gy(s, 0.0);
                let (x0, z0) = m(s - 0.07, -0.28);
                let (x1, z1) = m(s + 0.07, 0.28);
                self.bx(t, [x0, y - 0.02, z0], [x1, y + 0.045, z1], sleeper);
            }
            for off in [-0.16f32, 0.16] {
                for (p, q) in [(a, 0.0f32), (0.0, b)] {
                    if q - p < 0.01 {
                        continue;
                    }
                    let y = gy((p + q) * 0.5, off) + 0.045;
                    let (x0, z0) = m(p, off - 0.035);
                    let (x1, z1) = m(q, off + 0.035);
                    self.bx(t, [x0, y, z0], [x1, y + 0.05, z1], rail);
                }
            }
        }
        // Buffer stops where the track ends.
        for (bit, dx, dz) in [(N, 0.0f32, -1.0f32), (S, 0.0, 1.0), (W, -1.0, 0.0), (E, 1.0, 0.0)] {
            if c.stop & bit == 0 {
                continue;
            }
            let (ax, az) = (dx * 0.34, dz * 0.34);
            let (sx, sz) = (dz.abs(), dx.abs());
            let y = self.g(ax, az);
            for s in [-1.0f32, 1.0] {
                let (px, pz) = (ax + sx * s * 0.20, az + sz * s * 0.20);
                self.bx(t, [px - 0.045, y, pz - 0.045], [px + 0.045, y + 0.34, pz + 0.045], TIMBER);
                // A strut back along the track.
                self.m_pole(t, [px - dx * 0.22, y, pz - dz * 0.22], [px, y + 0.26, pz], 0.025, OLDWOOD);
            }
            let (h0, h1) = ([ax - sx * 0.30 - dx * 0.05, y + 0.20, az - sz * 0.30 - dz * 0.05], [ax + sx * 0.30 + dx * 0.05, y + 0.34, az + sz * 0.30 + dz * 0.05]);
            self.bx(t, h0, h1, [0.62, 0.16, 0.12]);
            self.bx(t, [h0[0] + sx * 0.12, h0[1] - 0.001, h0[2] + sz * 0.12], [h1[0] - sx * 0.12, h1[1] + 0.003, h1[2] - sz * 0.12], [0.86, 0.82, 0.74]);
        }
        if c.switch && self.detail {
            let (x, z) = (0.36, 0.38);
            let y = self.g(x, z);
            self.bx(t, [x - 0.06, y, z - 0.06], [x + 0.06, y + 0.12, z + 0.06], IRON);
            let lean = if self.r(0x510) < 0.5 { -0.14 } else { 0.14 };
            self.m_pole(t, [x, y + 0.10, z], [x + lean, y + 0.46, z], 0.024, IRON);
            self.bx(t, [x + lean - 0.04, y + 0.44, z - 0.04], [x + lean + 0.04, y + 0.52, z + 0.04], [0.70, 0.14, 0.10]);
        }
    }

    fn m_support(&self, t: &mut Mesh, s: Support) {
        let wood = jit(TIMBER, self.wx, self.wy, 0x600, 0.14);
        let tall = 1.22 + 0.10 * self.r(0x601);
        let span = s.span as f32;
        // (along gallery, across) to model x, z.
        let m = |a: f32, b: f32| if s.ns { [a, b] } else { [b, a] };
        let (b0, b1) = (-0.42, span - 0.58);
        for (k, b) in [b0, b1].into_iter().enumerate() {
            let lean = (self.r(0x602 + k as u32) - 0.5) * 0.08 + if k == 0 { 0.03 } else { -0.03 };
            let [x, z] = m(0.0, b);
            let [tx, tz] = m(0.0, b + lean);
            let y = self.g(x, z);
            self.m_pole(t, [x, y - 0.02, z], [tx, tall, tz], 0.075, wood);
            // A wedge driven in at the head.
            let [wx, wz] = m(0.0, b + lean + if k == 0 { 0.06 } else { -0.06 });
            self.bx(t, [wx - 0.04, tall - 0.12, wz - 0.04], [wx + 0.04, tall, wz + 0.04], mul(wood, 0.8));
        }
        let (c0, c1) = (-0.5, span - 0.5);
        if s.sag {
            let mid = (c0 + c1) * 0.5;
            let dip = 0.14;
            for (p, q) in [(c0, mid), (mid, c1)] {
                let ya = if p == c0 { tall + 0.08 } else { tall + 0.08 - dip };
                let yb = if q == c1 { tall + 0.08 } else { tall + 0.08 - dip };
                let [ax, az] = m(0.0, p);
                let [bx, bz] = m(0.0, q);
                self.m_pole(t, [ax, ya, az], [bx, yb, bz], 0.085, mul(wood, 0.9));
            }
            // The crack, and a prop post set under it in a hurry.
            let [mx, mz] = m(0.0, mid);
            self.bx(t, [mx - 0.03, tall - dip + 0.02, mz - 0.03], [mx + 0.03, tall - dip + 0.16, mz + 0.03], DARK);
            if span >= 2.0 {
                let y = self.g(mx, mz);
                self.m_pole(t, [mx + 0.05, y, mz + 0.05], [mx, tall - dip, mz], 0.055, jit(PLANK, self.wx, self.wy, 0x603, 0.1));
            }
        } else {
            let [ax, az] = m(-0.09, c0);
            let [bx, bz] = m(0.09, c1);
            self.bx(t, [ax, tall, az], [bx, tall + 0.17, bz], wood);
        }
        // Lagging boards over the cap, against the back.
        if self.detail {
            for k in 0..(s.span as i32 * 2) {
                let b = c0 + 0.25 + 0.5 * k as f32;
                let [ax, az] = m(-0.16, b - 0.2);
                let [bx, bz] = m(0.16, b + 0.2);
                let y = tall + 0.17 + if s.sag { -0.06 } else { 0.0 };
                self.bx(t, [ax, y, az], [bx, y + 0.04, bz], jit(OLDWOOD, self.wx + k, self.wy, 0x604, 0.15));
            }
        }
    }

    // ---- blockers -----------------------------------------------------

    fn m_cart(&self, t: &mut Mesh, sh: &mut Mesh, f: &Fr, load: u8, sunk: f32) {
        let body = jit(if self.r(0x700) < 0.7 { RUST } else { [0.30, 0.36, 0.34] }, self.wx, self.wy, 0x701, 0.08);
        let base = Fr { o: f.at([0.0, 0.16 - sunk, 0.0]), ax: f.ax };
        self.m_tub(t, &base, (0.24, 0.17), (0.31, 0.23), 0.36, body, [0.10, 0.07, 0.05]);
        // Chassis and axles.
        self.m_box(t, &base, [0.0, -0.03, 0.0], [0.27, 0.03, 0.12], IRON);
        for s in [-1.0f32, 1.0] {
            let o = base.at([s * 0.30, 0.10, 0.0]);
            self.m_box(t, &Fr { o, ax: base.ax }, [0.0, 0.0, 0.0], [0.03, 0.04, 0.06], IRON);
            for sz in [-1.0f32, 1.0] {
                let c = base.at([s * 0.16, -0.05, sz * 0.20]);
                self.m_wheel(t, c, base.ax[0], base.ax[1], 0.105);
            }
        }
        if load > 0 {
            self.m_heap(t, base.at([0.0, 0.30, 0.0]), 0.22, ore_rgb(load - 1), 6);
        }
        self.lozenge(sh, f.o[0], f.o[2], 0.34, 0.5, 0.30, 0.6);
    }

    fn m_tipped(&self, t: &mut Mesh, f: &Fr, load: u8) {
        let body = jit(RUST, self.wx, self.wy, 0x711, 0.10);
        let lie = f.roll(1.62);
        let base = Fr { o: f.at([0.0, 0.23, -0.06]), ax: lie.ax };
        self.m_tub(t, &base, (0.24, 0.17), (0.31, 0.23), 0.36, body, [0.10, 0.07, 0.05]);
        self.m_box(t, &base, [0.0, -0.03, 0.0], [0.27, 0.03, 0.12], IRON);
        for s in [-1.0f32, 1.0] {
            let c = base.at([s * 0.16, -0.05, -0.20]);
            self.m_wheel(t, c, base.ax[0], base.ax[1], 0.105);
        }
        // One wheel off and lying by it, the load spilt out the open top.
        self.m_wheel(t, f.at([0.34, 0.02, -0.30]), f.ax[0], f.ax[2], 0.105);
        let ore = if load > 0 { ore_rgb(load - 1) } else { SPOIL };
        self.m_heap(t, f.at([0.0, 0.0, 0.34]), 0.24, ore, 7);
    }

    fn m_buried(&self, t: &mut Mesh, f: &Fr) {
        let tilt = Fr { o: f.at([-0.10, 0.02, 0.0]), ax: f.ax }.pitch(-0.32);
        self.m_tub(t, &tilt, (0.24, 0.17), (0.31, 0.23), 0.36, jit(RUST, self.wx, self.wy, 0x721, 0.1), SPOIL);
        self.m_wheel(t, tilt.at([-0.16, 0.0, 0.21]), tilt.ax[0], tilt.ax[1], 0.105);
        // A fall of rock over the nose, and the cap beam that let go.
        for k in 0..8u32 {
            let a = TAU * k as f32 / 8.0 + self.r(0x722 + k);
            let rr = 0.12 + 0.26 * self.r(0x730 + k);
            let p = f.at([0.18 + a.cos() * rr, 0.10 + (0.4 - rr) * 0.55, a.sin() * rr * 0.9]);
            self.m_stone(t, p, 0.13 + 0.06 * self.r(0x740 + k), 0.16, jit(SPOIL, self.wx + k as i32, self.wy, 0x741, 0.12), 0x750 + k);
        }
        self.m_pole(t, f.at([-0.42, 0.04, 0.34]), f.at([0.46, 0.50, -0.30]), 0.07, OLDWOOD);
        self.m_pole(t, f.at([0.30, 0.02, 0.38]), f.at([0.55, 0.12, 0.10]), 0.06, mul(OLDWOOD, 0.85));
    }

    fn m_wheelbarrow(&self, t: &mut Mesh, f: &Fr) {
        let tray = Fr { o: f.at([0.0, 0.17, 0.0]), ax: f.ax }.pitch(-0.12);
        self.m_tub(t, &tray, (0.14, 0.12), (0.24, 0.19), 0.16, jit([0.36, 0.40, 0.38], self.wx, self.wy, 0x761, 0.1), [0.16, 0.14, 0.12]);
        if self.r(0x762) < 0.6 {
            self.m_heap(t, tray.at([0.0, 0.12, 0.0]), 0.15, SPOIL, 4);
        }
        self.m_wheel(t, f.at([0.30, 0.11, 0.0]), f.ax[0], f.ax[1], 0.11);
        for s in [-1.0f32, 1.0] {
            self.m_pole(t, f.at([0.30, 0.11, s * 0.04]), f.at([-0.50, 0.30, s * 0.17]), 0.022, PLANK);
            self.m_pole(t, f.at([-0.16, 0.16, s * 0.13]), f.at([-0.18, 0.0, s * 0.14]), 0.02, IRON);
        }
    }

    fn m_crates(&self, t: &mut Mesh, sh: &mut Mesh, f: &Fr) {
        self.m_crate(t, f, [-0.16, 0.0, -0.12], 0.17, 1);
        self.m_crate(t, f, [0.20, 0.0, -0.10], 0.15, 2);
        let top = Fr::yaw(f.at([-0.08, 0.34, -0.12]), 0.25 * (self.r(0x771) - 0.5));
        self.m_crate(t, &Fr { ax: [top.ax[0], f.ax[1], top.ax[2]], ..top }, [0.0, 0.0, 0.0], 0.14, 3);
        self.m_barrel(t, f, 0.22, 0.26, 0.40, 4);
        self.lozenge(sh, f.o[0], f.o[2], 0.4, 0.6, 0.3, 0.5);
    }

    fn m_barrels(&self, t: &mut Mesh, f: &Fr) {
        self.m_barrel(t, f, -0.18, -0.16, 0.48, 1);
        self.m_barrel(t, f, 0.16, -0.20, 0.46, 2);
        // One on its side, chocked.
        let side = Fr { o: f.at([0.0, 0.15, 0.24]), ax: [f.ax[1], mul(f.ax[0], -1.0), f.ax[2]] };
        self.m_barrel(t, &side, 0.0, 0.0, 0.44, 3);
        self.bx(t, [-0.02, self.g(-0.02, 0.38), 0.34], [0.06, self.g(0.0, 0.38) + 0.06, 0.42], OLDWOOD);
    }

    fn m_table(&self, t: &mut Mesh, sh: &mut Mesh, f: &Fr) {
        let wood = jit(PLANK, self.wx, self.wy, 0x781, 0.08);
        let top = 0.56;
        self.m_box(t, f, [0.0, top, 0.0], [0.40, 0.03, 0.26], wood);
        for (sx, sz) in [(-1.0f32, -1.0f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            self.m_box(t, f, [sx * 0.34, top * 0.5, sz * 0.20], [0.03, top * 0.5, 0.03], mul(wood, 0.75));
        }
        // The survey map, weighted down, and its pencil lines.
        let map = Fr::yaw(f.at([-0.08, top + 0.035, 0.02]), 0.18);
        let map = Fr { ax: [map.ax[0], f.ax[1], map.ax[2]], ..map };
        self.m_box(t, &map, [0.0, 0.0, 0.0], [0.19, 0.004, 0.14], [0.88, 0.80, 0.60]);
        for (x0, z0, x1, z1) in [(-0.15, -0.06, 0.04, -0.06), (0.04, -0.06, 0.04, 0.10), (0.04, 0.02, 0.15, 0.02), (-0.10, -0.06, -0.10, 0.08)] {
            let a = map.at([x0, 0.006, z0]);
            let b = map.at([x1, 0.006, z1]);
            self.m_pole(t, a, b, 0.012, [0.30, 0.20, 0.16]);
        }
        self.m_box(t, &map, [0.12, 0.03, -0.08], [0.03, 0.03, 0.03], SPOIL);
        // The lamp: base, glass, cap and bail. Model only.
        let lp = f.at([0.26, top + 0.03, -0.12]);
        let up = [0.0, 1.0, 0.0];
        self.m_box(t, &Fr::up(lp), [0.0, 0.02, 0.0], [0.055, 0.02, 0.055], IRON);
        self.pole(t, add(lp, mul(up, 0.04)), add(lp, mul(up, 0.15)), 0.045, 0.040, [1.0, 0.86, 0.52]);
        self.pole(t, add(lp, mul(up, 0.15)), add(lp, mul(up, 0.20)), 0.05, 0.02, IRON);
        self.m_pole(t, add(lp, [-0.04, 0.20, 0.0]), add(lp, [0.04, 0.24, 0.0]), 0.008, IRON);
        // A small steady pool on the map (`mine_light` API).
        let g = add(lp, mul(up, 0.10));
        self.emit(t, g[0], g[1], g[2], [1.0, 0.72, 0.38], 1.8, 0.04);
        // A mug and a stool.
        let mg = f.at([0.12, top + 0.03, 0.14]);
        self.pole(t, mg, add(mg, mul(up, 0.07)), 0.03, 0.03, [0.70, 0.66, 0.60]);
        let st = f.at([0.10, 0.0, 0.42]);
        self.pole(t, st, add(st, mul(up, 0.30)), 0.05, 0.04, OLDWOOD);
        self.m_ring(t, add(st, mul(up, 0.31)), f.ax[0], f.ax[2], 0.11, 7, wood);
        self.lozenge(sh, f.o[0], f.o[2], 0.42, 0.6, 0.3, 0.5);
    }

    fn m_rack(&self, t: &mut Mesh, f: &Fr) {
        let wood = jit(TIMBER, self.wx, self.wy, 0x791, 0.1);
        for s in [-1.0f32, 1.0] {
            self.m_box(t, f, [s * 0.36, 0.45, -0.30], [0.04, 0.45, 0.04], wood);
        }
        for y in [0.30, 0.82] {
            self.m_box(t, f, [0.0, y, -0.30], [0.40, 0.03, 0.03], mul(wood, 0.9));
        }
        for k in 0..5 {
            let x = -0.28 + 0.14 * k as f32;
            let kind = [0u8, 1, 0, 2, 1][k as usize];
            self.m_tool(t, f.at([x + 0.04, 0.0, -0.08]), f.at([x, 0.86, -0.26]), kind);
        }
    }

    fn m_collar(&self, t: &mut Mesh, w: f32, h: f32) {
        let wood = jit(TIMBER, self.wx, self.wy, 0x7A1, 0.1);
        let b = 0.10;
        for (a, c) in [([-w, -w], [w, -w + b]), ([-w, w - b], [w, w]), ([-w, -w + b], [-w + b, w - b]), ([w - b, -w + b], [w, w - b])] {
            let y = self.g((a[0] + c[0]) * 0.5, (a[1] + c[1]) * 0.5);
            self.bx(t, [a[0], y - 0.04, a[1]], [c[0], y + h, c[1]], wood);
        }
        let y = self.g(0.0, 0.0);
        self.face(t, [[-w + b, y + h - 0.03, -w + b], [w - b, y + h - 0.03, -w + b], [w - b, y + h - 0.03, w - b], [-w + b, y + h - 0.03, w - b]], V3::new(0.0, 1.0, 0.0), DARK, false);
    }

    fn m_winze(&self, t: &mut Mesh) {
        self.m_collar(t, 0.32, 0.16);
        let y = self.g(0.0, 0.0);
        for s in [-1.0f32, 1.0] {
            self.m_pole(t, [s * 0.40, y, -0.14], [s * 0.40, y + 0.66, 0.0], 0.045, TIMBER);
            self.m_pole(t, [s * 0.40, y, 0.14], [s * 0.40, y + 0.66, 0.0], 0.045, TIMBER);
        }
        let dy = y + 0.62;
        self.m_pole(t, [-0.42, dy, 0.0], [0.42, dy, 0.0], 0.075, OLDWOOD);
        self.m_pole(t, [-0.16, dy, 0.0], [0.18, dy, 0.0], 0.088, ROPE);
        // Crank.
        self.m_pole(t, [0.42, dy, 0.0], [0.50, dy, 0.0], 0.02, IRON);
        self.m_pole(t, [0.50, dy, 0.0], [0.50, dy - 0.16, 0.06], 0.02, IRON);
        self.m_pole(t, [0.50, dy - 0.16, 0.06], [0.58, dy - 0.16, 0.06], 0.022, PLANK);
        // Rope down to a bucket at the collar.
        self.m_pole(t, [0.0, dy - 0.05, 0.08], [0.0, y + 0.30, 0.08], 0.014, ROPE);
        let b = [0.0, y + 0.10, 0.08];
        self.pole(t, b, add(b, [0.0, 0.18, 0.0]), 0.075, 0.09, OLDWOOD);
        self.m_ring(t, add(b, [0.0, 0.181, 0.0]), [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], 0.085, 7, DARK);
    }

    /// The headframe over a 2x2 shaft column, drawn from its south-east
    /// cell: collar round the shaft mouth, four legs to a sheave, a rope
    /// down into the dark.
    fn m_headframe(&self, t: &mut Mesh, sh: &mut Mesh) {
        let wood = jit(TIMBER, self.wx, self.wy, 0x7B0, 0.1);
        let (ox, oz) = (-0.5f32, -0.5f32);
        let y = self.g(ox, oz);
        // Collar and the dark mouth.
        let (w, b, h) = (0.98f32, 0.16f32, 0.24f32);
        for (a, c) in [([-w, -w], [w, -w + b]), ([-w, w - b], [w, w]), ([-w, -w + b], [-w + b, w - b]), ([w - b, -w + b], [w, w - b])] {
            let gy = self.g(ox + (a[0] + c[0]) * 0.5, oz + (a[1] + c[1]) * 0.5);
            self.bx(t, [ox + a[0], gy - 0.04, oz + a[1]], [ox + c[0], gy + h, oz + c[1]], wood);
        }
        self.face(t, [[ox - w + b, y + h - 0.03, oz - w + b], [ox + w - b, y + h - 0.03, oz - w + b], [ox + w - b, y + h - 0.03, oz + w - b], [ox - w + b, y + h - 0.03, oz + w - b]], V3::new(0.0, 1.0, 0.0), DARK, false);
        let apex = y + 3.0 + 0.2 * self.r(0x7B1);
        for sz in [-1.0f32, 1.0] {
            for sx in [-1.0f32, 1.0] {
                let (fx, fz) = (ox + sx * 0.92, oz + sz * 0.90);
                self.m_pole(t, [fx, self.g(fx, fz), fz], [ox + sx * 0.18, apex, oz + sz * 0.24], 0.09, wood);
            }
            for yy in [1.0f32, 2.0] {
                let k = 0.92 - 0.25 * yy;
                self.m_pole(t, [ox - k, y + yy, oz + sz * (k - 0.02)], [ox + k, y + yy, oz + sz * (k - 0.02)], 0.055, OLDWOOD);
            }
        }
        self.bx(t, [ox - 0.26, apex - 0.05, oz - 0.32], [ox + 0.26, apex + 0.08, oz + 0.32], wood);
        // The sheave: rim, hub and spokes in the x-y plane.
        let hub = [ox, apex + 0.36, oz];
        let (u, v) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let rad = 0.36;
        for k in 0..12 {
            let a0 = TAU * k as f32 / 12.0;
            let a1 = TAU * (k + 1) as f32 / 12.0;
            let pa = add(hub, add(mul(u, a0.cos() * rad), mul(v, a0.sin() * rad)));
            let pb = add(hub, add(mul(u, a1.cos() * rad), mul(v, a1.sin() * rad)));
            self.m_pole(t, add(pa, [0.0, 0.0, 0.2]), add(pb, [0.0, 0.0, 0.2]), 0.04, IRON);
            if k % 2 == 0 {
                self.m_pole(t, add(hub, [0.0, 0.0, 0.2]), add(pa, [0.0, 0.0, 0.2]), 0.018, STEEL);
            }
        }
        self.m_ring(t, add(hub, [0.0, 0.0, 0.21]), u, v, 0.07, 6, STEEL);
        // Rope down the shaft to the cage, and off to the winding drum.
        self.m_pole(t, add(hub, [rad, 0.0, 0.2]), [ox + rad, y + 0.9, oz + 0.2], 0.02, ROPE);
        self.m_pole(t, add(hub, [-rad, 0.0, 0.2]), [ox - 0.9, y + 0.02, oz + 1.2], 0.02, ROPE);
        let cy = y + 0.9;
        self.bx(t, [ox + rad - 0.22, cy - 0.5, oz - 0.05], [ox + rad + 0.22, cy, oz + 0.45], IRON);
        self.bx(t, [ox + rad - 0.24, cy - 0.04, oz - 0.07], [ox + rad + 0.24, cy + 0.03, oz + 0.47], RUST);
        self.lozenge(sh, ox, oz, 1.0, 3.0, 0.2, 0.4);
    }

    fn m_platform(&self, t: &mut Mesh) {
        let wood = jit(TIMBER, self.wx, self.wy, 0x7C1, 0.1);
        let deck = 0.86;
        for (sx, sz) in [(-1.0f32, -1.0f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            let (x, z) = (sx * 0.38, sz * 0.30 - 0.12);
            self.bx(t, [x - 0.04, self.g(x, z) - 0.02, z - 0.04], [x + 0.04, deck, z + 0.04], wood);
        }
        for k in 0..4 {
            let z = -0.44 + 0.165 * k as f32;
            self.bx(t, [-0.45, deck, z], [0.45, deck + 0.05, z + 0.15], jit(PLANK, self.wx + k, self.wy, 0x7C2, 0.14));
        }
        // Rail along the open side, and a brace.
        self.bx(t, [-0.42, deck + 0.40, 0.17], [0.42, deck + 0.45, 0.21], wood);
        for x in [-0.40f32, 0.40] {
            self.bx(t, [x - 0.025, deck, 0.17], [x + 0.025, deck + 0.42, 0.21], wood);
        }
        self.m_pole(t, [-0.38, 0.1, 0.18], [0.38, deck - 0.05, 0.18], 0.03, OLDWOOD);
        let fy = self.g(0.22, 0.62);
        self.m_ladder(t, [0.22, fy, 0.62], [0.22, deck + 0.30, 0.20], 0.13, 4);
        // Somebody's kit up top.
        self.m_crate(t, &Fr::up([-0.20, deck + 0.05, -0.20]), [0.0, 0.0, 0.0], 0.11, 5);
    }

    fn m_orepile(&self, t: &mut Mesh, sh: &mut Mesh, ore: u8) {
        let y = self.g(0.0, 0.0);
        self.m_heap(t, [0.0, y, 0.0], 0.40, ore_rgb(ore), 9);
        self.m_heap(t, [0.0, y + 0.16, 0.0], 0.22, ore_rgb(ore), 4);
        self.m_tool(t, [0.20, y + 0.12, 0.10], [0.40, y + 0.76, 0.22], 1);
        self.lozenge(sh, 0.0, 0.0, 0.4, 0.4, 0.3, 0.5);
    }

    fn m_exit(&self, t: &mut Mesh) {
        let wood = jit(TIMBER, self.wx, self.wy, 0x7D1, 0.1);
        let top = 1.85;
        for (sx, sz) in [(-1.0f32, -1.0f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            let (x, z) = (sx * 0.46, sz * 0.46);
            self.bx(t, [x - 0.05, self.g(x, z) - 0.02, z - 0.05], [x + 0.05, top, z + 0.05], wood);
        }
        for (a, b) in [([-0.52, -0.52], [0.52, -0.42]), ([-0.52, 0.42], [0.52, 0.52]), ([-0.52, -0.42], [-0.42, 0.42]), ([0.42, -0.42], [0.52, 0.42])] {
            self.bx(t, [a[0], top, a[1]], [b[0], top + 0.14, b[1]], mul(wood, 0.9));
        }
        let y = self.g(0.0, -0.30);
        self.m_ladder(t, [0.0, y, -0.30], [0.0, top + 0.9, -0.40], 0.16, 9);
        // Grey daylight down the shaft.
        self.emit(t, 0.0, top + 0.6, 0.0, [0.55, 0.62, 0.72], 2.6, 0.0);
        // The hoist rope hanging in the shaft.
        self.m_pole(t, [0.30, top + 0.4, 0.20], [0.30, 0.35, 0.20], 0.014, ROPE);
    }

    // ---- wall-side clutter ----------------------------------------

    fn m_sign(&self, t: &mut Mesh) {
        let yel = [0.86, 0.70, 0.22];
        let red = [0.72, 0.14, 0.10];
        let f = Fr::up([0.0, 0.0, 0.0]);
        let (cy, cz) = if self.r(0x801) < 0.5 {
            // Nailed to the rock.
            (0.85, -0.42)
        } else {
            // On a stake driven in the floor.
            let y = self.g(0.0, -0.30);
            self.bx(t, [-0.035, y, -0.36], [0.035, 0.80, -0.29], OLDWOOD);
            (0.70, -0.27)
        };
        self.m_box(t, &f, [0.0, cy, cz], [0.24, 0.15, 0.022], yel);
        for a in [0.6f32, -0.6] {
            let fr = Fr { o: [0.0, cy, cz + 0.025], ax: f.ax }.pitch(a);
            self.m_box(t, &fr, [0.0, 0.0, 0.0], [0.17, 0.028, 0.006], red);
        }
        self.m_box(t, &f, [0.0, cy, cz], [0.255, 0.165, 0.016], mul(red, 0.8));
    }

    fn m_chalk(&self, t: &mut Mesh) {
        let ch = [0.74, 0.72, 0.66];
        let z = -0.47;
        let y0 = 0.70 + 0.2 * self.r(0x811);
        // Tally marks and a cross-stroke: someone counting tubs.
        for k in 0..4 {
            let x = -0.22 + 0.08 * k as f32;
            self.face(t, [[x, y0 + 0.24, z], [x + 0.05, y0 + 0.24, z], [x + 0.05, y0, z], [x, y0, z]], V3::new(0.0, 0.0, 1.0), ch, false);
        }
        self.face(t, [[-0.27, y0 + 0.04, z + 0.005], [0.06, y0 + 0.20, z + 0.005], [0.06, y0 + 0.15, z + 0.005], [-0.27, y0 - 0.01, z + 0.005]], V3::new(0.0, 0.0, 1.0), ch, false);
        // An arrow pointing on along the drift.
        let (ax, ay) = (0.20, y0 + 0.12);
        self.face(t, [[ax - 0.10, ay + 0.025, z], [ax + 0.06, ay + 0.025, z], [ax + 0.06, ay - 0.025, z], [ax - 0.10, ay - 0.025, z]], V3::new(0.0, 0.0, 1.0), ch, false);
        let tip = [ax + 0.14, ay, z];
        t.tri(self.p(tip[0], tip[1], tip[2]), self.p(ax + 0.05, ay + 0.08, z), self.p(ax + 0.05, ay - 0.08, z), (self.shade)(self.rn(V3::new(0.0, 0.0, 1.0)), ch, self.occ));
    }

    fn m_cobweb(&self, t: &mut Mesh) {
        let y = 1.05 + 0.25 * self.r(0x821);
        let a = [0.0, y + 0.40, -0.49];
        let b = [-0.49, y + 0.40, 0.0];
        let c = [-0.49, y - 0.10, -0.49];
        let pp = |q: [f32; 3]| self.p(q[0], q[1], q[2]);
        t.tri_blend(pp(a), pp(b), pp(c), [0.86, 0.86, 0.84], 0.18, false);
        // Radials and two rings of thread, a pixel thick.
        let ctr = mul(add(add(a, b), c), 1.0 / 3.0);
        let mid = |p: [f32; 3], q: [f32; 3], s: f32| add(p, mul(add(q, mul(p, -1.0)), s));
        let line = |t: &mut Mesh, p: [f32; 3], q: [f32; 3]| {
            let up = [0.0, PX, 0.0];
            t.quad_blend([pp(p), pp(q), pp(add(q, up)), pp(add(p, up))], [0.92, 0.92, 0.90], 0.45);
        };
        for p in [a, b, c, mid(a, b, 0.5), mid(b, c, 0.5), mid(c, a, 0.5)] {
            line(t, ctr, p);
        }
        for s in [0.45f32, 0.8] {
            let (qa, qb, qc) = (mid(ctr, a, s), mid(ctr, b, s), mid(ctr, c, s));
            line(t, qa, qb);
            line(t, qb, qc);
            line(t, qc, qa);
        }
    }

    fn m_mushrooms(&self, t: &mut Mesh) {
        let n = 3 + (h2(self.wx, self.wy, 0x831) % 3);
        let glow = self.r(0x832) < 0.4;
        for k in 0..n {
            let x = -0.28 + 0.56 * self.r(0x840 + k);
            let z = -0.44 + 0.18 * self.r(0x850 + k);
            let y = self.g(x, z);
            let h = 0.07 + 0.11 * self.r(0x860 + k);
            let r = 0.04 + 0.05 * self.r(0x870 + k);
            let cap = if glow { [0.50, 0.82, 0.86] } else { jit([0.80, 0.66, 0.46], self.wx + k as i32, self.wy, 0x880, 0.12) };
            self.pole(t, [x, y, z], [x, y + h, z], 0.018, 0.016, [0.86, 0.82, 0.72]);
            self.pole(t, [x, y + h - 0.03, z], [x, y + h + 0.012, z], 0.02, r, mul(cap, 0.8));
            self.m_ring(t, [x, y + h + 0.012, z], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], r, 6, cap);
        }
    }

    fn m_rope(&self, t: &mut Mesh) {
        let (cx, cz) = (-0.05 + 0.2 * self.r(0x891), -0.26);
        let y = self.g(cx, cz);
        for (ring, (r, h)) in [(0.15f32, 0.03f32), (0.13, 0.08), (0.11, 0.13)].into_iter().enumerate() {
            let n = if self.detail { 8 } else { 5 };
            for k in 0..n {
                let a0 = TAU * (k as f32 + ring as f32 * 0.3) / n as f32;
                let a1 = TAU * (k as f32 + 1.0 + ring as f32 * 0.3) / n as f32;
                self.m_pole(t, [cx + a0.cos() * r, y + h, cz + a0.sin() * r], [cx + a1.cos() * r, y + h, cz + a1.sin() * r], 0.03, ROPE);
            }
        }
        // The tail, run off along the floor.
        self.m_pole(t, [cx + 0.15, y + 0.03, cz], [cx + 0.34, y + 0.02, cz + 0.18], 0.025, ROPE);
    }

    fn m_bucket(&self, t: &mut Mesh) {
        let (x, z) = (-0.10 + 0.2 * self.r(0x8A1), -0.28);
        let y = self.g(x, z);
        let wood = jit(OLDWOOD, self.wx, self.wy, 0x8A2, 0.1);
        self.pole(t, [x, y, z], [x, y + 0.20, z], 0.08, 0.095, wood);
        for h in [0.04f32, 0.16] {
            self.pole(t, [x, y + h, z], [x, y + h + 0.025, z], 0.09, 0.093, IRON);
        }
        let water = self.r(0x8A3) < 0.5;
        self.m_ring(t, [x, y + 0.185, z], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], 0.082, 7, if water { [0.10, 0.18, 0.22] } else { DARK });
        self.m_pole(t, [x - 0.09, y + 0.20, z], [x, y + 0.30, z + 0.02], 0.01, IRON);
        self.m_pole(t, [x, y + 0.30, z + 0.02], [x + 0.09, y + 0.20, z], 0.01, IRON);
    }

    fn m_sacks(&self, t: &mut Mesh) {
        let n = 1 + h2(self.wx, self.wy, 0x8B1) % 3;
        for k in 0..n {
            let x = -0.22 + 0.22 * k as f32;
            let z = -0.30 + 0.06 * (k % 2) as f32;
            let y = self.g(x, z);
            let c = jit(BURLAP, self.wx + k as i32, self.wy, 0x8B2, 0.10);
            boulder(t, self.cam, self.v(x, y, z), 0.13, 0.26, 0.0, 6, h2(self.wx + k as i32, self.wy, 0x8B3), c, self.occ, self.shade);
            self.pole(t, [x, y + 0.24, z], [x, y + 0.31, z], 0.03, 0.045, mul(c, 0.85));
            self.m_pole(t, [x - 0.03, y + 0.25, z], [x + 0.03, y + 0.25, z], 0.012, ROPE);
        }
    }

    fn m_sleepers(&self, t: &mut Mesh) {
        let y = self.g(0.0, -0.1);
        for layer in 0..2 {
            for k in 0..3 {
                let o = -0.20 + 0.20 * k as f32;
                let (a, b) = if layer == 0 { ([o - 0.07, -0.38], [o + 0.07, 0.18]) } else { ([-0.30, o - 0.17], [0.30, o - 0.03]) };
                let y0 = y + 0.09 * layer as f32;
                self.bx(t, [a[0], y0, a[1]], [b[0], y0 + 0.09, b[1]], jit(OLDWOOD, self.wx + k, self.wy + layer, 0x8F0, 0.14));
            }
        }
        for z in [-0.20f32, -0.04] {
            self.bx(t, [-0.42, y + 0.18, z], [0.40, y + 0.24, z + 0.06], [0.48, 0.38, 0.32]);
        }
    }

    fn m_bones(&self, t: &mut Mesh) {
        let (x, z) = (-0.10 + 0.2 * self.r(0x8C1), -0.18 + 0.12 * self.r(0x8C2));
        let y = self.g(x, z);
        // Skull: a rounded dome, the brow ridge and two sockets.
        boulder(t, self.cam, self.v(x, y, z), 0.085, 0.13, 0.0, 6, h2(self.wx, self.wy, 0x8C3), BONE, self.occ, self.shade);
        self.bx(t, [x - 0.05, y + 0.01, z + 0.04], [x + 0.05, y + 0.05, z + 0.09], mul(BONE, 0.9));
        for s in [-1.0f32, 1.0] {
            self.bx(t, [x + s * 0.035 - 0.017, y + 0.055, z + 0.075], [x + s * 0.035 + 0.017, y + 0.085, z + 0.086], DARK);
        }
        // Long bones and a few ribs.
        for k in 0..3u32 {
            let a = TAU * self.r(0x8D0 + k);
            let (bx, bz) = (x + 0.20 * (k as f32 - 1.0), z + 0.16);
            let d = [a.cos() * 0.13, 0.0, a.sin() * 0.10];
            let p = [bx - d[0], self.g(bx, bz) + 0.02, bz - d[2]];
            let q = [bx + d[0], self.g(bx, bz) + 0.02, bz + d[2]];
            self.m_pole(t, p, q, 0.018, mul(BONE, 0.95));
            if self.detail {
                for e in [p, q] {
                    self.m_stone(t, e, 0.03, 0.035, BONE, 0x8E0 + k);
                }
            }
        }
        if self.detail {
            for k in 0..3 {
                let rz = z - 0.10 + 0.05 * k as f32;
                let ry = self.g(x + 0.25, rz);
                self.m_pole(t, [x + 0.16, ry + 0.01, rz], [x + 0.25, ry + 0.07, rz + 0.01], 0.012, BONE);
                self.m_pole(t, [x + 0.25, ry + 0.07, rz + 0.01], [x + 0.34, ry + 0.01, rz], 0.012, BONE);
            }
        }
    }
}

/// Draw one cell's props. `far` drops the clutter smaller than a pixel
/// or two at that distance.
/// `lit`: a torch or lantern (`mine_light`) has this cell, so the
/// wall-side clutter makes way for it.
pub(super) fn draw<SH, G>(s: &Site<'_, SH, G>, t: &mut Mesh, sh: &mut Mesh, c: &Cell, far: bool, lit: bool)
where
    SH: Fn(V3, [f32; 3], f32) -> [f32; 3],
    G: Fn(f32, f32) -> f32,
{
    #[cfg(test)]
    let (n0, t0) = (t.v.len(), std::time::Instant::now());
    let mut c = *c;
    if lit && c.item.is_some_and(|i| !i.blocks()) {
        c.item = None;
    }
    draw_cell(s, t, sh, &c, far);
    #[cfg(test)]
    {
        use std::sync::atomic::Ordering::Relaxed;
        PRIMS.fetch_add(t.v.len() - n0, Relaxed);
        NANOS.fetch_add(t0.elapsed().as_nanos() as usize, Relaxed);
    }
}

#[cfg(test)]
static PRIMS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
#[cfg(test)]
static NANOS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn draw_cell<SH, G>(s: &Site<'_, SH, G>, t: &mut Mesh, sh: &mut Mesh, c: &Cell, far: bool)
where
    SH: Fn(V3, [f32; 3], f32) -> [f32; 3],
    G: Fn(f32, f32) -> f32,
{
    use Item::*;
    let s = Site { detail: !far, ..*s };
    if c.rail != 0 {
        s.m_rails(t, c);
    }
    if let Some(sup) = c.support {
        s.m_support(t, sup);
    }
    let Some(item) = c.item else { return };
    if far && matches!(item, Chalk | Cobweb | Mushrooms | Bones) {
        return;
    }
    // Wall-side pieces are modelled against a wall at -z.
    let s = if c.side == W { s.facing(1.0, 0.0) } else { s };
    let y = s.g(0.0, 0.0);
    // Blockers turn with the track, or a quarter turn by hash.
    let along_ns = c.rail & (N | S) != 0 && c.rail & (E | W) == 0;
    let yaw = if c.rail != 0 {
        if along_ns { std::f32::consts::FRAC_PI_2 } else { 0.0 }
    } else {
        (h2(s.wx, s.wy, 0x901) % 4) as f32 * std::f32::consts::FRAC_PI_2 * 0.25 - 0.2
    };
    let f = Fr::yaw([0.0, y, 0.0], yaw);
    match item {
        Cart { load } => s.m_cart(t, sh, &f, load, 0.0),
        TippedCart { load } => s.m_tipped(t, &f, load),
        BuriedCart => s.m_buried(t, &f),
        Crates => s.m_crates(t, sh, &f),
        Barrels => s.m_barrels(t, &f),
        OrePile { ore } => s.m_orepile(t, sh, ore),
        Wheelbarrow => s.m_wheelbarrow(t, &f),
        Table => s.m_table(t, sh, &f),
        ToolRack => s.m_rack(t, &Fr::up([0.0, y, 0.0])),
        Winze => s.m_winze(t),
        Headframe => s.m_headframe(t, sh),
        ShaftFoot => {}
        Platform => s.m_platform(t),
        ExitShaft => s.m_exit(t),
        Ladder => {
            let fy = s.g(0.0, -0.16);
            s.m_ladder(t, [0.0, fy, -0.16], [0.0, fy + 1.55, -0.44], 0.15, 6);
        }
        Tools => {
            let n = 2 + h2(s.wx, s.wy, 0x911) % 2;
            for k in 0..n {
                let x = -0.24 + 0.22 * k as f32;
                let fy = s.g(x, -0.18);
                s.m_tool(t, [x, fy, -0.18], [x + 0.06, fy + 0.78, -0.44], (h2(s.wx, s.wy, 0x912 + k) % 2) as u8);
            }
        }
        Sledge => {
            let fy = s.g(0.10, -0.20);
            s.m_tool(t, [0.10, fy, -0.20], [0.18, fy + 0.62, -0.44], 2);
            s.m_tool(t, [-0.18, fy, -0.16], [-0.30, fy + 0.74, -0.44], 0);
        }
        Sign => s.m_sign(t),
        Chalk => s.m_chalk(t),
        Cobweb => s.m_cobweb(t),
        Mushrooms => s.m_mushrooms(t),
        Rope => s.m_rope(t),
        Bucket => s.m_bucket(t),
        Sack => s.m_sacks(t),
        Barrel => s.m_barrel(t, &Fr::up([0.0, y, 0.0]), 0.0, -0.28, 0.46, 9),
        Crate => s.m_crate(t, &Fr::up([0.0, y, 0.0]), [0.0, 0.0, -0.26], 0.15, 7),
        Bones => s.m_bones(t),
        Sleepers => s.m_sleepers(t),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn world() -> World {
        let mut w = World::new(0xDEAD_BEEF);
        w.dim = Dimension::Mines;
        w
    }

    fn sweep(w: &World, x0: i32, y0: i32, n: i32) -> Vec<((i32, i32), Cell)> {
        let mut v = Vec::new();
        for y in y0..y0 + n {
            for x in x0..x0 + n {
                if let Some(c) = cell_at(w, x, y) {
                    v.push(((x, y), c));
                }
            }
        }
        v
    }

    #[test]
    fn placement_is_deterministic() {
        let w = world();
        let a = plan_chunk(&|x, y| w.get(x, y), w.seed, 3, -2);
        let b = plan_chunk(&|x, y| w.get(x, y), w.seed, 3, -2);
        assert_eq!(a, b);
        // Chunk seams agree with a plan made from the far side.
        for (cx, cy) in [(3, -2), (4, -2)] {
            let c = plan_chunk(&|x, y| w.get(x, y), w.seed, cx, cy);
            for (i, cell) in c.iter().enumerate() {
                let (x, y) = (cx * CH + i as i32 % CH, cy * CH + i as i32 / CH);
                assert_eq!(cell_at(&w, x, y).unwrap_or_default(), *cell);
            }
        }
    }

    #[test]
    fn props_keep_to_their_tiles() {
        let w = world();
        let mut kinds = std::collections::HashSet::new();
        let cells = sweep(&w, -120, -120, 240);
        assert!(cells.iter().any(|(_, c)| c.rail != 0));
        assert!(cells.iter().any(|(_, c)| c.support.is_some()));
        for &((x, y), c) in &cells {
            let t = w.get(x, y);
            assert!(!matches!(t, Tile::OreRock | Tile::CaveWall | Tile::Stalactite | Tile::MineralWater), "{t:?} at {x},{y}");
            if t == Tile::MineExit {
                assert_eq!(c, Cell { item: Some(Item::ExitShaft), ..Cell::default() });
                continue;
            }
            // Nothing in the exit's pocket, where the player lands.
            for dy in -2..=2 {
                for dx in -2..=2 {
                    assert_ne!(w.get(x + dx, y + dy), Tile::MineExit, "prop by the exit at {x},{y}");
                }
            }
            if let Some(i) = c.item {
                kinds.insert(std::mem::discriminant(&i));
                // Anything in the way stands only where the way was shut.
                assert_eq!(i.blocks(), t == Tile::Rock, "{i:?} on {t:?} at {x},{y}");
                if !i.blocks() && c.side != 0 && !matches!(i, Item::Bones | Item::Cobweb) {
                    let back = if c.side == N { w.get(x, y - 1) } else { w.get(x - 1, y) };
                    assert!(bare_wall(back), "{i:?} backs on {back:?}");
                }
            }
        }
        assert!(kinds.len() >= 20, "only {} kinds", kinds.len());
    }

    /// Track is the layout's (`mines::rail_at`), one line per working,
    /// carts stand on it, camps and shafts are dressed.
    #[test]
    fn props_follow_the_layout() {
        let w = world();
        let cells: std::collections::HashMap<(i32, i32), Cell> = sweep(&w, -160, -160, 320).into_iter().collect();
        let rail = |x: i32, y: i32| cells.get(&(x, y)).map_or(0, |c| c.rail);
        let (mut on, mut laid, mut carts) = (0, 0, 0);
        for (&(x, y), c) in &cells {
            if c.rail == 0 || x.abs() > 155 || y.abs() > 155 {
                continue;
            }
            laid += 1;
            on += crate::mines::rail_at(x, y, w.seed).is_some() as usize;
            carts += matches!(c.item, Some(Item::Cart { .. } | Item::TippedCart { .. })) as usize;
            for (bit, dx, dy, back) in DIRS {
                if c.rail & bit != 0 {
                    assert!(rail(x + dx, y + dy) & back != 0, "track at {x},{y} runs off at {bit}");
                }
            }
            // Siding spurs (a cart's cell and the two after it) aside.
            let spur = (-1..=2).any(|k| cells.get(&(x + k, y)).is_some_and(|o| o.item.is_some_and(|i| i.blocks())));
            if c.rail & E != 0 && rail(x + 1, y) & W != 0 && !spur {
                assert!((1..=3).all(|d| rail(x, y - d) & E == 0), "twin track over {x},{y}");
            }
        }
        let kinds = |f: fn(&Item) -> bool| cells.values().filter(|c| c.item.as_ref().is_some_and(f)).count();
        let (tables, heads) = (kinds(|i| *i == Item::Table), kinds(|i| *i == Item::Headframe));
        println!("{laid} track cells, {on} on layout rails, {carts} carts, {tables} tables, {heads} headframes");
        assert!(on * 100 >= laid * 95, "track off the layout: {on} of {laid}");
        assert!(carts >= 5 && tables >= 1 && heads >= 1);
    }

    /// Every prop in view, for each kind's nearest example to a fixed point.
    /// `FISHCLI_DUMP=1 cargo test --release mine_props_dump -- --ignored`
    #[test]
    #[ignore]
    fn mine_props_dump() {
        use std::io::Write;
        let w = world();
        let cells = sweep(&w, -250, -250, 500);
        let mut shots: Vec<(String, (i32, i32))> = Vec::new();
        let names = ["Cart", "Crates", "OrePile", "ToolRack", "Ladder", "Tools", "Sign", "Bones", "TippedCart", "BuriedCart", "Table", "Headframe", "Winze", "Platform", "ExitShaft", "Cobweb"];
        for name in names {
            if let Some(&(p, _)) = cells
                .iter()
                .filter(|(_, c)| c.item.is_some_and(|i| format!("{i:?}").split(' ').next() == Some(name)))
                .min_by_key(|((x, y), _)| (x - 20).abs() + (y - 20).abs())
            {
                shots.push((name.to_lowercase(), p));
            }
        }
        // Exits are rare: search by the anchor hash alone.
        'exit: for r in 0..1500i32 {
            for x in -r..=r {
                for y in [-r, r] {
                    if crate::world::is_mine_entrance_anchor(x, y, w.seed) {
                        shots.push(("exit".into(), (x, y)));
                        break 'exit;
                    }
                }
            }
        }
        if let Some(&(p, _)) = cells.iter().find(|(_, c)| c.switch) {
            shots.push(("switch".into(), p));
        }
        let (wd, ht) = (720, 450);
        for (name, p) in shots {
            println!("{name} at {p:?}");
            // Stand off the prop so the player does not cover it.
            let p = (p.0 + 2, p.1 + 2);
            let c = render(&w, p, wd, ht, (1.0, 1.0, 1.0), 13.0, 40.0, Air::wind(0.0), Marks::default());
            let mut f = std::fs::File::create(format!("/tmp/fishcli-mprops-{name}.ppm")).unwrap();
            write!(f, "P6\n{wd} {ht}\n255\n").unwrap();
            let rgb: Vec<u8> = c.px.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
            f.write_all(&rgb).unwrap();
        }
    }

    /// Frame time with and without the props, on a busy view.
    #[test]
    #[ignore]
    fn mine_props_cost() {
        let w = world();
        let cells = sweep(&w, -90, -90, 180);
        let p = cells.iter().find(|(_, c)| c.switch).map(|(p, _)| *p).unwrap_or((40, 40));
        let near = cells.iter().filter(|((x, y), _)| (x - p.0).abs() < 20 && (y - p.1).abs() < 14).count();
        let time = |off: bool| {
            OFF.store(off, std::sync::atomic::Ordering::Relaxed);
            let _ = render(&w, p, 480, 300, (1.0, 1.0, 1.0), 13.0, 40.0, Air::wind(0.0), Marks::default());
            let n = 30;
            let t0 = std::time::Instant::now();
            for k in 0..n {
                let _ = render(&w, p, 480, 300, (1.0, 1.0, 1.0), 13.0, 40.0 + k as f64 * 0.1, Air::wind(0.0), Marks::default());
            }
            t0.elapsed().as_secs_f64() * 1000.0 / n as f64
        };
        let (a, b, a2, b2) = (time(true), time(false), time(true), time(false));
        OFF.store(false, std::sync::atomic::Ordering::Relaxed);
        use std::sync::atomic::Ordering::Relaxed;
        let (p0, n0) = (PRIMS.swap(0, Relaxed), NANOS.swap(0, Relaxed));
        let _ = render(&w, p, 480, 300, (1.0, 1.0, 1.0), 13.0, 40.0, Air::wind(0.0), Marks::default());
        println!("one frame: {} prims from props, {:.3} ms building them (summed over threads; {p0} prims / {:.1} ms over the timed runs)", PRIMS.load(Relaxed), NANOS.load(Relaxed) as f64 / 1e6, n0 as f64 / 1e6);
        println!("mine props at {p:?}, {near} prop cells nearby: off {:.2} ms, on {:.2} ms", (a + a2) * 0.5, (b + b2) * 0.5);
    }
}
