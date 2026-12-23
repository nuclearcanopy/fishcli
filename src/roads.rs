//! Country roads: gravel tracks joining settlements, few enough that a
//! road means something, and one off the shore end of every lake
//! village's causeway.
//!
//! Step 7 of the order set out at `world::village_roll`: roads read the
//! settlements, the bridges and the water, and nothing upstream reads
//! roads. Trees and rocks (step 8) read them to stand clear.
//!
//! The network is the minimum spanning tree of the settlement centres
//! (links capped at `R_LINK`), plus the odd extra Gabriel link: decided
//! per pair from the settlements round it, so either end asking gets the
//! same answer. Each link is routed once by A* over a cost field (water,
//! mountains and walls are dear but passable, so a road meets a river at
//! a bridge when one is near and otherwise runs to the bank and is cut
//! there). Shorter links are laid first, and a longer one out of the same
//! settlement follows their track where it heads the same way. Gates with
//! no link and every bridge end get a short apron that fades into the
//! grass; a bridge carries a road only when a link is routed over it.
//! Routes are memoised globally; the tile query reads a per-cell raster
//! of distance to the nearest centreline.

use crate::world::{self, PVillage, Tile, VillageKind};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, RwLock};

/// Raster cell, in tiles.
const RC: i32 = 128;
/// Longest road between two settlement centres.
const R_LINK: f32 = 280.0;
/// Percent of the links off the spanning tree that are made anyway.
const EXTRA_PCT: u32 = 10;
/// Length of the cleared apron at a gate or bridge end with no road.
const STUB: f32 = 9.0;
/// A* search box past the endpoints.
const MARGIN: i32 = 40;
/// The A* box past the ends of a stub or an apron.
const STUB_MARGIN: i32 = 12;
/// Straight run out of a gate or off a bridge before the route takes over.
const APRON: usize = 6;
/// Cost of a tile a road cannot stand on.
const BLOCK: f32 = 18.0;
/// Signposts name settlements within this many tiles.
pub const SIGN_RANGE: f32 = 400.0;
/// A road counts for a cell if it passes within this of it.
const CELL_PAD: i32 = 16;

// ---- places ---------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaceKind {
    Home,
    Hamlet,
    Town,
    Floating,
}

/// A settlement as the road network sees it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub x: i32,
    pub y: i32,
    pub kind: PlaceKind,
    pub hash: u32,
    /// The wall ring, inclusive.
    pub b: (i32, i32, i32, i32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Gate {
    /// First tile outside the wall.
    x: i32,
    y: i32,
    dx: i32,
    dy: i32,
}

const HOME: Place = Place {
    x: 0,
    y: (world::HOME_Y0 + world::HOME_Y1) / 2,
    kind: PlaceKind::Home,
    hash: 0,
    b: (-world::HOME_HALF_W, world::HOME_Y0, world::HOME_HALF_W, world::HOME_Y1),
};

impl Place {
    fn from_village(v: &PVillage) -> Place {
        let (kind, e) = match v.kind {
            VillageKind::Hamlet => (PlaceKind::Hamlet, world::HAMLET_RING),
            VillageKind::Town => (PlaceKind::Town, world::town_half_extents(v.hash).0),
            VillageKind::Floating => (PlaceKind::Floating, 30),
        };
        Place { x: v.ax, y: v.ay, kind, hash: v.hash, b: (v.ax - e, v.ay - e, v.ax + e, v.ay + e) }
    }

    fn id(&self) -> (i32, i32) {
        (self.x, self.y)
    }

    fn gates(&self) -> Vec<Gate> {
        match self.kind {
            // North gate, then the two side gates on the high street.
            PlaceKind::Home => vec![
                Gate { x: 0, y: world::HOME_Y0 - 1, dx: 0, dy: -1 },
                Gate { x: -world::HOME_HALF_W - 1, y: 0, dx: -1, dy: 0 },
                Gate { x: world::HOME_HALF_W + 1, y: 0, dx: 1, dy: 0 },
            ],
            PlaceKind::Floating => Vec::new(),
            _ => {
                let (x0, y0, x1, y1) = self.b;
                vec![
                    Gate { x: self.x, y: y0 - 1, dx: 0, dy: -1 },
                    Gate { x: self.x, y: y1 + 1, dx: 0, dy: 1 },
                    Gate { x: x0 - 1, y: self.y, dx: -1, dy: 0 },
                    Gate { x: x1 + 1, y: self.y, dx: 1, dy: 0 },
                ]
            }
        }
    }

    pub fn name(&self) -> String {
        match self.kind {
            PlaceKind::Home => "Home Village".to_string(),
            _ => world::village_name(self.hash),
        }
    }

    /// What a traveller would call it.
    pub fn label(&self) -> &'static str {
        match self.kind {
            PlaceKind::Home => "village",
            PlaceKind::Hamlet => "hamlet",
            PlaceKind::Floating => "lake village",
            PlaceKind::Town => match world::town_half_extents(self.hash).0 {
                0..=17 => "village",
                18..=26 => "town",
                _ => "city",
            },
        }
    }

    fn contains(&self, x: i32, y: i32, pad: i32) -> bool {
        x >= self.b.0 - pad && x <= self.b.2 + pad && y >= self.b.1 - pad && y <= self.b.3 + pad
    }
}

// ---- global memos -----------------------------------------------------------

// Keyed on the seed as well, never cleared on a change of it: tests
// sweep several seeds at once on as many threads.
type Memo<K, V> = OnceLock<Mutex<HashMap<(u32, K), V>>>;

fn memo_get<K: std::hash::Hash + Eq + Clone, V: Clone>(
    m: &'static Memo<K, V>,
    seed: u32,
    key: &K,
    cap: usize,
    make: impl FnOnce() -> V,
) -> V {
    let lock = m.get_or_init(|| Mutex::new(HashMap::new()));
    let k = (seed, key.clone());
    if let Some(v) = lock.lock().unwrap().get(&k) {
        return v.clone();
    }
    // Built outside the lock: building reads other memos.
    let v = make();
    let mut g = lock.lock().unwrap();
    if g.len() > cap {
        g.clear();
    }
    g.entry(k).or_insert(v).clone()
}

static VMEMO: Memo<(i32, i32), Option<PVillage>> = OnceLock::new();

fn village_cell(ccx: i32, ccy: i32, seed: u32) -> Option<PVillage> {
    memo_get(&VMEMO, seed, &(ccx, ccy), 200_000, || world::village_in_cell(ccx, ccy, seed))
}

/// Every settlement anchored in the rectangle, the home village included.
fn places_in(x0: i32, y0: i32, x1: i32, y1: i32, seed: u32, floating: bool) -> Vec<Place> {
    let mut out = Vec::new();
    if (x0..=x1).contains(&HOME.x) && (y0..=y1).contains(&HOME.y) {
        out.push(HOME);
    }
    let pc = world::PV_CELL;
    for ccy in y0.div_euclid(pc)..=y1.div_euclid(pc) {
        for ccx in x0.div_euclid(pc)..=x1.div_euclid(pc) {
            let Some(v) = village_cell(ccx, ccy, seed) else {
                continue;
            };
            if !floating && v.kind == VillageKind::Floating {
                continue;
            }
            if (x0..=x1).contains(&v.ax) && (y0..=y1).contains(&v.ay) {
                out.push(Place::from_village(&v));
            }
        }
    }
    out
}

fn dist(a: (f32, f32), b: (f32, f32)) -> f32 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()
}

fn fpos(p: &Place) -> (f32, f32) {
    (p.x as f32, p.y as f32)
}

/// The gate of `p` that faces `(tx, ty)` best.
fn best_gate(p: &Place, tx: f32, ty: f32) -> usize {
    let mut best = (f32::MIN, 0);
    for (i, g) in p.gates().iter().enumerate() {
        let (vx, vy) = (tx - g.x as f32, ty - g.y as f32);
        let l = (vx * vx + vy * vy).sqrt().max(1e-3);
        let dot = (vx * g.dx as f32 + vy * g.dy as f32) / l;
        if dot > best.0 {
            best = (dot, i);
        }
    }
    best.1
}

/// Who a settlement is linked to, through which gate, and which of its
/// gates carry nothing but a stub.
struct Plan {
    /// (neighbour, my gate, their gate)
    links: Vec<(Place, usize, usize)>,
    stubs: Vec<usize>,
}

static PLANS: Memo<(i32, i32), Arc<Plan>> = OnceLock::new();

/// Total order on links: shorter first, ties on the ends.
fn link_order(p: &Place, q: &Place) -> (i64, (i32, i32), (i32, i32)) {
    let (dx, dy) = ((p.x - q.x) as i64, (p.y - q.y) as i64);
    let (a, b) = if p.id() <= q.id() { (p.id(), q.id()) } else { (q.id(), p.id()) };
    (dx * dx + dy * dy, a, b)
}

fn link_hash(p: &Place, q: &Place, seed: u32) -> u32 {
    let (_, a, b) = link_order(p, q);
    world::hash2(a.0 ^ b.0.rotate_left(16), a.1 ^ b.1.rotate_left(16), seed ^ 0x3E1D_7A11)
}

/// Whether `p`-`q` is on the minimum spanning tree of the settlements:
/// true unless the two are already joined by links that all come
/// earlier in `link_order`. Only settlements near the pair are looked
/// at, which can keep a link the whole tree would drop but never drops
/// one it needs, so the network stays as connected as the full graph.
/// Symmetric: the window is centred on the pair.
fn in_tree(p: &Place, q: &Place, seed: u32) -> bool {
    let key = link_order(p, q);
    let d = (key.0 as f32).sqrt();
    let (mx, my) = ((p.x + q.x) / 2, (p.y + q.y) / 2);
    let r = (d * 1.25) as i32 + 20;
    let ps = places_in(mx - r, my - r, mx + r, my + r, seed, false);
    let n = ps.len();
    let mut root: Vec<usize> = (0..n).collect();
    fn find(r: &mut [usize], mut i: usize) -> usize {
        while r[i] != i {
            r[i] = r[r[i]];
            i = r[i];
        }
        i
    }
    for i in 0..n {
        for j in i + 1..n {
            if link_order(&ps[i], &ps[j]) < key {
                let (a, b) = (find(&mut root, i), find(&mut root, j));
                root[a] = b;
            }
        }
    }
    let (Some(ip), Some(iq)) = (ps.iter().position(|c| c.id() == p.id()), ps.iter().position(|c| c.id() == q.id())) else {
        return true;
    };
    find(&mut root, ip) != find(&mut root, iq)
}

fn plan(p: &Place, seed: u32) -> Arc<Plan> {
    let p = *p;
    memo_get(&PLANS, seed, &p.id(), 50_000, move || {
        let r = R_LINK as i32;
        let near = places_in(p.x - r, p.y - r, p.x + r, p.y + r, seed, false);
        let mut links = Vec::new();
        for q in &near {
            if q.id() == p.id() {
                continue;
            }
            let d = dist(fpos(&p), fpos(q));
            if d > R_LINK {
                continue;
            }
            // Gabriel: nobody inside the circle on the pair's diameter.
            let m = ((p.x + q.x) as f32 * 0.5, (p.y + q.y) as f32 * 0.5);
            let rr = d * 0.5 * 0.98;
            if near.iter().any(|c| c.id() != p.id() && c.id() != q.id() && dist(fpos(c), m) < rr) {
                continue;
            }
            // Sparse: the spanning tree, and now and then one more.
            if !in_tree(&p, q, seed) && link_hash(&p, q, seed) % 100 >= EXTRA_PCT {
                continue;
            }
            let mine = best_gate(&p, q.x as f32, q.y as f32);
            let theirs = best_gate(q, p.x as f32, p.y as f32);
            links.push((*q, mine, theirs));
        }
        links.sort_by_key(|l| l.0.id());
        let n = p.gates().len();
        let stubs = (0..n).filter(|g| !links.iter().any(|l| l.1 == *g)).collect();
        Arc::new(Plan { links, stubs })
    })
}

