//! River bridges, by kind: logs over a stream, a timber trestle over a
//! river, an arched masonry bridge over a big one, and the wreck of any
//! of them. `hydro` stamps where each tile sits along its span; this
//! turns that into a deck height and a model.
//!
//! Everything is built in span coordinates: `a` runs along the deck
//! across the tile (0 to 1, in the direction the span counts up), `c`
//! across it (0 to 1, lane 0's outer rail at 0), and `y` is world
//! height. Both orientations then share one model.

use super::{jit, r01, Cam, Light, Mesh, V3, DECK_RISE, PX, WRIGHT};
use crate::hydro::{HTile, BRIDGE_END, BRIDGE_EW, BRIDGE_GAP, BRIDGE_KIND, BRIDGE_LOG, BRIDGE_STONE, BRIDGE_TIMBER};

/// The water a bridge stands in: `tile_h` of a deck tile.
pub(super) const WATER: f32 = 0.08;

// ---- who built it ----------------------------------------------------
//
// `hydro` picks a bridge's kind off the river (log, timber, stone by
// channel width), and the kind fixes everything gameplay reads: which
// cells are deck, how wide, how high the deck stands. None of that
// changes here. What a bridge *looks* like comes off the settlement
// nearest to it, so a hamlet behind a log fence gets poles and planks
// over a wide river, not a masonry viaduct. Span scales the structure
// (bents, piers, arches); it never upgrades the class.

/// The people a bridge was built by, from the nearest settlement.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Folk {
    /// Nobody within reach: a plain beam bridge.
    Neutral,
    /// A hamlet inside a log palisade: driven poles, split planks.
    Rustic,
    /// A palisade town: a carpenter's braced trestle, a truss when long.
    Carpentered,
    /// A town walled in coursed stone: rubble arches, cutwaters.
    Arch,
    /// A stone town with a Roman quarter: flat ashlar-and-brick arches.
    Formal,
    /// A castle town: more arches, ashlar, lamps and a toll booth.
    Grand,
    /// A lake village on piles: built like its piers.
    Piles,
}

/// Local climate, where it changes what a bridge is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Clime {
    Temperate,
    /// Little timber: stone slabs or mud brick.
    Desert,
    /// Heavy timber with snow lying on it.
    Tundra,
    /// Boardwalk on piles.
    Swamp,
}

/// A bridge's look: who built it, the climate, and the settlement it
/// was read off (its anchor, for the list test).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Style {
    pub folk: Folk,
    pub clime: Clime,
    pub from: Option<(i32, i32)>,
}

/// Past this many tiles from a settlement's ground, nobody claims a
/// bridge. Most riverside towns get their crossing within 30 of a gate.
pub(crate) const STYLE_REACH: i32 = 64;

/// Squared distance from a point to a box, 0 inside it.
fn box_d2(x: i32, y: i32, b: (i32, i32, i32, i32)) -> i64 {
    let dx = (b.0 - x).max(x - b.2).max(0) as i64;
    let dy = (b.1 - y).max(y - b.3).max(0) as i64;
    dx * dx + dy * dy
}

/// What a settlement builds in, from what its own ground shows: the
/// wall it put up (`town_wall_tier`, the same answer its rampart is
/// rendered from), the lake it stands on, and for a stone town how
/// much of it is laid out Roman.
fn folk_of(v: &crate::world::PVillage, seed: u32) -> Folk {
    use crate::world::{VillageKind, WallTier};
    match v.kind {
        VillageKind::Hamlet => Folk::Rustic,
        VillageKind::Floating => Folk::Piles,
        VillageKind::Town => match crate::world::town_wall_tier(v.hash) {
            WallTier::Palisade => Folk::Carpentered,
            WallTier::Castle => Folk::Grand,
            WallTier::Stone => {
                // Roman courts are rare (a slot in ten at most, and the
                // specials take many slots): a stone town with two or
                // more has a Roman quarter, and builds its bridge so.
                if roman_share(v, seed).0 >= 2 {
                    Folk::Formal
                } else {
                    Folk::Arch
                }
            }
        },
    }
}

/// Roman courts in a settlement, and buildings all told.
fn roman_share(v: &crate::world::PVillage, seed: u32) -> (i32, i32) {
    let plan = crate::world::settlement_plan(v, seed);
    let (mut n, mut roman) = (0, 0);
    for b in plan.builds() {
        n += 1;
        roman += (b.kind == crate::world::BuildKind::Roman) as i32;
    }
    (roman, n)
}

/// The style of the bridge centred at `(cx, cy)` (lane 0, `k` 0).
///
/// Nearest settlement by distance from the centre to the ground it
/// occupies, ties broken on (hash, anchor), so the answer does not
/// depend on the order cells are swept in. A 3x3 of anchor cells
/// covers `STYLE_REACH` past the biggest town. Uncached; see `style`.
pub(crate) fn style_uncached(cx: i32, cy: i32, seed: u32) -> Style {
    use crate::world::{village_extent, village_in_cell, Biome, PV_CELL};
    let reach2 = (STYLE_REACH as i64) * (STYLE_REACH as i64);
    let mut best: Option<((i64, u32, i32, i32), Folk)> = None;
    // The home village has no wall and lives off its timber quay.
    let home = (-crate::world::HOME_HALF_W, crate::world::HOME_Y0, crate::world::HOME_HALF_W, 13);
    let d = box_d2(cx, cy, home);
    if d <= reach2 {
        best = Some(((d, 0, 0, 0), Folk::Carpentered));
    }
    let (gx, gy) = (cx.div_euclid(PV_CELL), cy.div_euclid(PV_CELL));
    for dy in -1..=1 {
        for dx in -1..=1 {
            let Some(v) = village_in_cell(gx + dx, gy + dy, seed) else { continue };
            let (ex, ey) = village_extent(v.kind, v.hash);
            let d = box_d2(cx, cy, (v.ax - ex, v.ay - ey, v.ax + ex, v.ay + ey));
            let key = (d, v.hash, v.ax, v.ay);
            if d > reach2 || best.is_some_and(|(b, _)| b <= key) {
                continue;
            }
            best = Some((key, folk_of(&v, seed)));
        }
    }
    // The climate where it stands, not the floodplain the river makes
    // round itself (which `biome_at` calls swamp wherever it is wet).
    let clime = match crate::world::biome_at_noise(cx, cy, seed) {
        Biome::Desert => Clime::Desert,
        Biome::Tundra => Clime::Tundra,
        Biome::Swamp => Clime::Swamp,
        _ => Clime::Temperate,
    };
    match best {
        Some(((_, _, ax, ay), folk)) => Style { folk, clime, from: Some((ax, ay)) },
        None => Style { folk: Folk::Neutral, clime, from: None },
    }
}

thread_local! {
    /// Recent answers by bridge centre: the renderer asks once per deck
    /// tile per frame, and a screen holds a handful of bridges.
    static STYLES: std::cell::RefCell<[Option<((i32, i32, u32), Style)>; 16]> = const { std::cell::RefCell::new([None; 16]) };
}

/// `style_uncached`, through a small per-thread cache.
pub(crate) fn style(cx: i32, cy: i32, seed: u32) -> Style {
    let key = (cx, cy, seed);
    let i = (super::h2(cx, cy, seed) & 15) as usize;
    if let Some(s) = STYLES.with(|c| c.borrow()[i].filter(|e| e.0 == key).map(|e| e.1)) {
        return s;
    }
    let s = style_uncached(cx, cy, seed);
    STYLES.with(|c| c.borrow_mut()[i] = Some((key, s)));
    s
}

/// Whose stone a masonry bridge is laid in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mason {
    /// Coursed rubble, the stone of a town's curtain.
    Rubble,
    /// Grey dressed ashlar, a castle town's.
    Ashlar,
    /// Brick spandrels between pale ashlar, the Roman way.
    Formal,
    /// Mud brick and sandstone.
    Sand,
}

/// What actually gets built: the folk and climate, read against the
/// river the bridge has to cross.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Model {
    /// Two trunks over a stream.
    Logs,
    /// The plain beam trestle nobody in particular built.
    Beam,
    /// Driven poles, split planks, a pole rail.
    Rustic,
    /// Sawn and braced; trussed when long.
    Carpentered,
    /// Boards laid along on piles; `true` is a swamp boardwalk.
    Piles(bool),
    /// Flat slabs on stone piers: masonry over a stream.
    Slab(Mason),
    /// Arched masonry.
    Arch(Mason),
}

/// The model for a bridge of hydro kind `kind` in style `s`. A log
/// kind is a stream a stride or two across: a stone town bridges it
/// with slabs, not an arch it has no height for.
pub(crate) fn model(kind: u8, s: Style) -> Model {
    let stream = kind == BRIDGE_LOG;
    let mason = |m: Mason| {
        let m = if s.clime == Clime::Desert { Mason::Sand } else { m };
        if stream {
            Model::Slab(m)
        } else {
            Model::Arch(m)
        }
    };
    match (s.folk, s.clime) {
        (Folk::Arch, _) => mason(Mason::Rubble),
        (Folk::Formal, _) => mason(Mason::Formal),
        (Folk::Grand, _) => mason(Mason::Ashlar),
        // People who live on stilts over their lake build on piles
        // whatever the country round it.
        (Folk::Piles, c) => Model::Piles(c == Clime::Swamp),
        // Where there is no timber to speak of, people lay stones.
        (_, Clime::Desert) => Model::Slab(Mason::Sand),
        (Folk::Neutral | Folk::Rustic, Clime::Swamp) => Model::Piles(true),
        (Folk::Neutral, _) if stream => Model::Logs,
        (Folk::Neutral, _) => Model::Beam,
        (Folk::Rustic, _) => Model::Rustic,
        (Folk::Carpentered, _) => Model::Carpentered,
    }
}

/// The centre a bridge tile belongs to: lane 0, `k` 0. The same name
/// `world::deck_key` gives a bridge.
pub(super) fn centre(h: &HTile, wx: i32, wy: i32) -> (i32, i32) {
    let (k, j) = (h.bk as i32, h.bj as i32);
    if h.bridge & BRIDGE_EW != 0 {
        (wx - k, wy - j)
    } else {
        (wx - j, wy - k)
    }
}

/// Height of a bridge's walking surface above `WATER`, `u` tiles along
/// its span from the centre. Timber and stone hump toward mid-span, the
/// longer the higher; logs sag a little under their own weight.
pub(super) fn rise(kind: u8, hl: u8, u: f32) -> f32 {
    let l = hl as f32 + 0.5;
    let q = (1.0 - (u / l) * (u / l)).max(0.0);
    match kind {
        BRIDGE_LOG => 0.56 - 0.05 * q,
        BRIDGE_TIMBER => DECK_RISE + (0.13 * hl as f32).min(0.7) * q,
        _ => DECK_RISE + (0.15 * hl as f32).min(1.05) * q,
    }
}

/// Deck height above the water at `(fx, fz)`, fractions of the tile.
/// A jetty, which carries no bridge, is flat at `DECK_RISE`.
pub(super) fn deck_rise(h: &HTile, fx: f32, fz: f32) -> f32 {
    let kind = h.bridge & BRIDGE_KIND;
    if kind == 0 {
        return DECK_RISE;
    }
    let a = if h.bridge & BRIDGE_EW != 0 { fx } else { fz };
    rise(kind, h.bhl, h.bk as f32 + a - 0.5)
}

/// Height to stand at `(fx, fz)` on a tile past the end of a deck, over
/// ground `g`: a ramp from the deck's lip to the ground, so stepping on or
/// off a span never pops. `nb(ex, ez)` is the deck tile on that side.
pub(super) fn off_end(fx: f32, fz: f32, g: f32, nb: impl Fn(i32, i32) -> Option<HTile>) -> f32 {
    for (ex, ez) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
        let Some(h) = nb(ex, ez) else { continue };
        let ew = h.bridge & BRIDGE_EW != 0;
        let along = if ew { ex } else { ez };
        // In line with the span, off the end it runs out of.
        if h.bridge & BRIDGE_END == 0 || along == 0 || (h.bhl != 0 && -along != (h.bk as i32).signum()) {
            continue;
        }
        let f = if ew { fx } else { fz };
        let d = if along > 0 { 1.0 - f } else { f };
        let a = if along > 0 { 0.0 } else { 1.0 };
        let lip = WATER + deck_rise(&h, a, a);
        // Stone runs onto its flagstones; timber and logs just meet the bank.
        let len = ramp_len(h.bridge & BRIDGE_KIND);
        return lip + (g - lip) * (d / len).min(1.0);
    }
    g
}

/// Masonry openings of a stone span, as (centre, half-width) in `u`,
/// west to east. A town's rubble bridge takes one arch, three on piers
/// when long; a castle town's goes to three sooner and five when long;
/// a Roman one is a row of equal arches.
fn openings(hl: u8, m: Mason) -> ([(f32, f32); 7], usize) {
    let e = hl as f32 - 1.3;
    let mut ops = [(0.0, 0.0); 7];
    let eq: [f32; 7] = [1.0; 7];
    let weights: &[f32] = match m {
        Mason::Rubble | Mason::Sand if hl < 6 => &[1.0],
        Mason::Rubble | Mason::Sand => &[0.75, 1.0, 0.75],
        Mason::Ashlar if hl < 4 => &[1.0],
        Mason::Ashlar if hl < 8 => &[0.8, 1.0, 0.8],
        Mason::Ashlar => &[0.6, 0.8, 1.0, 0.8, 0.6],
        Mason::Formal => {
            let n = ((((2.0 * e / 2.2) - 1.0) * 0.5).round() as usize * 2 + 1).clamp(1, 7);
            &eq[..n]
        }
    };
    let n = weights.len();
    let total: f32 = weights.iter().sum();
    let scale = (2.0 * e - (n - 1) as f32 * 2.0 * PIER) / (2.0 * total);
    let mut x = -e;
    for (i, w) in weights.iter().enumerate() {
        let w = w * scale;
        ops[i] = (x + w, w);
        x += 2.0 * w + 2.0 * PIER;
    }
    (ops, n)
}

/// Centres of the piers between a span's openings, in `u`.
fn piers(hl: u8, m: Mason) -> ([f32; 6], usize) {
    let (ops, n) = openings(hl, m);
    let mut out = [0.0; 6];
    for i in 0..n.saturating_sub(1) {
        out[i] = ops[i].0 + ops[i].1 + PIER;
    }
    (out, n.saturating_sub(1))
}

/// Half-thickness of a stone pier.
const PIER: f32 = 0.26;

/// A masonry bridge's materials: walling, the dressed stone of arch
/// rings and newels, coping, paving; course height and parapet.
struct Pal {
    wall: [f32; 3],
    vous: [f32; 3],
    cope: [f32; 3],
    flag: [f32; 3],
    course: f32,
    par: f32,
}

