//! Hydrography: where the rivers run, and which way.
//!
//! The land drains south to the sea. It is cut into a coarse grid, each
//! cell holds one node, and every node drains to one of the three nodes
//! south of it. That is Scheidegger's river model, and it gives what a
//! drainage basin has: streams that only ever join, basins of every
//! size, and a trunk that grows as it goes. A node sits on a lake when
//! its cell has one, so lakes are strung on the rivers and every one of
//! them reaches the sea.
//!
//! A channel exists where enough land drains through a node, which is
//! how a real channel starts, and it is as wide as that area says. The
//! course between two nodes is a sine-generated curve laid along a
//! spline, the shape a meander actually has, so a lazy reach loops back
//! on itself and leaves oxbows beside it. Wet reaches carry marsh.
//!
//! Everything is a pure function of the seed. Courses are built once per
//! edge and stamped into per-cell rasters, so a tile query is an array
//! read.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, RwLock};

/// Tiles across one drainage cell.
pub const CELL: i32 = 128;
/// How far upstream a basin is counted, in cells.
const DEPTH: u32 = 12;
/// Basin weight a node needs before it carries a channel. Must not
/// exceed `DEPTH`, or a river could dry up on its way down.
const MIN_AREA: u32 = 6;

pub const RIVER: u8 = 1;
/// Standing water: an oxbow or a marsh pool.
pub const STILL: u8 = 2;

/// Bridge kinds, in `HTile::bridge`. Zero is no bridge.
pub const BRIDGE_LOG: u8 = 1;
pub const BRIDGE_TIMBER: u8 = 2;
pub const BRIDGE_STONE: u8 = 3;
pub const BRIDGE_KIND: u8 = 3;
/// The deck runs east-west.
pub const BRIDGE_EW: u8 = 4;
/// A fallen span: this tile is where the deck used to be.
pub const BRIDGE_GAP: u8 = 8;
/// The end tile of a deck, where it meets the bank.
pub const BRIDGE_END: u8 = 16;
/// Paving on the bank leading onto a stone bridge. Not deck.
pub const BRIDGE_APPROACH: u8 = 32;

/// What the hydrography says about one tile.
#[derive(Clone, Copy, Default)]
pub struct HTile {
    pub flags: u8,
    pub bridge: u8,
    /// On a bridge: tiles along the span from its centre, signed.
    pub bk: i8,
    /// On a bridge: tiles either side of the centre tile.
    pub bhl: u8,
    /// On a bridge: lane across the deck, from the west or north rail.
    pub bj: u8,
    /// Floodplain wetness, 0 to 255.
    pub marsh: u8,
    /// Flow, in tiles per second of animation time.
    pub vx: f32,
    pub vz: f32,
    /// Distance down the course from the head of its reach.
    pub s: f32,
    /// Signed distance off the centreline.
    pub d: f32,
    /// Half-width of the channel here.
    pub hw: f32,
}

impl HTile {
    pub fn river(&self) -> bool {
        self.flags & RIVER != 0
    }
    pub fn still(&self) -> bool {
        self.flags & STILL != 0
    }
    pub fn water(&self) -> bool {
        self.flags & (RIVER | STILL) != 0
    }
    /// A tile the deck of a bridge stands on.
    pub fn deck(&self) -> bool {
        self.bridge & BRIDGE_KIND != 0 && self.bridge & (BRIDGE_GAP | BRIDGE_APPROACH) == 0
    }
    /// Paving that leads a road onto a bridge.
    pub fn approach(&self) -> bool {
        self.bridge & BRIDGE_APPROACH != 0
    }
}

#[derive(Clone, Copy)]
struct Node {
    x: f32,
    y: f32,
    /// Basin weight: one for plain ground, more for a lake or a mountain.
    w: u32,
    /// Radius of the lake the node sits in, or zero.
    lake_r: f32,
}

#[derive(Clone, Copy)]
struct Pt {
    x: f32,
    y: f32,
    tx: f32,
    ty: f32,
    s: f32,
    hw: f32,
    /// 0 at the ends of a reach, 1 along its middle.
    env: f32,
}

struct Oxbow {
    cx: f32,
    cy: f32,
    r: f32,
    /// Unit vector from the channel out to the lake.
    ox: f32,
    oy: f32,
    hw: f32,
}

struct Bridge {
    x: i32,
    y: i32,
    ew: bool,
    /// Tiles either side of the centre tile.
    hl: i32,
    wide: i32,
    kind: u8,
    broken: bool,
}

struct Edge {
    pts: Vec<Pt>,
    /// Bounds of everything the reach can stamp.
    bbox: (f32, f32, f32, f32),
    oxbows: Vec<Oxbow>,
    bridges: Vec<Bridge>,
    /// Reach of the marsh past the bank, or zero for a dry reach.
    marsh_r: f32,
}

pub struct Cell {
    tiles: Vec<HTile>,
}

/// Something a river has to go round.
#[derive(Clone, Copy)]
pub(crate) struct Obstacle {
    pub x: f32,
    pub y: f32,
    /// Bounding radius.
    pub r: f32,
    /// A settlement: half-extents of its footprint, walls and towers
    /// included. A river hugs the box rather than a circle round it, so
    /// a riverside town is beside the water and not a field away.
    pub half: Option<(f32, f32)>,
}

impl Obstacle {
    pub fn round(x: f32, y: f32, r: f32) -> Obstacle {
        Obstacle { x, y, r, half: None }
    }
    pub fn settlement(x: f32, y: f32, hx: f32, hy: f32) -> Obstacle {
        Obstacle { x, y, r: (hx * hx + hy * hy).sqrt(), half: Some((hx, hy)) }
    }
}

/// Dry ground left between a settlement's wall and a river's bank.
pub(crate) const BANK: f32 = 4.0;

struct Gen {
    seed: u32,
    edges: HashMap<(i32, i32), Option<Arc<Edge>>>,
}