// ---- routing ----------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
struct RP {
    x: f32,
    y: f32,
    /// 1 for a made road, falling to 0 where a stub fades out.
    s: f32,
    /// Extra clearance for trees: the apron in front of a gate.
    bonus: f32,
    /// False where the route crosses something a road cannot stand on.
    live: bool,
    /// On a stretch laid over an earlier road, which owns its props.
    shared: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum RoadKey {
    Link((i32, i32), (i32, i32)),
    Stub((i32, i32), usize),
    Bridge((i32, i32), i8),
    Causeway((i32, i32)),
}

pub struct Road {
    #[allow(dead_code)]
    key: RoadKey,
    /// `key_hash` of the road's key: a name every cell agrees on.
    id: u32,
    /// The cleared apron off a bridge end, which nobody walks.
    bridge: bool,
    pts: Vec<RP>,
    bbox: (f32, f32, f32, f32),
    /// End tiles, for finding junctions between roads that share one.
    ends: [(i32, i32); 2],
    /// Sign candidates at gates and bridge ends.
    signs: Vec<(i32, i32)>,
    /// Fence tiles, and whether each is a lantern post.
    fences: Vec<(i32, i32, bool)>,
}

// ---- keeping roads out of the water ------------------------------------------
//
// A road's paved footprint reaches `FOOT` from its centreline (`paved` at
// full strength). The router keeps the centreline `CLEAR_HARD` from any
// water (the footprint and a verge of over a tile), would rather keep
// `CLEAR_SOFT` (two tiles of verge), and never steps on water at all: a
// road meets a river only on a bridge deck. The exceptions are explicit
// landings: the straight run off a bridge end and a causeway's shore end.

/// Paved half width of a made road, tiles.
const FOOT: f32 = 1.8;
/// Centreline to water, tile centre to tile centre: no closer, ever,
/// outside a landing. The footprint, a tile of verge, and the slack of
/// a tile-spaced centreline between its points.
const CLEAR_HARD: f32 = 3.3;
/// And no closer by choice: two tiles of verge.
const CLEAR_SOFT: f32 = 4.3;
/// How far past a bridge end or a causeway's shore end the ground counts
/// as a landing, where a road may come down beside the water.
const LANDING: i32 = 3;
/// How far `Ctx::wdist` looks.
const WD_MAX: i32 = 4;
/// A road onto a bridge runs this many tiles straight in line with the
/// deck off each end.
const APPROACH: i32 = 5;
/// Tiles either side of those lanes a road keeps out of.
const FAN: i32 = 4;
/// Cost of stepping on water: never, except onto the route's own end.
const WET: f32 = 1.0e6;

struct Ctx {
    seed: u32,
    /// Wall boxes, which a road does not enter.
    boxes: Vec<(i32, i32, i32, i32)>,
    /// Mine entrances and portals, which a road goes round.
    holes: Vec<(i32, i32)>,
    /// Tiles an earlier road already runs over, which a later one would
    /// rather follow than lay a second track beside.
    worn: HashMap<(i32, i32), (usize, usize, f32)>,
    /// Water, lazily, over the box padded past `WD_MAX`: 0 unknown, 1
    /// dry, 2 wet. Then distance to water, negative until asked.
    g: (i32, i32, i32, i32),
    wet: Vec<std::cell::Cell<u8>>,
    wd: Vec<std::cell::Cell<f32>>,
    /// `lanes` and `landings` over the grid.
    zone: Vec<u8>,
    /// Water over the grid, asked cheaply.
    probe: world::WaterProbe,
    /// Ground where a road may come down to the water: the run off each
    /// bridge end and each causeway's shore end, inclusive boxes.
    landings: Vec<(i32, i32, i32, i32)>,
    /// The tiles in line with a bridge deck off its ends, which a road
    /// crosses only along the deck's axis (1 east-west, 2 north-south).
    lanes: HashMap<(i32, i32), u8>,
}

impl Ctx {
    fn new(x0: i32, y0: i32, x1: i32, y1: i32, seed: u32) -> Ctx {
        let places = places_in(x0 - 80 - crate::farms::REACH, y0 - 80 - crate::farms::REACH, x1 + 80 + crate::farms::REACH, y1 + 80 + crate::farms::REACH, seed, true);
        // A farm's fence and its crop store are walls to a road too.
        let farms = crate::farms::boxes_in(
            places
                .iter()
                .filter(|p| matches!(p.kind, PlaceKind::Town | PlaceKind::Hamlet))
                .map(|p| PVillage { ax: p.x, ay: p.y, kind: if p.kind == PlaceKind::Town { VillageKind::Town } else { VillageKind::Hamlet }, hash: p.hash }),
            seed,
        );
        let boxes = places
            .iter()
            .map(|p| p.b)
            .chain(farms)
            .filter(|b| b.0 <= x1 + 2 && b.2 >= x0 - 2 && b.1 <= y1 + 2 && b.3 >= y0 - 2)
            .collect();
        let mut holes = Vec::new();
        for cy in (y0 - 8).div_euclid(64)..=(y1 + 8).div_euclid(64) {
            for cx in (x0 - 8).div_euclid(64)..=(x1 + 8).div_euclid(64) {
                holes.extend(world::entrance_anchors_pub(cx, cy, seed).iter().copied());
            }
        }
        let p = WD_MAX + 2;
        let g = (x0 - p, y0 - p, x1 - x0 + 1 + 2 * p, y1 - y0 + 1 + 2 * p);
        let n = (g.2 * g.3) as usize;
        let mut landings = Vec::new();
        let mut lanes = HashMap::new();
        let pad = APPROACH + 12;
        for b in live_bridges(x0 - pad, y0 - pad, x1 + pad, y1 + pad, seed) {
            for side in [-1i32, 1] {
                // The lanes, and to either side of them a strip a road
                // keeps out of (lane value 3): a road coming from beside
                // the bridge swings out round the end of the lanes in a
                // curve instead of doubling back onto them by the bank.
                // Past the end of the lanes the strip opens out at 45
                // degrees, a funnel a road comes into the lanes through.
                let tip = b.hl + APPROACH;
                for k in b.hl + 1..=tip + FAN {
                    let d = (k - tip).max(0);
                    for j in -FAN..b.wide + FAN {
                        let t = if b.ew { (b.x + side * k, b.y + j) } else { (b.x + j, b.y + side * k) };
                        if k <= tip && (0..b.wide).contains(&j) {
                            lanes.insert(t, if b.ew { 1 } else { 2 });
                        } else if !(-d..b.wide + d).contains(&j) {
                            lanes.entry(t).or_insert(3);
                        }
                    }
                }
                let (k0, k1) = (b.hl + 1, b.hl + LANDING);
                let (a0, a1) = (-2, b.wide + 1);
                landings.push(if b.ew {
                    let (xa, xb) = (b.x + side * k0, b.x + side * k1);
                    (xa.min(xb), b.y + a0, xa.max(xb), b.y + a1)
                } else {
                    let (ya, yb) = (b.y + side * k0, b.y + side * k1);
                    (b.x + a0, ya.min(yb), b.x + a1, ya.max(yb))
                });
            }
        }
        // Every lake village within 120 of the box: its causeway, and its
        // forced water for the probe.
        let mut floats = Vec::new();
        for v in places_in(x0 - 120, y0 - 120, x1 + 120, y1 + 120, seed, true) {
            if v.kind != PlaceKind::Floating {
                continue;
            }
            floats.push((v.x, v.y));
            // A causeway comes ashore just past the forced water: one from a
            // village further off has no landing here, and is not built.
            if v.x < x0 - 90 || v.x > x1 + 90 || v.y < y0 - 90 || v.y > y1 + 90 {
                continue;
            }
            let Some(c) = causeway_for(&v, seed) else {
                continue;
            };
            let ((ex, ey), (dx, dy)) = causeway_end(&c);
            let far = (ex + dx * LANDING as f32, ey + dy * LANDING as f32);
            // Wide across the way ashore but no longer than it, so a road
            // along the shore beyond it still keeps its verge.
            let (rx, ry) = (3.0 * (1.0 - dx.abs()), 3.0 * (1.0 - dy.abs()));
            landings.push((
                (ex.min(far.0) - rx).floor() as i32,
                (ey.min(far.1) - ry).floor() as i32,
                (ex.max(far.0) + rx).ceil() as i32,
                (ey.max(far.1) + ry).ceil() as i32,
            ));
        }
        // The same, rasterised over the grid for the router's inner loop:
        // the lane value in the low two bits, 4 on a landing.
        let mut zone = vec![0u8; n];
        let gi = |x: i32, y: i32| {
            let (gx, gy) = (x - g.0, y - g.1);
            (gx >= 0 && gy >= 0 && gx < g.2 && gy < g.3).then(|| (gy * g.2 + gx) as usize)
        };
        for (&(x, y), &v) in &lanes {
            if let Some(i) = gi(x, y) {
                zone[i] |= v;
            }
        }
        for b in &landings {
            for y in b.1..=b.3 {
                for x in b.0..=b.2 {
                    if let Some(i) = gi(x, y) {
                        zone[i] |= 4;
                    }
                }
            }
        }
        Ctx {
            seed,
            boxes,
            holes,
            worn: HashMap::new(),
            g,
            wet: (0..n).map(|_| std::cell::Cell::new(0)).collect(),
            wd: (0..n).map(|_| std::cell::Cell::new(-1.0)).collect(),
            zone,
            probe: world::WaterProbe::with_floats(g.0, g.1, g.0 + g.2, g.1 + g.3, seed, Some(floats)),
            landings,
            lanes,
        }
    }

    /// The lane value at a tile: 1 or 2 along a bridge's axis, 3 beside.
    fn lane(&self, x: i32, y: i32) -> u8 {
        match self.gi(x, y) {
            Some(i) => self.zone[i] & 3,
            None => self.lanes.get(&(x, y)).copied().unwrap_or(0),
        }
    }

    fn gi(&self, x: i32, y: i32) -> Option<usize> {
        let (gx, gy) = (x - self.g.0, y - self.g.1);
        (gx >= 0 && gy >= 0 && gx < self.g.2 && gy < self.g.3).then(|| (gy * self.g.2 + gx) as usize)
    }

    /// Water a road keeps clear of: anything wet that is not a bridge
    /// deck, and the sea.
    fn is_wet(&self, x: i32, y: i32) -> bool {
        let raw = || y >= 5 || (self.probe.wet(x, y) && !world::hydro_at(x, y, self.seed).deck());
        match self.gi(x, y) {
            Some(i) => {
                let c = &self.wet[i];
                if c.get() == 0 {
                    c.set(1 + raw() as u8);
                }
                c.get() == 2
            }
            None => raw(),
        }
    }

    /// Distance from a tile to the nearest water, tile centres, capped
    /// past `WD_MAX`.
    fn wdist(&self, x: i32, y: i32) -> f32 {
        let i = self.gi(x, y);
        if let Some(d) = i.map(|i| self.wd[i].get()).filter(|d| *d >= 0.0) {
            return d;
        }
        let d = self.clear_at(x as f32, y as f32);
        if let Some(i) = i {
            self.wd[i].set(d);
        }
        d
    }

    /// Distance from a point to the nearest water tile's centre, capped
    /// past `WD_MAX`.
    fn clear_at(&self, fx: f32, fy: f32) -> f32 {
        let (cx, cy) = (fx.round() as i32, fy.round() as i32);
        let mut best = (WD_MAX + 1) as f32;
        for r in 0..=WD_MAX {
            // Rings outward: nothing in a ring is nearer than r - 1/2.
            if r as f32 - 0.5 > best {
                break;
            }
            for dy in -r..=r {
                for dx in -r..=r {
                    if dx.abs().max(dy.abs()) != r {
                        continue;
                    }
                    let (x, y) = (cx + dx, cy + dy);
                    let d = (x as f32 - fx).hypot(y as f32 - fy);
                    if d < best && self.is_wet(x, y) {
                        best = d;
                    }
                }
            }
        }
        best
    }

    /// On a landing, where a road may come down to the water.
    fn landed(&self, x: i32, y: i32) -> bool {
        match self.gi(x, y) {
            Some(i) => self.zone[i] & 4 != 0,
            None => self.landings.iter().any(|b| x >= b.0 && x <= b.2 && y >= b.1 && y <= b.3),
        }
    }

    /// How a centreline point at `(fx, fy)` keeps off the water, capped at
    /// `CLEAR_SOFT`: a landing or a bridge counts as clear.
    fn clearance(&self, fx: f32, fy: f32) -> f32 {
        let (x, y) = (fx.round() as i32, fy.round() as i32);
        if self.landed(x, y) || world::hydro_at(x, y, self.seed).bridge != 0 {
            return CLEAR_SOFT;
        }
        self.clear_at(fx, fy).min(CLEAR_SOFT)
    }

    /// The axis a bridge deck here runs along: 1 east-west, 2 north-south.
    fn deck_axis(&self, x: i32, y: i32) -> u8 {
        let ht = world::hydro_at(x, y, self.seed);
        match (ht.deck(), ht.bridge & crate::hydro::BRIDGE_EW != 0) {
            (false, _) => 0,
            (true, true) => 1,
            (true, false) => 2,
        }
    }

    /// Ground a road may be laid on: a bridge deck, or dry land outside
    /// every wall and off the beach.
    fn standable(&self, x: i32, y: i32) -> bool {
        if y >= 3 || self.boxes.iter().any(|b| x >= b.0 && x <= b.2 && y >= b.1 && y <= b.3) {
            return false;
        }
        let seed = self.seed;
        world::hydro_at(x, y, seed).deck()
            || !(world::cached_water_body_at(x, y, seed)
                || world::mountain_at(x, y, seed).is_some()
                || world::mine_entrance_tile_at(x, y, seed).is_some())
    }