/// Each off the settlement it belongs to: a stone town's rubble is its
/// curtain's, a castle town's ashlar its curtain's grey, the Roman
/// one the town's brick (`brickc`) between its pale ashlar.
fn palette(m: Mason) -> Pal {
    match m {
        Mason::Rubble => Pal { wall: [0.50, 0.46, 0.40], vous: [0.72, 0.68, 0.60], cope: [0.56, 0.52, 0.45], flag: [0.42, 0.39, 0.34], course: 0.19, par: 0.30 },
        Mason::Ashlar => Pal { wall: [0.47, 0.465, 0.46], vous: [0.68, 0.67, 0.64], cope: [0.60, 0.59, 0.57], flag: [0.44, 0.43, 0.42], course: 0.25, par: 0.34 },
        Mason::Formal => Pal { wall: [0.52, 0.31, 0.25], vous: [0.72, 0.70, 0.64], cope: [0.62, 0.60, 0.55], flag: [0.47, 0.45, 0.41], course: 0.10, par: 0.24 },
        Mason::Sand => Pal { wall: [0.64, 0.50, 0.35], vous: [0.78, 0.67, 0.50], cope: [0.72, 0.61, 0.45], flag: [0.62, 0.54, 0.42], course: 0.15, par: 0.28 },
    }
}

/// How far the walking surface ramps from a deck's lip down onto the
/// bank. Shared by `off_end` (feet) and the paving drawn there.
fn ramp_len(kind: u8) -> f32 {
    if kind == BRIDGE_STONE {
        1.1
    } else {
        0.5
    }
}

/// One tile of bridge and everything needed to build it.
pub(super) struct Span<'a> {
    pub h: HTile,
    /// Local corner of the tile.
    pub x0: f32,
    pub z0: f32,
    pub wx: i32,
    pub wy: i32,
    pub cam: &'a Cam,
    pub shade: &'a dyn Fn(V3, [f32; 3], f32) -> [f32; 3],
    /// Live ground height at a local point.
    pub ground: &'a dyn Fn(f32, f32) -> f32,
    /// Hydrography of a tile offset (along, across) from this one.
    pub nb: &'a dyn Fn(i32, i32) -> HTile,
    pub occ: f32,
    /// How lit the torches look: 0 by day, 1 at night.
    pub lamp: f32,
    pub wave: f32,
    /// Who built it: `style` at its centre.
    pub style: Style,
}