fn gen() -> &'static Mutex<Gen> {
    static G: OnceLock<Mutex<Gen>> = OnceLock::new();
    G.get_or_init(|| Mutex::new(Gen { seed: 0, edges: HashMap::new() }))
}

// ---- the skeleton ------------------------------------------------------
//
// Nodes, basins and the valley line between two nodes: the river before
// its course is meandered or bent round anything. Settlements choose
// their ground by it, and the courses then bend round the settlements,
// so nothing in this section may ask about a settlement. It reads the
// lakes and the fixed obstacles (home village, mountains) only. See
// `world::village_roll` for the whole order.
//
// Cached per thread rather than behind `gen()`: a course being built
// holds that lock while it asks where the settlements are, and they ask
// this.

struct Skel {
    seed: u32,
    nodes: HashMap<(i32, i32), Node>,
    areas: HashMap<(i32, i32), u32>,
    lines: HashMap<(i32, i32), Option<std::rc::Rc<ValleyLine>>>,
}

thread_local! {
    static SKEL: std::cell::RefCell<Skel> = std::cell::RefCell::new(Skel {
        seed: 0,
        nodes: HashMap::new(),
        areas: HashMap::new(),
        lines: HashMap::new(),
    });
}

fn skel<R>(seed: u32, f: impl FnOnce(&mut Skel) -> R) -> R {
    SKEL.with(|s| {
        let mut s = s.borrow_mut();
        if s.seed != seed || s.nodes.len() > 20_000 || s.lines.len() > 4_000 {
            s.seed = seed;
            s.nodes.clear();
            s.areas.clear();
            s.lines.clear();
        }
        f(&mut s)
    })
}

fn node(cx: i32, cy: i32, seed: u32) -> Node {
    if let Some(n) = skel(seed, |s| s.nodes.get(&(cx, cy)).copied()) {
        return n;
    }
    let h = h2(cx, cy, seed ^ 0x51ED_270B);
    let (x0, y0) = (cx * CELL, cy * CELL);
    let mut n = Node {
        x: (x0 + 24 + (h % 80) as i32) as f32 + 0.5,
        y: (y0 + 24 + ((h >> 8) % 80) as i32) as f32 + 0.5,
        w: 1,
        lake_r: 0.0,
    };
    if let Some((ax, ay, rx, ry, rank)) = crate::world::lake_in_rect(x0, y0, x0 + CELL, y0 + CELL, seed) {
        n.x = ax as f32 + 0.5;
        n.y = ay as f32 + 0.5;
        n.lake_r = rx.max(ry) as f32;
        n.w += rank;
    } else {
        let obs = crate::world::fixed_obstacles(x0 - 80, y0 - 80, x0 + CELL + 80, y0 + CELL + 80, seed);
        (n.x, n.y) = clear_of(n.x, n.y, &obs);
        // A spring line under a mountain: the massif is a source.
        if obs.iter().any(|o| o.r < 30.0 && (o.x - n.x).abs() < 70.0 && (o.y - n.y).abs() < 70.0) {
            n.w += 4;
        }
    }
    // Never south of the last row of land.
    n.y = n.y.min(-14.0);
    skel(seed, |s| s.nodes.insert((cx, cy), n));
    n
}

fn area_to(cx: i32, cy: i32, depth: u32, seed: u32) -> u32 {
    let mut a = node(cx, cy, seed).w;
    if depth > 0 {
        for d in -1..=1 {
            let ux = cx + d;
            if ux + down(ux, cy - 1, seed) == cx {
                a += area_to(ux, cy - 1, depth - 1, seed);
            }
        }
    }
    a
}

fn area(cx: i32, cy: i32, seed: u32) -> u32 {
    if let Some(a) = skel(seed, |s| s.areas.get(&(cx, cy)).copied()) {
        return a;
    }
    let a = area_to(cx, cy, DEPTH, seed);
    skel(seed, |s| s.areas.insert((cx, cy), a));
    a
}

/// Where the reach leaving `(cx, cy)` ends, and which way the water is
/// heading when it gets there.
fn target(cx: i32, cy: i32, seed: u32) -> (f32, f32, f32, f32, f32) {
    let n = node(cx, cy, seed);
    if cy >= -1 {
        // The mouth: a point out past the beach.
        let mut mx = n.x + (r01(cx, cy, seed ^ 0x3077) - 0.5) * 50.0;
        // Clear of the home village and its pier.
        if mx.abs() < 64.0 {
            mx = if n.x >= 0.0 { 64.0 } else { -64.0 };
        }
        return (mx, 10.5, 0.0, 1.0, 0.0);
    }
    let dc = cx + down(cx, cy, seed);
    let m = node(dc, cy + 1, seed);
    let (ex, ey, _, _, _) = if cy + 1 >= -1 {
        target(dc, cy + 1, seed)
    } else {
        let dd = dc + down(dc, cy + 1, seed);
        let q = node(dd, cy + 2, seed);
        (q.x, q.y, 0.0, 0.0, 0.0)
    };
    let (dx, dy) = (ex - m.x, ey - m.y);
    let l = (dx * dx + dy * dy).sqrt().max(1.0);
    (m.x, m.y, dx / l, dy / l, m.lake_r)
}

/// One reach before it meanders: the nodes at its ends, the basins
/// draining through them, and the valley line joining them.
struct Valley {
    n0: Node,
    x1: f32,
    y1: f32,
    d1x: f32,
    d1y: f32,
    lake1: f32,
    a0: u32,
    a1: u32,
    mouth: bool,
}