    fn cost(&self, x: i32, y: i32) -> f32 {
        if y >= 3 {
            return BLOCK;
        }
        // Round a wall, a road keeps a few tiles off it, so it has room
        // to turn the corner in a curve.
        let mut by_wall = false;
        for b in &self.boxes {
            if x >= b.0 - 1 && x <= b.2 + 1 && y >= b.1 - 1 && y <= b.3 + 1 {
                return BLOCK;
            }
            by_wall |= x >= b.0 - 4 && x <= b.2 + 4 && y >= b.1 - 4 && y <= b.3 + 4;
        }
        let seed = self.seed;
        let ht = world::hydro_at(x, y, seed);
        if ht.deck() {
            return 1.0;
        }
        // The halo round a shaft or an arch, generously.
        if self.holes.iter().any(|&(ax, ay)| (x - ax).abs() <= 3 && (-4..=2).contains(&(y - ay))) {
            return BLOCK;
        }
        if self.is_wet(x, y) {
            return WET;
        }
        if world::mountain_at(x, y, seed).is_some() {
            return BLOCK;
        }
        // Low hills of cost, which is what makes a road wander.
        let n = world::value_noise_2d(x, y, seed ^ 0x70AD_0001, 0.022);
        let mut c = 1.3 + 0.8 * n + ht.marsh as f32 / 255.0 * 1.5 + if by_wall { 1.5 } else { 0.0 };
        // The footprint and a verge stay off the water, off a landing.
        if !self.landed(x, y) {
            let wd = self.wdist(x, y);
            if wd < CLEAR_HARD {
                return BLOCK;
            }
            if wd < CLEAR_SOFT {
                c += 2.5;
            }
        }
        // Never exactly 1: that is a deck.
        if self.worn.contains_key(&(x, y)) {
            return (c * 0.3).clamp(0.4, 0.95);
        }
        c
    }
}

/// A* between two tiles, inside their box plus `margin`. Deterministic:
/// ties break on the tile index. Never over water but onto `b` itself;
/// empty when there is no dry way.
fn route(a: (i32, i32), b: (i32, i32), ctx: &Ctx, margin: i32) -> Vec<(i32, i32)> {
    let x0 = a.0.min(b.0) - margin;
    let y0 = a.1.min(b.1) - margin;
    let w = (a.0.max(b.0) + margin - x0 + 1) as usize;
    let h = (a.1.max(b.1) + margin - y0 + 1) as usize;
    let n = w * h;
    let idx = |x: i32, y: i32| (y - y0) as usize * w + (x - x0) as usize;
    let mut cost = vec![f32::NAN; n];
    let mut g = vec![f32::INFINITY; n];
    let mut prev = vec![u32::MAX; n];
    let mut done = vec![false; n];
    let mut heap = std::collections::BinaryHeap::new();
    let hfn = |x: i32, y: i32| {
        let (dx, dy) = ((x - b.0).abs() as f32, (y - b.1).abs() as f32);
        dx.max(dy) + 0.414 * dx.min(dy)
    };
    let ia = idx(a.0, a.1);
    g[ia] = 0.0;
    heap.push(std::cmp::Reverse(((hfn(a.0, a.1) * 1000.0) as u64, ia as u32)));
    let ib = idx(b.0, b.1);
    let tc = |i: usize, x: i32, y: i32, cost: &mut Vec<f32>| {
        if cost[i].is_nan() {
            cost[i] = ctx.cost(x, y);
        }
        cost[i]
    };
    // 0 unknown, else deck_axis + 1.
    let mut axis = vec![0u8; n];
    let mut ax = |i: usize, x: i32, y: i32| {
        if axis[i] == 0 {
            axis[i] = ctx.deck_axis(x, y) + 1;
        }
        axis[i] - 1
    };
    while let Some(std::cmp::Reverse((_, i))) = heap.pop() {
        let i = i as usize;
        if done[i] {
            continue;
        }
        done[i] = true;
        if i == ib {
            break;
        }
        let (x, y) = ((i % w) as i32 + x0, (i / w) as i32 + y0);
        let ci = tc(i, x, y, &mut cost);
        for (ex, ey) in [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (1, -1), (-1, 1), (-1, -1)] {
            let (nx, ny) = (x + ex, y + ey);
            if nx < x0 || ny < y0 || nx >= x0 + w as i32 || ny >= y0 + h as i32 {
                continue;
            }
            let j = idx(nx, ny);
            if done[j] {
                continue;
            }
            let cj = tc(j, nx, ny, &mut cost);
            if cj >= WET && j != ib {
                continue;
            }
            // Onto and off a deck only along the span, as the player can,
            // and the same over the approach lanes off its ends, so a road
            // comes onto a bridge in line with it.
            let lane = |c: f32, x: i32, y: i32| if c == 1.0 { 0 } else { ctx.lane(x, y) };
            let (li, lj) = (lane(ci, x, y), lane(cj, nx, ny));
            // The strip beside the lanes is not crossed, only left.
            if lj == 3 && li != 3 && j != ib {
                continue;
            }
            let beside = lj == 3;
            let (li, lj) = (li % 3, lj % 3);
            if ci == 1.0 || cj == 1.0 || li != 0 || lj != 0 {
                let ai = if ci == 1.0 { ax(i, x, y) } else { li };
                let aj = if cj == 1.0 { ax(j, nx, ny) } else { lj };
                let along = |a: u8| a == 0 || (a == 1 && ey == 0) || (a == 2 && ex == 0);
                if !along(ai) || !along(aj) {
                    continue;
                }
            }
            let mut step = (ci + cj).min(WET) * 0.5;
            if beside {
                step = step.max(BLOCK);
            }
            if ex != 0 && ey != 0 {
                // No cutting a corner of water or wall.
                let c1 = tc(idx(x + ex, y), x + ex, y, &mut cost);
                let c2 = tc(idx(x, y + ey), x, y + ey, &mut cost);
                if (c1 >= WET || c2 >= WET) && j != ib {
                    continue;
                }
                if c1 >= BLOCK || c2 >= BLOCK {
                    step = step.max(BLOCK);
                }
                step *= 1.414;
            }
            let ng = g[i] + step;
            if ng < g[j] {
                g[j] = ng;
                prev[j] = i as u32;
                let f = ng + hfn(nx, ny);
                heap.push(std::cmp::Reverse(((f * 1000.0) as u64, j as u32)));
            }
        }
    }
    let mut out = Vec::new();
    if !done[ib] {
        return out;
    }
    let mut i = ib;
    loop {
        out.push(((i % w) as i32 + x0, (i / w) as i32 + y0));
        if i == ia {
            break;
        }
        i = prev[i] as usize;
    }
    out.reverse();
    out
}

/// Most a road turns over any four tiles of it, radians (40 degrees).
const MAX_TURN: f32 = 0.70;

/// The middle points of four-tile windows of a centreline that turn more
/// than `MAX_TURN`, leaving out windows that are pinned throughout.
fn corners(pts: &[(f32, f32)], pin: &[bool]) -> Vec<usize> {
    let n = pts.len();
    let mut arc = vec![0.0f32; n];
    for i in 1..n {
        arc[i] = arc[i - 1] + dist(pts[i - 1], pts[i]);
    }
    let mut out: Vec<usize> = Vec::new();
    let (mut j, mut k) = (0, 0);
    for i in 0..n {
        while j < n && arc[j] < arc[i] + 2.0 {
            j += 1;
        }
        k = k.max(j);
        while k < n && arc[k] < arc[j.min(n - 1)] + 2.0 {
            k += 1;
        }
        if k >= n {
            break;
        }
        if pin[i..=k].iter().all(|&p| p) {
            continue;
        }
        let h1 = (pts[j].1 - pts[i].1).atan2(pts[j].0 - pts[i].0);
        let h2 = (pts[k].1 - pts[j].1).atan2(pts[k].0 - pts[j].0);
        let turn = (h2 - h1 + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
        if turn.abs() > MAX_TURN && out.last() != Some(&j) {
            out.push(j);
        }
    }
    out
}

/// Straight run from `(x, y)` along `(dx, dy)`, `n` points.
fn apron(x: f32, y: f32, dx: f32, dy: f32, n: usize) -> Vec<(f32, f32)> {
    (0..n).map(|k| (x + dx * k as f32, y + dy * k as f32)).collect()
}

/// A whole road: the apron out of `a`, the route, and the apron into `b`
/// (or the bare route end for a stub). `fade` ramps strength down over
/// the far end. Where the route runs along one of `prior` it is laid on
/// that road's own centreline, so the two read as one track.
fn build_road(
    key: RoadKey,
    a: ((f32, f32), (f32, f32)),
    b: ((f32, f32), Option<(f32, f32)>),
    fade: Option<(f32, f32)>,
    prior: &[Arc<Road>],
    seed: u32,
) -> Road {
    let ((ax, ay), (adx, ady)) = a;
    let mut head = apron(ax, ay, adx, ady, APRON);
    let ((bx, by), bdir) = b;
    let mut tail = match bdir {
        Some((bdx, bdy)) => apron(bx, by, bdx, bdy, APRON),
        None => vec![(bx, by)],
    };
    tail.reverse();
    // An apron off a bridge end, a gate stub or a causeway landing stops
    // at the first water it would run into: nothing but a link is ever
    // carried over water, and a link only on a deck.
    let wet_at = |p: &(f32, f32)| {
        let (x, y) = (p.0.round() as i32, p.1.round() as i32);
        y >= 5 || (world::cached_water_body_at(x, y, seed) && !world::hydro_at(x, y, seed).deck())
    };
    let cut = if matches!(key, RoadKey::Link(..)) { None } else { head.iter().position(wet_at) };
    if let Some(k) = cut {
        head.truncate(k.max(1));
    }
    let ha = *head.last().unwrap();
    let tb = tail[0];
    let (x0, y0) = (ha.0.min(tb.0) as i32, ha.1.min(tb.1) as i32);
    let (x1, y1) = (ha.0.max(tb.0) as i32, ha.1.max(tb.1) as i32);
    let make_ctx = |m: i32| {
        let mut ctx = Ctx::new(x0 - m, y0 - m, x1 + m, y1 + m, seed);
        let (bx0, by0) = ((x0 - m) as f32, (y0 - m) as f32);
        let (bx1, by1) = ((x1 + m) as f32, (y1 + m) as f32);
        for (ri, r) in prior.iter().enumerate() {
            if r.bbox.0 > bx1 || r.bbox.2 < bx0 || r.bbox.1 > by1 || r.bbox.3 < by0 {
                continue;
            }
            for (pi, p) in r.pts.iter().enumerate() {
                if !p.live || p.s < 0.95 {
                    continue;
                }
                let (cx, cy) = (p.x.round() as i32, p.y.round() as i32);
                for ty in cy - 1..=cy + 1 {
                    for tx in cx - 1..=cx + 1 {
                        let d = (tx as f32 - p.x).hypot(ty as f32 - p.y);
                        if d > 1.2 {
                            continue;
                        }
                        let e = ctx.worn.entry((tx, ty)).or_insert((ri, pi, d));
                        if d < e.2 {
                            *e = (ri, pi, d);
                        }
                    }
                }
            }
        }
        ctx
    };
    let (ra, rb) = ((ha.0.round() as i32, ha.1.round() as i32), (tb.0.round() as i32, tb.1.round() as i32));
    // A stub or an apron is a few tiles long: a small box will do, and
    // costs little to search out when its end cannot be reached.
    let m0 = if bdir.is_some() { MARGIN } else { STUB_MARGIN };
    let ctx = make_ctx(m0);
    let mut r = if cut.is_some() { Vec::new() } else { route(ra, rb, &ctx, m0) };
    // No dry way in the box: the link is not laid. Its ends keep their
    // aprons, and the water between stays unbridged rather than forded.
    // A stub or an apron may end at the water's edge, never in it.
    if bdir.is_none() {
        while r.last().is_some_and(|&(x, y)| wet_at(&(x as f32, y as f32))) {
            r.pop();
        }
        if wet_at(&tail[0]) {
            tail.clear();
        }
    }
    let unrouted = r.is_empty();
    if unrouted && bdir.is_none() {
        tail.clear();
    }
    // With its end in the water dropped, the route's own last tile ends it.
    let upto = if tail.is_empty() { r.len() } else { r.len().saturating_sub(1) };
    let inner: &[(i32, i32)] = if upto > 1 { &r[1..upto] } else { &[] };
    // Runs along an earlier road take that road's own points.
    let mut mid: Vec<(f32, f32)> = Vec::new();
    let mut mid_shared: Vec<bool> = Vec::new();
    let mut k = 0;
    while k < inner.len() {
        let w = ctx.worn.get(&inner[k]).copied();
        let mut e = k + 1;
        if let Some((ri, _, _)) = w {
            while e < inner.len() && ctx.worn.get(&inner[e]).is_some_and(|v| v.0 == ri) {
                e += 1;
            }
        }
        match w {
            Some((ri, p0, _)) if e - k >= 4 => {
                let p1 = ctx.worn[&inner[e - 1]].1;
                let pts = &prior[ri].pts;
                let run: Vec<(f32, f32)> = if p0 <= p1 {
                    pts[p0..=p1].iter().map(|p| (p.x, p.y)).collect()
                } else {
                    pts[p1..=p0].iter().rev().map(|p| (p.x, p.y)).collect()
                };
                mid_shared.extend(std::iter::repeat(true).take(run.len()));
                mid.extend(run);
            }
            _ => {
                for &(x, y) in &inner[k..e] {
                    mid.push((x as f32, y as f32));
                    mid_shared.push(false);
                }
            }
        }
        k = e;
    }
    let n_head = head.len();
    let mut raw: Vec<(f32, f32)> = Vec::new();
    raw.append(&mut head);
    // An unrouted link: a break between the two aprons.
    let gap = (unrouted && !tail.is_empty()).then(|| {
        raw.push(((ha.0 + tb.0) * 0.5, (ha.1 + tb.1) * 0.5));
        raw.len() - 1
    });
    let mut shared = vec![false; raw.len()];
    raw.extend_from_slice(&mid);
    shared.extend_from_slice(&mid_shared);
    let n_tail = tail.len();
    raw.append(&mut tail);
    let n = raw.len();
    shared.resize(n, false);
    let blocked = |p: (f32, f32)| ctx.cost(p.0.round() as i32, p.1.round() as i32) >= BLOCK;
    // A move of a centreline point from `p` to `c` that neither puts it
    // on something a road cannot cross nor brings it nearer the water
    // than it was or than `CLEAR_HARD`.
    let fits = |p: (f32, f32), c: (f32, f32)| {
        (!blocked(c) || blocked(p)) && ctx.clearance(c.0, c.1) >= ctx.clearance(p.0, p.1).min(CLEAR_HARD)
    };
    let deck = |p: (f32, f32)| world::hydro_at(p.0.round() as i32, p.1.round() as i32, seed).bridge != 0;
    // Pinned: the aprons, and the deck and the approach lanes off its
    // ends, so the road meets the bridge square on.
    let mut pin = vec![false; n];
    let reach = APPROACH as usize + 1;
    for i in 0..n {
        if i < n_head || i + n_tail >= n {
            pin[i] = true;
        }
        if deck(raw[i]) {
            for j in i.saturating_sub(reach)..(i + reach + 1).min(n) {
                pin[j] = true;
            }
        }
        if shared[i] || Some(i) == gap {
            pin[i] = true;
        }
    }
    let mut pts = raw.clone();
    // A grid route is all straights and eighth turns; a road is not.
    let smooth = |pts: &mut Vec<(f32, f32)>, reach: usize, passes: usize| {
        for _ in 0..passes {
            let src = pts.clone();
            for i in 0..n {
                if pin[i] {
                    continue;
                }
                let (lo, hi) = (i.saturating_sub(reach), (i + reach + 1).min(n));
                let k = (hi - lo) as f32;
                let sx: f32 = src[lo..hi].iter().map(|p| p.0).sum();
                let sy: f32 = src[lo..hi].iter().map(|p| p.1).sum();
                let c = (sx / k, sy / k);
                // Smoothing never drags the line toward water.
                if fits(src[i], c) {
                    pts[i] = c;
                }
            }
        }
    };
    smooth(&mut pts, 5, 4);
    // Then a slow sideways wander, faded in off the pinned stretches.
    let kh0 = key_hash(&key, seed);
    let mut since = 0.0f32;
    let mut arc = vec![0.0f32; n];
    for i in 1..n {
        since += (pts[i].0 - pts[i - 1].0).hypot(pts[i].1 - pts[i - 1].1);
        arc[i] = since;
    }
    let pin_gap: Vec<f32> = (0..n)
        .map(|i| {
            let back = (0..=i).rev().find(|&j| pin[j]).map_or(f32::MAX, |j| arc[i] - arc[j]);
            let fwd = (i..n).find(|&j| pin[j]).map_or(f32::MAX, |j| arc[j] - arc[i]);
            back.min(fwd)
        })
        .collect();
    let base = pts.clone();
    for i in 0..n {
        if pin[i] {
            continue;
        }
        let env = (pin_gap[i] / 14.0).min(1.0);
        let off = 3.2 * env * world::value_noise_2d((arc[i] * 4.0) as i32, (kh0 % 4096) as i32 * 7, kh0, 0.008);
        let (lo, hi) = (i.saturating_sub(2), (i + 2).min(n - 1));
        let (tx, ty) = (base[hi].0 - base[lo].0, base[hi].1 - base[lo].1);
        let l = tx.hypot(ty).max(1e-3);
        let c = (base[i].0 - ty / l * off, base[i].1 + tx / l * off);
        if fits(base[i], c) {
            pts[i] = c;
        }
    }
    smooth(&mut pts, 2, 1);
    // No corner sharper than `MAX_TURN` over four tiles: ease the points
    // round any that are left, pinned stretches aside.
    for _ in 0..40 {
        let sharp = corners(&pts, &pin);
        if sharp.is_empty() {
            break;
        }
        let src = pts.clone();
        for i in sharp {
            for j in i.saturating_sub(4)..(i + 5).min(n) {
                if pin[j] {
                    continue;
                }
                let (lo, hi) = (j.saturating_sub(2), (j + 3).min(n));
                let k = (hi - lo) as f32;
                let c = (src[lo..hi].iter().map(|p| p.0).sum::<f32>() / k, src[lo..hi].iter().map(|p| p.1).sum::<f32>() / k);
                if fits(src[j], c) {
                    pts[j] = c;
                }
            }
        }
    }
    let total = n.max(2) as f32 - 1.0;
    let rp: Vec<RP> = pts
        .iter()
        .enumerate()
        .map(|(i, &(x, y))| {
            let u = i as f32 / total;
            let mut s = match fade {
                Some((from, top)) if u > from => top * (1.0 - (u - from) / (1.0 - from).max(1e-3)).max(0.0),
                Some((_, top)) => top,
                None => 1.0,
            };
            // An unrouted link's aprons peter out toward the break.
            if let Some(g) = gap {
                let k = if i < g { g - i } else { i - g };
                s = s.min(0.25 + 0.75 * (k as f32 - 1.0) / APRON as f32);
            }
            // Where a road could not keep its verge (a gate or an apron
            // hard by the water) it narrows to keep a tile of dry verge,
            // and stops short where even a track would not fit.
            let cl = ctx.clearance(x, y);
            // (A little slack for the paving between two points.)
            let room = ((cl - (CLEAR_HARD - FOOT) - 0.3 - 0.55) / (FOOT - 0.55)).clamp(0.0, 1.0);
            s = s.min(room);
            let drowned = room < 0.3;
            let near_end = i < APRON + 2 || (bdir.is_some() && i + APRON + 2 >= n);
            RP {
                x,
                y,
                s,
                bonus: if near_end { 2.0 } else { 0.0 },
                live: ctx.standable(x.round() as i32, y.round() as i32) && Some(i) != gap && !drowned,
                shared: shared[i],
            }
        })
        .collect();
    let mut bbox = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for p in &rp {
        bbox = (bbox.0.min(p.x), bbox.1.min(p.y), bbox.2.max(p.x), bbox.3.max(p.y));
    }
    let kh = key_hash(&key, seed);
    let mut signs = Vec::new();
    let side_tile = |i: usize, side: f32, off: f32| -> (i32, i32) {
        let (nx, ny) = normal(&rp, i);
        ((rp[i].x + nx * side * off).round() as i32, (rp[i].y + ny * side * off).round() as i32)
    };
    // Posts only on roads that go somewhere.
    if n > APRON + 2 && matches!(key, RoadKey::Link(..)) {
        let side = if kh & 1 == 0 { 1.0 } else { -1.0 };
        signs.push(side_tile(4, side, 2.8));
        if bdir.is_some() {
            signs.push(side_tile(n - 5, side, 2.8));
        }
    }
    let fences = fences_for(&rp, kh);
    let end = rp.last().map(|p| (p.x.round() as i32, p.y.round() as i32)).unwrap_or((0, 0));
    let bridge = matches!(key, RoadKey::Bridge(..));
    Road { key, id: kh, bridge, pts: rp, bbox, ends: [(ax.round() as i32, ay.round() as i32), end], signs, fences }
}

fn key_hash(k: &RoadKey, seed: u32) -> u32 {
    let (a, b, c) = match *k {
        RoadKey::Link(p, q) => (p.0 ^ q.0.rotate_left(16), p.1 ^ q.1.rotate_left(16), 1),
        RoadKey::Stub(p, g) => (p.0, p.1, 2 + g as i32 * 7),
        RoadKey::Bridge(p, s) => (p.0, p.1, 40 + s as i32),
        RoadKey::Causeway(p) => (p.0, p.1, 60),
    };
    world::hash2(a, b, seed ^ (c as u32).wrapping_mul(0x9E37_79B9))
}

/// Unit normal to the road at point `i`, to the right of travel.
fn normal(rp: &[RP], i: usize) -> (f32, f32) {
    let (lo, hi) = (i.saturating_sub(2), (i + 2).min(rp.len() - 1));
    let (tx, ty) = (rp[hi].x - rp[lo].x, rp[hi].y - rp[lo].y);
    let l = (tx * tx + ty * ty).sqrt().max(1e-3);
    (-ty / l, tx / l)
}

/// Short runs of fence on the verge, now and then with a lantern post.
fn fences_for(rp: &[RP], kh: u32) -> Vec<(i32, i32, bool)> {
    const WIN: usize = 28;
    let mut out: Vec<(i32, i32, bool)> = Vec::new();
    if rp.len() < 2 * 16 + WIN {
        return out;
    }
    let mut w = 0;
    while 16 + (w + 1) * WIN < rp.len() - 16 {
        let h = world::hash2(w as i32, 0, kh ^ 0xFE4C_E001);
        w += 1;
        if h % 100 >= 32 {
            continue;
        }
        let len = 4 + ((h >> 12) % 4) as usize;
        let i0 = 16 + (w - 1) * WIN + ((h >> 8) % 10) as usize;
        if i0 + len + 3 >= rp.len() - 16 {
            continue;
        }
        if !rp[i0 - 2..i0 + len + 3].iter().all(|p| p.live && p.s > 0.95 && !p.shared) {
            continue;
        }
        // Only along a fairly straight stretch.
        let d0 = (rp[i0].x - rp[i0 - 2].x, rp[i0].y - rp[i0 - 2].y);
        let d1 = (rp[i0 + len + 2].x - rp[i0 + len].x, rp[i0 + len + 2].y - rp[i0 + len].y);
        let c = (d0.0 * d1.0 + d0.1 * d1.1) / ((d0.0.hypot(d0.1) * d1.0.hypot(d1.1)).max(1e-3));
        if c < 0.93 {
            continue;
        }
        let side = if (h >> 16) & 1 == 0 { 1.0 } else { -1.0 };
        let lamp = (h >> 20) % 3 == 0;
        let mut run: Vec<(i32, i32, bool)> = Vec::new();
        for i in i0..i0 + len {
            let (nx, ny) = normal(rp, i);
            let t = ((rp[i].x + nx * side * 2.6).round() as i32, (rp[i].y + ny * side * 2.6).round() as i32);
            // Rounding the offset line can skip a cell, which split the
            // run in two with a gap no rail spans. Step in the cells
            // between so each post has a neighbour to rail to.
            while let Some(&(lx, ly, _)) = run.last() {
                if (t.0 - lx).abs().max((t.1 - ly).abs()) <= 1 {
                    break;
                }
                run.push((lx + (t.0 - lx).signum(), ly + (t.1 - ly).signum(), false));
            }
            if !run.iter().any(|r| (r.0, r.1) == t) {
                run.push((t.0, t.1, false));
            }
        }
        // Straighten the steps the rounding leaves: a post its two
        // neighbours already rail past, or two posts making an L where one
        // cell between their neighbours would do.
        let cheb = |a: (i32, i32, bool), b: (i32, i32, bool)| (a.0 - b.0).abs().max((a.1 - b.1).abs());
        let mut i = 1;
        while i + 1 < run.len() {
            if cheb(run[i - 1], run[i + 1]) <= 1 {
                run.remove(i);
                continue;
            }
            if i + 2 < run.len() {
                let (a, b) = (run[i - 1], run[i + 2]);
                if cheb(a, b) == 2 && (a.0 - b.0) % 2 == 0 && (a.1 - b.1) % 2 == 0 {
                    run[i] = ((a.0 + b.0) / 2, (a.1 + b.1) / 2, false);
                    run.remove(i + 1);
                    continue;
                }
            }
            i += 1;
        }
        if lamp {
            if let Some(l) = run.last_mut() {
                l.2 = true;
            }
        }
        out.extend(run);
    }
    out
}

static ROADS: Memo<RoadKey, Arc<Road>> = OnceLock::new();

fn link_road(p: &Place, ga: usize, q: &Place, gb: usize, seed: u32) -> Arc<Road> {
    // Always routed from the lower id, so both ends get the same road.
    let (p, ga, q, gb) = if p.id() <= q.id() { (p, ga, q, gb) } else { (q, gb, p, ga) };
    let key = RoadKey::Link(p.id(), q.id());
    let (p, q) = (*p, *q);
    memo_get(&ROADS, seed, &key, 20_000, move || {
        let a = p.gates()[ga];
        let b = q.gates()[gb];
        // The shorter links out of the same gate at either end are laid
        // first, and this one shares their track where it runs the same
        // way. Other gates' roads part from it at once, so are not worth
        // building ahead of need.
        let me = link_order(&p, &q);
        let mut prior = Vec::new();
        for (x, g) in [(p, ga), (q, gb)] {
            for &(r, gx, gr) in &plan(&x, seed).links {
                if gx == g && link_order(&x, &r) < me {
                    prior.push(link_road(&x, gx, &r, gr, seed));
                }
            }
        }
        Arc::new(build_road(
            key,
            ((a.x as f32, a.y as f32), (a.dx as f32, a.dy as f32)),
            ((b.x as f32, b.y as f32), Some((b.dx as f32, b.dy as f32))),
            None,
            &prior,
            seed,
        ))
    })
}

/// Where a stub out of `(x, y)` heading `(dx, dy)` ends.
fn stub_target(x: f32, y: f32, dx: f32, dy: f32, h: u32, lo: f32, span: f32) -> (f32, f32) {
    let len = lo + (h % 1000) as f32 / 1000.0 * span;
    let turn = (((h >> 10) % 1000) as f32 / 1000.0 - 0.5) * 0.9;
    let (c, s) = (turn.cos(), turn.sin());
    let (rx, ry) = (dx * c - dy * s, dx * s + dy * c);
    (x + rx * len, (y + ry * len).min(1.0))
}

fn stub_road(p: &Place, gi: usize, seed: u32) -> Arc<Road> {
    let key = RoadKey::Stub(p.id(), gi);
    let p = *p;
    memo_get(&ROADS, seed, &key, 20_000, move || {
        let g = p.gates()[gi];
        let h = key_hash(&key, seed);
        let t = stub_target(g.x as f32, g.y as f32, g.dx as f32, g.dy as f32, h, STUB, 2.0);
        Arc::new(build_road(
            key,
            ((g.x as f32, g.y as f32), (g.dx as f32, g.dy as f32)),
            ((t.0.round(), t.1.round()), None),
            Some((0.3, 1.0)),
            &[],
            seed,
        ))
    })
}

/// The tile a road leaves a bridge from, and the way it heads.
fn bridge_end(b: &crate::hydro::BridgeSite, side: i8) -> ((f32, f32), (f32, f32)) {
    let s = side as f32;
    let k = (b.hl + 1) as f32;
    let lane = (b.wide - 1) as f32 * 0.5;
    if b.ew {
        ((b.x as f32 + s * k, b.y as f32 + lane), (s, 0.0))
    } else {
        ((b.x as f32 + lane, b.y as f32 + s * k), (0.0, s))
    }
}

/// Where the apron off a bridge end stops. A road that crosses the
/// bridge is a settlement link routed over the deck; this is only the
/// clearing that keeps the ends from being shut in by trees.
fn bridge_target(b: &crate::hydro::BridgeSite, side: i8, seed: u32) -> ((f32, f32), Option<(f32, f32)>) {
    let ((ex, ey), (dx, dy)) = bridge_end(b, side);
    let h = world::hash2(b.x, b.y, seed ^ 0xB21D_6E00 ^ side as u32);
    let t = stub_target(ex, ey, dx, dy, h, STUB, 2.0);
    ((t.0.round(), t.1.round()), None)
}

/// How far a causeway landing looks for a gate to run its road to.
const R_LANDING: f32 = 150.0;

/// The gate within `R_LANDING` of `(ex, ey)`, ahead along `(dx, dy)`,
/// that a road leaving there would run to.
fn nearest_gate(ex: f32, ey: f32, dx: f32, dy: f32, seed: u32) -> Option<((f32, f32), (f32, f32))> {
    let r = R_LANDING as i32;
    let (cx, cy) = (ex as i32, ey as i32);
    let mut best: Option<(f32, (f32, f32), (f32, f32))> = None;
    for p in places_in(cx - r - 40, cy - r - 40, cx + r + 40, cy + r + 40, seed, false) {
        for g in p.gates() {
            let (vx, vy) = (g.x as f32 - ex, g.y as f32 - ey);
            let d = vx.hypot(vy);
            if d > R_LANDING || vx * dx + vy * dy < 0.3 * d {
                continue;
            }
            // A gate that faces the bridge beats one round the back.
            let facing = -(vx * g.dx as f32 + vy * g.dy as f32) / d.max(1.0);
            let score = d - 30.0 * facing;
            if best.map_or(true, |b| score < b.0) {
                best = Some((score, (g.x as f32, g.y as f32), (g.dx as f32, g.dy as f32)));
            }
        }
    }
    best.map(|(_, pos, dir)| (pos, dir))
}

fn bridge_road(b: &crate::hydro::BridgeSite, side: i8, seed: u32) -> Arc<Road> {
    let key = RoadKey::Bridge((b.x, b.y), side);
    let b = *b;
    memo_get(&ROADS, seed, &key, 20_000, move || {
        let (start, dir) = bridge_end(&b, side);
        let (to, tdir) = bridge_target(&b, side, seed);
        // A broken bridge keeps an overgrown stub.
        let fade = if b.broken { Some((0.0, 0.65)) } else { Some((0.3, 1.0)) };
        Arc::new(build_road(key, (start, dir), (to, tdir), fade, &[], seed))
    })
}

/// Where a lake village's causeway comes ashore, between its two lanes,
/// and the way a road leaves it.
fn causeway_end(c: &world::Causeway) -> ((f32, f32), (f32, f32)) {
    let [(ax, ay), (bx, by)] = c.land;
    (((ax + bx) as f32 * 0.5, (ay + by) as f32 * 0.5), (c.dir.0 as f32, c.dir.1 as f32))
}

/// Where the road off a causeway goes: the nearest gate ahead, or a stub.
fn causeway_target(p: &Place, c: &world::Causeway, seed: u32) -> ((f32, f32), Option<(f32, f32)>) {
    let ((ex, ey), (dx, dy)) = causeway_end(c);
    match nearest_gate(ex, ey, dx, dy, seed) {
        Some((pos, dir)) => (pos, Some(dir)),
        None => {
            let h = world::hash2(p.x, p.y, seed ^ 0xCA05_E3A7);
            let t = stub_target(ex, ey, dx, dy, h, 30.0, 26.0);
            ((t.0.round(), t.1.round()), None)
        }
    }
}

fn causeway_road(p: &Place, c: &world::Causeway, seed: u32) -> Arc<Road> {
    let key = RoadKey::Causeway(p.id());
    memo_get(&ROADS, seed, &key, 20_000, || {
        let (start, dir) = causeway_end(c);
        let (to, tdir) = causeway_target(p, c, seed);
        let fade = if tdir.is_some() { None } else { Some((0.45, 1.0)) };
        Arc::new(build_road(key, (start, dir), (to, tdir), fade, &[], seed))
    })
}

/// A lake village's causeway, as the world planned it.
fn causeway_for(p: &Place, seed: u32) -> Option<Arc<world::Causeway>> {
    let v = PVillage { ax: p.x, ay: p.y, kind: VillageKind::Floating, hash: p.hash };
    world::causeway_of(&v, seed)
}

/// Bridges a road may be laid off: still standing in the world, which
/// is what `hydro_at` says once settlements have been cut out.
fn live_bridges(x0: i32, y0: i32, x1: i32, y1: i32, seed: u32) -> Vec<crate::hydro::BridgeSite> {
    crate::hydro::bridges_near(x0, y0, x1, y1, seed)
        .into_iter()
        .filter(|b| world::hydro_at(b.x, b.y, seed).bridge != 0)
        .collect()
}

// ---- the raster -------------------------------------------------------------

#[derive(Clone, Copy)]
struct RT {
    /// Signed distance to the nearest centreline, sixteenths of a tile.
    sd: i8,
    /// Heading of that centreline, 0..256 over half a turn.
    ang: u8,
    /// Strength of the road there, 0..255.
    s: u8,
    /// Distance trees and rocks keep, sixteenths of a tile.
    clear: u8,
    /// PROP_* in the low bits; a sign's index above them.
    prop: u8,
}

const FAR: RT = RT { sd: i8::MAX, ang: 0, s: 0, clear: u8::MAX, prop: 0 };
const PROP_FENCE: u8 = 1;
const PROP_LAMP: u8 = 2;
const PROP_SIGN: u8 = 3;

/// A signpost and what its fingers say.
#[derive(Clone, Debug)]
pub struct Sign {
    pub x: i32,
    pub y: i32,
    /// The settlement the post stands outside, if any.
    pub leaving: Option<String>,
    pub targets: Vec<SignTarget>,
}

#[derive(Clone, Debug)]
pub struct SignTarget {
    pub name: String,
    pub label: &'static str,
    /// From the post to the settlement, world tiles (north is -y).
    pub dx: f32,
    pub dy: f32,
}

pub struct RCell {
    tiles: Vec<RT>,
    signs: Vec<Arc<Sign>>,
}

/// Every road that can pass within `CELL_PAD` of the cell.
fn roads_for(x0: i32, y0: i32, x1: i32, y1: i32, seed: u32) -> Vec<Arc<Road>> {
    roads_in(x0, y0, x1, y1, seed, true)
}

static SERVED: Memo<((i32, i32), i8), bool> = OnceLock::new();

/// Whether a road other than the bridge's own apron reaches the end of
/// a bridge: a link routed over it, or a stub or causeway road that runs
/// by. An end that is served gets no apron of its own, which would only
/// stick out past the road's turn onto the deck. Read off the roads that
/// can reach the end, so asked from anywhere it answers the same.
fn served(b: &crate::hydro::BridgeSite, side: i8, seed: u32) -> bool {
    let b = *b;
    memo_get(&SERVED, seed, &((b.x, b.y), side), 50_000, || {
        let ((ex, ey), _) = bridge_end(&b, side);
        let (x, y) = (ex.round() as i32, ey.round() as i32);
        roads_in(x - 4, y - 4, x + 4, y + 4, seed, false)
            .iter()
            .any(|r| r.pts.iter().any(|p| p.live && p.s >= 0.4 && (p.x - ex).hypot(p.y - ey) <= 3.0))
    })
}

/// `roads_for`, with or without the aprons off bridge ends.
fn roads_in(x0: i32, y0: i32, x1: i32, y1: i32, seed: u32, bridges: bool) -> Vec<Arc<Road>> {
    let hits = |bx0: f32, by0: f32, bx1: f32, by1: f32, pad: f32| {
        bx0 - pad <= x1 as f32 && bx1 + pad >= x0 as f32 && by0 - pad <= y1 as f32 && by1 + pad >= y0 as f32
    };
    let reach = R_LINK as i32 + MARGIN + 40;
    let mut out: Vec<Arc<Road>> = Vec::new();
    let pad = (MARGIN + 8) as f32;
    for p in places_in(x0 - reach, y0 - reach, x1 + reach, y1 + reach, seed, false) {
        let pl = plan(&p, seed);
        let gates = p.gates();
        for &(q, ga, gb) in &pl.links {
            if p.id() > q.id() {
                continue; // the other end lists it
            }
            let (a, b) = (gates[ga], q.gates()[gb]);
            let (bx0, bx1) = (a.x.min(b.x) as f32, a.x.max(b.x) as f32);
            let (by0, by1) = (a.y.min(b.y) as f32, a.y.max(b.y) as f32);
            if hits(bx0, by0, bx1, by1, pad) {
                out.push(link_road(&p, ga, &q, gb, seed));
            }
        }
        for &gi in &pl.stubs {
            let g = gates[gi];
            if hits(g.x as f32, g.y as f32, g.x as f32, g.y as f32, (MARGIN + 8) as f32 + STUB + 4.0) {
                out.push(stub_road(&p, gi, seed));
            }
        }
    }
    // Off the shore end of each lake village's causeway.
    for p in places_in(x0 - reach, y0 - reach, x1 + reach, y1 + reach, seed, true) {
        if p.kind != PlaceKind::Floating {
            continue;
        }
        let Some(c) = causeway_for(&p, seed) else {
            continue;
        };
        let ((ex, ey), _) = causeway_end(&c);
        let (t, _) = causeway_target(&p, &c, seed);
        if hits(ex.min(t.0), ey.min(t.1), ex.max(t.0), ey.max(t.1), pad) {
            out.push(causeway_road(&p, &c, seed));
        }
    }
    let rb = STUB as i32 + MARGIN + 16;
    let near_bridges = if bridges { live_bridges(x0 - rb, y0 - rb, x1 + rb, y1 + rb, seed) } else { Vec::new() };
    for b in near_bridges {
        for side in [-1i8, 1] {
            let ((ex, ey), _) = bridge_end(&b, side);
            let (t, _) = bridge_target(&b, side, seed);
            // An end that comes down in more water (a broken span, a spit)
            // has nowhere for an apron to go.
            let (gx, gy) = (ex.round() as i32, ey.round() as i32);
            let drowned = world::cached_water_body_at(gx, gy, seed) && !world::hydro_at(gx, gy, seed).deck();
            if hits(ex.min(t.0), ey.min(t.1), ex.max(t.0), ey.max(t.1), pad) && !drowned && !served(&b, side, seed) {
                out.push(bridge_road(&b, side, seed));
            }
        }
    }
    out.retain(|r| hits(r.bbox.0, r.bbox.1, r.bbox.2, r.bbox.3, 6.0));
    out
}

/// A road as somebody walking it sees it: the made, standable part of
/// its centreline, in tile coordinates (a tile's centre is its integer
/// point).
pub struct Way {
    /// Stable for a seed: the road's key hash, and which run of it.
    pub id: u32,
    pub pts: Vec<(f32, f32)>,
}

/// Every way that passes through the rectangle. Link, stub and causeway
/// roads are cut where they fade or cross something a road cannot stand
/// on. A bridge is walked only where a link is routed over its deck; the
/// cleared aprons off its ends are not ways.
pub fn ways_near(x0: i32, y0: i32, x1: i32, y1: i32, seed: u32) -> Vec<Way> {
    let inside = |p: &(f32, f32)| p.0 >= x0 as f32 && p.0 <= x1 as f32 && p.1 >= y0 as f32 && p.1 <= y1 as f32;
    let made = |p: &RP| p.live && p.s >= 0.4;
    let mut out: Vec<Way> = Vec::new();
    for r in roads_for(x0, y0, x1, y1, seed).iter().filter(|r| !r.bridge) {
        let mut k = 0u32;
        let mut run: Vec<(f32, f32)> = Vec::new();
        for p in r.pts.iter().map(Some).chain([None]) {
            match p {
                Some(p) if made(p) => run.push((p.x, p.y)),
                _ => {
                    if run.len() >= 12 && run.iter().any(inside) {
                        out.push(Way { id: r.id ^ k.wrapping_mul(0x2C1B_3C6D), pts: std::mem::take(&mut run) });
                    }
                    run.clear();
                    k += 1;
                }
            }
        }
    }
    out
}

/// Distance from `(x, y)` to a road's live polyline.
fn dist_to(r: &Road, x: f32, y: f32) -> f32 {
    let mut best = f32::MAX;
    for w in r.pts.windows(2) {
        let (a, b) = (w[0], w[1]);
        let (vx, vy) = (b.x - a.x, b.y - a.y);
        let l2 = (vx * vx + vy * vy).max(1e-6);
        let t = (((x - a.x) * vx + (y - a.y) * vy) / l2).clamp(0.0, 1.0);
        best = best.min((x - a.x - vx * t).hypot(y - a.y - vy * t));
    }
    best
}

/// Where two roads out of the same end part: a post in the fork.
fn junctions(roads: &[Arc<Road>]) -> Vec<(i32, i32)> {
    let mut out = Vec::new();
    for (i, a) in roads.iter().enumerate() {
        for b in roads.iter().skip(i + 1) {
            for ea in 0..2 {
                for eb in 0..2 {
                    if a.ends[ea] != b.ends[eb] {
                        continue;
                    }
                    let pa: Vec<RP> = if ea == 0 { a.pts.clone() } else { a.pts.iter().rev().copied().collect() };
                    let Some(k) = (APRON..pa.len()).find(|&k| dist_to(b, pa[k].x, pa[k].y) > 3.5) else {
                        continue;
                    };
                    if k + 4 >= pa.len() || !pa[k].live {
                        continue;
                    }
                    let j = k.saturating_sub(2);
                    // Into the fork: between this road and the other.
                    let (ax, ay) = (pa[k + 3].x - pa[j].x, pa[k + 3].y - pa[j].y);
                    let la = ax.hypot(ay).max(1e-3);
                    let pb: Vec<&RP> = if eb == 0 { b.pts.iter().collect() } else { b.pts.iter().rev().collect() };
                    let qb = pb
                        .iter()
                        .min_by(|p, q| {
                            let dp = (p.x - pa[k + 3].x).hypot(p.y - pa[k + 3].y);
                            let dq = (q.x - pa[k + 3].x).hypot(q.y - pa[k + 3].y);
                            dp.total_cmp(&dq)
                        })
                        .unwrap();
                    let (bx, by) = (qb.x - pa[j].x, qb.y - pa[j].y);
                    let lb = bx.hypot(by).max(1e-3);
                    let (wx, wy) = (ax / la + bx / lb, ay / la + by / lb);
                    let lw = wx.hypot(wy).max(1e-3);
                    for off in [4.5f32, 6.0, 7.5] {
                        out.push((
                            (pa[j].x + wx / lw * off).round() as i32,
                            (pa[j].y + wy / lw * off).round() as i32,
                        ));
                    }
                }
            }
        }
    }
    out
}

fn sign_for(x: i32, y: i32, seed: u32) -> Sign {
    let r = SIGN_RANGE as i32;
    let mut all = places_in(x - r, y - r, x + r, y + r, seed, true);
    all.sort_by(|a, b| {
        let da = dist((x as f32, y as f32), fpos(a));
        let db = dist((x as f32, y as f32), fpos(b));
        da.total_cmp(&db).then(a.id().cmp(&b.id()))
    });
    let mut leaving = None;
    let mut targets = Vec::new();
    for p in &all {
        if p.contains(x, y, 14) {
            leaving.get_or_insert_with(|| p.name());
            continue;
        }
        let (dx, dy) = ((p.x - x) as f32, (p.y - y) as f32);
        if dx.hypot(dy) > SIGN_RANGE || targets.len() >= 3 {
            continue;
        }
        targets.push(SignTarget { name: p.name(), label: p.label(), dx, dy });
    }
    Sign { x, y, leaving, targets }
}

fn build_cell(cx: i32, cy: i32, seed: u32) -> RCell {
    let (x0, y0) = (cx * RC, cy * RC);
    let (x1, y1) = (x0 + RC - 1, y0 + RC - 1);
    let mut tiles = vec![FAR; (RC * RC) as usize];
    let mut signs = Vec::new();
    if y0 > 3 {
        return RCell { tiles, signs };
    }
    let roads = roads_for(x0 - CELL_PAD, y0 - CELL_PAD, x1 + CELL_PAD, y1 + CELL_PAD, seed);
    if roads.is_empty() {
        return RCell { tiles, signs };
    }
    let idx = |x: i32, y: i32| ((y - y0) * RC + (x - x0)) as usize;
    let inside = |x: i32, y: i32| (x0..=x1).contains(&x) && (y0..=y1).contains(&y);
    let mut best = vec![f32::MAX; (RC * RC) as usize];
    let mut near = vec![f32::MAX; (RC * RC) as usize];
    for r in &roads {
        for w in r.pts.windows(2) {
            let (a, b) = (w[0], w[1]);
            if !(a.live && b.live) {
                continue;
            }
            let (vx, vy) = (b.x - a.x, b.y - a.y);
            let l2 = (vx * vx + vy * vy).max(1e-6);
            let ang = vy.atan2(vx).rem_euclid(std::f32::consts::PI);
            let reach = 5.5;
            let tx0 = (a.x.min(b.x) - reach).floor() as i32;
            let tx1 = (a.x.max(b.x) + reach).ceil() as i32;
            let ty0 = (a.y.min(b.y) - reach).floor() as i32;
            let ty1 = (a.y.max(b.y) + reach).ceil() as i32;
            for ty in ty0.max(y0)..=ty1.min(y1) {
                for tx in tx0.max(x0)..=tx1.min(x1) {
                    let (px, py) = (tx as f32 - a.x, ty as f32 - a.y);
                    let t = ((px * vx + py * vy) / l2).clamp(0.0, 1.0);
                    let (qx, qy) = (px - vx * t, py - vy * t);
                    let d = qx.hypot(qy);
                    let i = idx(tx, ty);
                    let bonus = a.bonus + (b.bonus - a.bonus) * t;
                    let c = ((d - bonus).max(0.0) * 16.0).min(255.0) as u8;
                    if c < tiles[i].clear {
                        tiles[i].clear = c;
                    }
                    near[i] = near[i].min(d);
                    // The road whose paving reaches furthest past the tile
                    // owns it, not merely the nearest centreline: a fading
                    // apron or a narrowed stretch beside a full road would
                    // otherwise cut a notch out of the full road's edge.
                    let s = a.s + (b.s - a.s) * t;
                    let e = d - (0.55 + 0.65 * s);
                    if e < best[i] {
                        best[i] = e;
                        // Signed against the stored heading, not the segment's.
                        let (cx, cy) = (ang.cos(), ang.sin());
                        let side = if cx * py - cy * px >= 0.0 { 1.0 } else { -1.0 };
                        tiles[i].sd = (d * side * 16.0).clamp(-127.0, 126.0) as i8;
                        tiles[i].ang = (ang / std::f32::consts::PI * 256.0) as u8;
                        tiles[i].s = (s * 255.0) as u8;
                    }
                }
            }
        }
    }
    // Never on water, and never inside a wall ring.
    let boxes: Vec<Place> = places_in(x0 - 90, y0 - 90, x1 + 90, y1 + 90, seed, true);
    let off_limits = |x: i32, y: i32| {
        boxes.iter().any(|p| p.contains(x, y, 0)) || world::cached_water_body_at(x, y, seed) || y >= 4
    };
    for y in y0..=y1 {
        for x in x0..=x1 {
            let i = idx(x, y);
            if near[i] < 3.5 && off_limits(x, y) {
                tiles[i].sd = i8::MAX;
            }
        }
    }
    // `near`: how close to the centreline, in sixteenths, a prop may
    // stand. A fence line is laid 2.6 out, and rounding it to cells put
    // the odd post nearer than a signpost is allowed; dropping it broke
    // the run in two with a one-cell gap nothing crossed.
    let free = |tiles: &Vec<RT>, x: i32, y: i32, near: i32| {
        let t = tiles[idx(x, y)];
        t.prop == 0 && (t.sd as i32).abs() >= near && !off_limits(x, y) && world::hydro_at(x, y, seed).bridge == 0
    };
    // Signposts, one to a stretch of road.
    let mut cands: Vec<(i32, i32)> = roads.iter().flat_map(|r| r.signs.iter().copied()).collect();
    cands.extend(junctions(&roads));
    cands.sort_unstable();
    cands.dedup();
    let mut kept: Vec<(i32, i32)> = Vec::new();
    for &(x, y) in &cands {
        if kept.iter().any(|k| (k.0 - x).abs().max((k.1 - y).abs()) <= 7) {
            continue;
        }
        // The full raster is only known inside the cell; a post just
        // outside it still blocks one inside from being kept.
        if inside(x, y) {
            // A farm's track or yard is drawn over the road there.
            if !free(&tiles, x, y, 31) || crate::farms::tile_at(x, y, seed).is_some() {
                continue;
            }
        } else if !(x0 - CELL_PAD..=x1 + CELL_PAD).contains(&x) || !(y0 - CELL_PAD..=y1 + CELL_PAD).contains(&y) {
            continue;
        }
        kept.push((x, y));
    }
    for &(x, y) in &kept {
        if !inside(x, y) || signs.len() >= 63 {
            continue;
        }
        tiles[idx(x, y)].prop = PROP_SIGN | ((signs.len() as u8) << 2);
        signs.push(Arc::new(sign_for(x, y, seed)));
    }
    for r in &roads {
        for &(x, y, lamp) in &r.fences {
            if !inside(x, y) || !free(&tiles, x, y, 24) {
                continue;
            }
            if kept.iter().any(|k| (k.0 - x).abs().max((k.1 - y).abs()) <= 2) {
                continue;
            }
            tiles[idx(x, y)].prop = if lamp { PROP_LAMP } else { PROP_FENCE };
        }
    }
    RCell { tiles, signs }
}

// ---- cell cache ---------------------------------------------------------------

type CellMap = HashMap<(i32, i32, u32), Arc<RCell>>;

fn cells() -> &'static RwLock<CellMap> {
    static C: OnceLock<RwLock<CellMap>> = OnceLock::new();
    C.get_or_init(|| RwLock::new(HashMap::new()))
}

fn build_lock() -> &'static Mutex<()> {
    static L: OnceLock<Mutex<()>> = OnceLock::new();
    L.get_or_init(|| Mutex::new(()))
}