impl Span<'_> {
    fn ew(&self) -> bool {
        self.h.bridge & BRIDGE_EW != 0
    }
    fn kind(&self) -> u8 {
        self.h.bridge & BRIDGE_KIND
    }
    fn model(&self) -> Model {
        model(self.kind(), self.style)
    }
    fn mason(&self) -> Mason {
        match self.model() {
            Model::Arch(m) | Model::Slab(m) => m,
            _ => Mason::Rubble,
        }
    }
    fn wide(&self) -> i32 {
        if self.kind() == BRIDGE_LOG {
            1
        } else {
            2
        }
    }
    fn k(&self) -> i32 {
        self.h.bk as i32
    }
    fn hl(&self) -> i32 {
        self.h.bhl as i32
    }
    fn u(&self, a: f32) -> f32 {
        self.k() as f32 + a - 0.5
    }
    fn yu(&self, u: f32) -> f32 {
        WATER + rise(self.kind(), self.h.bhl, u)
    }
    /// Deck top at `a`.
    fn y(&self, a: f32) -> f32 {
        self.yu(self.u(a))
    }
    fn xz(&self, a: f32, c: f32) -> (f32, f32) {
        if self.ew() {
            (self.x0 + a, self.z0 + c)
        } else {
            (self.x0 + c, self.z0 + a)
        }
    }
    fn p(&self, a: f32, c: f32, y: f32) -> (f32, f32, f32) {
        let (x, z) = self.xz(a, c);
        self.cam.project(V3::new(x, y, z))
    }
    /// World direction of `a`, `c` and up, mixed.
    fn n(&self, a: f32, c: f32, y: f32) -> V3 {
        if self.ew() {
            V3::new(a, y, c).norm()
        } else {
            V3::new(c, y, a).norm()
        }
    }
    /// The bridge's centre on lane 0: one key for every tile of it.
    fn key(&self) -> (i32, i32) {
        centre(&self.h, self.wx, self.wy)
    }
    fn r(&self, i: i32, salt: u32) -> f32 {
        let (kx, ky) = self.key();
        r01(kx.wrapping_mul(31).wrapping_add(i), ky.wrapping_mul(17).wrapping_sub(i), salt)
    }
    fn tint(&self, c: [f32; 3], i: i32, salt: u32, amt: f32) -> [f32; 3] {
        let (kx, ky) = self.key();
        jit(c, kx.wrapping_mul(31).wrapping_add(i), ky.wrapping_mul(17).wrapping_sub(i), salt, amt)
    }
    fn lit(&self, n: V3, c: [f32; 3]) -> [f32; 3] {
        (self.shade)(n, c, self.occ)
    }
    fn lo(&self) -> bool {
        self.h.bj == 0
    }
    fn hi(&self) -> bool {
        self.h.bj as i32 == self.wide() - 1
    }
    /// The edge (`a` = 0 or 1) a fallen span lies beyond, if any.
    fn stub(&self) -> Option<f32> {
        let gap = |s: i32| {
            let n = (self.nb)(s, 0);
            n.bridge & BRIDGE_GAP != 0 && n.bridge & BRIDGE_KIND == self.kind()
        };
        if gap(-1) {
            Some(0.0)
        } else if gap(1) {
            Some(1.0)
        } else {
            None
        }
    }

    // ---- primitives ----------------------------------------------------

    fn quad(&self, t: &mut Mesh, q: [(f32, f32, f32); 4], n: V3, c: [f32; 3]) {
        t.quad(q.map(|(a, cc, y)| self.p(a, cc, y)), self.lit(n, c));
    }

    /// Sloped top from `a0` to `a1`, `c0` to `c1`.
    #[allow(clippy::too_many_arguments)]
    fn top(&self, t: &mut Mesh, a0: f32, a1: f32, c0: f32, c1: f32, y0: f32, y1: f32, col: [f32; 3]) {
        let s = (y1 - y0) / (a1 - a0).max(1e-4);
        self.quad(t, [(a0, c0, y0), (a1, c0, y1), (a1, c1, y1), (a0, c1, y0)], self.n(-s, 0.0, 1.0), col);
    }

    /// Upright face in the plane of constant `c`, facing `sg`.
    #[allow(clippy::too_many_arguments)]
    fn side(&self, t: &mut Mesh, c: f32, sg: f32, a0: f32, a1: f32, t0: f32, t1: f32, b0: f32, b1: f32, col: [f32; 3]) {
        self.quad(t, [(a0, c, t0), (a1, c, t1), (a1, c, b1), (a0, c, b0)], self.n(0.0, sg, 0.0), col);
    }

    /// Upright face in the plane of constant `a`, facing `sg`.
    #[allow(clippy::too_many_arguments)]
    fn end(&self, t: &mut Mesh, a: f32, sg: f32, c0: f32, c1: f32, top: f32, bot: f32, col: [f32; 3]) {
        self.quad(t, [(a, c0, top), (a, c1, top), (a, c1, bot), (a, c0, bot)], self.n(sg, 0.0, 0.0), col);
    }

    /// A beam along the span: `b` and `h` are its bottom and top
    /// heights at each end.
    #[allow(clippy::too_many_arguments)]
    fn beam(&self, t: &mut Mesh, a0: f32, a1: f32, c0: f32, c1: f32, b: (f32, f32), h: (f32, f32), col: [f32; 3]) {
        self.top(t, a0, a1, c0, c1, h.0, h.1, col);
        let d = [col[0] * 0.8, col[1] * 0.8, col[2] * 0.8];
        self.side(t, c1, 1.0, a0, a1, h.0, h.1, b.0, b.1, d);
        self.side(t, c0, -1.0, a0, a1, h.0, h.1, b.0, b.1, d);
        self.end(t, a1, 1.0, c0, c1, h.1, b.1, d);
        self.end(t, a0, -1.0, c0, c1, h.0, b.0, d);
    }

    /// An upright square post.
    #[allow(clippy::too_many_arguments)]
    fn post(&self, t: &mut Mesh, a: f32, c: f32, r: f32, y0: f32, y1: f32, col: [f32; 3]) {
        let r = r.max(PX * 0.6);
        self.beam(t, a - r, a + r, c - r, c + r, (y0, y0), (y1, y1), col);
    }

    /// A flat strut between two points, `th` deep, facing `n`.
    #[allow(clippy::too_many_arguments)]
    fn strut(&self, t: &mut Mesh, p0: (f32, f32, f32), p1: (f32, f32, f32), th: f32, n: V3, col: [f32; 3]) {
        let h = th.max(PX) * 0.5;
        self.quad(
            t,
            [(p0.0, p0.1, p0.2 + h), (p1.0, p1.1, p1.2 + h), (p1.0, p1.1, p1.2 - h), (p0.0, p0.1, p0.2 - h)],
            n,
            col,
        );
    }

    /// A round timber along a path of (a, c, y) centres, as a six-sided
    /// prism. Its faces are lit as if it lay along the span, which is
    /// near enough for one that has fallen in.
    fn prism(&self, t: &mut Mesh, path: &dyn Fn(f32) -> (f32, f32, f32), n: i32, r: f32, col: [f32; 3]) {
        let ring = |s: f32| {
            let (a, c, y) = path(s);
            [0, 1, 2, 3, 4, 5].map(|i| {
                let th = (i as f32 + 0.5) * std::f32::consts::FRAC_PI_3;
                (a, c + th.cos() * r, y + th.sin() * r)
            })
        };
        let mut prev = ring(0.0);
        for k in 1..=n {
            let cur = ring(k as f32 / n as f32);
            for i in 0..6 {
                let i2 = (i + 1) % 6;
                let th = (i as f32 + 1.0) * std::f32::consts::FRAC_PI_3;
                let (nc, ny) = (th.cos(), th.sin());
                // Lit underside reads as a hole; keep the belly dark.
                let f = if ny < -0.1 { 0.55 } else { 1.0 };
                self.quad(t, [prev[i], cur[i], cur[i2], prev[i2]], self.n(0.0, nc, ny), [col[0] * f, col[1] * f, col[2] * f]);
            }
            prev = cur;
        }
    }

    /// The sawn or snapped end of a round timber.
    #[allow(clippy::too_many_arguments)]
    fn cap(&self, t: &mut Mesh, a: f32, c: f32, y: f32, r: f32, sg: f32, col: [f32; 3]) {
        let ctr = self.p(a, c, y);
        let rim: [(f32, f32, f32); 6] = [0, 1, 2, 3, 4, 5].map(|i| {
            let th = (i as f32 + 0.5) * std::f32::consts::FRAC_PI_3;
            self.p(a, c + th.cos() * r, y + th.sin() * r)
        });
        let lc = self.lit(self.n(sg, 0.0, 0.0), col);
        for i in 0..6 {
            t.tri(ctr, rim[i], rim[(i + 1) % 6], lc);
        }
    }

    /// A billboarded disc of light, as an octagon: a square halo reads
    /// as a lit box round the flame.
    #[allow(clippy::too_many_arguments)]
    fn glow(&self, t: &mut Mesh, a: f32, c: f32, y: f32, rad: f32, col: [f32; 3], alpha: f32) {
        let r = rad.max(PX);
        let (x, z) = self.xz(a, c);
        let p = |u: f32, v: f32| self.cam.project(V3::new(x + WRIGHT.x * u, y + v, z + WRIGHT.z * u));
        let ctr = p(0.0, 0.0);
        let rim: [(f32, f32, f32); 8] = [0, 1, 2, 3, 4, 5, 6, 7].map(|i| {
            let th = (i as f32 + 0.5) * std::f32::consts::FRAC_PI_4;
            p(th.cos() * r, th.sin() * r)
        });
        for i in 0..8 {
            // Strict on the spoke it shares with the last one, so no
            // pixel along it is blended twice.
            t.tri_blend(ctr, rim[i], rim[(i + 1) % 8], col, alpha, true);
        }
    }

    /// A torch burning at `(a, c, y)`, registered as a `Light` for the
    /// pool round it after dark. The flame's core is solid so it is
    /// never lost; the halo goes to `gl`.
    #[allow(clippy::too_many_arguments)]
    fn torch(&self, t: &mut Mesh, gl: &mut Mesh, a: f32, c: f32, y: f32) {
        let iron = [0.16, 0.15, 0.15];
        self.beam(t, a - 0.09, a + 0.09, c - 0.09, c + 0.09, (y - 0.06, y - 0.06), (y + 0.05, y + 0.05), iron);
        let (kx, ky) = self.key();
        let fl = (self.wave * 2.3 + r01(self.wx, self.wy, 0xB7C1) * 6.28 + (kx + ky) as f32).sin();
        let flick = 0.84 + 0.16 * fl;
        let fy = y + 0.15 + 0.015 * fl;
        let core = [1.0, 0.90, 0.55];
        {
            let (x, z) = self.xz(a, c);
            let r = 0.07f32.max(PX);
            let (bx, bz) = (WRIGHT.x * r, WRIGHT.z * r);
            let p = |x: f32, y: f32, z: f32| self.cam.project(V3::new(x, y, z));
            t.quad([p(x - bx, fy + r, z - bz), p(x + bx, fy + r, z + bz), p(x + bx, fy - r, z + bz), p(x - bx, fy - r, z - bz)], core);
        }
        // The light on the deck and the paving round the foot is
        // `relight`'s, off this.
        let (x, z) = self.xz(a, c);
        gl.light(Light::flame(V3::new(x, fy, z), [0.90, 0.50, 0.21], 3.4));
        self.glow(gl, a, c, fy + 0.03, 0.16, [1.0, 0.55, 0.16], (0.60 + 0.3 * self.lamp) * flick);
        self.glow(gl, a, c, fy, 0.08, core, 1.0);
    }

    /// A timber from `p0` to `p1` in any direction: round with six
    /// sides, square with four. `cap` closes the far end.
    #[allow(clippy::too_many_arguments)]
    fn rod(&self, t: &mut Mesh, p0: (f32, f32, f32), p1: (f32, f32, f32), r: f32, sides: usize, cap: bool, col: [f32; 3]) {
        let d = (p1.0 - p0.0, p1.1 - p0.1, p1.2 - p0.2);
        let l = (d.0 * d.0 + d.1 * d.1 + d.2 * d.2).sqrt().max(1e-5);
        let d = (d.0 / l, d.1 / l, d.2 / l);
        let cross = |a: (f32, f32, f32), b: (f32, f32, f32)| (a.1 * b.2 - a.2 * b.1, a.2 * b.0 - a.0 * b.2, a.0 * b.1 - a.1 * b.0);
        // Square to the rod, off whichever axis it is least along.
        let u = cross(d, if d.2.abs() < 0.8 { (0.0, 0.0, 1.0) } else { (1.0, 0.0, 0.0) });
        let ul = (u.0 * u.0 + u.1 * u.1 + u.2 * u.2).sqrt().max(1e-5);
        let u = (u.0 / ul, u.1 / ul, u.2 / ul);
        let v = cross(d, u);
        let r = r.max(PX * 0.5);
        let n = sides.clamp(3, 8);
        let step = std::f32::consts::TAU / n as f32;
        let off = |i: usize, th0: f32| {
            let th = (i as f32 + th0) * step;
            let (c, s) = (th.cos(), th.sin());
            (u.0 * c + v.0 * s, u.1 * c + v.1 * s, u.2 * c + v.2 * s)
        };
        let at = |p: (f32, f32, f32), o: (f32, f32, f32)| (p.0 + o.0 * r, p.1 + o.1 * r, p.2 + o.2 * r);
        let snow = self.cold();
        for i in 0..n {
            let (o0, o1, nm) = (off(i, 0.5), off(i + 1, 0.5), off(i + 1, 0.0));
            // A lit underside reads as a hole; keep the belly dark. Snow
            // lies on whatever faces the sky.
            let f = if nm.2 < -0.1 { 0.55 } else { 1.0 };
            let c = if snow && nm.2 > 0.6 { self.snowy(col) } else { [col[0] * f, col[1] * f, col[2] * f] };
            self.quad(t, [at(p0, o0), at(p1, o0), at(p1, o1), at(p0, o1)], self.n(nm.0, nm.1, nm.2), c);
        }
        if cap {
            let ctr = self.p(p1.0, p1.1, p1.2);
            let c = if snow && d.2 > 0.6 { self.snowy(col) } else { col };
            let lc = self.lit(self.n(d.0, d.1, d.2), [c[0] * 1.08, c[1] * 1.04, c[2] * 1.0]);
            for i in 0..n {
                let (a, b) = (at(p1, off(i, 0.5)), at(p1, off(i + 1, 0.5)));
                t.tri(ctr, self.p(a.0, a.1, a.2), self.p(b.0, b.1, b.2), lc);
            }
        }
    }

    /// In the tundra: snow lying on it.
    fn cold(&self) -> bool {
        self.style.clime == Clime::Tundra
    }
    /// A sky-facing colour with snow on it.
    fn snowy(&self, c: [f32; 3]) -> [f32; 3] {
        let s = [0.86, 0.88, 0.92];
        [c[0] * 0.2 + s[0] * 0.8, c[1] * 0.2 + s[1] * 0.8, c[2] * 0.2 + s[2] * 0.8]
    }
    fn is_end(&self) -> bool {
        self.h.bridge & BRIDGE_END != 0
    }
    /// Live ground at a span point.
    fn gnd(&self, a: f32, c: f32) -> f32 {
        let (x, z) = self.xz(a, c);
        (self.ground)(x, z)
    }
    /// How far a timber standing at `(a, c)` goes down: into the bed
    /// over water, to just under the ground on a bank.
    fn foot(&self, a: f32, c: f32) -> f32 {
        (self.gnd(a, c) - 0.08).max(WATER - 0.95)
    }

    // ---- models by who built them ----------------------------------------

    /// A hamlet's crossing: split planks pinned across round stringers,
    /// on bents of driven poles, with a pole handrail. Nothing is square
    /// and nothing quite lines up.
    fn rustic(&self, t: &mut Mesh) {
        let (k, hl) = (self.k(), self.hl());
        let (lo, hi) = (self.lo(), self.hi());
        let wide = self.wide() as f32;
        let stub = self.stub();
        let heavy = if self.cold() { 1.3 } else { 1.0 };
        // Grey, weathered split timber and the bark of the palisade.
        let split = self.tint([0.50, 0.42, 0.32], 0, 0xB401, 0.06);
        let bark = self.tint([0.42, 0.32, 0.21], 1, 0xB402, 0.06);
        let bj = self.h.bj as i32;
        // A wobble keyed on the span, not the tile, so a rail or a
        // stringer bends through the joint instead of kinking at it.
        let wob = |u: f32, i: i32| 0.035 * (u * 0.9 + self.r(i, 0xB403) * 6.28).sin();
        let (da0, da1) = match stub {
            Some(e) if e < 0.5 => (0.15, 1.0),
            Some(_) => (0.0, 0.85),
            None => (0.0, 1.0),
        };

        // Planks: four to a tile, each its own length, tilt and grey.
        const NP: i32 = 4;
        for p in 0..NP {
            // Butted: a crack under a pixel wide only speckles.
            let (a0, a1) = (p as f32 / NP as f32, (p + 1) as f32 / NP as f32);
            if a1 < da0 || a0 > da1 {
                continue;
            }
            let gi = (k * NP + p) * 2 + bj;
            let e0 = if lo { -0.12 + (self.r(gi, 0xB404) - 0.5) * 0.18 } else { 0.0 };
            let e1 = if hi { 1.12 + (self.r(gi, 0xB405) - 0.5) * 0.18 } else { 1.0 };
            let w = (self.r(gi, 0xB406) - 0.5) * 0.025;
            let c = self.tint(split, gi, 0xB407, 0.16);
            let c = if p % 2 == 0 { c } else { [c[0] * 0.80, c[1] * 0.80, c[2] * 0.80] };
            let (y0, y1) = (self.y(a0) + w, self.y(a1) - w * 0.5);
            self.top(t, a0, a1, e0, e1, y0, y1, c);
            let d = [c[0] * 0.7, c[1] * 0.7, c[2] * 0.7];
            if lo {
                self.side(t, e0, -1.0, a0, a1, y0, y1, y0 - 0.06, y1 - 0.06, d);
            }
            if hi {
                self.side(t, e1, 1.0, a0, a1, y0, y1, y0 - 0.06, y1 - 0.06, d);
            }
            // Snow lies where nobody treads: on the ragged plank ends.
            if self.cold() {
                let sn = self.snowy(c);
                if lo {
                    self.top(t, a0, a1, e0, e0 + 0.14, y0 + 0.005, y1 + 0.005, sn);
                }
                if hi {
                    self.top(t, a0, a1, e1 - 0.14, e1, y0 + 0.005, y1 + 0.005, sn);
                }
            }
        }
        // Dark under the planks, so the cracks between them read.
        let (cl, ch) = (if lo { -0.06 } else { 0.0 }, if hi { 1.06 } else { 1.0 });
        self.top(t, da0, da1, cl, ch, self.y(da0) - 0.05, self.y(da1) - 0.05, [bark[0] * 0.45, bark[1] * 0.45, bark[2] * 0.45]);

        // Round stringers under the plank ends and under the middle.
        let mut lines: Vec<(f32, i32)> = Vec::new();
        if lo {
            lines.push((0.06, 0));
        }
        if hi {
            lines.push((0.94, 1));
        }
        if lo && wide > 1.5 {
            lines.push((1.0, 2));
        }
        for &(c, i) in &lines {
            let r = 0.085 * heavy;
            let at = |a: f32| (a, c + wob(self.u(a), i) * 0.5, self.y(a) - 0.06 - r);
            self.rod(t, at(da0), at(da1), r, 6, false, self.tint(bark, i, 0xB408, 0.08));
        }

        // Bents of two or three poles driven into the bed, a cross pole
        // lashed under the stringers, one brace across.
        let bent = k.abs() < hl && (k % 2 == 0 || hl <= 3) && stub.is_none();
        if bent && lo {
            let yb = self.y(0.5) - 0.06 - 0.17 * heavy;
            let lean = |i: i32| (self.r(i + k * 5, 0xB409) - 0.5) * 0.16;
            let mut poles = vec![(-0.02, 0), (wide + 0.02, 1)];
            if wide > 1.5 {
                poles.push((1.0, 2));
            }
            for &(c, i) in &poles {
                let a = 0.5 + lean(i) * 0.4;
                let c0 = c + if c < 0.5 { -0.12 } else if c > wide - 0.5 { 0.12 } else { lean(i + 7) };
                self.rod(t, (a + lean(i), c0, self.foot(a, c0)), (0.5, c, yb + 0.10), 0.075 * heavy, 6, true, self.tint(bark, i + k * 3, 0xB40A, 0.10));
            }
            let cross = self.tint(bark, k, 0xB40B, 0.08);
            self.rod(t, (0.5, -0.20, yb - 0.04 + lean(3) * 0.2), (0.5, wide + 0.20, yb - 0.04 - lean(3) * 0.2), 0.07 * heavy, 6, true, cross);
            let lowy = WATER + 0.10;
            if yb - lowy > 0.3 {
                self.rod(t, (0.53, 0.0, yb - 0.10), (0.53, wide, lowy), 0.045, 6, true, cross);
            }
        }

        // A pole handrail on crooked posts. A footbridge of logs keeps
        // one, on the downstream side; a wider one has both.
        let rails = if wide < 1.5 { [false, hi] } else { [lo, hi] };
        for (on, c, sg) in [(rails[0], -0.04, -1.0), (rails[1], 1.04, 1.0)] {
            if !on {
                continue;
            }
            let i = if sg < 0.0 { 10 } else { 11 };
            let col = self.tint(bark, i, 0xB40C, 0.08);
            let top = |a: f32| {
                let u = self.u(a);
                (a, c + wob(u, i) * 0.6, self.y(a) + 0.52 + wob(u * 1.7, i + 1) * 0.6)
            };
            let mut posts = vec![0.5];
            if k == -hl {
                posts.push(0.15);
            }
            if k == hl {
                posts.push(0.85);
            }
            for &a in &posts {
                let tp = top(a);
                let foot = (a + (self.r(i + k, 0xB40D) - 0.5) * 0.10, c + sg * 0.04, self.y(a) - 0.25);
                self.rod(t, foot, (tp.0, tp.1, tp.2 + 0.07), 0.05 * heavy, 6, true, col);
            }
            let (r0, r1) = match stub {
                Some(e) if e < 0.5 => (0.5, 1.0),
                Some(_) => (0.0, 0.5),
                None => (if k == -hl { 0.15 } else { 0.0 }, if k == hl { 0.85 } else { 1.0 }),
            };
            self.rod(t, top(r0), top((r0 + r1) * 0.5), 0.038 * heavy, 6, false, col);
            self.rod(t, top((r0 + r1) * 0.5), top(r1), 0.038 * heavy, 6, false, col);
        }

        // Where it lands: a sill log bedded across the bank and a stake
        // either end of it.
        if self.is_end() && lo {
            let ae = if k < 0 { 0.10 } else { 0.90 };
            let ys = self.y(ae) - 0.14;
            self.rod(t, (ae, -0.25, ys), (ae, wide + 0.25, ys - 0.03), 0.10 * heavy, 6, true, self.tint(bark, k, 0xB40E, 0.08));
            for c in [-0.18, wide + 0.18] {
                self.rod(t, (ae + 0.08, c, self.foot(ae, c)), (ae + 0.08, c, ys + 0.12), 0.05, 6, true, bark);
            }
        }
    }

    /// A palisade town's bridge: sawn planks on squared stringers,
    /// braced bents with battered legs, a railed parapet with
    /// balusters, and on a long span a truss down each side.
    fn carpentered(&self, t: &mut Mesh) {
        let (k, hl) = (self.k(), self.hl());
        let (lo, hi) = (self.lo(), self.hi());
        let wide = self.wide() as f32;
        let stub = self.stub();
        let heavy = if self.cold() { 1.35 } else { 1.0 };
        // The plank the town's warehouses are clad in, and tarred frame.
        let board = self.tint([0.47, 0.33, 0.21], 0, 0xB501, 0.05);
        let frame = self.tint([0.27, 0.20, 0.14], 1, 0xB502, 0.05);
        let rail = self.tint([0.40, 0.28, 0.17], 2, 0xB503, 0.05);
        let truss = hl >= 4 && self.kind() != BRIDGE_LOG;
        let (da0, da1) = match stub {
            Some(e) if e < 0.5 => (0.12, 1.0),
            Some(_) => (0.0, 0.88),
            None => (0.0, 1.0),
        };
        let (cl, ch) = (if lo { -0.07 } else { 0.0 }, if hi { 1.07 } else { 1.0 });

        // Six boards to a tile, cut square and laid tight.
        const NP: i32 = 6;
        for p in 0..NP {
            let (a0, a1) = (p as f32 / NP as f32, (p + 1) as f32 / NP as f32);
            if a1 <= da0 + 0.01 || a0 >= da1 - 0.01 {
                continue;
            }
            let gi = (k * NP + p) * 2 + self.h.bj as i32;
            let c = self.tint(board, gi, 0xB504, 0.09);
            let c = if p % 2 == 0 { c } else { [c[0] * 0.88, c[1] * 0.88, c[2] * 0.88] };
            self.top(t, a0, a1, cl, ch, self.y(a0), self.y(a1), c);
        }
        let sp = |a: f32| self.y(a) - 0.035;
        self.top(t, da0, da1, cl + 0.02, ch - 0.02, sp(da0), sp(da1), [frame[0] * 0.7, frame[1] * 0.7, frame[2] * 0.7]);
        // Squared stringers, with a kerb board along the deck edge.
        for (on, c0, c1) in [(lo, -0.07, 0.07), (hi, 0.93, 1.07)] {
            if !on {
                continue;
            }
            self.beam(t, da0, da1, c0, c1, (self.y(da0) - 0.26, self.y(da1) - 0.26), (sp(da0), sp(da1)), frame);
            let (k0, k1) = if c0 < 0.0 { (c0, c0 + 0.10) } else { (c1 - 0.10, c1) };
            self.beam(t, da0, da1, k0, k1, (self.y(da0), self.y(da1)), (self.y(da0) + 0.07, self.y(da1) + 0.07), rail);
        }

        // The sides: a truss on a long span, a railing on a short one.
        for (on, c0, c1, sg) in [(lo, -0.07, 0.03, -1.0f32), (hi, 0.97, 1.07, 1.0)] {
            if !on {
                continue;
            }
            let cm = (c0 + c1) * 0.5;
            let (r0, r1): (f32, f32) = match stub {
                Some(e) if e < 0.5 => (0.5, 1.0),
                Some(_) => (0.0, 0.5),
                None => (if k == -hl { 0.12 } else { 0.0 }, if k == hl { 0.88 } else { 1.0 }),
            };
            let mut posts = vec![0.5];
            if k == -hl {
                posts.push(0.12);
            }
            if k == hl {
                posts.push(0.88);
            }
            if truss {
                // Verticals each tile, chords top and bottom, and the
                // diagonals of each panel falling toward mid-span.
                let th = 1.05;
                for &a in &posts {
                    let ht = if a == 0.5 { th + 0.06 } else { 0.64 };
                    self.post(t, a, cm, 0.055 * heavy, self.y(a) - 0.24, self.y(a) + ht, frame);
                }
                let (t0, t1) = (r0.max(if k == -hl { 0.5 } else { 0.0 }), r1.min(if k == hl { 0.5 } else { 1.0 }));
                if t1 > t0 {
                    self.beam(t, t0, t1, c0 - 0.01, c1 + 0.01, (self.y(t0) + th - 0.10, self.y(t1) + th - 0.10), (self.y(t0) + th, self.y(t1) + th), frame);
                }
                // End posts raked down from the top chord to the deck.
                if (k == -hl || k == hl) && stub.is_none() {
                    let (ae, at) = if k < 0 { (0.12, 0.5) } else { (0.88, 0.5) };
                    let (lo_a, hi_a, b, h) = if ae < at {
                        (ae, at, (self.y(ae) - 0.02, self.y(at) + th - 0.12), (self.y(ae) + 0.10, self.y(at) + th))
                    } else {
                        (at, ae, (self.y(at) + th - 0.12, self.y(ae) - 0.02), (self.y(at) + th, self.y(ae) + 0.10))
                    };
                    self.beam(t, lo_a, hi_a, c0, c1, b, h, frame);
                }
                // Each tile holds half of two panels: [0, 0.5] and [0.5, 1].
                for (h0, h1) in [(0.0f32, 0.5f32), (0.5, 1.0)] {
                    let (h0, h1) = (h0.max(r0), h1.min(r1));
                    if h1 - h0 < 0.2 || (k == -hl && h0 < 0.5) || (k == hl && h1 > 0.5) {
                        continue;
                    }
                    // The panel this half belongs to, and its outer post.
                    let pu = self.u((h0 + h1) * 0.5);
                    let ua = if h0 < 0.25 { self.u(0.0) - 0.5 } else { self.u(0.5) };
                    let ub = ua + 1.0;
                    let outer_a = if pu < 0.0 { ua } else { ub };
                    let lift = |u: f32| {
                        // 1 at the outer post's top, 0 at the inner foot.
                        let f = (u - ua) / (ub - ua);
                        if outer_a == ua {
                            1.0 - f
                        } else {
                            f
                        }
                    };
                    let yat = |a: f32| {
                        let f = lift(self.u(a));
                        self.y(a) + 0.04 + (th - 0.16) * f
                    };
                    self.beam(t, h0, h1, c0 + 0.01, c1 - 0.01, (yat(h0) - 0.07, yat(h1) - 0.07), (yat(h0) + 0.07, yat(h1) + 0.07), frame);
                }
                // A handrail along the inside of the truss.
                self.beam(t, r0, r1, c0 - sg * 0.03, c1 - sg * 0.03, (self.y(r0) + 0.48, self.y(r1) + 0.48), (self.y(r0) + 0.54, self.y(r1) + 0.54), rail);
            } else {
                for &a in &posts {
                    self.post(t, a, cm, 0.055 * heavy, self.y(a) - 0.24, self.y(a) + 0.64, frame);
                    // A cap on each post.
                    self.beam(t, a - 0.075, a + 0.075, cm - 0.075, cm + 0.075, (self.y(a) + 0.64, self.y(a) + 0.64), (self.y(a) + 0.69, self.y(a) + 0.69), rail);
                }
                for s in 0..2 {
                    let (a0, a1) = (r0 + (r1 - r0) * s as f32 * 0.5, r0 + (r1 - r0) * (s + 1) as f32 * 0.5);
                    self.beam(t, a0, a1, c0 - 0.01, c1 + 0.01, (self.y(a0) + 0.50, self.y(a1) + 0.50), (self.y(a0) + 0.60, self.y(a1) + 0.60), rail);
                    self.beam(t, a0, a1, c0 + 0.01, c1 - 0.01, (self.y(a0) + 0.12, self.y(a1) + 0.12), (self.y(a0) + 0.18, self.y(a1) + 0.18), rail);
                }
                // Balusters between the rails.
                for b in [0.25, 0.75] {
                    if b > r0 && b < r1 {
                        self.post(t, b, cm, 0.02, self.y(b) + 0.17, self.y(b) + 0.51, rail);
                    }
                }
            }
        }

        // Bents: battered legs, a cap, an X across and knee braces along.
        // A truss carries most of the load, so they stand further apart.
        let every = if truss { 4 } else { 2 };
        let bent = k % every == 0 && k.abs() < hl;
        if bent {
            let yb = self.y(0.5) - 0.26;
            let mut leg = |c_top: f32, c_foot: f32| {
                let foot = self.foot(0.5, c_foot);
                self.rod(t, (0.5, c_foot, foot), (0.5, c_top, yb - 0.10), 0.065 * heavy, 4, false, frame);
            };
            if lo {
                leg(0.06, -0.14);
                if wide > 1.5 {
                    leg(1.0, 1.0);
                }
            }
            if hi {
                leg(0.94, 1.14);
            }
            if lo {
                self.beam(t, 0.40, 0.60, -0.14, wide + 0.14, (yb - 0.12, yb - 0.12), (yb, yb), frame);
                let lowy = WATER + 0.06;
                let n = self.n(1.0, 0.0, 0.0);
                if yb - lowy > 0.35 {
                    self.strut(t, (0.58, -0.04, yb - 0.15), (0.58, wide + 0.04, lowy), 0.07, n, rail);
                    self.strut(t, (0.58, -0.04, lowy), (0.58, wide + 0.04, yb - 0.15), 0.07, n, rail);
                    self.strut(t, (0.42, -0.04, yb - 0.15), (0.42, wide + 0.04, lowy), 0.07, self.n(-1.0, 0.0, 0.0), rail);
                }
            }
            // Knee braces from each outer leg up to its stringer.
            for (on, c) in [(lo, -0.08), (hi, 1.08)] {
                if !on {
                    continue;
                }
                for d in [-1.0f32, 1.0] {
                    let (a0, a1) = if d < 0.0 { (0.12, 0.46) } else { (0.54, 0.88) };
                    let (b, h) = if d < 0.0 {
                        ((self.y(a0) - 0.30, yb - 0.40), (self.y(a0) - 0.22, yb - 0.32))
                    } else {
                        ((yb - 0.40, self.y(a1) - 0.30), (yb - 0.32, self.y(a1) - 0.22))
                    };
                    self.beam(t, a0, a1, c - 0.025, c + 0.025, b, h, rail);
                }
            }
            // Sway bracing along the outside to the next bent, unless the
            // span between has fallen.
            let whole = k + every < hl
                && (1..=every).all(|s| (self.nb)(s, 0).bridge & BRIDGE_GAP == 0)
                && stub.is_none();
            if whole && !truss {
                let far = 0.5 + every as f32;
                let yn = self.yu(self.u(far)) - 0.40;
                for (on, c, sg) in [(lo, -0.10, -1.0), (hi, 1.10, 1.0)] {
                    if on {
                        let n = self.n(0.0, sg, 0.0);
                        let lowy = WATER + 0.08;
                        self.strut(t, (0.5, c, yb - 0.30), (far, c, lowy), 0.07, n, rail);
                        self.strut(t, (0.5, c, lowy), (far, c, yn), 0.07, n, rail);
                    }
                }
            }
        }

        // The abutment: squared timbers cribbed up under the end.
        if self.is_end() {
            let yb = self.y(0.5) - 0.26;
            let mut y = WATER - 0.25;
            let mut n = 0;
            while y < yb - 0.02 {
                let y1 = (y + 0.14).min(yb);
                let c = self.tint(frame, k * 9 + n, 0xB505, 0.12);
                self.beam(t, 0.0, 1.0, cl - 0.04, ch + 0.04, (y, y), (y1, y1), c);
                y = y1 + 0.005;
                n += 1;
            }
        }
    }

    /// A lake village's bridge, built the way its piers are: boards laid
    /// along on paired piles, a rope strung between the taller ones. In
    /// a swamp the same thing goes up cheaper: a boardwalk, piles
    /// leaning, one pole rail.
    fn piles(&self, t: &mut Mesh, swamp: bool) {
        let (k, hl) = (self.k(), self.hl());
        let (lo, hi) = (self.lo(), self.hi());
        let wide = self.wide() as f32;
        let stub = self.stub();
        let heavy = if self.cold() { 1.3 } else { 1.0 };
        let board = if swamp { [0.42, 0.36, 0.27] } else { [0.46, 0.32, 0.19] };
        let pile = if swamp { [0.30, 0.27, 0.21] } else { [0.30, 0.22, 0.15] };
        let (da0, da1) = match stub {
            Some(e) if e < 0.5 => (0.15, 1.0),
            Some(_) => (0.0, 0.85),
            None => (0.0, 1.0),
        };
        let (cl, ch) = (if lo { -0.04 } else { 0.0 }, if hi { 1.04 } else { 1.0 });
        let sp = |a: f32| self.y(a) - 0.02;
        self.top(t, da0, da1, cl, ch, sp(da0), sp(da1), [board[0] * 0.5, board[1] * 0.48, board[2] * 0.46]);
        // Boards along the span, keyed on their line across the world
        // like the piers' are, so a board runs through a tile joint.
        const NB: i32 = 4;
        let (kx, ky) = self.key();
        for b in 0..NB {
            let (c0, c1) = (b as f32 / NB as f32, (b + 1) as f32 / NB as f32);
            let (c0, c1) = (if b == 0 { cl } else { c0 }, if b == NB - 1 { ch } else { c1 });
            let line = self.h.bj as i32 * NB + b;
            let c = jit(board, (kx + ky) * 7 + line, (self.u(0.5).floor() as i32).div_euclid(3) + if line % 2 == 0 { 0 } else { 1000 }, 0xB601, 0.16);
            self.top(t, da0, da1, c0, c1, self.y(da0), self.y(da1), c);
        }
        // Fascia along the outer edges.
        let fa = [board[0] * 0.62, board[1] * 0.62, board[2] * 0.62];
        if lo {
            self.side(t, cl, -1.0, da0, da1, self.y(da0), self.y(da1), self.y(da0) - 0.10, self.y(da1) - 0.10, fa);
        }
        if hi {
            self.side(t, ch, 1.0, da0, da1, self.y(da0), self.y(da1), self.y(da0) - 0.10, self.y(da1) - 0.10, fa);
        }

        // Piles: a pair across every tile, and a head beam over them.
        if stub.is_none() || k % 2 == 0 {
            let yh = self.y(0.5) - 0.10;
            let r = if swamp { 0.05 } else { 0.065 } * heavy;
            for c in [0.10, 0.90] {
                let i = (c * 10.0) as i32 + self.h.bj as i32 * 3 + k * 7;
                let lean = if swamp { (self.r(i, 0xB602) - 0.5) * 0.18 } else { 0.0 };
                let cc = self.tint(pile, i, 0xB603, 0.08);
                self.rod(t, (0.5 + lean, c + lean * 0.5, self.foot(0.5, c)), (0.5, c, yh), r, 6, false, cc);
                // Green slime where the water laps it.
                self.rod(t, (0.5 + lean * 0.9, c + lean * 0.45, WATER - 0.04), (0.5 + lean * 0.75, c + lean * 0.37, WATER + 0.10), r + 0.008, 6, false, [0.20, 0.27, 0.16]);
            }
            self.beam(t, 0.42, 0.58, -0.02, 1.02, (yh - 0.08, yh - 0.08), (yh, yh), [pile[0] * 1.1, pile[1] * 1.1, pile[2] * 1.1]);
        }

        // Rail: rope between taller piles every other tile, or in a
        // swamp a pole rail along one side.
        let rope = [0.55, 0.48, 0.34];
        for (on, c, sg) in [(lo && !swamp, -0.02, -1.0f32), (hi, 1.02, 1.0)] {
            if !on {
                continue;
            }
            let ht = if swamp { 0.46 } else { 0.58 };
            let posted = |kk: i32| kk.abs() == hl || (kk + hl) % 2 == 0;
            let mut posts = Vec::new();
            if posted(k) {
                posts.push(0.5);
            }
            for &a in &posts {
                let i = k * 3 + if sg < 0.0 { 1 } else { 2 };
                self.rod(t, (a, c, self.foot(a, c)), (a, c, self.y(a) + ht), 0.055 * heavy, 6, true, self.tint(pile, i, 0xB604, 0.08));
            }
            if stub.is_some() {
                continue;
            }
            if swamp {
                let (r0, r1) = (if k == -hl { 0.5 } else { 0.0 }, if k == hl { 0.5 } else { 1.0 });
                let at = |a: f32| (a, c, self.y(a) + ht - 0.06);
                self.rod(t, at(r0), at(r1), 0.032 * heavy, 6, false, self.tint(pile, k, 0xB605, 0.06));
            } else {
                // The rope hangs in a catenary from post to post: the
                // post at the middle of this tile or the last one.
                let u0 = if posted(k) { k as f32 } else { k as f32 - 1.0 };
                let sag = |u: f32| {
                    let f = (u - u0) / 2.0;
                    0.16 * 4.0 * f * (1.0 - f)
                };
                let (r0, r1) = (if k == -hl { 0.5 } else { 0.0 }, if k == hl { 0.5 } else { 1.0 });
                let n = 3;
                for s in 0..n {
                    let (a0, a1) = (r0 + (r1 - r0) * s as f32 / n as f32, r0 + (r1 - r0) * (s + 1) as f32 / n as f32);
                    let at = |a: f32| (a, c, self.y(a) + ht - 0.05 - sag(self.u(a)));
                    self.rod(t, at(a0), at(a1), 0.016, 4, false, rope);
                }
            }
        }
    }

    /// Flat stones laid pier to pier: what people who build in masonry
    /// put over a stream, and what anyone in the desert puts over a
    /// river. Mud-brick parapet in the desert, a kerb in a town.
    fn slab(&self, t: &mut Mesh, gl: &mut Mesh, m: Mason) {
        let (k, hl) = (self.k(), self.hl());
        let (lo, hi) = (self.lo(), self.hi());
        let wide = self.wide() as f32;
        let stub = self.stub();
        let pal = palette(m);
        let (cl, ch) = (if lo { -0.06 } else { 0.0 }, if hi { 1.06 } else { 1.0 });
        let (da0, da1) = match stub {
            Some(e) if e < 0.5 => (0.30, 1.0),
            Some(_) => (0.0, 0.70),
            None => (0.0, 1.0),
        };
        // One slab a tile, each set a hair differently.
        let gi = k * 2 + self.h.bj as i32;
        let w = (self.r(gi, 0xB701) - 0.5) * 0.02;
        let c = self.tint(pal.flag, gi, 0xB702, 0.10);
        let th = 0.16;
        let (y0, y1) = (self.y(da0) + w, self.y(da1) + w);
        // Butted end to end: a joint under a pixel wide only speckles,
        // so alternate slabs are shaded apart instead.
        let c = if k.rem_euclid(2) == 0 { c } else { [c[0] * 0.9, c[1] * 0.9, c[2] * 0.9] };
        self.top(t, da0, da1, cl, ch, y0, y1, c);
        let d = [c[0] * 0.78, c[1] * 0.78, c[2] * 0.78];
        if lo {
            self.side(t, cl, -1.0, da0, da1, y0, y1, y0 - th, y1 - th, d);
        }
        if hi {
            self.side(t, ch, 1.0, da0, da1, y0, y1, y0 - th, y1 - th, d);
        }
        if let Some(e) = stub {
            let a = if e < 0.5 { da0 } else { da1 };
            self.end(t, a, if e < 0.5 { -1.0 } else { 1.0 }, cl, ch, self.y(a) + w, self.y(a) + w - th, d);
        }

        // A pier of stacked stones under every joint but the banks'.
        if lo && k > -hl && stub.map_or(true, |e| e > 0.5) {
            let top = self.y(0.0) - th;
            let mut y = WATER - 0.55;
            let mut i = 0;
            while y < top - 0.01 {
                let hgt = (0.16 + 0.10 * self.r(k * 13 + i, 0xB703)).min(top - y);
                let inset = 0.02 * (i % 2) as f32;
                let c = self.tint(pal.wall, k * 13 + i, 0xB704, 0.12);
                let (ha, sa) = (0.20 + 0.04 * self.r(i + k, 0xB705), (self.r(i * 3 + k, 0xB706) - 0.5) * 0.05);
                self.beam(t, sa - ha + inset, sa + ha - inset, -0.10 + inset, wide + 0.10 - inset, (y, y), (y + hgt, y + hgt), c);
                y += hgt;
                i += 1;
            }
            // Cutwaters both ways: which way the stream runs is not
            // the masonry's business.
            let tip_y = WATER + 0.30;
            for (cf, sg) in [(-0.10, -1.0), (wide + 0.10, 1.0)] {
                let tip = cf + sg * 0.26;
                let c = self.tint(pal.wall, k * 5, 0xB707, 0.06);
                for (e, na) in [(-0.20, -1.0), (0.20, 1.0)] {
                    self.quad(t, [(e, cf, tip_y), (0.0, tip, tip_y), (0.0, tip, WATER - 0.55), (e, cf, WATER - 0.55)], self.n(na, sg, 0.0), c);
                }
                let cc = self.lit(self.n(0.0, sg, 1.0), [c[0] * 1.08, c[1] * 1.08, c[2] * 1.08]);
                t.tri(self.p(-0.20, cf, tip_y), self.p(0.0, tip, tip_y), self.p(0.0, cf, tip_y + 0.14), cc);
                t.tri(self.p(0.0, tip, tip_y), self.p(0.20, cf, tip_y), self.p(0.0, cf, tip_y + 0.14), cc);
            }
        }

        // Edges: a mud-brick parapet in the desert, kerbstones in town.
        for (on, c0, c1) in [(lo, -0.06, 0.10), (hi, 0.90, 1.06)] {
            if !on || stub.is_some() {
                continue;
            }
            let i = k + (c0 > 0.5) as i32 * 31;
            if m == Mason::Sand {
                // Mud brick, a paler render along the top.
                let ht = 0.32;
                let c = self.tint(pal.wall, i, 0xB708, 0.05);
                self.beam(t, 0.0, 1.0, c0, c1, (self.y(0.0) - 0.02, self.y(1.0) - 0.02), (self.y(0.0) + ht, self.y(1.0) + ht), c);
                let cap = self.cap_col(pal.cope);
                self.beam(t, 0.0, 1.0, c0 - 0.01, c1 + 0.01, (self.y(0.0) + ht, self.y(1.0) + ht), (self.y(0.0) + ht + 0.05, self.y(1.0) + ht + 0.05), cap);
            } else {
                let c = self.tint(pal.cope, i, 0xB708, 0.06);
                let c = if self.cold() { self.snowy(c) } else { c };
                self.beam(t, 0.02, 0.98, c0, c1, (self.y(0.02) - 0.02, self.y(0.98) - 0.02), (self.y(0.02) + 0.10, self.y(0.98) + 0.10), c);
            }
        }

        // Landing: a block bedded in the bank, and at a town's crossing
        // a marker stone each side.
        if self.is_end() {
            let ae = if k < 0 { 0.0 } else { 1.0 };
            let out = if k < 0 { -1.0 } else { 1.0 };
            if lo {
                let ya = self.y(ae) - th;
                let c = self.tint(pal.wall, k, 0xB709, 0.08);
                let (a0, a1) = if out < 0.0 { (-0.25, 0.25) } else { (0.75, 1.25) };
                self.beam(t, a0, a1, -0.12, wide + 0.12, (self.foot(ae, 0.5), self.foot(ae, 0.5)), (ya, ya), c);
            }
            if m != Mason::Sand {
                let an = if k < 0 { 0.18 } else { 0.82 };
                for (on, cn) in [(lo, -0.12), (hi, 1.12)] {
                    if on {
                        let y = self.y(an);
                        let c = self.tint(pal.vous, k + cn as i32, 0xB70A, 0.04);
                        self.post(t, an, cn, 0.09, y - 0.2, y + 0.36, c);
                        self.beam(t, an - 0.11, an + 0.11, cn - 0.11, cn + 0.11, (y + 0.36, y + 0.36), (y + 0.42, y + 0.42), self.cap_col(pal.cope));
                        if m == Mason::Ashlar {
                            self.torch(t, gl, an, cn, y + 0.47);
                        }
                    }
                }
            }
        }
    }

    fn cap_col(&self, c: [f32; 3]) -> [f32; 3] {
        if self.cold() {
            self.snowy(c)
        } else {
            [c[0] * 1.1, c[1] * 1.1, c[2] * 1.1]
        }
    }

    // ---- models --------------------------------------------------------

    /// `gl` takes the torchlight, which goes over the finished props.
    pub fn build(&self, t: &mut Mesh, gl: &mut Mesh) {
        let gap = self.h.bridge & BRIDGE_GAP != 0;
        match (self.model(), gap) {
            (Model::Logs, false) => self.logs(t),
            (Model::Logs, true) => self.logs_fallen(t),
            (Model::Beam, false) => self.timber(t),
            (Model::Rustic, false) => self.rustic(t),
            (Model::Carpentered, false) => self.carpentered(t),
            (Model::Piles(swamp), false) => self.piles(t, swamp),
            (Model::Slab(m), false) => self.slab(t, gl, m),
            (Model::Arch(_), false) => self.stone(t, gl),
            (Model::Arch(_) | Model::Slab(_), true) => self.stone_fallen(t),
            (_, true) => self.timber_fallen(t),
        }
    }

    /// One of a log bridge's two trunks: where it lies and how thick.
    fn trunk(&self, i: i32) -> (f32, impl Fn(f32) -> (f32, f32) + '_) {
        let r = 0.13 + 0.035 * self.r(i, 0xB101);
        let c0 = 0.30 + 0.40 * i as f32 + (self.r(i, 0xB102) - 0.5) * 0.06;
        let tilt = (self.r(i, 0xB103) - 0.5) * 0.025;
        let ph = self.r(i, 0xB104) * 6.28;
        let lift = (self.r(i, 0xB105) - 0.5) * 0.03;
        (r, move |u: f32| {
            (
                c0 + tilt * u + 0.022 * (u * 0.9 + ph).sin(),
                WATER + rise(BRIDGE_LOG, self.h.bhl, u) - r + lift + 0.012 * (u * 1.7 + ph).sin(),
            )
        })
    }

    fn bark(&self, i: i32) -> [f32; 3] {
        self.tint([0.33, 0.24, 0.15], i, 0xB106, 0.10)
    }

    fn logs(&self, t: &mut Mesh) {
        let (k, hl) = (self.k(), self.hl());
        let a0 = if k == -hl { -0.30 } else { 0.0 };
        let a1 = if k == hl { 1.30 } else { 1.0 };
        let wood = [0.66, 0.53, 0.36];
        for i in 0..2 {
            let (r, at) = self.trunk(i);
            let bark = self.bark(i);
            let path = |s: f32| {
                let a = a0 + (a1 - a0) * s;
                let (c, y) = at(self.u(a));
                (a, c, y)
            };
            self.prism(t, &path, 3, r, bark);
            for (a, sg, end) in [(a0, -1.0, k == -hl), (a1, 1.0, k == hl)] {
                if end {
                    let (c, y) = at(self.u(a));
                    self.cap(t, a, c, y, r, sg, wood);
                }
            }
            // A stub of a lopped branch, so a trunk is not a pipe.
            if self.r(i * 7 + k, 0xB107) < 0.25 {
                let a = 0.3 + 0.4 * self.r(i * 7 + k, 0xB108);
                let (c, y) = at(self.u(a));
                let sg = if i == 0 { -1.0 } else { 1.0 };
                self.strut(t, (a, c + sg * r * 0.8, y + r * 0.3), (a + 0.12, c + sg * (r + 0.16), y + r * 0.9), 0.05, self.n(0.0, sg, 0.4), bark);
            }
        }
    }

    /// Where a log bridge broke, each half hangs off its bank into the
    /// stream.
    fn logs_fallen(&self, t: &mut Mesh) {
        let g = self.hl() / 3;
        let g = g.max(1);
        let k = self.k();
        if k.abs() == g {
            // The stub is on the bank side of this tile.
            let ae = if k > 0 { 1.0 } else { 0.0 };
            let dir = if k > 0 { -1.0 } else { 1.0 };
            for i in 0..2 {
                let (r, at) = self.trunk(i);
                let (c0, y0) = at(self.u(ae));
                let reach = 0.75 + 0.2 * self.r(i + k, 0xB111);
                let drop = y0 - (WATER - 0.08);
                let path = |s: f32| (ae + dir * reach * s, c0 + 0.08 * s * (i as f32 - 0.5), y0 - drop * s * s);
                self.prism(t, &path, 3, r, self.bark(i));
                let (ea, ec, ey) = path(1.0);
                self.cap(t, ea, ec, ey, r * 0.9, dir, [0.74, 0.62, 0.44]);
            }
        } else if k == 0 {
            // The middle that went: one length caught in the stream.
            let r = 0.12;
            let bob = 0.015 * (self.wave * 1.3).sin();
            let sk = (self.r(3, 0xB112) - 0.5) * 0.5;
            let path = |s: f32| (0.15 + 0.7 * s, 0.35 + sk * s, WATER - 0.03 + bob);
            self.prism(t, &path, 2, r, self.bark(0));
            self.cap(t, 0.85, 0.35 + sk, WATER - 0.03 + bob, r, 1.0, [0.62, 0.50, 0.34]);
        }
    }

    fn timber(&self, t: &mut Mesh) {
        let (k, hl) = (self.k(), self.hl());
        let stub = self.stub();
        let end = self.h.bridge & BRIDGE_END != 0;
        let (lo, hi) = (self.lo(), self.hi());
        let wide = self.wide() as f32;
        let board = self.tint([0.50, 0.36, 0.22], 0, 0xB201, 0.08);
        let dark = [board[0] * 0.55, board[1] * 0.52, board[2] * 0.50];
        let post = [board[0] * 0.62, board[1] * 0.58, board[2] * 0.54];
        let cl = if lo { -0.07 } else { 0.0 };
        let ch = if hi { 1.07 } else { 1.0 };
        // What of the tile still has a deck: short of a fallen span by
        // however far the planks broke back.
        let (da0, da1) = match stub {
            Some(e) if e < 0.5 => (0.12, 1.0),
            Some(_) => (0.0, 0.88),
            None => (0.0, 1.0),
        };

        // Planks laid across the span, as a bridge is decked.
        const NP: i32 = 5;
        for p in 0..NP {
            // No gaps between boards: a gap under a pixel wide only
            // speckles. Alternate boards are shaded apart instead.
            let a0 = p as f32 / NP as f32;
            let a1 = (p + 1) as f32 / NP as f32;
            let (mut c0, mut c1) = (cl, ch);
            let gi = (k * NP + p) * 2 + self.h.bj as i32;
            if let Some(e) = stub {
                let d = if e > 0.5 { NP - 1 - p } else { p };
                let hs = self.r(gi, 0xB202);
                if d == 0 && hs < 0.75 {
                    continue;
                }
                if d <= 2 {
                    let cut = 0.30 + 0.45 * self.r(gi, 0xB203);
                    if hs < 0.5 {
                        c1 = cl + (ch - cl) * cut;
                    } else {
                        c0 = ch - (ch - cl) * cut;
                    }
                }
            }
            // A plank's own slant on the arch, and a hair of warp.
            let c = self.tint(board, gi, 0xB204, 0.12);
            let c = if p % 2 == 0 { c } else { [c[0] * 0.84, c[1] * 0.84, c[2] * 0.84] };
            let w = (self.r(gi, 0xB205) - 0.5) * 0.012;
            self.top(t, a0, a1, c0, c1, self.y(a0) + w, self.y(a1) + w, c);
        }
        // Soffit under the boards, so the gaps between them read dark
        // rather than as speckles of river.
        let sp = |a: f32| self.y(a) - 0.035;
        const NS: i32 = 4;
        for s in 0..NS {
            let a0 = da0 + (da1 - da0) * s as f32 / NS as f32;
            let a1 = da0 + (da1 - da0) * (s + 1) as f32 / NS as f32;
            self.top(t, a0, a1, cl + 0.02, ch - 0.02, sp(a0), sp(a1), dark);
            // Stringers along both outer edges, under the plank ends.
            for (on, c0, c1) in [(lo, -0.05, 0.07), (hi, 0.93, 1.05)] {
                if on {
                    self.beam(t, a0, a1, c0, c1, (self.y(a0) - 0.19, self.y(a1) - 0.19), (sp(a0), sp(a1)), post);
                }
            }
        }

        // Nobody's bridge is plain: one handrail on a post a tile, bents
        // of two posts and a cap with a single brace, nothing else.
        // Handrail: a post on every tile, a rail between.
        let rail = self.tint([0.34, 0.24, 0.15], 1, 0xB206, 0.06);
        let ra0 = if k == -hl { 0.12 } else { 0.0 };
        let ra1 = if k == hl { 0.88 } else { 1.0 };
        for (on, c0, c1) in [(lo, -0.06, 0.04), (hi, 0.96, 1.06)] {
            if !on {
                continue;
            }
            let cm = (c0 + c1) * 0.5;
            let mut posts = vec![0.5];
            if k == -hl {
                posts.push(0.12);
            }
            if k == hl {
                posts.push(0.88);
            }
            for &a in &posts {
                self.post(t, a, cm, 0.06, self.y(a) - 0.18, self.y(a) + 0.56, post);
            }
            // Rails run the tile, or only to the post on a broken stub,
            // with the rest of the rail hanging off it.
            let (r0, r1) = match stub {
                Some(e) if e < 0.5 => (0.5, ra1),
                Some(_) => (ra0, 0.5),
                None => (ra0, ra1),
            };
            for s in 0..2 {
                let (a0, a1) = (r0 + (r1 - r0) * s as f32 * 0.5, r0 + (r1 - r0) * (s + 1) as f32 * 0.5);
                self.beam(t, a0, a1, c0, c1, (self.y(a0) + 0.42, self.y(a1) + 0.42), (self.y(a0) + 0.53, self.y(a1) + 0.53), rail);
            }
            if let Some(e) = stub {
                let ye = self.y(e);
                let sg = if c0 < 0.0 { -1.0 } else { 1.0 };
                self.strut(t, (0.5, c1, self.y(0.5) + 0.47), (e, c1 + 0.03 * sg, ye + 0.02), 0.10, self.n(0.0, sg, 0.2), rail);
            }
        }

        // Trestle bents under every other tile: posts into the bed, a cap
        // beam, and an X of bracing across.
        let bent = k % 2 == 0 && k.abs() < hl;
        if bent {
            let yb = self.y(0.5) - 0.19;
            let bed = WATER - 0.95;
            for (on, c) in [(lo, 0.06), (hi, 0.94)] {
                if on {
                    self.post(t, 0.5, c, 0.065, bed, yb, post);
                }
            }
            if lo {
                let cw = wide - 0.06;
                self.beam(t, 0.42, 0.58, -0.06, wide + 0.06, (yb - 0.11, yb - 0.11), (yb, yb), post);
                let n = self.n(1.0, 0.0, 0.0);
                let lowy = WATER + 0.06;
                self.strut(t, (0.57, 0.06, yb - 0.14), (0.57, cw, lowy), 0.06, n, rail);
            }
        }

        // Where the deck lands, a timber crib holds the bank up under it.
        if end {
            let (a0, a1) = (0.0, 1.0);
            let yb = self.y(0.5) - 0.19;
            let mut y = WATER - 0.25;
            let mut n = 0;
            while y < yb - 0.02 {
                let y1 = (y + 0.16).min(yb);
                let c = self.tint([0.36, 0.27, 0.18], k * 9 + n, 0xB207, 0.10);
                self.beam(t, a0, a1, cl, ch, (y, y), (y1, y1), c);
                y = y1 + 0.005;
                n += 1;
            }
        }
    }

    /// A trestle whose middle went: snapped stringers and planks hang
    /// off each stub, a bent stands to its knees in the water, and what
    /// came off floats.
    fn timber_fallen(&self, t: &mut Mesh) {
        let g = (self.hl() / 3).max(1);
        let k = self.k();
        let (lo, hi) = (self.lo(), self.hi());
        let board = self.tint([0.50, 0.36, 0.22], 0, 0xB201, 0.08);
        let post = [board[0] * 0.62, board[1] * 0.58, board[2] * 0.54];
        if k.abs() == g {
            let ae = if k > 0 { 1.0 } else { 0.0 };
            let dir = if k > 0 { -1.0 } else { 1.0 };
            let ye = self.y(ae);
            for (on, c) in [(lo, 0.01), (hi, 0.99)] {
                if !on {
                    continue;
                }
                // A box, not a strut: hanging this steep, a flat strut
                // is edge-on and thins to a dotted line.
                let reach = 0.55 + 0.25 * self.r(k * 3 + self.h.bj as i32, 0xB211);
                let a1 = ae + dir * reach;
                let (lo_a, hi_a) = if dir > 0.0 { (ae, a1) } else { (a1, ae) };
                let (top_lo, top_hi) = if dir > 0.0 { (ye - 0.04, WATER + 0.02) } else { (WATER + 0.02, ye - 0.04) };
                self.beam(t, lo_a, hi_a, c - 0.06, c + 0.06, (top_lo - 0.15, top_hi - 0.15), (top_lo, top_hi), [post[0] * 1.1, post[1] * 1.1, post[2] * 1.1]);
            }
            // A plank or two dangling by a nail.
            for p in 0..2 {
                let gi = k * 11 + p * 3 + self.h.bj as i32;
                if self.r(gi, 0xB212) < 0.4 {
                    continue;
                }
                let c0 = 0.1 + 0.55 * self.r(gi, 0xB213);
                let len = 0.35 + 0.25 * self.r(gi, 0xB214);
                let c = self.tint(board, gi, 0xB204, 0.15);
                let (a1, y1) = (ae + dir * 0.18, ye - len);
                let s = (ye - y1) / 0.18;
                self.quad(t, [(ae, c0, ye), (ae, c0 + 0.2, ye), (a1, c0 + 0.2, y1), (a1, c0, y1)], self.n(dir * s, 0.0, 1.0), c);
            }
        }
        // The bent under the gap, snapped off above the water.
        if k % 2 == 0 {
            for (on, c) in [(lo, 0.06), (hi, 0.94)] {
                if !on {
                    continue;
                }
                let hgt = WATER + 0.18 + 0.25 * self.r(k * 5 + c as i32, 0xB215);
                self.post(t, 0.5, c, 0.065, WATER - 0.95, hgt, post);
                // Splintered top.
                let tip = self.p(0.5, c, hgt + 0.10);
                let a = self.p(0.435, c + 0.065, hgt);
                let b = self.p(0.565, c + 0.065, hgt);
                t.tri(a, b, tip, self.lit(self.n(0.0, 1.0, 0.5), [0.66, 0.52, 0.34]));
            }
        }
        if k == 0 || (k.abs() < g && self.r(k, 0xB216) < 0.5) {
            // Loose planks on the current.
            let bob = 0.012 * (self.wave * 1.1 + k as f32).sin();
            for p in 0..2 {
                let gi = k * 13 + p + self.h.bj as i32 * 5;
                let (ca, cc) = (0.2 + 0.5 * self.r(gi, 0xB217), 0.15 + 0.6 * self.r(gi, 0xB218));
                let th = self.r(gi, 0xB219) * 3.1;
                let (dx, dz) = (th.cos() * 0.32, th.sin() * 0.32);
                let (ox, oz) = (-th.sin() * 0.08, th.cos() * 0.08);
                let y = WATER + 0.02 + bob;
                let c = self.tint(board, gi, 0xB204, 0.15);
                self.quad(
                    t,
                    [
                        (ca - dx - ox, cc - dz - oz, y),
                        (ca + dx - ox, cc + dz - oz, y),
                        (ca + dx + ox, cc + dz + oz, y),
                        (ca - dx + ox, cc - dz + oz, y),
                    ],
                    self.n(0.0, 0.0, 1.0),
                    c,
                );
            }
        }
    }

    /// Underside of a stone span at `u`: the arch it is over, or `None`
    /// where the masonry runs down into the bed.
    fn soffit(&self, u: f32) -> Option<f32> {
        let mason = self.mason();
        let (ops, n) = openings(self.h.bhl, mason);
        for &(m, w) in &ops[..n] {
            let s = (u - m) / w;
            if s.abs() < 1.0 {
                // A Roman arch springs off an impost above the water and
                // rises less than half its span: flatter, more formal.
                let (spring, crown) = if mason == Mason::Formal {
                    let spring = WATER + 0.12;
                    (spring, (self.yu(m) - 0.40).min(spring + w * 0.62))
                } else {
                    (WATER - 0.06, (self.yu(m) - 0.44).min(WATER + w * 1.1))
                };
                return Some(spring + (crown - spring) * (1.0 - s * s).sqrt());
            }
        }
        None
    }

    /// Centre of the arch over `u`, or a long way off if none.
    fn crown_at(&self, u: f32) -> f32 {
        let (ops, n) = openings(self.h.bhl, self.mason());
        ops[..n].iter().find(|o| (u - o.0).abs() < o.1).map_or(1e3, |o| o.0)
    }

    fn stone(&self, t: &mut Mesh, gl: &mut Mesh) {
        let (k, hl) = (self.k(), self.hl());
        let stub = self.stub();
        let end = self.is_end();
        let (lo, hi) = (self.lo(), self.hi());
        let m = self.mason();
        let pal = palette(m);
        let par = pal.par;
        let wall = self.tint(pal.wall, 0, 0xB301, 0.05);
        let bed = WATER - 0.55;
        const NS: i32 = 6;
        let ch_ = pal.course;
        let sl = |s: i32| s as f32 / NS as f32;
        // Ragged end over a fallen span: masonry gives out a little
        // short of the tile edge, unevenly.
        let keep = |a: f32, c: f32| -> bool {
            match stub {
                Some(e) => {
                    let jag = 0.10 + 0.30 * self.r((c * 7.0) as i32 + k * 3, 0xB302);
                    (a - e).abs() > jag
                }
                None => true,
            }
        };
        // Blocks a course: rubble is small and random, ashlar long,
        // brick short and laid in a regular bond.
        let per = match m {
            Mason::Ashlar => 2.0,
            Mason::Formal => 5.0,
            _ => 3.0,
        };
        let var = match m {
            Mason::Rubble => 0.13,
            Mason::Sand => 0.09,
            Mason::Formal => 0.07,
            Mason::Ashlar => 0.05,
        };

        // The two outer faces: spandrel and parapet in coursed blocks,
        // the arch ring picked out in voussoirs.
        for (on, cf, sg) in [(lo, 0.0, -1.0), (hi, 1.0, 1.0)] {
            if !on {
                continue;
            }
            for s in 0..NS {
                let (a0, a1) = (sl(s), sl(s + 1));
                if !keep((a0 + a1) * 0.5, cf) {
                    continue;
                }
                let (u0, u1) = (self.u(a0), self.u(a1));
                let (b0, b1) = (self.soffit(u0).unwrap_or(bed), self.soffit(u1).unwrap_or(bed));
                let (t0, t1) = (self.y(a0) + par, self.y(a1) + par);
                let mut r = 0;
                loop {
                    let (ylo, yhi) = (bed + r as f32 * ch_, bed + (r + 1) as f32 * ch_);
                    if ylo > t0.max(t1) {
                        break;
                    }
                    let (lo0, lo1) = (ylo.max(b0), ylo.max(b1));
                    let (hi0, hi1) = (yhi.min(t0).max(lo0), yhi.min(t1).max(lo1));
                    if hi0 - lo0 > 0.004 || hi1 - lo1 > 0.004 {
                        let bi = ((self.u((a0 + a1) * 0.5) + 20.0) * per + (r % 2) as f32 * 0.5).floor() as i32;
                        let c = self.tint(wall, bi * 41 + r + (sg as i32) * 977, 0xB303, var);
                        self.side(t, cf, sg, a0, a1, hi0, hi1, lo0, lo1, c);
                    }
                    r += 1;
                }
                // Voussoirs, standing a hair proud of the face.
                if let (Some(i0), Some(i1)) = (self.soffit(u0), self.soffit(u1)) {
                    // Paler than the walling, so the curve reads even on
                    // the face out of the sun; the keystone taller still.
                    let v = self.tint(pal.vous, s + k * NS, 0xB304, 0.05);
                    let v = if s % 2 == 0 { v } else { [v[0] * 0.88, v[1] * 0.88, v[2] * 0.88] };
                    let c = cf + sg * 0.015;
                    let key = (self.u((a0 + a1) * 0.5) - self.crown_at(u0)).abs() < 0.5 / NS as f32 + 1e-3;
                    let th = if key { 0.34 } else { 0.21 };
                    self.side(t, c, sg, a0, a1, i0 + th, i1 + th, i0, i1, v);
                    // The vault's shade on the water under it.
                    let wy = WATER + 0.015;
                    t.quad_blend(
                        [(a0, 0.0, wy), (a1, 0.0, wy), (a1, 1.0, wy), (a0, 1.0, wy)].map(|(a, c, y)| self.p(a, c, y)),
                        [0.01, 0.02, 0.03],
                        0.55,
                    );
                }
                // String course at deck level.
                // Flush with the face: a projecting ledge is a sub-pixel
                // top and only speckles.
                let sc = [pal.cope[0] * 1.12, pal.cope[1] * 1.12, pal.cope[2] * 1.12];
                let c = cf + sg * 0.012;
                let (y0, y1) = (self.y(a0), self.y(a1));
                self.side(t, c, sg, a0, a1, y0 + 0.02, y1 + 0.02, y0 - 0.08, y1 - 0.08, sc);
            }
            // Parapet: the inner face and the coping over it.
            let cp = cf - sg * 0.16;
            let cope = self.tint(pal.cope, k, 0xB305, 0.05);
            let ctop = if self.cold() { self.snowy(cope) } else { cope };
            for s in 0..NS {
                let (a0, a1) = (sl(s), sl(s + 1));
                if !keep((a0 + a1) * 0.5, cp) {
                    continue;
                }
                let (y0, y1) = (self.y(a0), self.y(a1));
                let c = self.tint(wall, s + k * NS, 0xB306, 0.08);
                self.side(t, cp, -sg, a0, a1, y0 + par, y1 + par, y0, y1, c);
                let (ca, cb) = if sg > 0.0 { (cp - 0.02, cf + 0.03) } else { (cf - 0.03, cp + 0.02) };
                self.top(t, a0, a1, ca, cb, y0 + par + 0.05, y1 + par + 0.05, ctop);
                let co = if sg > 0.0 { cb } else { ca };
                self.side(t, co, sg, a0, a1, y0 + par + 0.05, y1 + par + 0.05, y0 + par - 0.01, y1 + par - 0.01, cope);
                let ci = if sg > 0.0 { ca } else { cb };
                self.side(t, ci, -sg, a0, a1, y0 + par + 0.05, y1 + par + 0.05, y0 + par - 0.01, y1 + par - 0.01, cope);
            }
            // Cutwaters on the piers; on a Roman bridge only up to the
            // impost the arches spring from.
            let (ps, np) = piers(self.h.bhl, m);
            for &pc in &ps[..np] {
                let ap = pc - k as f32 + 0.5;
                if !(0.0..1.0).contains(&ap) {
                    continue;
                }
                let tip = cf + sg * 0.36;
                let top = if m == Mason::Formal { WATER + 0.12 } else { WATER + 0.42 };
                let c = if m == Mason::Formal { self.tint(pal.vous, k * 5, 0xB307, 0.04) } else { self.tint(wall, k * 5, 0xB307, 0.06) };
                for (e, na) in [(ap - PIER, -1.0), (ap + PIER, 1.0)] {
                    self.quad(t, [(e, cf, top), (ap, tip, top), (ap, tip, bed), (e, cf, bed)], self.n(na, sg, 0.0), c);
                }
                let tc = self.p(ap, cf, top + 0.24);
                let a = self.p(ap - PIER, cf, top);
                let b = self.p(ap + PIER, cf, top);
                let tp = self.p(ap, tip, top);
                let cc = self.lit(self.n(0.0, sg, 1.0), [c[0] * 1.08, c[1] * 1.08, c[2] * 1.08]);
                t.tri(a, tp, tc, cc);
                t.tri(tp, b, tc, cc);
            }
        }

        // Paving between the parapets.
        let pc0 = if lo { 0.16 } else { 0.0 };
        let pc1 = if hi { 0.84 } else { 1.0 };
        for s in 0..3 {
            let (a0, a1) = (s as f32 / 3.0, (s + 1) as f32 / 3.0);
            for q in 0..2 {
                let (c0, c1) = (pc0 + (pc1 - pc0) * q as f32 * 0.5, pc0 + (pc1 - pc0) * (q + 1) as f32 * 0.5);
                if !keep((a0 + a1) * 0.5, (c0 + c1) * 0.5) {
                    continue;
                }
                let c = self.tint(pal.flag, (k * 3 + s) * 4 + q + self.h.bj as i32 * 2, 0xB308, 0.10);
                self.top(t, a0, a1, c0, c1, self.y(a0), self.y(a1), c);
            }
        }
        // A Roman bridge's kerbs: a dressed stone up along each parapet.
        if m == Mason::Formal {
            for (on, c0, c1) in [(lo, 0.16, 0.27), (hi, 0.73, 0.84)] {
                if on && stub.is_none() {
                    let c = self.tint(pal.vous, k, 0xB30D, 0.04);
                    self.beam(t, 0.0, 1.0, c0, c1, (self.y(0.0) - 0.02, self.y(1.0) - 0.02), (self.y(0.0) + 0.06, self.y(1.0) + 0.06), c);
                }
            }
        }
        // The broken face over the gap.
        if let Some(e) = stub {
            let sg = if e > 0.5 { 1.0 } else { -1.0 };
            for q in 0..4 {
                let (c0, c1) = (q as f32 * 0.25, (q + 1) as f32 * 0.25);
                let jag = 0.10 + 0.30 * self.r(((c0 + c1) * 3.5) as i32 + k * 3, 0xB302);
                let a = e - sg * jag;
                let bot = self.soffit(self.u(a)).unwrap_or(bed);
                let top = self.y(a) - 0.04 - 0.10 * self.r(q + k * 4, 0xB309);
                let c = self.tint(wall, q + k * 4, 0xB30A, 0.08);
                self.end(t, a, sg, c0, c1, top, bot, c);
                self.top(t, a - sg * 0.05, a, c0, c1, top, top, c);
            }
        }

        // The ends, by whose bridge it is.
        let newel = self.tint(pal.vous, 7, 0xB30B, 0.04);
        let newel = [newel[0] * 0.9, newel[1] * 0.9, newel[2] * 0.9];
        if end {
            // Paving first: light is blended without depth, so anything
            // drawn after a torch over its glow would put it out.
            self.approach(t, &pal);
            let an = if k < 0 { 0.20 } else { 0.80 };
            for (on, cn) in [(lo, 0.08), (hi, 0.92)] {
                if !on {
                    continue;
                }
                let y = self.y(an);
                match m {
                    // A castle town: a tall newel with a figure on it.
                    Mason::Ashlar => {
                        self.post(t, an, cn, 0.19, bed, y + 0.86, newel);
                        self.beam(t, an - 0.23, an + 0.23, cn - 0.23, cn + 0.23, (y + 0.86, y + 0.86), (y + 0.95, y + 0.95), self.cap_col(pal.cope));
                        self.statue(t, an, cn, y + 0.95);
                    }
                    // A Roman bridge: a squat dressed marker either side.
                    Mason::Formal => {
                        self.post(t, an, cn, 0.12, y - 0.1, y + 0.42, newel);
                        self.beam(t, an - 0.09, an + 0.09, cn - 0.09, cn + 0.09, (y + 0.42, y + 0.42), (y + 0.50, y + 0.50), self.cap_col(pal.cope));
                    }
                    // A plain pier with a pointed cap.
                    _ => {
                        self.post(t, an, cn, 0.17, bed, y + 0.70, newel);
                        self.beam(t, an - 0.20, an + 0.20, cn - 0.20, cn + 0.20, (y + 0.70, y + 0.70), (y + 0.78, y + 0.78), self.cap_col(pal.cope));
                        self.pyramid(t, an, cn, 0.17, y + 0.78, y + 0.98, self.cap_col(pal.cope));
                    }
                }
            }
            if m == Mason::Ashlar && k < 0 && lo && stub.is_none() {
                self.booth(t);
            }
        }
        // A castle town lights its bridge: lamps along both parapets. A
        // long rubble bridge keeps the one pair at mid-span.
        let lamps = m == Mason::Ashlar && !end && k % 3 == 0;
        let mid = m == Mason::Rubble && !end && k == 0 && hl >= 6;
        if (lamps || mid) && stub.is_none() {
            for (on, cn) in [(lo, 0.08), (hi, 0.92)] {
                if on {
                    let y = self.y(0.5) + par + 0.05;
                    self.post(t, 0.5, cn, 0.035, y, y + 0.52, [0.16, 0.15, 0.15]);
                    self.torch(t, gl, 0.5, cn, y + 0.56);
                }
            }
        }
        // And a lamp on each end newel, outboard of its figure.
        if m == Mason::Ashlar && end {
            let an = if k < 0 { 0.20 } else { 0.80 };
            for (on, cn) in [(lo, 0.08), (hi, 0.92)] {
                if on {
                    let y = self.y(an) + 0.95;
                    let co = cn + if cn < 0.5 { -0.16 } else { 0.16 };
                    self.post(t, an, co, 0.03, y, y + 0.30, [0.16, 0.15, 0.15]);
                    self.torch(t, gl, an, co, y + 0.34);
                }
            }
        }
    }

    /// A four-sided point on a pier.
    #[allow(clippy::too_many_arguments)]
    fn pyramid(&self, t: &mut Mesh, a: f32, c: f32, r: f32, y0: f32, y1: f32, col: [f32; 3]) {
        let apex = self.p(a, c, y1);
        let s = (y1 - y0) / r;
        for (p, q, n) in [
            ((a - r, c - r), (a + r, c - r), (0.0, -1.0)),
            ((a + r, c - r), (a + r, c + r), (1.0, 0.0)),
            ((a + r, c + r), (a - r, c + r), (0.0, 1.0)),
            ((a - r, c + r), (a - r, c - r), (-1.0, 0.0)),
        ] {
            let lc = self.lit(self.n(n.0 * s, n.1 * s, 1.0), col);
            t.tri(self.p(p.0, p.1, y0), self.p(q.0, q.1, y0), apex, lc);
        }
    }

    /// A robed figure on a newel cap at height `y`: plinth, body, head.
    fn statue(&self, t: &mut Mesh, a: f32, c: f32, y: f32) {
        let st = self.tint([0.70, 0.69, 0.65], 3, 0xB30E, 0.03);
        self.beam(t, a - 0.12, a + 0.12, c - 0.12, c + 0.12, (y, y), (y + 0.08, y + 0.08), [st[0] * 0.9, st[1] * 0.9, st[2] * 0.9]);
        // Robe narrowing to the shoulders.
        self.rod(t, (a, c, y + 0.08), (a, c, y + 0.40), 0.08, 6, false, st);
        self.beam(t, a - 0.07, a + 0.07, c - 0.10, c + 0.10, (y + 0.34, y + 0.34), (y + 0.42, y + 0.42), st);
        self.rod(t, (a, c, y + 0.42), (a, c, y + 0.53), 0.048, 6, true, st);
        // One arm raised, so it is a figure and not a bollard.
        self.rod(t, (a, c + 0.09, y + 0.38), (a + 0.03, c + 0.13, y + 0.60), 0.022, 4, true, st);
    }

    /// The toll keeper's booth, on the bank beside a castle town's
    /// bridge, if the bank there is dry and level enough to hold it.
    fn booth(&self, t: &mut Mesh) {
        let (a0, a1, c0, c1) = (-0.05, 0.65, -1.05, -0.40);
        let gs = [self.gnd(a0, c0), self.gnd(a1, c0), self.gnd(a0, c1), self.gnd(a1, c1)];
        let lo_g = gs.iter().copied().fold(f32::MAX, f32::min);
        let hi_g = gs.iter().copied().fold(f32::MIN, f32::max);
        if lo_g < WATER + 0.25 || hi_g - lo_g > 0.3 {
            return;
        }
        let pal = palette(Mason::Ashlar);
        let wall = self.tint(pal.wall, 11, 0xB30F, 0.04);
        let (g, eave) = (lo_g - 0.1, hi_g + 0.95);
        self.beam(t, a0, a1, c0, c1, (g, g), (eave, eave), wall);
        // A door toward the deck, and a window that is lit at night.
        let door = [0.20, 0.14, 0.10];
        self.side(t, c1 + 0.005, 1.0, 0.12, 0.40, hi_g + 0.62, hi_g + 0.62, hi_g, hi_g, door);
        let wc = if self.lamp > 0.3 { [0.95, 0.72, 0.38] } else { self.lit(self.n(1.0, 0.0, 0.0), [0.12, 0.12, 0.14]) };
        let wa = a1 + 0.005;
        t.quad([(wa, c0 + 0.22, hi_g + 0.70), (wa, c0 + 0.42, hi_g + 0.70), (wa, c0 + 0.42, hi_g + 0.45), (wa, c0 + 0.22, hi_g + 0.45)].map(|(a, c, y)| self.p(a, c, y)), wc);
        // Slate hip roof.
        let slate = self.tint([0.33, 0.34, 0.38], 12, 0xB310, 0.05);
        let slate = if self.cold() { self.snowy(slate) } else { slate };
        let o = 0.09;
        let (ra0, ra1, rc0, rc1) = (a0 - o, a1 + o, c0 - o, c1 + o);
        let apex = self.p((a0 + a1) * 0.5, (c0 + c1) * 0.5, eave + 0.48);
        for (p, q, n) in [
            ((ra0, rc0), (ra1, rc0), (0.0, -1.0)),
            ((ra1, rc0), (ra1, rc1), (1.0, 0.0)),
            ((ra1, rc1), (ra0, rc1), (0.0, 1.0)),
            ((ra0, rc1), (ra0, rc0), (-1.0, 0.0)),
        ] {
            let lc = self.lit(self.n(n.0, n.1, 0.9), slate);
            t.tri(self.p(p.0, p.1, eave - 0.03), self.p(q.0, q.1, eave - 0.03), apex, lc);
        }
    }

    /// Flagstones leading off the end of a masonry bridge, stepping down
    /// from the deck to the road. Where `hydro` paved an approach (a
    /// river-sized stone kind) they run out along it; otherwise only as
    /// far as the deck's own ramp.
    fn approach(&self, t: &mut Mesh, pal: &Pal) {
        let lip = [pal.flag[0] * 0.85, pal.flag[1] * 0.85, pal.flag[2] * 0.85];
        let k = self.k();
        let out = if k < 0 { -1.0 } else { 1.0 };
        let ae = if k < 0 { 0.0 } else { 1.0 };
        let ye = self.y(ae);
        let (lo, hi) = (self.lo(), self.hi());
        let paved = self.kind() == BRIDGE_STONE;
        let ramp = ramp_len(self.kind());
        let len: f32 = if paved { 2.4 } else { 0.8 };
        let rows: i32 = if paved { 6 } else { 2 };
        let lift = if paved { 0.19 } else { 0.04 };
        let y_at = |a: f32, c: f32| {
            let d = (a - ae) * out;
            // A slab's depth proud of the ground: the road under it is
            // gravelled, and the gravel stands up through anything less.
            let g = self.gnd(a, c) + lift;
            let rr = ((1.0 - d / ramp).max(0.0)) * (ye - g).max(0.0);
            g + rr
        };
        for r in 0..rows {
            let (d0, d1) = (len * r as f32 / rows as f32, len * (r + 1) as f32 / rows as f32);
            let (a0, a1) = (ae + out * d0, ae + out * (d1 - 0.03));
            // Flares outward as it leaves the bridge.
            let fl0 = d0 * 0.16;
            let fl1 = d1 * 0.16;
            let cols = if lo && hi { 3 } else { 2 };
            let (cl, ch) = (if lo { -0.05 } else { 0.0 }, if hi { 1.05 } else { 1.0 });
            for q in 0..cols {
                let off = if r % 2 == 0 { 0.0 } else { 0.5 / cols as f32 };
                let f0 = (q as f32 / cols as f32 + off).min(1.0);
                let f1 = ((q + 1) as f32 / cols as f32 + off - 0.02).min(1.0);
                if f1 <= f0 {
                    continue;
                }
                let cc = |f: f32, fl: f32| {
                    let c0 = cl - if lo { fl } else { 0.0 };
                    let c1 = ch + if hi { fl } else { 0.0 };
                    c0 + (c1 - c0) * f
                };
                let pts = [(a0, cc(f0, fl0)), (a1, cc(f0, fl1)), (a1, cc(f1, fl1)), (a0, cc(f1, fl0))];
                let c = self.tint(pal.flag, r * 7 + q + self.h.bj as i32 * 31 + k, 0xB30C, 0.10);
                let c = [c[0] * 1.1, c[1] * 1.1, c[2] * 1.1];
                self.quad(t, pts.map(|(a, c)| (a, c, y_at(a, c))), self.n(0.0, 0.0, 1.0), c);
            }
        }
        // The last slab's edge, where the paving meets the road.
        {
            let a = ae + out * (len - 0.03);
            let fl = len * 0.16;
            let (c0, c1) = (if lo { -0.05 - fl } else { 0.0 }, if hi { 1.05 + fl } else { 1.0 });
            let (y0, y1) = (y_at(a, c0), y_at(a, c1));
            self.quad(t, [(a, c0, y0), (a, c1, y1), (a, c1, y1 - 0.3), (a, c0, y0 - 0.3)], self.n(out, 0.0, 0.0), lip);
        }
        // Kerbs along the outer edges.
        let kerb = [pal.cope[0] * 0.8, pal.cope[1] * 0.8, pal.cope[2] * 0.8];
        let nk = if paved { 3 } else { 1 };
        for (on, sg) in [(lo, -1.0), (hi, 1.0)] {
            if !on {
                continue;
            }
            for r in 0..nk {
                let (d0, d1) = (len * r as f32 / nk as f32, len * (r + 1) as f32 / nk as f32 - 0.04);
                let (a0, a1) = (ae + out * d0, ae + out * d1);
                let base = if sg < 0.0 { -0.05 } else { 1.05 };
                let (c0, c1) = (base + sg * d0 * 0.16, base + sg * d1 * 0.16);
                let (y0, y1) = (y_at(a0, c0), y_at(a1, c1));
                let w = 0.15 * sg;
                self.quad(t, [(a0, c0, y0 + 0.07), (a1, c1, y1 + 0.07), (a1, c1 + w, y1 + 0.07), (a0, c0 + w, y0 + 0.07)], self.n(0.0, 0.0, 1.0), kerb);
                self.quad(t, [(a0, c0 + w, y0 + 0.07), (a1, c1 + w, y1 + 0.07), (a1, c1 + w, y1 - 0.30), (a0, c0 + w, y0 - 0.30)], self.n(0.0, sg, 0.0), [kerb[0] * 0.8, kerb[1] * 0.8, kerb[2] * 0.8]);
            }
        }
    }

    /// Masonry that came down: rubble heaped in the stream, and the
    /// stump of a pier if one stood here.
    fn stone_fallen(&self, t: &mut Mesh) {
        let k = self.k();
        let m = self.mason();
        let pal = palette(m);
        let n = 3 + (self.r(k * 3 + self.h.bj as i32, 0xB311) * 4.0) as i32;
        for i in 0..n {
            let gi = (k * 8 + i) * 2 + self.h.bj as i32;
            let (a, c) = (0.12 + 0.76 * self.r(gi, 0xB312), 0.12 + 0.76 * self.r(gi, 0xB313));
            let s = 0.10 + 0.13 * self.r(gi, 0xB314);
            let top = WATER + 0.02 + 0.28 * self.r(gi, 0xB315);
            let col = self.tint(pal.wall, gi, 0xB316, 0.10);
            self.beam(t, a - s, a + s, c - s * 0.8, c + s * 0.8, (WATER - 0.4, WATER - 0.4), (top, top + 0.04 * (i % 3) as f32), col);
        }
        if matches!(self.model(), Model::Slab(_)) {
            return;
        }
        let (ps, np) = piers(self.h.bhl, m);
        for &pc in &ps[..np] {
            let ap = pc - k as f32 + 0.5;
            if (0.0..1.0).contains(&ap) {
                let col = self.tint(pal.wall, k, 0xB317, 0.05);
                let h = WATER + 0.5 + 0.2 * self.r(k, 0xB318);
                self.beam(t, ap - PIER, ap + PIER, 0.0, 1.0, (WATER - 0.5, WATER - 0.5), (h, h - 0.15), col);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::{hydro_at, Tile, World};

    /// Walking a span from bank to bank, what the feet stand on never
    /// jumps: up the ramp, over the arch, down the far side. `stand` in
    /// the object pass is this, over the live ground.
    #[test]
    fn the_lift_is_continuous_along_a_crossing() {
        let w = World::new(0xDEAD_BEEF);
        let ground = |x: f32, z: f32| 0.6 + 0.04 * (x * 0.7).sin() + 0.04 * (z * 0.9).cos();
        let deck = |x: i32, y: i32| {
            let h = hydro_at(x, y, w.seed);
            (h.deck() && w.get_cached(x, y) == Tile::Dock).then_some(h)
        };
        let stand = |x: f32, z: f32| {
            let (tx, tz) = (x.floor() as i32, z.floor() as i32);
            let (fx, fz) = (x - tx as f32, z - tz as f32);
            match deck(tx, tz) {
                Some(h) => WATER + deck_rise(&h, fx, fz),
                None => off_end(fx, fz, ground(x, z), |ex, ez| deck(tx + ex, tz + ez)),
            }
        };
        let mut kinds = std::collections::HashSet::new();
        for y in -800..0 {
            for x in -500..500 {
                let h = hydro_at(x, y, w.seed);
                if !(h.deck() && h.bk == 0 && h.bj == 0) || !kinds.insert(h.bridge & BRIDGE_KIND) {
                    continue;
                }
                let ew = h.bridge & BRIDGE_EW != 0;
                let reach = h.bhl as f32 + 3.0;
                let (mut last, mut worst, mut top) = (None::<f32>, 0.0f32, 0.0f32);
                for i in 0..=(reach * 200.0) as i32 {
                    let s = -reach + i as f32 * 0.01;
                    let (px, pz) = if ew { (x as f32 + 0.5 + s, y as f32 + 0.5) } else { (x as f32 + 0.5, y as f32 + 0.5 + s) };
                    let v = stand(px, pz);
                    if let Some(l) = last {
                        worst = worst.max((v - l).abs());
                    }
                    top = top.max(v);
                    last = Some(v);
                }
                assert!(worst < 0.03, "kind {} at ({x}, {y}) jumps {worst:.3} in 0.01 tile", h.bridge & BRIDGE_KIND);
                assert!(top > 0.6, "never got onto the deck at ({x}, {y})");
            }
        }
        assert_eq!(kinds.len(), 3, "a bridge of each kind");
    }

    /// Every standing bridge on the default seed's middle map, as
    /// (centre, kind, half-length) with the centre read off its tiles.
    fn sample(seed: u32) -> Vec<(crate::hydro::BridgeSite, (i32, i32))> {
        crate::hydro::bridges_near(-1400, -1800, 1400, -10, seed)
            .into_iter()
            .filter(|b| !b.broken && hydro_at(b.x, b.y, seed).deck())
            .map(|b| {
                let h = hydro_at(b.x, b.y, seed);
                (b, centre(&h, b.x, b.y))
            })
            .collect()
    }

    /// Where each bridge is, what it looks like and whose it is, for
    /// rendering: `cargo test --release -- --ignored --nocapture list_bridge_styles`.
    #[test]
    #[ignore]
    fn list_bridge_styles() {
        let seed = std::env::var("FISHCLI_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(0xDEAD_BEEF);
        for (b, c) in sample(seed) {
            let s = style_uncached(c.0, c.1, seed);
            let what = s.from.map_or("-".to_string(), |(ax, ay)| {
                let v = (-1..=1)
                    .flat_map(|dy| (-1..=1).map(move |dx| (dx, dy)))
                    .find_map(|(dx, dy)| {
                        crate::world::village_in_cell(ax.div_euclid(crate::world::PV_CELL) + dx, ay.div_euclid(crate::world::PV_CELL) + dy, seed)
                            .filter(|v| (v.ax, v.ay) == (ax, ay))
                    });
                match v {
                    Some(v) => {
                        let (r, n) = roman_share(&v, seed);
                        format!("{:?} r{} at {ax},{ay} roman {r}/{n}", v.kind, crate::world::village_extent(v.kind, v.hash).0)
                    }
                    None => "home".to_string(),
                }
            });
            let kind = ["", "log", "timber", "stone"][b.kind as usize];
            println!(
                "BRIDGE {},{} {kind} {} hl={} {:?} {:?} from {what}",
                c.0,
                c.1,
                if b.ew { "ew" } else { "ns" },
                b.hl,
                s.folk,
                s.clime
            );
        }
    }

    /// The same bridge gets the same style however the world is swept:
    /// asked cold, asked again, asked in reverse after every other one.
    #[test]
    fn style_is_deterministic_and_order_independent() {
        let seed = 0xDEAD_BEEF;
        let bs = sample(seed);
        assert!(bs.len() > 10, "only {} bridges", bs.len());
        let fwd: Vec<Style> = bs.iter().map(|(_, c)| style(c.0, c.1, seed)).collect();
        let rev: Vec<Style> = bs.iter().rev().map(|(_, c)| style_uncached(c.0, c.1, seed)).collect();
        let rev: Vec<Style> = rev.into_iter().rev().collect();
        assert_eq!(fwd, rev);
        // Every tile of a bridge names the same centre, so they all
        // draw in one style.
        for (b, c) in &bs {
            for k in -b.hl..=b.hl {
                for j in 0..b.wide {
                    let (x, y) = if b.ew { (c.0 + k, c.1 + j) } else { (c.0 + j, c.1 + k) };
                    let h = hydro_at(x, y, seed);
                    if h.deck() {
                        assert_eq!(centre(&h, x, y), *c, "tile {x},{y} of bridge {c:?}");
                    }
                }
            }
        }
        // And the cache answers what the uncached lookup does under
        // another thread's history.
        let other = std::thread::spawn(move || bs.iter().rev().map(|(_, c)| style(c.0, c.1, seed)).collect::<Vec<_>>()).join().unwrap();
        assert_eq!(fwd, other.into_iter().rev().collect::<Vec<_>>());
    }

    /// The class comes off the nearest settlement and nothing else: a
    /// hamlet's bridge is never masonry however wide the river, a stone
    /// town's is always stone, and out in the country it is the plain
    /// timber one.
    #[test]
    fn style_follows_the_nearest_settlement() {
        use crate::world::{village_extent, village_in_cell, town_wall_tier, VillageKind, WallTier};
        let seed = 0xDEAD_BEEF;
        let (mut hamlet, mut stone, mut far) = (0, 0, 0);
        for (b, c) in sample(seed) {
            let s = style_uncached(c.0, c.1, seed);
            let masonry = matches!(model(b.kind, s), Model::Arch(_) | Model::Slab(_));
            let Some((ax, ay)) = s.from else {
                assert_eq!(s.folk, Folk::Neutral);
                assert!(!masonry || s.clime == Clime::Desert, "a lone bridge at {c:?} is {:?}", model(b.kind, s));
                far += 1;
                continue;
            };
            if (ax, ay) == (0, 0) {
                continue;
            }
            let v = (-1..=1)
                .flat_map(|dy| (-1..=1).map(move |dx| (dx, dy)))
                .find_map(|(dx, dy)| {
                    village_in_cell(ax.div_euclid(crate::world::PV_CELL) + dx, ay.div_euclid(crate::world::PV_CELL) + dy, seed).filter(|v| (v.ax, v.ay) == (ax, ay))
                })
                .expect("the settlement it names");
            // Nothing nearer than the one named.
            let (ex, ey) = village_extent(v.kind, v.hash);
            let d = box_d2(c.0, c.1, (ax - ex, ay - ey, ax + ex, ay + ey));
            assert!(d <= (STYLE_REACH * STYLE_REACH) as i64);
            match v.kind {
                VillageKind::Hamlet => {
                    hamlet += 1;
                    assert_eq!(s.folk, Folk::Rustic);
                    assert!(!matches!(model(b.kind, s), Model::Arch(_)), "hamlet bridge at {c:?} is an arch");
                }
                VillageKind::Town if town_wall_tier(v.hash) != WallTier::Palisade => {
                    stone += 1;
                    assert!(masonry, "stone town bridge at {c:?} is {:?}", model(b.kind, s));
                }
                VillageKind::Town => assert!(!masonry || s.clime == Clime::Desert),
                VillageKind::Floating => assert_eq!(s.folk, Folk::Piles),
            }
        }
        assert!(hamlet > 0 && stone > 0 && far > 0, "hamlet {hamlet}, stone {stone}, far {far}");
        // A wide river out in the country is still crossed in timber.
        for (b, c) in sample(seed) {
            let s = Style { folk: Folk::Neutral, clime: Clime::Temperate, from: None };
            assert!(!matches!(model(b.kind, s), Model::Arch(_) | Model::Slab(_)), "{c:?}");
        }
    }

    /// Choosing a style changes no gameplay: the deck cells and their
    /// heights are what `hydro` stamped, whatever the style.
    #[test]
    fn deck_cells_are_unchanged_by_style() {
        let seed = 0xDEAD_BEEF;
        let w = World::new(seed);
        let mut n = 0;
        for (b, c) in sample(seed).into_iter().take(40) {
            let wide = if b.kind == BRIDGE_LOG { 1 } else { 2 };
            for k in -b.hl - 1..=b.hl + 1 {
                for j in -1..=wide {
                    let (x, y) = if b.ew { (c.0 + k, c.1 + j) } else { (c.0 + j, c.1 + k) };
                    let on = k.abs() <= b.hl && (0..wide).contains(&j);
                    let h = hydro_at(x, y, seed);
                    if on {
                        assert!(h.deck() && w.get_cached(x, y) == Tile::Dock, "deck missing at {x},{y}");
                        let r = deck_rise(&h, 0.5, 0.5);
                        assert_eq!(r, rise(b.kind, b.hl as u8, k as f32), "deck height moved at {x},{y}");
                        n += 1;
                    } else {
                        assert!(!h.deck() || centre(&h, x, y) != c, "deck spilled to {x},{y}");
                    }
                }
            }
        }
        assert!(n > 100);
    }

    /// Triangles a whole bridge costs in each model, per hydro kind,
    /// built off a real bridge of that kind with the style forced.
    /// Printed for the log; a loose ceiling keeps it sane.
    #[test]
    fn triangle_counts_stay_sane() {
        use super::super::TILE_PX;
        let seed = 0xDEAD_BEEF;
        let scale = TILE_PX / super::super::RES_DIV as f32 / std::f32::consts::SQRT_2;
        let cam = Cam::new(400.0, 300.0, scale, V3::new(0.0, 0.0, 0.0));
        let shade = |_: V3, c: [f32; 3], _: f32| c;
        let ground = |_: f32, _: f32| 0.5;
        let bs = sample(seed);
        let folks = [Folk::Neutral, Folk::Rustic, Folk::Carpentered, Folk::Arch, Folk::Formal, Folk::Grand, Folk::Piles];
        let mut out = String::new();
        for kind in [BRIDGE_LOG, BRIDGE_TIMBER, BRIDGE_STONE] {
            let Some((b, c)) = bs.iter().find(|(b, _)| b.kind == kind).copied() else { continue };
            for folk in folks {
                for clime in [Clime::Temperate, Clime::Tundra, Clime::Desert] {
                    let style = Style { folk, clime, from: None };
                    let (mut m, mut gl) = (Mesh::default(), Mesh::default());
                    for k in -b.hl..=b.hl {
                        for j in 0..b.wide {
                            let (x, y) = if b.ew { (c.0 + k, c.1 + j) } else { (c.0 + j, c.1 + k) };
                            let h = hydro_at(x, y, seed);
                            let nb = |da: i32, dc: i32| {
                                let (ex, ez) = if b.ew { (da, dc) } else { (dc, da) };
                                hydro_at(x + ex, y + ez, seed)
                            };
                            let sp = Span { h, x0: 0.0, z0: 0.0, wx: x, wy: y, cam: &cam, shade: &shade, ground: &ground, nb: &nb, occ: 1.0, lamp: 1.0, wave: 0.0, style };
                            sp.build(&mut m, &mut gl);
                        }
                    }
                    let n = m.v.len() + gl.v.len();
                    out += &format!("{} hl{} {:?} {:?} {:?}: {n} tris\n", ["", "log", "timber", "stone"][kind as usize], b.hl, model(kind, style), folk, clime);
                    let tiles = ((2 * b.hl + 1) * b.wide) as usize;
                    assert!(n < tiles * 900, "{:?} over {kind}: {n} triangles", model(kind, style));
                }
            }
        }
        println!("{out}");
    }

    /// What a lookup costs, cold and through the cache. Printed, not
    /// asserted on beyond a loose ceiling: the numbers are for the log.
    #[test]
    fn style_lookup_is_cheap() {
        let seed = 0xDEAD_BEEF;
        let bs = sample(seed);
        // Warm the settlement caches the renderer would already have.
        for (_, c) in &bs {
            style_uncached(c.0, c.1, seed);
        }
        let t = std::time::Instant::now();
        let reps = 20;
        for _ in 0..reps {
            for (_, c) in &bs {
                std::hint::black_box(style_uncached(c.0, c.1, seed));
            }
        }
        let cold = t.elapsed().as_secs_f64() * 1e6 / (reps * bs.len()) as f64;
        let t = std::time::Instant::now();
        let n = 200_000;
        for i in 0..n {
            let (_, c) = bs[i % 4];
            std::hint::black_box(style(c.0, c.1, seed));
        }
        let hot = t.elapsed().as_secs_f64() * 1e9 / n as f64;
        println!("style lookup: uncached {cold:.2} us, cached {hot:.1} ns over {} bridges", bs.len());
        assert!(cold < 2000.0 && hot < 2000.0);
    }
}