/// The reach leaving node `(cx, cy)`, if enough land drains through it
/// to carry a channel.
fn valley(cx: i32, cy: i32, seed: u32) -> Option<Valley> {
    if cy > -1 {
        return None;
    }
    let a0 = area(cx, cy, seed);
    if a0 < MIN_AREA {
        return None;
    }
    let mouth = cy == -1;
    let n0 = node(cx, cy, seed);
    let (x1, y1, d1x, d1y, lake1) = target(cx, cy, seed);
    let a1 = if mouth { a0 + a0 / 3 } else { area(cx + down(cx, cy, seed), cy + 1, seed) };
    Some(Valley { n0, x1, y1, d1x, d1y, lake1, a0, a1, mouth })
}

impl Valley {
    /// Unit vector along the chord from node to node.
    fn chord(&self) -> (f32, f32, f32) {
        let (cxv, cyv) = (self.x1 - self.n0.x, self.y1 - self.n0.y);
        let chord = (cxv * cxv + cyv * cyv).sqrt().max(1.0);
        (cxv / chord, cyv / chord, chord)
    }

    /// The valley line: a spline that leaves along the chord and arrives
    /// heading the way the next reach leaves, so a river is smooth
    /// through a node and a tributary comes in at a slant. Points with
    /// the arc length to each.
    fn line(&self) -> Vec<(f32, f32, f32)> {
        let (ex, ey, chord) = self.chord();
        let (m0x, m0y) = (ex * chord * 0.7, ey * chord * 0.7);
        let (m1x, m1y) = (self.d1x * chord * 0.7, self.d1y * chord * 0.7);
        let (n0, x1, y1) = (self.n0, self.x1, self.y1);
        let base = |t: f32| -> (f32, f32) {
            let (t2, t3) = (t * t, t * t * t);
            let (h00, h10, h01, h11) = (2.0 * t3 - 3.0 * t2 + 1.0, t3 - 2.0 * t2 + t, -2.0 * t3 + 3.0 * t2, t3 - t2);
            (
                h00 * n0.x + h10 * m0x + h01 * x1 + h11 * m1x,
                h00 * n0.y + h10 * m0y + h01 * y1 + h11 * m1y,
            )
        };
        let nb = (chord * 1.3) as usize + 8;
        let mut bl: Vec<(f32, f32, f32)> = Vec::with_capacity(nb + 1);
        let mut acc = 0.0f32;
        let mut prev = base(0.0);
        bl.push((prev.0, prev.1, 0.0));
        for i in 1..=nb {
            let p = base(i as f32 / nb as f32);
            acc += ((p.0 - prev.0).powi(2) + (p.1 - prev.1).powi(2)).sqrt();
            bl.push((p.0, p.1, acc));
            prev = p;
        }
        bl
    }
}

/// How far a reach's meander and its bend round a settlement have come
/// into effect, `u` of the way down its valley line.
fn envelope(u: f32) -> f32 {
    sm(u / 0.2) * sm((1.0 - u) / 0.2)
}

/// A reach's valley line, thinned for settlements to read.
pub(crate) struct ValleyLine {
    /// `(x, y, envelope)` every few tiles.
    pub pts: Vec<(f32, f32, f32)>,
    /// Unit chord, which is the frame a course is bent round obstacles in.
    pub ex: f32,
    pub ey: f32,
    /// Widest half-width the channel reaches, estuary included.
    pub hw: f32,
    pub bbox: (f32, f32, f32, f32),
}

fn valley_line(cx: i32, cy: i32, seed: u32) -> Option<std::rc::Rc<ValleyLine>> {
    if let Some(l) = skel(seed, |s| s.lines.get(&(cx, cy)).cloned()) {
        return l;
    }
    let l = valley(cx, cy, seed).map(|v| {
        let bl = v.line();
        let lb = bl.last().map_or(1.0, |b| b.2).max(1.0);
        let (ex, ey, _) = v.chord();
        let mut pts = Vec::new();
        let mut next = 0.0f32;
        let mut bbox = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for b in &bl {
            if b.2 >= next || b.2 >= lb {
                pts.push((b.0, b.1, envelope(b.2 / lb)));
                next = b.2 + 3.0;
                bbox = (bbox.0.min(b.0), bbox.1.min(b.1), bbox.2.max(b.0), bbox.3.max(b.1));
            }
        }
        let hw = half_width(v.a1.max(v.a0)) * if v.mouth { 2.1 } else { 1.0 };
        std::rc::Rc::new(ValleyLine { pts, ex, ey, hw, bbox })
    });
    skel(seed, |s| s.lines.insert((cx, cy), l.clone()));
    l
}

/// Every channel's valley line that comes within the rectangle.
pub(crate) fn valleys_near(x0: i32, y0: i32, x1: i32, y1: i32, seed: u32) -> Vec<std::rc::Rc<ValleyLine>> {
    let mut out = Vec::new();
    if y0 > 24 {
        return out;
    }
    for cy in y0.div_euclid(CELL) - 2..=(y1.div_euclid(CELL) + 1).min(-1) {
        for cx in x0.div_euclid(CELL) - 2..=x1.div_euclid(CELL) + 2 {
            let Some(l) = valley_line(cx, cy, seed) else {
                continue;
            };
            let b = l.bbox;
            if b.0 > x1 as f32 || b.2 < x0 as f32 || b.1 > y1 as f32 || b.3 < y0 as f32 {
                continue;
            }
            out.push(l);
        }
    }
    out
}

type CellMap = (u32, HashMap<(i32, i32), Arc<Cell>>);

fn cells() -> &'static RwLock<CellMap> {
    static C: OnceLock<RwLock<CellMap>> = OnceLock::new();
    C.get_or_init(|| RwLock::new((0, HashMap::new())))
}

thread_local! {
    /// The cells this thread read last. A frame's tiles fall in a handful
    /// of cells, so this keeps the shared map's lock off the tile path.
    static RECENT: std::cell::RefCell<[Option<((i32, i32, u32), Arc<Cell>)>; 4]> =
        const { std::cell::RefCell::new([None, None, None, None]) };
}