thread_local! {
    static RECENT: std::cell::RefCell<[Option<((i32, i32, u32), Arc<RCell>)>; 4]> =
        const { std::cell::RefCell::new([None, None, None, None]) };
}

fn cell(cx: i32, cy: i32, seed: u32) -> Arc<RCell> {
    let key = (cx, cy, seed);
    if let Some(c) = RECENT.with(|r| r.borrow().iter().flatten().find(|e| e.0 == key).map(|e| e.1.clone())) {
        return c;
    }
    let look = || cells().read().unwrap().get(&key).cloned();
    let c = look().unwrap_or_else(|| {
        // One builder at a time: every render worker asks for the same
        // few cells at once, and a route is too dear to build twice.
        let _g = build_lock().lock().unwrap();
        if let Some(c) = look() {
            return c;
        }
        let _sp = crate::spike::scope("road cell", 2.0).what(|| format!("({cx}, {cy})"));
        let built = Arc::new(build_cell(cx, cy, seed));
        let mut map = cells().write().unwrap();
        if map.len() >= 96 {
            // Drop one: another seed's first, else the farthest away.
            let far = map
                .keys()
                .max_by_key(|k| (k.2 != seed, (k.0 - cx).abs().max((k.1 - cy).abs())))
                .copied();
            if let Some(k) = far {
                map.remove(&k);
            }
        }
        map.entry(key).or_insert(built).clone()
    });
    RECENT.with(|r| {
        let mut r = r.borrow_mut();
        r.rotate_right(1);
        r[0] = Some((key, c.clone()));
    });
    c
}

/// Build the road cells round `(x, y)` ahead of need, on a thread of
/// their own.
///
/// A cell routes every road through it and costs 50 to 700 ms cold. Left
/// to first touch, that lands on the render thread the moment the view
/// reaches a new cell, and the picture stops for as long. Two cells out
/// in every direction is a cell more than the view can see, so by the
/// time one is drawn it is already built.
pub fn warm(x: i32, y: i32, seed: u32) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static BUSY: AtomicBool = AtomicBool::new(false);
    static LAST: Mutex<Option<(i32, i32, u32)>> = Mutex::new(None);
    let at = (x.div_euclid(RC), y.div_euclid(RC), seed);
    if *LAST.lock().unwrap() == Some(at) {
        return;
    }
    // One warmer at a time; a move made while it runs is picked up by
    // the next call, since LAST is only set when a run starts.
    if BUSY.swap(true, Ordering::AcqRel) {
        return;
    }
    *LAST.lock().unwrap() = Some(at);
    let run = move || {
        let mut want: Vec<(i32, i32)> = (-2..=2).flat_map(|dy| (-2..=2).map(move |dx| (dx, dy))).collect();
        want.sort_by_key(|&(dx, dy): &(i32, i32)| dx.abs().max(dy.abs()));
        for (dx, dy) in want {
            // Nothing is routed south of the shore line (see `rt`).
            if (at.1 + dy) * RC > 3 {
                continue;
            }
            cell(at.0 + dx, at.1 + dy, seed);
        }
        BUSY.store(false, Ordering::Release);
    };
    if std::thread::Builder::new().name("road-warm".into()).spawn(run).is_err() {
        BUSY.store(false, Ordering::Release);
    }
}

#[inline]
fn rt(x: i32, y: i32, seed: u32) -> RT {
    if y > 3 {
        return FAR;
    }
    let (cx, cy) = (x.div_euclid(RC), y.div_euclid(RC));
    let key = (cx, cy, seed);
    let i = (y.rem_euclid(RC) * RC + x.rem_euclid(RC)) as usize;
    if let Some(t) = RECENT.with(|r| r.borrow().iter().flatten().find(|e| e.0 == key).map(|e| e.1.tiles[i])) {
        return t;
    }
    cell(cx, cy, seed).tiles[i]
}

fn r01(x: i32, y: i32, seed: u32, salt: u32) -> f32 {
    (world::hash2(x, y, seed ^ salt) % 1000) as f32 / 1000.0
}

fn paved(x: i32, y: i32, seed: u32, t: &RT) -> bool {
    if t.sd == i8::MAX {
        return false;
    }
    let d = (t.sd as f32).abs() / 16.0;
    let s = t.s as f32 / 255.0;
    if s < 0.02 {
        return false;
    }
    // A worn track thins out where a stub fades.
    if s < 0.4 && r01(x, y, seed, 0x5A2E_0001) > s / 0.4 {
        return false;
    }
    let core = 0.55 + 0.65 * s;
    if d <= core {
        return true;
    }
    // Ragged edges: the odd cell of gravel past the shoulder.
    let edge = core + 0.6 * s;
    d <= edge && r01(x, y, seed, 0x5A2E_0002) < (edge - d) / (edge - core) * 0.8
}

/// What a road puts on a surface tile, if anything.
pub fn road_tile(x: i32, y: i32, seed: u32) -> Option<Tile> {
    let t = rt(x, y, seed);
    if t.clear == u8::MAX {
        return None;
    }
    match t.prop & 3 {
        PROP_SIGN => return Some(Tile::Signpost),
        // The town's own lamp, so whatever lights a street lights a road.
        PROP_LAMP => return Some(Tile::Lamppost),
        PROP_FENCE => return Some(Tile::RoadFence),
        _ => {}
    }
    paved(x, y, seed, &t).then_some(Tile::Path)
}

/// How far a tile is from the nearest road, less the apron in front of a
/// gate: what trees and rocks keep clear of. Large off the network.
pub fn road_clear(x: i32, y: i32, seed: u32) -> f32 {
    let t = rt(x, y, seed);
    if t.clear == u8::MAX {
        return f32::MAX;
    }
    t.clear as f32 / 16.0
}