fn h2(x: i32, y: i32, seed: u32) -> u32 {
    crate::world::hash2(x, y, seed)
}

fn r01(x: i32, y: i32, seed: u32) -> f32 {
    (h2(x, y, seed) >> 8) as f32 / (1u32 << 24) as f32
}

fn sm(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Which way a cell drains: to the cell south-west, south or south-east.
fn down(cx: i32, cy: i32, seed: u32) -> i32 {
    (h2(cx, cy, seed ^ 0xD4A1_9E33) % 3) as i32 - 1
}

/// Half-width of a channel draining `area`.
fn half_width(area: u32) -> f32 {
    (0.45 + 0.22 * (area as f32).sqrt()).min(2.6)
}

/// Move a point out of every obstacle that holds it.
fn clear_of(mut x: f32, mut y: f32, obs: &[Obstacle]) -> (f32, f32) {
    for &Obstacle { x: ox, y: oy, r, .. } in obs {
        let (dx, dy) = (x - ox, y - oy);
        let d = (dx * dx + dy * dy).sqrt();
        let want = r * 1.25;
        if d < want {
            let (ux, uy) = if d > 0.01 { (dx / d, dy / d) } else { (1.0, 0.0) };
            x = ox + ux * want;
            y = oy + uy * want;
        }
    }
    (x, y)
}

impl Gen {
    fn edge(&mut self, cx: i32, cy: i32) -> Option<Arc<Edge>> {
        if cy > -1 {
            return None;
        }
        if let Some(e) = self.edges.get(&(cx, cy)) {
            return e.clone();
        }
        let e = self.build_edge(cx, cy).map(Arc::new);
        if self.edges.len() > 512 {
            self.edges.clear();
        }
        self.edges.insert((cx, cy), e.clone());
        e
    }

    fn build_edge(&mut self, cx: i32, cy: i32) -> Option<Edge> {
        let seed = self.seed;
        let v = valley(cx, cy, seed)?;
        let Valley { n0, x1, y1, lake1, a0, a1, mouth, .. } = v;
        let (hw0, hw1) = (half_width(a0), half_width(a1.max(a0)));
        let hwm = (hw0 + hw1) * 0.5;
        let (ex, ey, _) = v.chord();
        let bl = v.line();
        let acc = bl.last().map_or(0.0, |b| b.2);
        let lb = acc.max(1.0);

        // The meander. The heading swings as a sine of the distance
        // travelled, which is the curve a river settles into, and a big
        // enough swing folds it into loops.
        let hh = h2(cx, cy, seed ^ 0x6D0E_A7D5);
        let lazy = ((hh >> 4) & 0xFF) as f32 / 255.0;
        // Most reaches wander; a few are properly lazy.
        let omega = (0.48 + 1.0 * lazy * lazy + 0.010 * a0.min(30) as f32).min(1.55);
        let lam = 26.0 * hwm + 22.0 + ((hh >> 12) & 0xF) as f32 * 0.8;
        let k = std::f32::consts::TAU / lam;
        // No two bends alike: the swing and the spacing both drift down
        // the reach, or the course comes out as a sine wave.
        let drift = |s: f32, salt: u32| -> f32 {
            let u = s / lam * 0.61;
            let i = u.floor() as i32;
            let f = sm(u - i as f32);
            let a = r01(i, cx * 131 + cy, seed ^ salt);
            let b = r01(i + 1, cx * 131 + cy, seed ^ salt);
            a + (b - a) * f
        };
        let mut phase = 0.0f32;
        let ph = std::f32::consts::FRAC_PI_2 + if hh & 1 == 0 { 0.0 } else { std::f32::consts::PI };
        const DS: f32 = 0.5;
        let mut raw: Vec<(f32, f32, f32, f32)> = Vec::new(); // x, y, env, eta
        let mut apex: Vec<(usize, f32)> = Vec::new();
        let mut cross: Vec<usize> = Vec::new();
        let (mut xi, mut eta, mut s) = (0.0f32, 0.0f32, 0.0f32);
        let mut bi = 0usize;
        let mut last_theta = 0.0f32;
        let mut last_eta = 0.0f32;
        while xi < lb && raw.len() < 6000 {
            while bi + 2 < bl.len() && bl[bi + 1].2 < xi {
                bi += 1;
            }
            let (a, b) = (bl[bi], bl[bi + 1]);
            let f = ((xi - a.2) / (b.2 - a.2).max(1e-4)).clamp(0.0, 1.0);
            let (bx, by) = (a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f);
            let (tx, ty) = {
                let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                let l = (dx * dx + dy * dy).sqrt().max(1e-4);
                (dx / l, dy / l)
            };
            let u = xi / lb;
            let env = envelope(u);
            raw.push((bx - ty * eta * env, by + tx * eta * env, env, eta * env));
            let theta = omega * (0.45 + 1.0 * drift(s, 0xD21F_7001)) * env * (phase + ph).sin();
            phase += k * (0.6 + 0.8 * drift(s, 0xD21F_7002)) * DS;
            let n = raw.len() - 1;
            if n > 0 {
                if (theta > 0.0) != (last_theta > 0.0) && env > 0.97 {
                    apex.push((n, eta));
                }
                if (eta > 0.0) != (last_eta > 0.0) && env > 0.6 {
                    cross.push(n);
                }
            }
            last_theta = theta;
            last_eta = eta;
            xi += theta.cos() * DS;
            eta += theta.sin() * DS;
            s += DS;
        }
        raw.push((x1, y1, 0.0, 0.0));

        // Keep the course out of the villages and off the mountains.
        let (mut bx0, mut by0, mut bx1, mut by1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for p in &raw {
            bx0 = bx0.min(p.0);
            by0 = by0.min(p.1);
            bx1 = bx1.max(p.0);
            by1 = by1.max(p.1);
        }
        let obs = crate::world::hydro_obstacles(
            bx0 as i32 - 70,
            by0 as i32 - 70,
            bx1 as i32 + 70,
            by1 as i32 + 70,
            seed,
        );
        let (nx, ny) = (-ey, ex);
        // Room the channel itself takes beside a settlement's bank.
        let hw_max = hw1.max(hw0) * if mouth { 2.1 } else { 1.0 };
        for o in &obs {
            let (ox, oy) = (o.x, o.y);
            // Which side to pass on: the side the valley line is on.
            let mut best = (f32::MAX, 1.0f32);
            for b in &bl {
                let (vx, vy) = (b.0 - ox, b.1 - oy);
                let d2 = vx * vx + vy * vy;
                if d2 < best.0 {
                    best = (d2, if vx * nx + vy * ny >= 0.0 { 1.0 } else { -1.0 });
                }
            }
            let side = best.1;
            // How far out the centreline has to stay, `a` along the chord.
            // A settlement is a box: the centreline keeps a bank and the
            // channel's own half-width off it for as long as it is
            // alongside, and eases back in past the ends. Anything else
            // is a circle.
            let profile: Box<dyn Fn(f32) -> f32> = match o.half {
                Some((bx, by)) => {
                    let h = bx * nx.abs() + by * ny.abs() + BANK + hw_max;
                    let w = bx * ex.abs() + by * ey.abs() + BANK + hw_max;
                    let taper = h.max(16.0) * 1.5;
                    Box::new(move |a: f32| {
                        let a = a.abs();
                        if a <= w {
                            h
                        } else {
                            h * sm(1.0 - (a - w) / taper)
                        }
                    })
                }
                None => {
                    let r = o.r;
                    Box::new(move |a: f32| {
                        if a.abs() >= 2.2 * r {
                            return 0.0;
                        }
                        let c = (std::f32::consts::PI * a / (4.4 * r)).cos();
                        1.2 * r * c * c
                    })
                }
            };
            for p in raw.iter_mut() {
                let (vx, vy) = (p.0 - ox, p.1 - oy);
                let a = vx * ex + vy * ey;
                let need = profile(a) * p.2;
                if need <= 0.0 {
                    continue;
                }
                let l = (vx * nx + vy * ny) * side;
                if l < need {
                    p.0 += nx * side * (need - l);
                    p.1 += ny * side * (need - l);
                }
            }
        }

        // Path length, heading and width down the finished course.
        let np = raw.len();
        let mut pts: Vec<Pt> = Vec::with_capacity(np);
        let mut s_at = 0.0f32;
        for i in 0..np {
            if i > 0 {
                s_at += ((raw[i].0 - raw[i - 1].0).powi(2) + (raw[i].1 - raw[i - 1].1).powi(2)).sqrt();
            }
            let (a, b) = (raw[i.saturating_sub(1)], raw[(i + 1).min(np - 1)]);
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let l = (dx * dx + dy * dy).sqrt().max(1e-4);
            pts.push(Pt {
                x: raw[i].0,
                y: raw[i].1,
                tx: dx / l,
                ty: dy / l,
                s: s_at,
                hw: 0.0,
                env: raw[i].2,
            });
        }
        let total = s_at.max(1.0);
        for p in pts.iter_mut() {
            let mut hw = hw0 + (hw1 - hw0) * sm(p.s / total);
            if mouth {
                // An estuary: the channel opens out as it meets the sea.
                hw *= 1.0 + 1.1 * sm((p.s - (total - 26.0)) / 26.0);
            }
            p.hw = hw;
        }

        // Oxbows, on the outside of the tightest bends of a lazy reach.
        let mut oxbows = Vec::new();
        if omega > 0.80 {
            for &(i, e) in &apex {
                let p = pts[i];
                if h2(i as i32, cx * 31 + cy, seed ^ 0x0B0E_0001) % 3 != 0 || e.abs() < 4.0 {
                    continue;
                }
                let sign = if e >= 0.0 { 1.0 } else { -1.0 };
                let (ox, oy) = (-p.ty * sign, p.tx * sign);
                let r = 3.2 + 1.5 * p.hw + r01(i as i32, cx + cy * 17, seed ^ 0x0B0E_0002) * 2.2;
                let ohw = (p.hw * 0.8).max(0.75);
                let (ccx, ccy) = (p.x + ox * (r + p.hw + ohw + 1.8), p.y + oy * (r + p.hw + ohw + 1.8));
                if ccy > -8.0 || obs.iter().any(|o| ((ccx - o.x).powi(2) + (ccy - o.y).powi(2)).sqrt() < o.r + r + 4.0) {
                    continue;
                }
                // Not where another loop of the same reach already runs.
                let clear = pts.iter().step_by(2).all(|q| {
                    let d = ((q.x - ccx).powi(2) + (q.y - ccy).powi(2)).sqrt();
                    (d - r).abs() > q.hw + ohw + 1.2 || (q.x - p.x).abs() + (q.y - p.y).abs() < 3.0 * r
                });
                if !clear {
                    continue;
                }
                oxbows.push(Oxbow { cx: ccx, cy: ccy, r, ox, oy, hw: ohw });
            }
        }

        // A bridge at the course point `i`, if both ends come down on
        // dry land outside every settlement and it is not crowding one
        // already built.
        let site = |i: usize, built: &[Bridge], spacing: i32| -> Option<Bridge> {
            let p = pts[i];
            if p.env < 0.6 {
                return None;
            }
            let d0 = ((p.x - n0.x).powi(2) + (p.y - n0.y).powi(2)).sqrt();
            let d1 = ((p.x - x1).powi(2) + (p.y - y1).powi(2)).sqrt();
            if d0 < n0.lake_r + 8.0 || d1 < lake1 + 8.0 || p.y > -6.0 {
                return None;
            }
            let (bx, by) = (p.x.floor() as i32, p.y.floor() as i32);
            if built.iter().any(|o| (o.x - bx).abs() + (o.y - by).abs() < spacing) {
                return None;
            }
            let ew = p.ty.abs() >= p.tx.abs();
            let across = if ew { p.ty.abs() } else { p.tx.abs() }.max(0.6);
            let kind = if p.hw < 1.18 {
                BRIDGE_LOG
            } else if p.hw < 1.9 {
                BRIDGE_TIMBER
            } else {
                BRIDGE_STONE
            };
            let wide = if kind == BRIDGE_LOG { 1 } else { 2 };
            // A log only has to reach the banks.
            let mut hl = (p.hw / across).ceil() as i32 + if kind == BRIDGE_LOG { 1 } else { 2 };
            // Both ends have to come down on dry land.
            let dry = |tx: i32, ty: i32| -> bool {
                let (fx, fy) = (tx as f32 + 0.5, ty as f32 + 0.5);
                pts.iter().all(|q| ((q.x - fx).powi(2) + (q.y - fy).powi(2)).sqrt() > q.hw.max(0.75) + 0.35)
                    && !crate::world::lake_at(tx, ty, seed)
                    && !obs.iter().any(|o| match o.half {
                        Some((hx, hy)) => (fx - o.x).abs() <= hx + 1.0 && (fy - o.y).abs() <= hy + 1.0,
                        None => ((fx - o.x).powi(2) + (fy - o.y).powi(2)).sqrt() < o.r - 6.0,
                    })
            };
            let ends_dry = |hl: i32| -> bool {
                (0..wide).all(|j| {
                    if ew {
                        dry(bx - hl, by + j) && dry(bx + hl, by + j)
                    } else {
                        dry(bx + j, by - hl) && dry(bx + j, by + hl)
                    }
                })
            };
            // Stretch a little to find the banks, never into a causeway,
            // and never across a lake the river happens to feed.
            let reach = hl + 3;
            let mut ok = ends_dry(hl);
            while !ok && hl < reach.min(9) {
                hl += 1;
                ok = ends_dry(hl);
            }
            let ok = ok
                && (-hl..=hl).all(|k| {
                    let (tx, ty) = if ew { (bx + k, by) } else { (bx, by + k) };
                    !crate::world::lake_at(tx, ty, seed)
                });
            ok.then_some(Bridge { x: bx, y: by, ew, hl, wide, kind, broken: false })
        };

        // Bridges, where the course crosses its own valley line: the
        // straight stretch between two bends.
        let mut bridges: Vec<Bridge> = Vec::new();
        let want = ((lb / 80.0).round() as usize).max(1);
        for b in 0..want {
            let goal = (b as f32 + 0.5) / want as f32 * total;
            let mut order: Vec<usize> = cross.clone();
            order.sort_by(|x, y| (pts[*x].s - goal).abs().total_cmp(&(pts[*y].s - goal).abs()));
            for &i in order.iter().take(4) {
                if let Some(mut br) = site(i, &bridges, 30) {
                    br.broken = want > 1 && h2(br.x, br.y, seed ^ 0xB20C_E001) % 6 == 0;
                    bridges.push(br);
                    break;
                }
            }
        }

        // A settlement the river runs past gets its own crossing, as
        // near one of its gates as the banks allow: a riverside town
        // with the far bank out of reach is cut off from half the map.
        for o in &obs {
            let Some((hx, hy)) = o.half else {
                continue;
            };
            let beside = pts.iter().any(|p| {
                p.env >= 0.6 && (p.x - o.x).abs() <= hx + BANK + p.hw + 3.0 && (p.y - o.y).abs() <= hy + BANK + p.hw + 3.0
            });
            if !beside {
                continue;
            }
            let gates = [(o.x + hx, o.y), (o.x - hx, o.y), (o.x, o.y + hy), (o.x, o.y - hy)];
            let gap = |p: &Pt| gates.iter().map(|g| (p.x - g.0).powi(2) + (p.y - g.1).powi(2)).fold(f32::MAX, f32::min);
            if bridges.iter().any(|b| {
                let (fx, fy) = (b.x as f32, b.y as f32);
                !b.broken && (fx - o.x).abs() <= hx + 24.0 && (fy - o.y).abs() <= hy + 24.0
            }) {
                continue;
            }
            let mut order: Vec<usize> = (0..pts.len()).filter(|&i| gap(&pts[i]) < 30.0 * 30.0).collect();
            order.sort_by(|a, b| gap(&pts[*a]).total_cmp(&gap(&pts[*b])));
            let mut tried: Vec<usize> = Vec::new();
            for i in order {
                if tried.len() >= 12 {
                    break;
                }
                if tried.iter().any(|&t| t.abs_diff(i) < 4) {
                    continue;
                }
                tried.push(i);
                if let Some(br) = site(i, &bridges, 12) {
                    bridges.push(br);
                    break;
                }
            }
        }

        // Some reaches are wet: the lazy ones, the big ones, the mouth.
        // Some reaches are wet. A lazy one carries a strip of wet ground
        // down each bank; the mouth, and now and then a whole reach, is
        // a proper swamp with standing pools.
        let swamp = mouth || (hh >> 20) % 6 == 0 || (a0 >= 22 && (hh >> 20) % 2 == 0);
        let marsh_r = if swamp {
            9.0 + ((hh >> 24) & 0x7) as f32 * 1.2 + hwm
        } else if omega > 1.0 {
            3.0 + ((hh >> 24) & 0x3) as f32 * 0.7 + hwm
        } else {
            0.0
        };

        let pad = marsh_r.max(4.0) + 4.0;
        let mut bbox = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for p in &pts {
            bbox.0 = bbox.0.min(p.x - pad);
            bbox.1 = bbox.1.min(p.y - pad);
            bbox.2 = bbox.2.max(p.x + pad);
            bbox.3 = bbox.3.max(p.y + pad);
        }
        // A long span can reach past the channel's own pad.
        for b in &bridges {
            let e = (b.hl + b.wide + 3) as f32;
            bbox.0 = bbox.0.min(b.x as f32 - e);
            bbox.1 = bbox.1.min(b.y as f32 - e);
            bbox.2 = bbox.2.max(b.x as f32 + e);
            bbox.3 = bbox.3.max(b.y as f32 + e);
        }
        for o in &oxbows {
            let e = o.r + o.hw + 5.0;
            bbox.0 = bbox.0.min(o.cx - e);
            bbox.1 = bbox.1.min(o.cy - e);
            bbox.2 = bbox.2.max(o.cx + e);
            bbox.3 = bbox.3.max(o.cy + e);
        }
        Some(Edge { pts, bbox, oxbows, bridges, marsh_r })
    }

    fn build_cell(&mut self, cx: i32, cy: i32) -> Cell {
        let n = (CELL * CELL) as usize;
        let mut tiles = vec![HTile::default(); n];
        // How far outside the nearest channel each tile is.
        let mut margin = vec![f32::MAX; n];
        let (x0, y0) = (cx * CELL, cy * CELL);
        let (fx0, fy0, fx1, fy1) = (x0 as f32, y0 as f32, (x0 + CELL) as f32, (y0 + CELL) as f32);
        let seed = self.seed;
        for r in cy - 2..=cy + 1 {
            for c in cx - 2..=cx + 2 {
                let Some(e) = self.edge(c, r) else {
                    continue;
                };
                if e.bbox.0 > fx1 || e.bbox.2 < fx0 || e.bbox.1 > fy1 || e.bbox.3 < fy0 {
                    continue;
                }
                stamp(&e, &mut tiles, &mut margin, x0, y0);
            }
        }
        // Pools in the marsh, well back from the channel so a bridge
        // always lands on ground, and off the ground a road leaves a
        // bridge by.
        let mut by_bridge = vec![false; n];
        for ty in 0..CELL {
            for tx in 0..CELL {
                if tiles[(ty * CELL + tx) as usize].bridge == 0 {
                    continue;
                }
                for y in (ty - 3).max(0)..=(ty + 3).min(CELL - 1) {
                    for x in (tx - 3).max(0)..=(tx + 3).min(CELL - 1) {
                        by_bridge[(y * CELL + x) as usize] = true;
                    }
                }
            }
        }
        for ty in 0..CELL {
            for tx in 0..CELL {
                let i = (ty * CELL + tx) as usize;
                let t = &mut tiles[i];
                if t.marsh < 120 || t.flags != 0 || t.bridge != 0 || margin[i] < 3.2 || by_bridge[i] {
                    continue;
                }
                let (wx, wy) = (x0 + tx, y0 + ty);
                if wy > -3 {
                    continue;
                }
                let nz = crate::world::value_noise_2d(wx, wy, seed ^ 0x9001_5EED, 0.23);
                if nz > 0.62 - 0.30 * (t.marsh as f32 / 255.0) {
                    t.flags |= STILL;
                }
            }
        }
        Cell { tiles }
    }
}

fn stamp(e: &Edge, tiles: &mut [HTile], margin: &mut [f32], x0: i32, y0: i32) {
    let idx = |tx: i32, ty: i32| -> Option<usize> {
        let (lx, ly) = (tx - x0, ty - y0);
        ((0..CELL).contains(&lx) && (0..CELL).contains(&ly)).then(|| (ly * CELL + lx) as usize)
    };
    let total = e.pts.last().map_or(1.0, |p| p.s);
    for (pi, p) in e.pts.iter().enumerate() {
        let hw = p.hw.max(0.75);
        let marsh = e.marsh_r > 0.0 && pi % 3 == 0;
        let reach = if marsh { hw + e.marsh_r } else { hw + 0.5 };
        let (tx0, tx1) = ((p.x - reach - 0.5).floor() as i32, (p.x + reach + 0.5).ceil() as i32);
        let (ty0, ty1) = ((p.y - reach - 0.5).floor() as i32, (p.y + reach + 0.5).ceil() as i32);
        if tx1 < x0 || tx0 >= x0 + CELL || ty1 < y0 || ty0 >= y0 + CELL {
            continue;
        }
        // Narrow water runs faster.
        let speed = (1.25 - 0.28 * p.hw).clamp(0.5, 1.1);
        // A marsh thins out toward the ends of its reach, unless the
        // reach ends in the sea.
        let fade = if total - p.s < 30.0 && p.y > -40.0 { 1.0 } else { p.env };
        for ty in ty0..=ty1 {
            for tx in tx0..=tx1 {
                let Some(i) = idx(tx, ty) else {
                    continue;
                };
                let (dx, dy) = (tx as f32 + 0.5 - p.x, ty as f32 + 0.5 - p.y);
                let dist = (dx * dx + dy * dy).sqrt();
                let m = dist - hw;
                if marsh && dist < reach {
                    let v = ((1.0 - (m.max(0.0) / e.marsh_r)) * fade * 255.0) as i32;
                    tiles[i].marsh = tiles[i].marsh.max(v.clamp(0, 255) as u8);
                }
                if m < margin[i] {
                    margin[i] = m;
                    if m <= 0.0 {
                        let t = &mut tiles[i];
                        t.flags = (t.flags | RIVER) & !STILL;
                        t.vx = p.tx * speed;
                        t.vz = p.ty * speed;
                        t.s = p.s + dx * p.tx + dy * p.ty;
                        t.d = dx * -p.ty + dy * p.tx;
                        t.hw = hw;
                    }
                }
            }
        }
    }
    for o in &e.oxbows {
        let reach = o.r + o.hw + 4.0;
        for ty in (o.cy - reach).floor() as i32..=(o.cy + reach).ceil() as i32 {
            for tx in (o.cx - reach).floor() as i32..=(o.cx + reach).ceil() as i32 {
                let Some(i) = idx(tx, ty) else {
                    continue;
                };
                let (dx, dy) = (tx as f32 + 0.5 - o.cx, ty as f32 + 0.5 - o.cy);
                let d = (dx * dx + dy * dy).sqrt();
                // Wet ground in and around the old loop.
                if d < reach {
                    let v = (255.0 * (1.0 - (d - o.r).max(0.0) / (o.hw + 4.0))) as i32;
                    tiles[i].marsh = tiles[i].marsh.max(v.clamp(0, 255) as u8);
                    // No pools here: the horseshoe is the water.
                    margin[i] = margin[i].min(1.0);
                }
                // A horseshoe: the ring, less the gap that faces the river.
                let away = if d > 0.01 { (dx * o.ox + dy * o.oy) / d } else { 1.0 };
                if (d - o.r).abs() <= o.hw && away > -0.55 && tiles[i].flags & RIVER == 0 && margin[i] > 0.9 {
                    tiles[i].flags |= STILL;
                }
            }
        }
    }
    for b in &e.bridges {
        let gap = if b.broken { (b.hl / 3).max(1) } else { -1 };
        for k in -b.hl..=b.hl {
            for j in 0..b.wide {
                let (tx, ty) = if b.ew { (b.x + k, b.y + j) } else { (b.x + j, b.y + k) };
                let Some(i) = idx(tx, ty) else {
                    continue;
                };
                let mut v = b.kind | if b.ew { BRIDGE_EW } else { 0 };
                if k.abs() <= gap {
                    v |= BRIDGE_GAP;
                }
                if k.abs() == b.hl {
                    v |= BRIDGE_END;
                }
                let t = &mut tiles[i];
                t.bridge = v;
                t.bk = k as i8;
                t.bhl = b.hl as u8;
                t.bj = j as u8;
            }
        }
        // A stone bridge carries a road: pave a stretch of it off each
        // end, wherever another bridge has not already claimed the tile.
        if b.kind == BRIDGE_STONE {
            for k in (-b.hl - 2..-b.hl).chain(b.hl + 1..=b.hl + 2) {
                for j in 0..b.wide {
                    let (tx, ty) = if b.ew { (b.x + k, b.y + j) } else { (b.x + j, b.y + k) };
                    let Some(i) = idx(tx, ty) else {
                        continue;
                    };
                    let t = &mut tiles[i];
                    if t.bridge == 0 {
                        t.bridge = b.kind | BRIDGE_APPROACH | if b.ew { BRIDGE_EW } else { 0 };
                        t.bk = k as i8;
                        t.bhl = b.hl as u8;
                        t.bj = j as u8;
                    }
                }
            }
        }
    }
}

fn cell(cx: i32, cy: i32, seed: u32) -> Arc<Cell> {
    let key = (cx, cy, seed);
    if let Some(c) = RECENT.with(|r| r.borrow().iter().flatten().find(|e| e.0 == key).map(|e| e.1.clone())) {
        return c;
    }
    let found = {
        let map = cells().read().unwrap();
        (map.0 == seed).then(|| map.1.get(&(cx, cy)).cloned()).flatten()
    };
    let c = found.unwrap_or_else(|| {
        let built = {
            let mut g = gen().lock().unwrap();
            if g.seed != seed {
                g.seed = seed;
                g.edges.clear();
            }
            let _sp = crate::spike::scope("hydro cell", 2.0).what(|| format!("({cx}, {cy})"));
            Arc::new(g.build_cell(cx, cy))
        };
        let mut map = cells().write().unwrap();
        if map.0 != seed || map.1.len() > 96 {
            map.0 = seed;
            map.1.clear();
        }
        map.1.entry((cx, cy)).or_insert(built).clone()
    });
    RECENT.with(|r| {
        let mut r = r.borrow_mut();
        r.rotate_right(1);
        r[0] = Some((key, c.clone()));
    });
    c
}

/// A bridge as sited, for laying roads onto it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BridgeSite {
    pub x: i32,
    pub y: i32,
    pub ew: bool,
    /// Tiles either side of the centre tile.
    pub hl: i32,
    pub wide: i32,
    pub kind: u8,
    pub broken: bool,
}

/// Every bridge whose centre lies in the rectangle, read off the
/// courses rather than the stamped tiles, so no cell has to be built.
/// Settlement cut-outs are not applied: check `world::hydro_at`.
pub fn bridges_near(x0: i32, y0: i32, x1: i32, y1: i32, seed: u32) -> Vec<BridgeSite> {
    let mut out = Vec::new();
    let mut g = gen().lock().unwrap();
    if g.seed != seed {
        g.seed = seed;
        g.edges.clear();
    }
    // The same node window `build_cell` stamps from.
    for r in y0.div_euclid(CELL) - 2..=y1.div_euclid(CELL) + 1 {
        for c in x0.div_euclid(CELL) - 2..=x1.div_euclid(CELL) + 2 {
            let Some(e) = g.edge(c, r) else {
                continue;
            };
            for b in &e.bridges {
                if (x0..=x1).contains(&b.x) && (y0..=y1).contains(&b.y) {
                    out.push(BridgeSite { x: b.x, y: b.y, ew: b.ew, hl: b.hl, wide: b.wide, kind: b.kind, broken: b.broken });
                }
            }
        }
    }
    out.sort_unstable_by_key(|b| (b.x, b.y));
    out.dedup();
    out
}

/// The hydrography of one surface tile.
pub fn tile(x: i32, y: i32, seed: u32) -> HTile {
    // Nothing drains south of the outer bar.
    if y > 24 {
        return HTile::default();
    }
    let (cx, cy) = (x.div_euclid(CELL), y.div_euclid(CELL));
    let c = cell(cx, cy, seed);
    c.tiles[(y.rem_euclid(CELL) * CELL + x.rem_euclid(CELL)) as usize]
}