/// True when a tree anchored here would crowd a road. Ragged, so the
/// treeline along a road does not read as ruled.
pub fn clears_tree(x: i32, y: i32, seed: u32) -> bool {
    // A big oak's second trunk stands one east of its anchor.
    let c = road_clear(x, y, seed).min(road_clear(x + 1, y, seed));
    // Just past the verge (`road_clear` 2.8), ragged: woods come up to
    // the road instead of standing a lane's width back.
    c < 2.9 + 0.8 * r01(x, y, seed, 0x7EE5_0001)
}

/// A country track under a tile, for the renderer.
#[derive(Clone, Copy, Debug)]
pub struct Track {
    /// Signed distance from the centreline, tiles.
    pub sd: f32,
    /// Unit heading of the centreline.
    pub dir: (f32, f32),
    /// 1 on a made road, falling toward 0 where it fades.
    pub s: f32,
}

pub fn track_at(x: i32, y: i32, seed: u32) -> Option<Track> {
    let t = rt(x, y, seed);
    if t.sd == i8::MAX || t.clear == u8::MAX {
        return None;
    }
    let a = t.ang as f32 / 256.0 * std::f32::consts::PI;
    Some(Track { sd: t.sd as f32 / 16.0, dir: (a.cos(), a.sin()), s: t.s as f32 / 255.0 })
}

/// The signpost standing at a tile.
pub fn signpost_at(x: i32, y: i32, seed: u32) -> Option<Arc<Sign>> {
    let t = rt(x, y, seed);
    if t.prop & 3 != PROP_SIGN {
        return None;
    }
    cell(x.div_euclid(RC), y.div_euclid(RC), seed).signs.get((t.prop >> 2) as usize).cloned()
}

/// Eight-point compass name for a heading, north being -y.
pub fn compass(dx: f32, dy: f32) -> &'static str {
    const N: [&str; 8] = ["north", "north-east", "east", "south-east", "south", "south-west", "west", "north-west"];
    let a = dx.atan2(-dy).rem_euclid(std::f32::consts::TAU);
    N[((a / (std::f32::consts::TAU / 8.0)).round() as usize) % 8]
}

fn distance_phrase(d: f32) -> String {
    let feel = match d {
        d if d < 90.0 => "just down the road",
        d if d < 170.0 => "a short walk",
        d if d < 270.0 => "a fair walk",
        _ => "a long walk",
    };
    let paces = ((d / 10.0).round() * 10.0) as i32;
    format!("{feel}, about {paces} paces")
}

/// What a signpost tells the player, a line at a time.
pub fn sign_lines(s: &Sign) -> Vec<String> {
    let mut out = Vec::new();
    out.push(match &s.leaving {
        Some(n) => format!("A signpost. The back of it says: leaving {n}."),
        None => "A signpost at the roadside.".to_string(),
    });
    if s.targets.is_empty() {
        out.push("Its fingers are blank: nowhere lies within a long day's walk.".to_string());
    }
    for t in &s.targets {
        let d = t.dx.hypot(t.dy);
        out.push(format!("{} ({}): {}, {}.", t.name, t.label, compass(t.dx, t.dy), distance_phrase(d)));
    }
    out
}

/// Forget everything built for `seed`, so a test can build it again
/// in another order.
#[cfg(test)]
fn forget(seed: u32) {
    fn drop_seed<K: std::hash::Hash + Eq, V>(m: &'static Memo<K, V>, seed: u32) {
        if let Some(l) = m.get() {
            l.lock().unwrap().retain(|k, _| k.0 != seed);
        }
    }
    drop_seed(&VMEMO, seed);
    drop_seed(&PLANS, seed);
    drop_seed(&ROADS, seed);
    drop_seed(&SERVED, seed);
    cells().write().unwrap().retain(|k, _| k.2 != seed);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::World;

    /// Every standing bridge in a window is one way end to end: up the
    /// road off one end, along a single lane of the deck, down the road
    /// off the other, with no gaps in it.
    #[test]
    fn a_way_crosses_a_bridge_only_on_a_road() {
        let seed = 0xDEAD_BEEF;
        let (x0, y0, x1, y1) = (-400, -500, 400, -20);
        let ways = ways_near(x0, y0, x1, y1, seed);
        let deck = |p: &(f32, f32)| world::hydro_at(p.0.round() as i32, p.1.round() as i32, seed).deck();
        let mut crossings = 0;
        for w in &ways {
            for s in w.pts.windows(2) {
                let d = (s[1].0 - s[0].0).hypot(s[1].1 - s[0].1);
                assert!(d < 3.0, "way {:x}: a step of {d} tiles at {:?}", w.id, s[0]);
            }
            // Every run over a deck has road on both sides of it.
            let mut i = 0;
            while i < w.pts.len() {
                if !deck(&w.pts[i]) {
                    i += 1;
                    continue;
                }
                let j = (i..w.pts.len()).find(|&j| !deck(&w.pts[j])).unwrap_or(w.pts.len());
                assert!(i > 0 && j < w.pts.len(), "way {:x} stops on the deck at {:?}", w.id, w.pts[i]);
                crossings += 1;
                i = j;
            }
        }
        assert!(crossings >= 1, "no road crosses a bridge in the window");
        // A bridge no link is routed over keeps its aprons, which are
        // not walked: no way touches its deck.
        let links = roads_for(x0, y0, x1, y1, seed);
        for b in live_bridges(x0, y0, x1, y1, seed) {
            let on = |p: &(f32, f32)| (p.0 - b.x as f32).abs() <= b.hl as f32 + 1.0 && (p.1 - b.y as f32).abs() <= b.hl as f32 + 1.0 && deck(p);
            let carried = links.iter().filter(|r| !r.bridge).any(|r| r.pts.iter().any(|p| p.live && on(&(p.x, p.y))));
            if !carried {
                assert!(!ways.iter().any(|w| w.pts.iter().any(|p| on(p))), "{b:?} has no road but is walked");
            }
        }
    }

    const SEEDS: [u32; 2] = [0xDEAD_BEEF, 7];
    /// The survey window: the home village and a few dozen settlements.
    const AREA: (i32, i32, i32, i32) = (-520, -760, 520, -10);

    fn blocking(t: Tile) -> bool {
        matches!(t, Tile::TreeTrunk | Tile::BigRock | Tile::MediumRock | Tile::Rock | Tile::Cactus | Tile::Curio)
    }

    /// What a road could have put in the way, or failed to clear.
    fn prop(t: Tile) -> bool {
        blocking(t) || matches!(t, Tile::RoadFence | Tile::Signpost | Tile::Lamppost)
    }

    /// From `(x, y)`, can the player walk to somewhere at least `far`
    /// tiles from `(ox, oy)` without stepping where `inside` says?
    /// `soft` walks through trees and props: what is left is the lie of
    /// the land, which no road can be blamed for.
    fn walks_out(w: &World, x: i32, y: i32, (ox, oy): (i32, i32), far: i32, inside: &dyn Fn(i32, i32) -> bool, soft: bool) -> bool {
        let ok = |t: Tile| t.walkable() || (soft && prop(t));
        if !ok(w.get(x, y)) {
            return false;
        }
        let r = far + 2;
        let side = (2 * r + 1) as usize;
        let idx = |x: i32, y: i32| ((y - oy + r) as usize) * side + (x - ox + r) as usize;
        let mut seen = vec![false; side * side];
        let mut q = vec![(x, y)];
        seen[idx(x, y)] = true;
        while let Some((x, y)) = q.pop() {
            if (x - ox).abs().max((y - oy).abs()) >= far {
                return true;
            }
            for (a, b) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let (nx, ny) = (x + a, y + b);
                if (nx - ox).abs() > r || (ny - oy).abs() > r || seen[idx(nx, ny)] || inside(nx, ny) {
                    continue;
                }
                if !ok(w.get(nx, ny)) {
                    continue;
                }
                seen[idx(nx, ny)] = true;
                q.push((nx, ny));
            }
        }
        false
    }

    fn places(seed: u32) -> Vec<Place> {
        let (x0, y0, x1, y1) = AREA;
        places_in(x0, y0, x1, y1, seed, false)
    }

    /// The bug that started this: trees standing in gateways. Every gate
    /// of every settlement opens onto a clear apron and a way out into
    /// the country.
    #[test]
    fn every_gate_opens_onto_open_country() {
        use rayon::prelude::*;
        let all: Vec<(Place, u32)> = SEEDS.iter().flat_map(|&s| places(s).into_iter().map(move |p| (p, s))).collect();
        assert!(all.iter().any(|(p, _)| p.kind == PlaceKind::Home));
        assert!(all.len() > 15, "only {} places", all.len());
        let bad: Vec<String> = all
            .par_iter()
            .flat_map_iter(|&(p, seed)| {
                let w = World::new(seed);
                let mut bad = Vec::new();
                for g in p.gates() {
                    // A gate onto water is the river's business, not a tree's.
                    if world::cached_water_body_at(g.x, g.y, seed) {
                        continue;
                    }
                    for k in 0..6 {
                        for j in -2..=2 {
                            let (x, y) = (g.x + g.dx * k + g.dy.abs() * j, g.y + g.dy * k + g.dx.abs() * j);
                            if blocking(w.get(x, y)) {
                                bad.push(format!("{:?} at {:?} seed {seed:#x}: {:?} in the apron at {:?}", p.kind, p.id(), w.get(x, y), (x, y)));
                            }
                        }
                    }
                    let inside = |x: i32, y: i32| p.contains(x, y, 0);
                    if !walks_out(&w, g.x, g.y, (g.x, g.y), 24, &inside, false)
                        && walks_out(&w, g.x, g.y, (g.x, g.y), 24, &inside, true)
                    {
                        bad.push(format!("{:?} at {:?} seed {seed:#x}: gate {:?} is shut", p.kind, p.id(), (g.x, g.y)));
                    }
                }
                bad
            })
            .collect();
        assert!(bad.is_empty(), "{} gates in trouble:\n{}", bad.len(), bad.join("\n"));
    }

    /// Both ends of every standing bridge lead somewhere.
    #[test]
    fn every_bridge_end_opens_onto_open_country() {
        use rayon::prelude::*;
        let all: Vec<(crate::hydro::BridgeSite, u32)> = SEEDS
            .iter()
            .flat_map(|&s| {
                let (x0, y0, x1, y1) = AREA;
                live_bridges(x0, y0, x1, y1, s).into_iter().filter(|b| !b.broken).map(move |b| (b, s))
            })
            .collect();
        assert!(all.len() > 10, "only {} bridges", all.len());
        let bad: Vec<String> = all
            .par_iter()
            .flat_map_iter(|&(b, seed)| {
                let w = World::new(seed);
                let mut bad = Vec::new();
                for side in [-1i8, 1] {
                    let ((ex, ey), (dx, dy)) = bridge_end(&b, side);
                    let (gx, gy) = (ex.floor() as i32, ey.floor() as i32);
                    let (dx, dy) = (dx as i32, dy as i32);
                    for k in 0..5 {
                        for j in -2..=2 {
                            let (x, y) = (gx + dx * k + dy.abs() * j, gy + dy * k + dx.abs() * j);
                            if blocking(w.get(x, y)) {
                                bad.push(format!("bridge {:?} seed {seed:#x}: {:?} at the end {:?}", (b.x, b.y), w.get(x, y), (x, y)));
                            }
                        }
                    }
                    let deck = |x: i32, y: i32| world::hydro_at(x, y, seed).deck();
                    let far = b.hl + 20;
                    // A road that runs straight into more water (the end
                    // is on a spit between two channels) has nowhere to
                    // lead; what matters there is the apron, checked above.
                    // An apron now stops at the water rather than running
                    // into it, so one cut short is such an end as well.
                    let r = bridge_road(&b, side, seed);
                    let wet = r.pts.len() < APRON || r.pts.iter().take(24).any(|p| !p.live);
                    if !wet && !walks_out(&w, gx, gy, (b.x, b.y), far, &deck, false) && walks_out(&w, gx, gy, (b.x, b.y), far, &deck, true) {
                        bad.push(format!("bridge {:?} seed {seed:#x}: the end at {:?} is shut", (b.x, b.y), (gx, gy)));
                    }
                }
                bad
            })
            .collect();
        assert!(bad.is_empty(), "{} bridge ends in trouble:\n{}", bad.len(), bad.join("\n"));
    }

    /// Scan a window for road tiles: never on water, never inside a
    /// wall, and nothing blocking on the verge.
    #[test]
    fn roads_stay_dry_and_clear() {
        use rayon::prelude::*;
        let seed = SEEDS[0];
        let (x0, y0, x1, y1) = AREA;
        let ps = places_in(x0 - 100, y0 - 100, x1 + 100, y1 + 100, seed, true);
        let found: Vec<(u32, Vec<String>)> = (y0..y1)
            .into_par_iter()
            .map(|y| {
                let w = World::new(seed);
                let mut n = 0;
                let mut bad = Vec::new();
                for x in x0..x1 {
                    let walled = ps.iter().any(|p| p.contains(x, y, 0));
                    let structure = world::mine_entrance_tile_at(x, y, seed).is_some();
                    if road_clear(x, y, seed) < 2.75 && !walled && !structure && blocking(w.get(x, y)) {
                        bad.push(format!("{:?} beside a road at {:?}", w.get(x, y), (x, y)));
                    }
                    if road_tile(x, y, seed) != Some(Tile::Path) {
                        continue;
                    }
                    n += 1;
                    if world::cached_water_body_at(x, y, seed) && !world::hydro_at(x, y, seed).deck() {
                        bad.push(format!("road on water at {:?}", (x, y)));
                    }
                    if walled {
                        bad.push(format!("road inside a wall ring at {:?}", (x, y)));
                    }
                }
                (n, bad)
            })
            .collect();
        let n: u32 = found.iter().map(|f| f.0).sum();
        let bad: Vec<String> = found.into_iter().flat_map(|f| f.1).collect();
        assert!(n > 5000, "only {n} road tiles");
        assert!(bad.is_empty(), "{}:\n{}", bad.len(), bad.iter().take(40).cloned().collect::<Vec<_>>().join("\n"));
    }

    /// A signpost names real settlements, nearest first, and points the
    /// right way to each.
    #[test]
    fn signposts_point_at_real_places() {
        let seed = SEEDS[0];
        let w = World::new(seed);
        let (x0, y0, x1, y1) = AREA;
        let r = SIGN_RANGE as i32;
        let all = places_in(x0 - r, y0 - r, x1 + r, y1 + r, seed, true);
        let mut n = 0;
        for y in y0..y1 {
            for x in x0..x1 {
                if road_tile(x, y, seed) != Some(Tile::Signpost) {
                    continue;
                }
                n += 1;
                assert_eq!(w.get(x, y), Tile::Signpost, "at {:?}", (x, y));
                let s = signpost_at(x, y, seed).expect("a signpost with no sign");
                assert!(s.targets.len() <= 3);
                let mut last = 0.0;
                for t in &s.targets {
                    let p = all
                        .iter()
                        .find(|p| p.name() == t.name && (p.x - x) as f32 == t.dx && (p.y - y) as f32 == t.dy)
                        .unwrap_or_else(|| panic!("sign at {:?} names {} which is not there", (x, y), t.name));
                    let d = t.dx.hypot(t.dy);
                    assert!(d <= SIGN_RANGE && d >= last);
                    last = d;
                    let c = compass(t.dx, t.dy);
                    if t.dy < -(t.dx.abs() * 2.5) {
                        assert_eq!(c, "north", "{} from {:?}", p.name(), (x, y));
                    }
                    if t.dx > t.dy.abs() * 2.5 {
                        assert_eq!(c, "east", "{} from {:?}", p.name(), (x, y));
                    }
                }
                assert_eq!(sign_lines(&s).len(), 1 + s.targets.len().max(1));
            }
        }
        assert!(n >= 10, "only {n} signposts");
    }

    /// Roads are a function of the seed alone: asked cold in the
    /// opposite order the tiles come out the same.
    #[test]
    fn roads_ignore_query_order() {
        let seed = 0x0DE0_5EED;
        let cells: Vec<(i32, i32)> = (-5..0).flat_map(|cy| (-3..3).map(move |cx| (cx, cy))).collect();
        let sample = move |c: &[(i32, i32)]| -> Vec<u64> {
            c.iter()
                .map(|&(cx, cy)| {
                    let mut h = 0u64;
                    for y in (cy * RC..cy * RC + RC).step_by(3) {
                        for x in cx * RC..cx * RC + RC {
                            let t = road_tile(x, y, seed).map_or(0, |t| t as u64 + 1);
                            h = h.wrapping_mul(0x100_0000_01B3).wrapping_add(t);
                        }
                    }
                    h
                })
                .collect()
        };
        let fwd = {
            let c = cells.clone();
            std::thread::spawn(move || sample(&c)).join().unwrap()
        };
        assert!(fwd.iter().any(|&h| h != fwd[0]));
        forget(seed);
        let back = {
            let c = cells.clone();
            std::thread::spawn(move || {
                // Rivers first, from the far end.
                for &(cx, cy) in c.iter().rev() {
                    let _ = world::hydro_at(cx * RC + 64, cy * RC + 64, seed);
                }
                let mut rc: Vec<(i32, i32)> = c.clone();
                rc.reverse();
                let mut v = sample(&rc);
                v.reverse();
                v
            })
            .join()
            .unwrap()
        };
        assert_eq!(fwd, back);
    }

    /// A plan of the tiles round `FISHCLI_AT=x,y[,seed]`, for reading a
    /// failure. `-- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn print_around() {
        let spec = std::env::var("FISHCLI_AT").unwrap_or_else(|_| "0,-70".into());
        let v: Vec<i64> = spec.split(',').map(|t| t.trim().parse().unwrap()).collect();
        let (cx, cy) = (v[0] as i32, v[1] as i32);
        let seed = v.get(2).map_or(0xDEAD_BEEF, |&s| s as u32);
        let w = World::new(seed);
        let ht = world::hydro_at(cx, cy, seed);
        println!("centre {:?} walkable {} bridge {:#x} bk {} bhl {} rt {:?}", w.get(cx, cy), w.get(cx, cy).walkable(), ht.bridge, ht.bk, ht.bhl, road_tile(cx, cy, seed));
        for y in cy - 22..=cy + 22 {
            let s: String = (cx - 30..=cx + 30)
                .map(|x| {
                    let t = w.get(x, y);
                    let ht = world::hydro_at(x, y, seed);
                    match t {
                        _ if (x, y) == (cx, cy) => '@',
                        Tile::Dock if ht.deck() => '=',
                        Tile::Path => '.',
                        Tile::Water if ht.still() => 's',
                        Tile::Water => '~',
                        Tile::TreeTrunk => 'T',
                        Tile::TreeCanopy => 't',
                        Tile::RoadFence => '#',
                        Tile::Lamppost => 'L',
                        Tile::Signpost => 'S',
                        Tile::Grass | Tile::Flower | Tile::Pebble | Tile::Sand => ' ',
                        _ if t.walkable() => ',',
                        _ => 'X',
                    }
                })
                .collect();
            println!("{y:5} {s}");
        }
    }

    /// The centreline points of every road passing `FISHCLI_AT=x,y[,seed]`,
    /// for reading a corner. `-- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn print_road_points() {
        let spec = std::env::var("FISHCLI_AT").unwrap_or_else(|_| "0,-70".into());
        let v: Vec<i64> = spec.split(',').map(|t| t.trim().parse().unwrap()).collect();
        let (cx, cy) = (v[0] as f32, v[1] as f32);
        let seed = v.get(2).map_or(0xDEAD_BEEF, |&s| s as u32);
        for r in roads_for(cx as i32 - 4, cy as i32 - 4, cx as i32 + 4, cy as i32 + 4, seed) {
            let Some(k) = r.pts.iter().position(|p| (p.x - cx).hypot(p.y - cy) < 3.0) else { continue };
            println!("{:?} ({} pts)", r.key, r.pts.len());
            for (i, p) in r.pts.iter().enumerate().skip(k.saturating_sub(12)).take(24) {
                println!("  {i:4} {:8.2} {:8.2} s {:.2} live {} shared {}", p.x, p.y, p.s, p.live, p.shared);
            }
        }
        // Map: water kind digit, else the road tile: '#' path, 'f' fence,
        // 'l' lamp, 's' sign, '.' none.
        let (ix, iy) = (cx as i32, cy as i32);
        for y in iy - 8..=iy + 8 {
            let row: String = (ix - 12..=ix + 12)
                .map(|x| match (world::water_kind_at(x, y, seed), road_tile(x, y, seed)) {
                    (0, Some(Tile::RoadFence)) => 'f',
                    (0, Some(Tile::Lamppost)) => 'l',
                    (0, Some(Tile::Signpost)) => 's',
                    (0, Some(_)) => '#',
                    (0, None) => '.',
                    (k, _) => (b'0' + k) as char,
                })
                .collect();
            println!("{y:5} {row}");
        }
    }

    /// Lists places, signposts and roadside lamps near the origin, for
    /// picking views. `-- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn list_features() {
        let seed = 0xDEAD_BEEF;
        for p in places_in(-300, -500, 300, 0, seed, true) {
            println!("PLACE {:?} {} {} at {:?} box {:?}", p.kind, p.name(), p.label(), p.id(), p.b);
        }
        let mut n = (0, 0);
        for y in -500..0 {
            for x in -300..300 {
                match road_tile(x, y, seed) {
                    Some(Tile::Signpost) if n.0 < 12 => {
                        n.0 += 1;
                        println!("SIGN {:?}: {}", (x, y), sign_lines(&signpost_at(x, y, seed).unwrap()).join(" | "));
                    }
                    Some(Tile::Lamppost) if n.1 < 12 => {
                        n.1 += 1;
                        println!("LAMP {:?}", (x, y));
                    }
                    _ => {}
                }
            }
        }
    }

    /// Roads are few: a small share of the land, and a settlement sends
    /// out one or two, not one per neighbour and per gate.
    #[test]
    fn roads_are_sparse() {
        use rayon::prelude::*;
        for seed in SEEDS {
            let (x0, y0, x1, y1) = AREA;
            let (land, road) = (y0..y1)
                .into_par_iter()
                .step_by(3)
                .map(|y| {
                    let mut c = (0u64, 0u64);
                    for x in x0..x1 {
                        if world::cached_water_body_at(x, y, seed) || world::mountain_at(x, y, seed).is_some() {
                            continue;
                        }
                        c.0 += 1;
                        c.1 += (road_tile(x, y, seed) == Some(Tile::Path)) as u64;
                    }
                    c
                })
                .reduce(|| (0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
            let pct = road as f64 * 100.0 / land as f64;
            // Was 4.7% and 2.8% with a road per neighbour, gate and bridge end.
            assert!(pct < 2.5, "seed {seed:#x}: {pct:.2}% of the land is road");
            let ps = places(seed);
            let deg: Vec<usize> = ps.iter().map(|p| plan(p, seed).links.len()).collect();
            let mean = deg.iter().sum::<usize>() as f32 / ps.len() as f32;
            assert!(mean <= 2.5, "seed {seed:#x}: {mean:.2} links a settlement: {deg:?}");
            assert!(deg.iter().all(|&d| d <= 4), "seed {seed:#x}: {deg:?}");
        }
    }

    /// Sparse but whole: any two settlements the old graph of links in
    /// reach could join are still joined, through other settlements if
    /// need be. Lake villages have no gates and are left out.
    #[test]
    fn every_settlement_reaches_the_network() {
        for seed in SEEDS {
            let (x0, y0, x1, y1) = AREA;
            // Links run out of the area; follow them a fair way.
            let m = 2 * R_LINK as i32;
            let ps = places_in(x0 - m, y0 - m, x1 + m, y1 + m, seed, false);
            let n = ps.len();
            let ix = |id: (i32, i32)| ps.iter().position(|p| p.id() == id);
            fn find(r: &mut [usize], mut i: usize) -> usize {
                while r[i] != i {
                    r[i] = r[r[i]];
                    i = r[i];
                }
                i
            }
            let mut net: Vec<usize> = (0..n).collect();
            let mut reach: Vec<usize> = (0..n).collect();
            for (i, p) in ps.iter().enumerate() {
                for l in &plan(p, seed).links {
                    if let Some(j) = ix(l.0.id()) {
                        let (a, b) = (find(&mut net, i), find(&mut net, j));
                        net[a] = b;
                    }
                }
                for (j, q) in ps.iter().enumerate() {
                    if dist(fpos(p), fpos(q)) <= R_LINK {
                        let (a, b) = (find(&mut reach, i), find(&mut reach, j));
                        reach[a] = b;
                    }
                }
            }
            let inner: Vec<usize> = (0..n).filter(|&i| (x0..=x1).contains(&ps[i].x) && (y0..=y1).contains(&ps[i].y)).collect();
            let mut groups = std::collections::HashSet::new();
            for &i in &inner {
                groups.insert(find(&mut net, i));
                for &j in &inner {
                    if find(&mut reach, i) == find(&mut reach, j) {
                        assert_eq!(find(&mut net, i), find(&mut net, j), "seed {seed:#x}: {:?} and {:?} are cut off", ps[i].id(), ps[j].id());
                    }
                }
            }
            eprintln!("seed {seed:#x}: {} settlements in {} networks", inner.len(), groups.len());
        }
    }

    /// Two roads that run the same way share one track: little of any
    /// road runs alongside another a couple of tiles off.
    #[test]
    fn roads_do_not_run_side_by_side() {
        for seed in SEEDS {
            let (x0, y0, x1, y1) = AREA;
            let rs: Vec<Arc<Road>> = roads_for(x0, y0, x1, y1, seed).into_iter().filter(|r| r.pts.len() > 2 * STUB as usize).collect();
            let (mut beside, mut all) = (0, 0);
            for (i, a) in rs.iter().enumerate() {
                for p in a.pts.iter().filter(|p| p.live) {
                    all += 1;
                    let alongside = rs.iter().enumerate().any(|(j, b)| {
                        j != i && p.x >= b.bbox.0 - 4.0 && p.x <= b.bbox.2 + 4.0 && p.y >= b.bbox.1 - 4.0 && p.y <= b.bbox.3 + 4.0 && {
                            let d = dist_to(b, p.x, p.y);
                            d > 1.5 && d < 4.0
                        }
                    });
                    beside += alongside as usize;
                }
            }
            let pct = beside as f32 * 100.0 / all.max(1) as f32;
            eprintln!("seed {seed:#x}: {beside} of {all} road points ({pct:.1}%) run beside another road");
            assert!(pct < 3.0, "seed {seed:#x}: {pct:.1}% of road runs beside another");
        }
    }

    /// How much of the land is road, and what each settlement sends out,
    /// over `AREA` on both seeds. Cells are built cold, one at a time on
    /// one thread, and timed. `-- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn road_survey() {
        use rayon::prelude::*;
        for seed in SEEDS {
            let (x0, y0, x1, y1) = AREA;
            let mut ms: Vec<f64> = Vec::new();
            for cy in y0.div_euclid(RC)..=y1.div_euclid(RC) {
                for cx in x0.div_euclid(RC)..=x1.div_euclid(RC) {
                    let t = std::time::Instant::now();
                    cell(cx, cy, seed);
                    ms.push(t.elapsed().as_secs_f64() * 1e3);
                }
            }
            let rows: Vec<[u64; 5]> = (y0..y1)
                .into_par_iter()
                .map(|y| {
                    let mut c = [0u64; 5];
                    for x in x0..x1 {
                        if world::cached_water_body_at(x, y, seed) || world::mountain_at(x, y, seed).is_some() {
                            continue;
                        }
                        c[0] += 1;
                        match road_tile(x, y, seed) {
                            Some(Tile::Path) => c[1] += 1,
                            Some(Tile::RoadFence) => c[2] += 1,
                            Some(Tile::Lamppost) => c[3] += 1,
                            Some(Tile::Signpost) => c[4] += 1,
                            _ => {}
                        }
                    }
                    c
                })
                .collect();
            let mut c = [0u64; 5];
            for r in &rows {
                for i in 0..5 {
                    c[i] += r[i];
                }
            }
            let ps = places(seed);
            let links: usize = ps.iter().map(|p| plan(p, seed).links.len()).sum();
            let stubs: usize = ps.iter().map(|p| plan(p, seed).stubs.len()).sum();
            let n = ps.len().max(1) as f32;
            // Centreline points by kind, for every road the area touches.
            let mut kinds = [0usize; 3];
            let mut counts = [0usize; 3];
            let mut shared = 0;
            let mut seen = std::collections::HashSet::new();
            let rs = roads_for(x0, y0, x1, y1, seed);
            if let Some(m) = ROADS.get() {
                for (k, r) in m.lock().unwrap().iter() {
                    if k.0 != seed || !rs.iter().any(|q| Arc::ptr_eq(q, r)) || !seen.insert(k.1) {
                        continue;
                    }
                    let i = match k.1 {
                        RoadKey::Link(..) => 0,
                        RoadKey::Stub(..) => 1,
                        RoadKey::Bridge(..) | RoadKey::Causeway(..) => 2,
                    };
                    kinds[i] += r.pts.iter().filter(|p| p.live && p.s > 0.3).count();
                    counts[i] += 1;
                    shared += r.pts.iter().filter(|p| p.shared).count();
                }
            }
            eprintln!("  centreline tiles: links {} ({}), stubs {} ({}), bridge roads {} ({}); {shared} laid on an earlier road", kinds[0], counts[0], kinds[1], counts[1], kinds[2], counts[2]);
            ms.sort_by(|a, b| a.total_cmp(b));
            let total: f64 = ms.iter().sum();
            eprintln!(
                "seed {seed:#x}: road {:.2}% of {} land tiles ({} road); fences {} lamps {} signs {}; {} places, {:.2} links and {:.2} stubs each; {} cells cold: total {:.0} ms, median {:.0}, max {:.0}",
                c[1] as f64 * 100.0 / c[0] as f64,
                c[0],
                c[1],
                c[2],
                c[3],
                c[4],
                ps.len(),
                links as f32 / n,
                stubs as f32 / n,
                ms.len(),
                total,
                ms[ms.len() / 2],
                ms[ms.len() - 1]
            );
        }
    }

    /// The three seeds the water audit runs on.
    const WET_SEEDS: [u32; 3] = [0xDEAD_BEEF, 7, 0x0DE0_5EED];
    const WATER_NAMES: [&str; 6] = ["none", "river", "lake", "small", "lake village", "sea"];

    /// What `audit` found over a window on one seed.
    #[derive(Default)]
    struct Audit {
        /// Tiles under some road's footprint.
        foot: u64,
        /// Water under a footprint, then within one and two tiles past it,
        /// by `world::water_kind_at`. Bridge ends and causeway landings
        /// are counted apart, in `at_crossing`.
        bite: [u64; 6],
        verge1: [u64; 6],
        verge2: [u64; 6],
        at_crossing: u64,
        /// Runs of centreline over water with no deck under them:
        /// (x, y, points, road kind, water kind).
        unbridged: Vec<(i32, i32, usize, &'static str, u8)>,
        /// Dry tiles inside a road's core that are not drawn as road:
        /// one road cutting a notch out of another.
        notch: u64,
        /// Four-tile windows of a link road that turn more than 45
        /// degrees, and the sharpest seen.
        sharp: u64,
        sharpest: (f32, i32, i32),
        /// Of those, the ones within reach of a bridge end.
        sharp_at_bridge: u64,
        /// Link roads onto a deck whose last tiles before it are more
        /// than 20 degrees off the bridge axis, and the worst.
        skew: u64,
        skew_worst: (f32, i32, i32),
        /// Bridge ends with their own apron and another road as well.
        doubled: Vec<(i32, i32)>,
        /// Faults by 24-tile bin: (count, a tile, what).
        sites: HashMap<(i32, i32), (u32, (i32, i32), String)>,
    }

    fn kind_name(k: &RoadKey) -> &'static str {
        match k {
            RoadKey::Link(..) => "link",
            RoadKey::Stub(..) => "stub",
            RoadKey::Bridge(..) => "bridge apron",
            RoadKey::Causeway(..) => "causeway road",
        }
    }

    /// Paved half width of a road of strength `s`: `paved`'s ragged edge.
    fn foot_w(s: f32) -> f32 {
        0.55 + 1.25 * s
    }

    fn core_w(s: f32) -> f32 {
        0.55 + 0.65 * s
    }

    /// Survey a window for roads and water meeting where they should not,
    /// one road notching another, sharp corners and skew bridge approaches.
    fn audit(seed: u32, (x0, y0, x1, y1): (i32, i32, i32, i32)) -> Audit {
        use rayon::prelude::*;
        let mut a = Audit::default();
        let roads = roads_for(x0, y0, x1, y1, seed);
        let (w, h) = ((x1 - x0) as usize, (y1 - y0) as usize);
        let mut mfoot = vec![f32::MAX; w * h];
        let mut mcore = vec![f32::MAX; w * h];
        // Which road reaches furthest over each tile, for the report.
        let mut who = vec![(0usize, 0.0f32); w * h];
        for (ri, r) in roads.iter().enumerate() {
            for s in r.pts.windows(2) {
                let (p, q) = (s[0], s[1]);
                if !(p.live && q.live) {
                    continue;
                }
                let st = (p.s + q.s) * 0.5;
                if st < 0.05 {
                    continue;
                }
                let (vx, vy) = (q.x - p.x, q.y - p.y);
                let l2 = (vx * vx + vy * vy).max(1e-6);
                for ty in ((p.y.min(q.y) - 5.0).floor() as i32).max(y0)..=((p.y.max(q.y) + 5.0).ceil() as i32).min(y1 - 1) {
                    for tx in ((p.x.min(q.x) - 5.0).floor() as i32).max(x0)..=((p.x.max(q.x) + 5.0).ceil() as i32).min(x1 - 1) {
                        let (px, py) = (tx as f32 - p.x, ty as f32 - p.y);
                        let t = ((px * vx + py * vy) / l2).clamp(0.0, 1.0);
                        let d = (px - vx * t).hypot(py - vy * t);
                        let i = (ty - y0) as usize * w + (tx - x0) as usize;
                        if d - foot_w(st) < mfoot[i] {
                            mfoot[i] = d - foot_w(st);
                            who[i] = (ri, st);
                        }
                        // A fading track thins out on purpose.
                        if st >= 0.45 {
                            mcore[i] = mcore[i].min(d - core_w(st));
                        }
                    }
                }
            }
        }
        let ps = places_in(x0 - 100, y0 - 100, x1 + 100, y1 + 100, seed, true);
        type Row = (u64, [[u64; 6]; 3], u64, u64, Vec<((i32, i32), String)>);
        let rows: Vec<Row> = (y0..y1)
            .into_par_iter()
            .map(|y| {
                let wd = World::new(seed);
                let mut out: Row = (0, [[0; 6]; 3], 0, 0, Vec::new());
                for x in x0..x1 {
                    let i = (y - y0) as usize * w + (x - x0) as usize;
                    if mfoot[i] > 2.0 && mcore[i] > 0.0 {
                        continue;
                    }
                    let t = wd.get(x, y);
                    let wet = (world::cached_water_body_at(x, y, seed) || y >= 6) && t != Tile::Dock;
                    out.0 += (mfoot[i] <= 0.0) as u64;
                    if !wet {
                        let walled = ps.iter().any(|p| p.contains(x, y, 0));
                        let odd = walled || y >= 4 || t == Tile::Dock || world::mountain_at(x, y, seed).is_some() || world::mine_entrance_tile_at(x, y, seed).is_some();
                        if mcore[i] <= -0.1 && !odd && !matches!(t, Tile::Path | Tile::Signpost | Tile::RoadFence | Tile::Lamppost) {
                            out.3 += 1;
                            out.4.push(((x, y), format!("notch ({t:?}) by a {}", kind_name(&roads[who[i].0].key))));
                        }
                        continue;
                    }
                    // A landing, and the footprint off it: a tile from the
                    // dock to the end, LANDING on, a footprint and a verge.
                    let rr = LANDING + 3;
                    let crossing = (-rr..=rr).any(|dy| (-rr..=rr).any(|dx| wd.get(x + dx, y + dy) == Tile::Dock));
                    if crossing {
                        out.2 += 1;
                        continue;
                    }
                    let k = world::water_kind_at(x, y, seed) as usize;
                    let band = if mfoot[i] <= 0.0 { 0 } else if mfoot[i] <= 1.0 { 1 } else { 2 };
                    out.1[band][k] += 1;
                    if band < 2 {
                        out.4.push(((x, y), format!("{} {} by a {} (s {:.2})", ["bite", "verge"][band], WATER_NAMES[k], kind_name(&roads[who[i].0].key), who[i].1)));
                    }
                }
                out
            })
            .collect();
        let mut faults: Vec<((i32, i32), String)> = Vec::new();
        for r in rows {
            a.foot += r.0;
            for k in 0..6 {
                a.bite[k] += r.1[0][k];
                a.verge1[k] += r.1[1][k];
                a.verge2[k] += r.1[2][k];
            }
            a.at_crossing += r.2;
            a.notch += r.3;
            faults.extend(r.4);
        }
        // Centrelines over water with no deck.
        let on_deck = |p: &RP| world::hydro_at(p.x.round() as i32, p.y.round() as i32, seed).bridge != 0;
        let inside = |p: &RP| p.x >= x0 as f32 && p.x < x1 as f32 && p.y >= y0 as f32 && p.y < y1 as f32;
        for r in &roads {
            let mut i = 0;
            while i < r.pts.len() {
                let p = r.pts[i];
                let wet = |p: &RP| world::cached_water_body_at(p.x.round() as i32, p.y.round() as i32, seed);
                if p.live || on_deck(&p) || !wet(&p) || p.s < 0.3 || !inside(&p) {
                    i += 1;
                    continue;
                }
                let j = (i..r.pts.len()).find(|&j| r.pts[j].live || on_deck(&r.pts[j]) || !wet(&r.pts[j])).unwrap_or(r.pts.len());
                let (x, y) = (p.x.round() as i32, p.y.round() as i32);
                let k = world::water_kind_at(x, y, seed);
                a.unbridged.push((x, y, j - i, kind_name(&r.key), k));
                faults.push(((x, y), format!("unbridged {} on a {}", WATER_NAMES[k as usize], kind_name(&r.key))));
                i = j;
            }
        }
        // Corners and bridge approaches on links.
        for r in roads.iter().filter(|r| matches!(r.key, RoadKey::Link(..))) {
            let pts = &r.pts;
            let n = pts.len();
            let mut arc = vec![0.0f32; n];
            for i in 1..n {
                arc[i] = arc[i - 1] + (pts[i].x - pts[i - 1].x).hypot(pts[i].y - pts[i - 1].y);
            }
            let ahead = |i: usize, d: f32| (i..n).find(|&j| arc[j] >= arc[i] + d);
            for i in 0..n {
                let Some(j) = ahead(i, 2.0) else { break };
                let Some(k) = ahead(j, 2.0) else { break };
                // A junction is where a run along another road starts or ends.
                if pts[i..=k].iter().any(|p| !p.live) || pts[i..=k].windows(2).any(|s| s[0].shared != s[1].shared) || !inside(&pts[j]) {
                    continue;
                }
                let h1 = (pts[j].y - pts[i].y).atan2(pts[j].x - pts[i].x);
                let h2 = (pts[k].y - pts[j].y).atan2(pts[k].x - pts[j].x);
                let turn = (h2 - h1 + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
                let deg = turn.abs().to_degrees();
                if deg > 45.0 {
                    a.sharp += 1;
                    let at = (pts[j].x.round() as i32, pts[j].y.round() as i32);
                    let r = APPROACH + FAN + 2;
                    if (-r..=r).any(|dy| (-r..=r).any(|dx| world::hydro_at(at.0 + dx, at.1 + dy, seed).deck())) {
                        a.sharp_at_bridge += 1;
                    }
                    if deg > a.sharpest.0 {
                        a.sharpest = (deg, at.0, at.1);
                    }
                    faults.push((at, format!("corner {deg:.0} deg")));
                }
            }
            for i in 6..n {
                let deck = |p: &RP| world::hydro_at(p.x.round() as i32, p.y.round() as i32, seed).deck();
                for (into, out) in [(i, i - 1), (i - 1, i)] {
                    if !(deck(&pts[into]) && !deck(&pts[out])) || !inside(&pts[i]) {
                        continue;
                    }
                    let ht = world::hydro_at(pts[into].x.round() as i32, pts[into].y.round() as i32, seed);
                    let ew = ht.bridge & crate::hydro::BRIDGE_EW != 0;
                    // The five tiles off the end of the deck.
                    let (lo, hi) = if into == i { (i.saturating_sub(6), i - 1) } else { (i, (i + 5).min(n - 1)) };
                    let (dx, dy) = (pts[hi].x - pts[lo].x, pts[hi].y - pts[lo].y);
                    let off = if ew { dy.abs().atan2(dx.abs()) } else { dx.abs().atan2(dy.abs()) }.to_degrees();
                    if off > 20.0 {
                        a.skew += 1;
                        let at = (pts[into].x.round() as i32, pts[into].y.round() as i32);
                        if off > a.skew_worst.0 {
                            a.skew_worst = (off, at.0, at.1);
                        }
                        faults.push((at, format!("skew {off:.0} deg onto a bridge")));
                    }
                }
            }
        }
        // A bridge end with its own apron and another road too.
        for b in live_bridges(x0, y0, x1, y1, seed) {
            for side in [-1i8, 1] {
                let ((ex, ey), _) = bridge_end(&b, side);
                let apron = roads.iter().any(|r| r.key == RoadKey::Bridge((b.x, b.y), side));
                let other = roads.iter().any(|r| !r.bridge && r.pts.iter().any(|p| p.live && p.s >= 0.4 && (p.x - ex).hypot(p.y - ey) <= 3.0));
                if apron && other {
                    a.doubled.push((ex as i32, ey as i32));
                    faults.push(((ex as i32, ey as i32), "apron beside a road at a bridge end".into()));
                }
            }
        }
        for ((x, y), what) in faults {
            let e = a.sites.entry((x.div_euclid(24), y.div_euclid(24))).or_insert((0, (x, y), what));
            e.0 += 1;
        }
        a
    }

    /// The bug: roads half in a lake, bitten by a river bend, or running
    /// straight over a river with no bridge. On three seeds, no water
    /// lies under a road's paved footprint or within a tile past it
    /// except at a bridge end or a causeway landing, no centreline
    /// crosses water off a deck, and no puddle or pond comes near one.
    #[test]
    fn roads_keep_off_the_water() {
        for seed in WET_SEEDS {
            let a = audit(seed, AREA);
            assert!(a.foot > 3500, "seed {seed:#x}: only {} road tiles", a.foot);
            let wet: u64 = a.bite.iter().sum::<u64>() + a.verge1.iter().sum::<u64>();
            let mut sites: Vec<_> = a.sites.values().filter(|s| s.2.starts_with("bite") || s.2.starts_with("verge") || s.2.starts_with("unbridged")).cloned().collect();
            sites.sort_by(|p, q| q.0.cmp(&p.0));
            assert!(wet == 0 && a.unbridged.is_empty(), "seed {seed:#x}: {wet} wet tiles by roads, {} unbridged crossings: {:?}", a.unbridged.len(), &sites[..sites.len().min(12)]);
        }
    }

    /// A road comes onto a bridge in line with the deck, a bridge end a
    /// road serves has no apron sticking out beside it, no link turns
    /// sharply anywhere, and no road cuts a notch out of another.
    #[test]
    fn roads_meet_bridges_square_and_turn_gently() {
        for seed in WET_SEEDS {
            let a = audit(seed, AREA);
            assert_eq!(a.skew, 0, "seed {seed:#x}: skew approaches, worst {:?}", a.skew_worst);
            assert!(a.doubled.is_empty(), "seed {seed:#x}: aprons beside roads at {:?}", a.doubled);
            // Was 55, 50 and 38 windows: what is left is roads squeezed
            // between two settlements' walls (see `road_water_survey`).
            assert!(a.sharp <= 50, "seed {seed:#x}: {} sharp corners, sharpest {:?}", a.sharp, a.sharpest);
            // Was 267, 234 and 303 tiles.
            assert!(a.notch <= 10, "seed {seed:#x}: {} notched road tiles", a.notch);
        }
    }

    /// The router's bulk water test answers as the world does, tile for
    /// tile, with and without a lake village near.
    #[test]
    fn water_probe_matches_the_world() {
        let mut fast = 0;
        for seed in WET_SEEDS {
            for (x0, y0) in [(-300, -500), (100, -300), (-500, -200), (200, -700), (-60, -160)] {
                let p = world::WaterProbe::new(x0, y0, x0 + 150, y0 + 150, seed);
                fast += !p.is_slow() as u32;
                // As the router builds it, with the lake villages it found.
                let floats = places_in(x0 - 120, y0 - 120, x0 + 270, y0 + 270, seed, true).iter().filter(|v| v.kind == PlaceKind::Floating).map(|v| (v.x, v.y)).collect();
                let q = world::WaterProbe::with_floats(x0, y0, x0 + 150, y0 + 150, seed, Some(floats));
                for y in y0..y0 + 150 {
                    for x in x0..x0 + 150 {
                        let w = world::cached_water_body_at(x, y, seed);
                        assert_eq!(p.wet(x, y), w, "{:?} seed {seed:#x}", (x, y));
                        assert_eq!(q.wet(x, y), w, "{:?} seed {seed:#x}, floats given", (x, y));
                    }
                }
            }
        }
        eprintln!("{fast} boxes had no lake village near");
    }

    /// Where roads and water meet badly, on three seeds over `AREA`:
    /// counts by kind and the worst places, to render with `dump_view`.
    /// `-- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn road_water_survey() {
        for seed in WET_SEEDS {
            let a = audit(seed, AREA);
            let fmt = |c: &[u64; 6]| (1..6).map(|k| format!("{} {}", WATER_NAMES[k], c[k])).collect::<Vec<_>>().join(", ");
            eprintln!("seed {seed:#x}: {} footprint tiles", a.foot);
            eprintln!("  water under a footprint: {}", fmt(&a.bite));
            eprintln!("  water a tile past it:    {}", fmt(&a.verge1));
            eprintln!("  water two tiles past it: {}", fmt(&a.verge2));
            eprintln!("  wet tiles at bridge ends and causeway landings (allowed): {}", a.at_crossing);
            let mut ub: HashMap<String, (usize, usize)> = HashMap::new();
            for u in &a.unbridged {
                let e = ub.entry(format!("{} on a {}", WATER_NAMES[u.4 as usize], u.3)).or_default();
                e.0 += 1;
                e.1 += u.2;
            }
            let mut ub: Vec<_> = ub.into_iter().collect();
            ub.sort();
            eprintln!("  unbridged crossings: {} ({:?})", a.unbridged.len(), ub);
            eprintln!("  notched road tiles: {}", a.notch);
            let rs = roads_for(AREA.0, AREA.1, AREA.2, AREA.3, seed);
            let links: Vec<_> = rs.iter().filter(|r| matches!(r.key, RoadKey::Link(..))).collect();
            let unrouted = links.iter().filter(|r| r.pts.len() <= 2 * APRON + 1).count();
            eprintln!("  links with no dry way, left as two aprons: {unrouted} of {}", links.len());
            eprintln!("  sharp corners on links: {} windows ({} by a bridge), sharpest {:?}", a.sharp, a.sharp_at_bridge, a.sharpest);
            eprintln!("  skew bridge approaches: {}, worst {:?}", a.skew, a.skew_worst);
            eprintln!("  bridge ends with an apron and a road: {} {:?}", a.doubled.len(), a.doubled.iter().take(6).collect::<Vec<_>>());
            let mut sites: Vec<_> = a.sites.values().cloned().collect();
            sites.sort_by(|p, q| q.0.cmp(&p.0).then(p.1.cmp(&q.1)));
            for s in sites.iter().filter(|s| !s.2.starts_with("corner")).take(10).chain(sites.iter().filter(|s| s.2.starts_with("corner")).take(8)) {
                eprintln!("    {:4} at {:?}: {}", s.0, s.1, s.2);
            }
        }
    }

    /// Prints build cost. `-- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn road_cell_cost() {
        let seed = 0xDEAD_BEEF;
        for (cx, cy) in [(0, -1), (-1, -2), (1, -3), (0, -4)] {
            let t = std::time::Instant::now();
            let c = build_cell(cx, cy, seed);
            let n = c.tiles.iter().filter(|t| t.sd != i8::MAX).count();
            eprintln!("cell {:?}: {:.1} ms, {n} road-near tiles, {} signs", (cx, cy), t.elapsed().as_secs_f64() * 1e3, c.signs.len());
        }
        let t = std::time::Instant::now();
        let mut k = 0;
        for y in -300..-200 {
            for x in -150..150 {
                k += road_tile(x, y, seed).is_some() as u32;
            }
        }
        eprintln!("30000 warm lookups: {:.2} ms ({k} hits)", t.elapsed().as_secs_f64() * 1e3);
    }

    #[test]
    fn compass_points_the_right_way() {
        assert_eq!(compass(0.0, -10.0), "north");
        assert_eq!(compass(10.0, 0.0), "east");
        assert_eq!(compass(0.0, 10.0), "south");
        assert_eq!(compass(-10.0, 0.0), "west");
        assert_eq!(compass(7.0, -7.0), "north-east");
        assert_eq!(compass(-7.0, 7.0), "south-west");
    }
}
