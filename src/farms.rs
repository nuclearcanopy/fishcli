//! Town farms: where each settlement's fields lie and how they are laid
//! out, the yard with the farm hut, and the town's crop store.
//!
//! Between steps 6 and 7 of the order at `world::village_roll`: a farm
//! reads the settlements, the water (lakes and river courses), the
//! mountains, mine heads, portals and wells, and the farms of the
//! neighbours that outrank it. Roads (step 7) treat a farm and its store
//! as walls and go round; trees and rocks (step 8) stand clear of it.
//! Nothing upstream reads a farm, so a farm is a pure function of its
//! settlement and the seed, whichever tile is asked about first.
//!
//! What grows and who works it, hour by hour, is `life`; who may take
//! from the store is `ledger`.

use crate::world::{self, Biome, Build, BuildKind, PVillage, Tile, VillageKind};
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, OnceLock};

pub mod ledger;
pub mod life;

/// The yard: hut, lean-to, pens, ricks. Fixed, mirrored east-west.
pub const YARD_W: i32 = 14;
pub const YARD_H: i32 = 11;
const YARD: [&str; YARD_H as usize] = [
    "..............",
    ".HHHHHL.FFFFF.",
    ".HHHHHL.FpppF.",
    ".HHHHH..FpppF.",
    ".HHHHHB.FpppF.",
    "........FFTFF.",
    ".M............",
    "...ttt.Y.FFFF.",
    ".K.ttt.Y.FcoF.",
    ".......R.FFFF.",
    "..............",
];
/// Clear ground left between a settlement's wall and its farm's fence.
const GAPS: [i32; 5] = [5, 9, 14, 20, 28];
/// No farm, track or store reaches farther than this from its anchor.
/// Under `PV_CELL`, so a sweep of the neighbouring cells finds them all.
pub const REACH: i32 = 112;

// Cell kinds inside the farm's rectangle.
const FENCE: u16 = 1;
const HEAD: u16 = 2;
const YARDC: u16 = 3;
const WALK: u16 = 4;
const HUT: u16 = 5;
const PEN: u16 = 6;
const RUN: u16 = 7;
const FIELD: u16 = 0x100;
const PROP: u16 = 0x200;

/// Things standing in the yard and the fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Prop {
    /// Open shed against the hut's side, the tool rack under it.
    LeanTo,
    /// Rain barrel off the hut's gutter: the watering cans are filled here.
    Butt,
    Manure,
    Hay,
    Cart,
    /// Water and feed trough set in the pen's fence.
    Trough,
    /// Hen house in the run.
    Coop,
    /// Drying rack for herbs, flax and onions.
    Rack,
    Scarecrow,
}

/// What a farm cell is, for the renderer and the farmer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cell {
    Fence,
    /// Grass headland between fields, and the open yard.
    Grass,
    /// Trodden yard path, the threshing floor, the gate.
    Walk,
    Hut,
    /// Inside the beasts' pen.
    Pen,
    /// Inside the hens' run.
    Run,
    /// A crop tile of field `n`.
    Field(u8),
    Prop(Prop),
}

/// One field: a rectangle under one crop, worked in rows.
#[derive(Clone, Debug)]
pub struct Field {
    pub rect: (i32, i32, i32, i32),
    /// Rows run east-west.
    pub along_x: bool,
    /// Days in one cycle of this field.
    pub len: u32,
    /// Phase of the cycle, days.
    pub off: u32,
    pub farmer: u8,
    /// Flooded rice paddy.
    pub paddy: bool,
    pub salt: u32,
    /// Every crop tile in the order it is worked: along a row, back down
    /// the next. The scarecrow's tile is not in it.
    pub order: Vec<(i32, i32)>,
}

impl Field {
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.rect.0 && x <= self.rect.2 && y >= self.rect.1 && y <= self.rect.3
    }
    /// Index of a tile in `order`.
    pub fn index_of(&self, x: i32, y: i32) -> Option<usize> {
        if !self.contains(x, y) {
            return None;
        }
        let (w, h) = (self.rect.2 - self.rect.0 + 1, self.rect.3 - self.rect.1 + 1);
        let (u, v) = (x - self.rect.0, y - self.rect.1);
        let (row, col, n) = if self.along_x { (v, u, w) } else { (u, v, h) };
        let k = (row * n + if row % 2 == 0 { col } else { n - 1 - col }) as usize;
        (k < self.order.len() && self.order[k] == (x, y)).then_some(k)
    }
    pub fn area(&self) -> usize {
        self.order.len()
    }
}

/// A settlement's farm.
pub struct Farm {
    /// The settlement's anchor: the name every caller agrees on.
    pub town: (i32, i32),
    pub vhash: u32,
    pub hamlet: bool,
    pub biome: Biome,
    pub climate: u8,
    /// Fence ring, inclusive.
    pub rect: (i32, i32, i32, i32),
    cells: Vec<u16>,
    pub fields: Vec<Field>,
    pub props: Vec<((i32, i32), Prop)>,
    pub hut: Build,
    pub store: Build,
    /// Track from the fence gate to the town gate, sorted.
    track: Vec<(i32, i32)>,
    /// The same, in walking order from the farm gate.
    pub track_path: Vec<(i32, i32)>,
    /// Gap in the fence.
    pub gate: (i32, i32),
    /// Where the farmer stands to do each yard chore.
    pub door_step: (i32, i32),
    pub rack_step: (i32, i32),
    pub butt_step: (i32, i32),
    pub trough_step: (i32, i32),
    pub bench: (i32, i32),
    pub cart_step: (i32, i32),
    pub manure_step: (i32, i32),
    pub thresh: (i32, i32),
    pub store_step: (i32, i32),
    /// The beasts' pen interior and the hens' run, inclusive.
    pub pen: (i32, i32, i32, i32),
    pub run: (i32, i32, i32, i32),
    pub farmers: u8,
    /// Everything the farm writes, inclusive.
    pub bbox: (i32, i32, i32, i32),
}

impl Farm {
    fn cell_raw(&self, x: i32, y: i32) -> u16 {
        let (x0, y0, x1, y1) = self.rect;
        if x < x0 || x > x1 || y < y0 || y > y1 {
            return 0;
        }
        self.cells[((y - y0) * (x1 - x0 + 1) + (x - x0)) as usize]
    }

    /// What the farm has at a cell inside its fence.
    pub fn cell(&self, x: i32, y: i32) -> Option<Cell> {
        let c = self.cell_raw(x, y);
        Some(match c {
            0 => return None,
            FENCE => Cell::Fence,
            HEAD | YARDC => Cell::Grass,
            WALK => Cell::Walk,
            HUT => Cell::Hut,
            PEN => Cell::Pen,
            RUN => Cell::Run,
            c if c & 0xFF00 == FIELD => Cell::Field((c & 0xFF) as u8),
            c if c & 0xFF00 == PROP => Cell::Prop(self.props[(c & 0xFF) as usize].1),
            _ => return None,
        })
    }

    pub fn on_track(&self, x: i32, y: i32) -> bool {
        self.track.binary_search(&(x, y)).is_ok()
    }

    /// The tile the farm writes, if any.
    pub fn tile(&self, x: i32, y: i32) -> Option<Tile> {
        let (bx0, by0, bx1, by1) = self.bbox;
        if x < bx0 || x > bx1 || y < by0 || y > by1 {
            return None;
        }
        if let Some(t) = world::build_tile(&self.store, x, y) {
            return Some(t);
        }
        if self.on_track(x, y) {
            return Some(Tile::Path);
        }
        Some(match self.cell(x, y)? {
            Cell::Fence => Tile::RoadFence,
            Cell::Grass => Tile::Grass,
            Cell::Walk => Tile::Path,
            Cell::Hut => world::build_tile(&self.hut, x, y).unwrap_or(Tile::Wall),
            Cell::Pen | Cell::Run | Cell::Field(_) => Tile::Field,
            Cell::Prop(_) => Tile::FarmProp,
        })
    }

    /// Ground the farmer walks on between jobs: headland, yard, track.
    /// Crops are walked only while being worked.
    pub fn walkway(&self, x: i32, y: i32) -> bool {
        if (x, y) == self.store_step || self.on_track(x, y) {
            return true;
        }
        matches!(self.cell_raw(x, y), HEAD | YARDC | WALK)
    }

    /// The field a tile belongs to.
    pub fn field_at(&self, x: i32, y: i32) -> Option<(usize, &Field)> {
        match self.cell(x, y)? {
            Cell::Field(i) => Some((i as usize, &self.fields[i as usize])),
            Cell::Prop(Prop::Scarecrow) => self.fields.iter().enumerate().find(|(_, f)| f.contains(x, y)),
            _ => None,
        }
    }

    pub fn name(&self) -> String {
        world::village_name(self.vhash)
    }

    /// Crop tiles, all fields.
    pub fn area(&self) -> usize {
        self.fields.iter().map(|f| f.area()).sum()
    }

    /// Does anything of this farm stand within `pad` of `(x, y)`?
    pub fn claims(&self, x: i32, y: i32, pad: i32) -> bool {
        let (bx0, by0, bx1, by1) = self.bbox;
        if x < bx0 - pad || x > bx1 + pad || y < by0 - pad || y > by1 + pad {
            return false;
        }
        let r = self.rect;
        if x >= r.0 - pad && x <= r.2 + pad && y >= r.1 - pad && y <= r.3 + pad {
            return true;
        }
        let s = &self.store;
        if x >= s.x0 - pad && x <= s.x1 + pad && y >= s.y0 - pad && y <= s.y1 + pad {
            return true;
        }
        self.track.iter().any(|&(tx, ty)| (tx - x).abs() <= pad && (ty - y).abs() <= pad)
    }

    /// Wall-like boxes a road goes round: the fenced farm and the store.
    pub fn boxes(&self) -> [(i32, i32, i32, i32); 2] {
        let s = &self.store;
        [self.rect, (s.x0, s.y0, s.x1, s.y1)]
    }
}

// ---- the ground ----------------------------------------------------------

/// Water, or ground that will be: sea, lake, river, bridge and its
/// approach.
fn wet(x: i32, y: i32, seed: u32) -> bool {
    if y >= 2 || world::cached_water_body_at(x, y, seed) {
        return true;
    }
    let h = world::hydro_at(x, y, seed);
    h.water() || h.deck() || h.approach()
}

/// Something else is here or wants to be: a settlement, a mountain, a
/// mine head, a portal, a well, the home village.
fn taken(x: i32, y: i32, pad: i32, seed: u32) -> bool {
    x.abs() <= world::HOME_HALF_W + 12 && y >= world::HOME_Y0 - 12
        || world::in_settlement(x, y, pad, seed)
        || world::mountain_at(x, y, seed).is_some()
        || world::mine_entrance_tile_at(x, y, seed).is_some()
        || world::dim_portal_for(x, y, seed).is_some()
        || world::portal_frame_at(x, y, seed).is_some()
        || world::well_at(x, y, seed)
}

/// The lake villages near a point, which make their own water and are
/// not in `in_settlement`.
fn floating_near(x0: i32, y0: i32, x1: i32, y1: i32, seed: u32) -> bool {
    world::villages_in_rect(x0, y0, x1, y1, seed).iter().any(|v| {
        if v.kind != VillageKind::Floating {
            return false;
        }
        let (e, _) = world::village_extent(v.kind, v.hash);
        let e = e + 8;
        v.ax + e >= x0 && v.ax - e <= x1 && v.ay + e >= y0 && v.ay - e <= y1
    })
}

// ---- planning ------------------------------------------------------------

fn ring_of(v: &PVillage) -> i32 {
    let (rx, ry) = world::village_extent(v.kind, v.hash);
    rx.max(ry)
}

/// Inside the wedge a road keeps out of each gate: the straight apron,
/// then a stub that may turn by a quarter either way (`roads::stub_road`).
fn in_lane(v: &PVillage, x: i32, y: i32) -> bool {
    let e = match v.kind {
        VillageKind::Hamlet => world::HAMLET_RING,
        _ => world::town_half_extents(v.hash).0,
    };
    let (dx, dy) = (x - v.ax, y - v.ay);
    let lane = |along: i32, lat: i32| {
        let d = along - e - 1;
        (0..=15).contains(&d) && lat.abs() as f32 <= 2.5 + d.min(12) as f32 * 0.5
    };
    lane(-dy, dx) || lane(dy, dx) || lane(-dx, dy) || lane(dx, dy)
}

/// First cells past the clear ground before each gate, three across:
/// `in_settlement` with no pad reaches one cell past the wall.
fn gate_cells(v: &PVillage) -> Vec<(i32, i32)> {
    let (rx, ry) = world::village_extent(v.kind, v.hash);
    let (gx, gy) = (rx + 2, ry + 2);
    let mut out = Vec::new();
    for k in -1..=1 {
        out.push((v.ax + k, v.ay - gy));
        out.push((v.ax + k, v.ay + gy));
        out.push((v.ax - gx, v.ay + k));
        out.push((v.ax + gx, v.ay + k));
    }
    out
}

/// Settlements within reach whose farms outrank this one's: theirs are
/// placed first and this one keeps clear of them. The comparison is on
/// the raw settlement, never on a farm, so it cannot recurse in a loop.
fn rivals(v: &PVillage, seed: u32) -> Vec<Arc<Farm>> {
    let (cx, cy) = (v.ax.div_euclid(world::PV_CELL), v.ay.div_euclid(world::PV_CELL));
    let mut out = Vec::new();
    for dcy in -2..=2 {
        for dcx in -2..=2 {
            let Some(o) = world::village_in_cell(cx + dcx, cy + dcy, seed) else { continue };
            if o.kind == VillageKind::Floating || world::settlement_key(&o) <= world::settlement_key(v) {
                continue;
            }
            if (o.ax - v.ax).abs() > 2 * REACH || (o.ay - v.ay).abs() > 2 * REACH {
                continue;
            }
            if let Some(f) = farm_of(&o, seed) {
                out.push(f);
            }
        }
    }
    out
}

/// Split `lo..=hi` into runs of about `want` cells with a one-cell gap
/// between them.
fn split(lo: i32, hi: i32, want: i32) -> Vec<(i32, i32)> {
    let len = hi - lo + 1;
    if len < 4 {
        return Vec::new();
    }
    let n = (((len + 1) as f32 / (want + 1) as f32).round() as i32).max(1);
    let total = len - (n - 1);
    let (base, rem) = (total / n, total % n);
    let mut out = Vec::new();
    let mut a = lo;
    for k in 0..n {
        let w = base + i32::from(k < rem);
        out.push((a, a + w - 1));
        a += w + 1;
    }
    out
}

/// Farm size for a settlement: `(long, short)` sides of the fence.
fn farm_size(v: &PVillage, biome: Biome) -> (i32, i32) {
    let base = match v.kind {
        VillageKind::Hamlet => (34, 24),
        _ => match ring_of(v) {
            0..=14 => (44, 28),
            15..=17 => (50, 32),
            18..=23 => (56, 36),
            24..=26 => (62, 40),
            _ => (70, 44),
        },
    };
    // Hard country feeds fewer fields.
    let k = if matches!(biome, Biome::Desert | Biome::Tundra) { 0.9 } else { 1.0 };
    ((base.0 as f32 * k) as i32, (base.1 as f32 * k) as i32)
}

/// Plan `v`'s farm, or decide it has none.
fn plan(v: &PVillage, seed: u32) -> Option<Farm> {
    if v.kind == VillageKind::Floating {
        return None;
    }
    let _sp = crate::spike::scope("farm plan", 2.0).what(|| format!("({}, {})", v.ax, v.ay));
    let biome = world::cached_biome_at(v.ax, v.ay, seed);
    let rivals = rivals(v, seed);
    let ring = ring_of(v);
    let (long, short) = farm_size(v, biome);
    let rot = (v.hash >> 3) % 4;
    let hflip = (v.hash >> 5) & 1 == 1;
    for k in [1.0f32, 0.85, 0.72] {
        let (lw, sw) = (((long as f32 * k) as i32).max(YARD_W + 12), ((short as f32 * k) as i32).max(YARD_H + 10));
        for g in GAPS {
            for si in 0..4 {
                let side = (si + rot) % 4;
                for swap in [false, true] {
                    let (along, depth) = if swap { (sw, lw) } else { (lw, sw) };
                    for hi in 0..2 {
                        let half = if (hi == 0) ^ hflip { 1 } else { -1 };
                        for shift in [4, 8, ring / 2 + 4] {
                            let r = candidate(v, side, half, shift, g, along, depth);
                            if let Some(f) = try_site(v, seed, biome, r, &rivals) {
                                return Some(f);
                            }
                        }
                    }
                }
            }
        }
    }
    None
}

/// A fence rectangle on `side` (0 north, 1 east, 2 south, 3 west) of the
/// settlement, `g` out from the wall, its `along` side beside the wall
/// and off the gate's axis by three cells plus `shift`.
#[allow(clippy::too_many_arguments)]
fn candidate(v: &PVillage, side: u32, half: i32, shift: i32, g: i32, along: i32, depth: i32) -> (i32, i32, i32, i32) {
    let (rx, ry) = world::village_extent(v.kind, v.hash);
    let ring = if side % 2 == 0 { ry } else { rx };
    let off = 3 + shift;
    let span = |c: i32| if half > 0 { (c + off, c + off + along - 1) } else { (c - off - along + 1, c - off) };
    match side {
        0 => {
            let (x0, x1) = span(v.ax);
            (x0, v.ay - ring - g - depth + 1, x1, v.ay - ring - g)
        }
        1 => {
            let (y0, y1) = span(v.ay);
            (v.ax + ring + g, y0, v.ax + ring + g + depth - 1, y1)
        }
        2 => {
            let (x0, x1) = span(v.ax);
            (x0, v.ay + ring + g, x1, v.ay + ring + g + depth - 1)
        }
        _ => {
            let (y0, y1) = span(v.ay);
            (v.ax - ring - g - depth + 1, y0, v.ax - ring - g, y1)
        }
    }
}

fn try_site(v: &PVillage, seed: u32, biome: Biome, r: (i32, i32, i32, i32), rivals: &[Arc<Farm>]) -> Option<Farm> {
    let (x0, y0, x1, y1) = r;
    if y1 > -2 || (x0 - v.ax).abs().max((x1 - v.ax).abs()) > REACH - 4 || (y0 - v.ay).abs().max((y1 - v.ay).abs()) > REACH - 4 {
        return None;
    }
    let clash = |x: i32, y: i32| rivals.iter().any(|f| f.claims(x, y, 2));
    // Corners and the middle first, then a coarse grid, then all of it:
    // most rejected sites fail on the first few cells.
    let bad = |x: i32, y: i32| wet(x, y, seed) || in_lane(v, x, y) || taken(x, y, 3, seed) || clash(x, y);
    for (x, y) in [(x0, y0), (x1, y0), (x0, y1), (x1, y1), ((x0 + x1) / 2, (y0 + y1) / 2)] {
        if bad(x, y) {
            return None;
        }
    }
    if floating_near(x0, y0, x1, y1, seed) {
        return None;
    }
    for step in [4, 1] {
        for y in (y0 - 1..=y1 + 1).step_by(step) {
            for x in (x0 - 1..=x1 + 1).step_by(step) {
                // A cell of dry margin round the fence.
                let edge = x < x0 || x > x1 || y < y0 || y > y1;
                if if edge { wet(x, y, seed) } else { bad(x, y) } {
                    return None;
                }
            }
        }
    }
    layout(v, seed, biome, r, rivals)
}

/// Fill a site that has passed the survey: yard, fields, gate, track
/// and store. `None` if the track or the store cannot be laid.
fn layout(v: &PVillage, seed: u32, biome: Biome, r: (i32, i32, i32, i32), rivals: &[Arc<Farm>]) -> Option<Farm> {
    let (x0, y0, x1, y1) = r;
    let (w, h) = (x1 - x0 + 1, y1 - y0 + 1);
    let mut cells = vec![HEAD; (w * h) as usize];
    let idx = |x: i32, y: i32| ((y - y0) * w + (x - x0)) as usize;
    for x in x0..=x1 {
        cells[idx(x, y0)] = FENCE;
        cells[idx(x, y1)] = FENCE;
    }
    for y in y0..=y1 {
        cells[idx(x0, y)] = FENCE;
        cells[idx(x1, y)] = FENCE;
    }
    // Inside the fence.
    let (ix0, iy0, ix1, iy1) = (x0 + 1, y0 + 1, x1 - 1, y1 - 1);
    // The yard goes in the corner nearest the settlement.
    let east = (ix0 + ix1) / 2 < v.ax;
    let south = (iy0 + iy1) / 2 < v.ay;
    let yx0 = if east { ix1 - YARD_W + 1 } else { ix0 };
    let yy0 = if south { iy1 - YARD_H + 1 } else { iy0 };
    let mut props: Vec<((i32, i32), Prop)> = Vec::new();
    let at = |lx: i32, ly: i32| (yx0 + if east { YARD_W - 1 - lx } else { lx }, yy0 + ly);
    let (mut pen, mut run) = ((i32::MAX, i32::MAX, i32::MIN, i32::MIN), (i32::MAX, i32::MAX, i32::MIN, i32::MIN));
    let grow = |b: &mut (i32, i32, i32, i32), x: i32, y: i32| *b = (b.0.min(x), b.1.min(y), b.2.max(x), b.3.max(y));
    for (ly, row) in YARD.iter().enumerate() {
        for (lx, ch) in row.bytes().enumerate() {
            let (x, y) = at(lx as i32, ly as i32);
            let c = match ch {
                b'H' => HUT,
                b'F' => FENCE,
                b'p' => {
                    grow(&mut pen, x, y);
                    PEN
                }
                b'c' => {
                    grow(&mut run, x, y);
                    RUN
                }
                b't' => WALK,
                b'.' => YARDC,
                _ => {
                    let p = match ch {
                        b'L' => Prop::LeanTo,
                        b'B' => Prop::Butt,
                        b'M' => Prop::Manure,
                        b'Y' => Prop::Hay,
                        b'K' => Prop::Cart,
                        b'T' => Prop::Trough,
                        b'o' => Prop::Coop,
                        _ => Prop::Rack,
                    };
                    props.push(((x, y), p));
                    PROP | (props.len() as u16 - 1)
                }
            };
            cells[idx(x, y)] = c;
        }
    }
    let (hx0, hx1) = {
        let (a, _) = at(1, 1);
        let (b, _) = at(5, 1);
        (a.min(b), a.max(b))
    };
    let key = world::hash2(hx0, yy0 + 1, seed.wrapping_add(0xFA51_0001));
    let mut hut = Build { kind: BuildKind::FarmHut, x0: hx0, y0: yy0 + 1, x1: hx1, y1: yy0 + 4, door: (0, 0), door_tile: Tile::DoorHouse, key, var: key >> 11 };
    hut.door = (hut.x0 + hut.w() / 2, hut.y1);
    let door_step = (hut.door.0, hut.door.1 + 1);
    let rack_step = at(7, 2);
    let butt_step = at(7, 4);
    let trough_step = at(10, 6);
    let bench = at(1, 5);
    let cart_step = at(2, 8);
    let manure_step = at(2, 6);
    let thresh = at(4, 7);
    // The gate: a fence cell on the yard's outside nearest the
    // settlement's nearest gate.
    let tg = *gate_cells(v)
        .iter()
        .min_by_key(|&&(gx, gy)| (gx - (x0 + x1) / 2).abs() + (gy - (y0 + y1) / 2).abs())
        .unwrap();
    let mut gates: Vec<((i32, i32), (i32, i32))> = Vec::new();
    let (fx, fy) = (if east { x1 } else { x0 }, if south { y1 } else { y0 });
    for ly in 1..YARD_H - 1 {
        gates.push(((fx, yy0 + ly), (if east { fx - 1 } else { fx + 1 }, yy0 + ly)));
    }
    for lx in 1..YARD_W - 1 {
        gates.push(((yx0 + lx, fy), (yx0 + lx, if south { fy - 1 } else { fy + 1 })));
    }
    let (gate, inner) = gates
        .into_iter()
        .filter(|&(_, (ix, iy))| cells[idx(ix, iy)] == YARDC)
        .min_by_key(|&((gx, gy), _)| ((gx - tg.0).abs() + (gy - tg.1).abs(), gx, gy))?;
    cells[idx(gate.0, gate.1)] = WALK;
    // Pave the yard from the door to the gate.
    {
        let yard = |x: i32, y: i32| x >= yx0 && x < yx0 + YARD_W && y >= yy0 && y < yy0 + YARD_H && matches!(cells[idx(x, y)], YARDC | WALK);
        let path = bfs(door_step, |p| p == inner, |x, y| yard(x, y), (yx0, yy0, yx0 + YARD_W - 1, yy0 + YARD_H - 1))?;
        for (x, y) in path {
            cells[idx(x, y)] = WALK;
        }
    }

    // Fields, in two bands round the yard, worked out in a frame where
    // the yard is in the north-west corner.
    let (iw, ih) = (ix1 - ix0 + 1, iy1 - iy0 + 1);
    let to_w = |u: i32, v: i32| (if east { ix1 - u } else { ix0 + u }, if south { iy1 - v } else { iy0 + v });
    let mut fields: Vec<Field> = Vec::new();
    let paddy_land = biome == Biome::Swamp;
    for (u0, v0, u1, v1) in [(1, YARD_H + 1, iw - 2, ih - 2), (YARD_W + 1, 1, iw - 2, YARD_H - 1)] {
        let fw = 8 + (world::hash2(u0, v0, v.hash) % 4) as i32;
        let fh = 6 + (world::hash2(v0, u0, v.hash) % 3) as i32;
        for (a, b) in split(u0, u1, fw) {
            for (c, d) in split(v0, v1, fh) {
                let (p, q) = (to_w(a, c), to_w(b, d));
                let rect = (p.0.min(q.0), p.1.min(q.1), p.0.max(q.0), p.1.max(q.1));
                let n = fields.len();
                if n >= 0xFF {
                    continue;
                }
                let salt = world::hash2(rect.0, rect.1, seed.wrapping_add(0xF1E1_D000));
                let (fw, fh) = (rect.2 - rect.0 + 1, rect.3 - rect.1 + 1);
                let along_x = fw >= fh;
                let mut order = Vec::with_capacity((fw * fh) as usize);
                let (rows, cols) = if along_x { (fh, fw) } else { (fw, fh) };
                for row in 0..rows {
                    for k in 0..cols {
                        let col = if row % 2 == 0 { k } else { cols - 1 - k };
                        order.push(if along_x { (rect.0 + col, rect.1 + row) } else { (rect.0 + row, rect.1 + col) });
                    }
                }
                for &(x, y) in &order {
                    cells[idx(x, y)] = FIELD | n as u16;
                }
                // A scarecrow in every other field, on the last tile
                // worked, so the rows run on unbroken.
                if salt % 2 == 0 && order.len() >= 30 {
                    let (sx, sy) = order.pop().unwrap();
                    props.push(((sx, sy), Prop::Scarecrow));
                    cells[idx(sx, sy)] = PROP | (props.len() as u16 - 1);
                }
                fields.push(Field {
                    rect,
                    along_x,
                    len: 9 + salt % 2,
                    off: n as u32 * 3 + (salt >> 4) % 3,
                    farmer: 0,
                    paddy: paddy_land && salt % 3 != 0,
                    salt,
                    order,
                });
            }
        }
    }
    if fields.len() < 2 {
        return None;
    }
    let farmers = if v.kind == VillageKind::Hamlet { 1 } else { ((fields.len() + 3) / 5).clamp(1, 3) as u8 };
    // Each farmer takes the fields in turn, nearest the hut first.
    let mut near: Vec<usize> = (0..fields.len()).collect();
    near.sort_by_key(|&i| {
        let f = &fields[i];
        ((f.rect.0 + f.rect.2) / 2 - door_step.0).abs() + ((f.rect.1 + f.rect.3) / 2 - door_step.1).abs()
    });
    for (k, &i) in near.iter().enumerate() {
        fields[i].farmer = (k % farmers as usize) as u8;
    }

    // The track: gate to the settlement's gate, over dry open ground.
    let targets = gate_cells(v);
    let ring = ring_of(v) + 2;
    let (bx0, by0, bx1, by1) = (x0.min(v.ax - ring) - 6, y0.min(v.ay - ring) - 6, x1.max(v.ax + ring) + 6, y1.max(v.ay + ring) + 6);
    let start = (gate.0 + (gate.0 - inner.0), gate.1 + (gate.1 - inner.1));
    let inside = |x: i32, y: i32| x >= x0 && x <= x1 && y >= y0 && y <= y1;
    let open = |x: i32, y: i32| {
        if targets.contains(&(x, y)) {
            return true;
        }
        !inside(x, y) && !wet(x, y, seed) && !taken(x, y, 0, seed) && !rivals.iter().any(|f| f.claims(x, y, 1))
    };
    if !open(start.0, start.1) {
        return None;
    }
    let path = bfs(start, |p| targets.contains(&p), open, (bx0, by0, bx1, by1))?;
    let track_path = path.clone();
    let mut track = path;
    track.sort_unstable();

    // The store, by the settlement end of the track with its door on
    // it. Off the straight runs out of every gate, which the roads keep.
    let (sw, sd) = if v.kind == VillageKind::Hamlet { (4, 3) } else { (5, 4) };
    let free = |x: i32, y: i32| {
        !inside(x, y) && !track.contains(&(x, y)) && !in_lane(v, x, y) && !wet(x, y, seed) && !taken(x, y, 1, seed) && !rivals.iter().any(|f| f.claims(x, y, 2))
    };
    let mut store = None;
    let mut store_step = (0, 0);
    // Door on the south face over a step below, which the camera sees
    // into, or failing that on the north face over a step above. The
    // margin may lean on the farm's own fence.
    'find: for north in [false, true] {
        for &(sx, sy) in track_path.iter().rev() {
            let bx0 = sx - sw / 2;
            let (by0, by1) = if north { (sy + 1, sy + sd) } else { (sy - sd, sy - 1) };
            let bx1 = bx0 + sw - 1;
            let step_row = if north { by0 - 1 } else { by1 + 1 };
            let ok = (by0 - 1..=by1 + 1).all(|y| {
                (bx0 - 1..=bx1 + 1).all(|x| {
                    let body = x >= bx0 && x <= bx1 && y >= by0 && y <= by1;
                    if body {
                        free(x, y)
                    } else {
                        y == step_row || inside(x, y) || free(x, y)
                    }
                })
            });
            if ok {
                let key = world::hash2(bx0, by0, seed.wrapping_add(0xC209_5701));
                let mut b = Build { kind: BuildKind::CropStore, x0: bx0, y0: by0, x1: bx1, y1: by1, door: (0, 0), door_tile: Tile::CropBin, key, var: key >> 11 };
                b.door = (b.x0 + b.w() / 2, if north { b.y0 } else { b.y1 });
                store = Some(b);
                store_step = (sx, sy);
                break 'find;
            }
        }
    }
    let store = store?;
    let mut bbox = r;
    for &(x, y) in &track {
        bbox = (bbox.0.min(x), bbox.1.min(y), bbox.2.max(x), bbox.3.max(y));
    }
    bbox = (bbox.0.min(store.x0), bbox.1.min(store.y0), bbox.2.max(store.x1), bbox.3.max(store.y1));
    // `farms_near` skips y > 0, so nothing of a farm may reach it.
    if bbox.3 > 0 || (bbox.0 - v.ax).abs().max((bbox.2 - v.ax).abs()) > REACH || (bbox.1 - v.ay).abs().max((bbox.3 - v.ay).abs()) > REACH {
        return None;
    }
    Some(Farm {
        town: (v.ax, v.ay),
        vhash: v.hash,
        hamlet: v.kind == VillageKind::Hamlet,
        biome,
        climate: crate::crops::climate_of(biome),
        rect: r,
        cells,
        fields,
        props,
        hut,
        store,
        track,
        track_path,
        gate,
        door_step,
        rack_step,
        butt_step,
        trough_step,
        bench,
        cart_step,
        manure_step,
        thresh,
        store_step,
        pen,
        run,
        farmers,
        bbox,
    })
}

/// Shortest four-way walk from `a` to the first cell `goal` accepts,
/// inside `bounds`, over cells `open` accepts. Ends included.
pub(crate) fn bfs(
    a: (i32, i32),
    goal: impl Fn((i32, i32)) -> bool,
    open: impl Fn(i32, i32) -> bool,
    bounds: (i32, i32, i32, i32),
) -> Option<Vec<(i32, i32)>> {
    let (bx0, by0, bx1, by1) = bounds;
    let w = bx1 - bx0 + 1;
    let inb = |x: i32, y: i32| x >= bx0 && x <= bx1 && y >= by0 && y <= by1;
    if !inb(a.0, a.1) {
        return None;
    }
    let ix = |x: i32, y: i32| ((y - by0) * w + (x - bx0)) as usize;
    let mut prev = vec![u32::MAX; (w * (by1 - by0 + 1)) as usize];
    prev[ix(a.0, a.1)] = ix(a.0, a.1) as u32;
    let mut q = VecDeque::from([a]);
    while let Some(c) = q.pop_front() {
        if goal(c) {
            let mut out = vec![c];
            let mut at = c;
            while at != a {
                let p = prev[ix(at.0, at.1)] as i32;
                at = (bx0 + p % w, by0 + p / w);
                out.push(at);
            }
            out.reverse();
            return Some(out);
        }
        for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            let (nx, ny) = (c.0 + dx, c.1 + dy);
            if !inb(nx, ny) || prev[ix(nx, ny)] != u32::MAX || !open(nx, ny) {
                continue;
            }
            prev[ix(nx, ny)] = ix(c.0, c.1) as u32;
            q.push_back((nx, ny));
        }
    }
    None
}

// ---- the cache -----------------------------------------------------------
//
// Same shape as `world::settlement_plan`: a few per thread with no lock,
// then one shared map of once-cells so a farm is planned once.

type Key = (i32, i32, u32);
type Slot = Arc<OnceLock<Option<Arc<Farm>>>>;
thread_local! {
    static NEAR: RefCell<Vec<(Key, Option<Arc<Farm>>)>> = const { RefCell::new(Vec::new()) };
}
static SHARED: Mutex<Option<HashMap<Key, Slot>>> = Mutex::new(None);

/// The farm of settlement `v`, planned on first use.
pub fn farm_of(v: &PVillage, seed: u32) -> Option<Arc<Farm>> {
    if v.kind == VillageKind::Floating {
        return None;
    }
    let key = (v.ax, v.ay, seed);
    if let Some(hit) = NEAR.with(|c| {
        let mut c = c.borrow_mut();
        let k = c.iter().position(|e| e.0 == key)?;
        if k != 0 {
            let e = c.remove(k);
            c.insert(0, e);
        }
        Some(c[0].1.clone())
    }) {
        return hit;
    }
    let slot: Slot = {
        let mut m = SHARED.lock().unwrap();
        let m = m.get_or_insert_with(Default::default);
        if m.len() > 512 {
            m.clear();
        }
        m.entry(key).or_default().clone()
    };
    let f = slot.get_or_init(|| plan(v, seed).map(Arc::new)).clone();
    NEAR.with(|c| {
        let mut c = c.borrow_mut();
        c.insert(0, (key, f.clone()));
        c.truncate(12);
    });
    f
}

/// The farm of the settlement anchored at `town`, if it still stands.
pub fn farm_of_town(town: (i32, i32), seed: u32) -> Option<Arc<Farm>> {
    let (cx, cy) = (town.0.div_euclid(world::PV_CELL), town.1.div_euclid(world::PV_CELL));
    let v = world::village_in_cell(cx, cy, seed).filter(|v| (v.ax, v.ay) == town)?;
    farm_of(&v, seed)
}

/// Farms whose ground might reach `(x, y)`.
pub fn farms_near(x: i32, y: i32, seed: u32) -> impl Iterator<Item = Arc<Farm>> {
    let (cx, cy) = (x.div_euclid(world::PV_CELL), y.div_euclid(world::PV_CELL));
    let mut out: Vec<Arc<Farm>> = Vec::new();
    if y <= 0 {
        for dcy in -1..=1 {
            for dcx in -1..=1 {
                let Some(v) = world::village_in_cell(cx + dcx, cy + dcy, seed) else { continue };
                if v.kind == VillageKind::Floating || (x - v.ax).abs() > REACH || (y - v.ay).abs() > REACH {
                    continue;
                }
                if let Some(f) = farm_of(&v, seed) {
                    out.push(f);
                }
            }
        }
    }
    out.into_iter()
}

/// The farm whose ground covers `(x, y)`.
pub fn farm_at(x: i32, y: i32, seed: u32) -> Option<Arc<Farm>> {
    farms_near(x, y, seed).find(|f| {
        let b = f.bbox;
        x >= b.0 && x <= b.2 && y >= b.1 && y <= b.3 && f.tile(x, y).is_some()
    })
}

/// What a farm writes at a surface tile.
pub fn tile_at(x: i32, y: i32, seed: u32) -> Option<Tile> {
    farm_at(x, y, seed).and_then(|f| f.tile(x, y))
}

/// The farm hut or crop store standing at a tile.
pub fn build_at(x: i32, y: i32, seed: u32) -> Option<Build> {
    let f = farm_at(x, y, seed)?;
    for b in [&f.hut, &f.store] {
        if world::build_tile(b, x, y).is_some() {
            return Some(*b);
        }
    }
    None
}

/// Whether a tree anchored here would stand in a farm, its track or its
/// store, or close enough to put a canopy over one.
pub fn clears(x: i32, y: i32, seed: u32) -> bool {
    farms_near(x, y, seed).any(|f| f.claims(x, y, 2))
}

/// Every farm of a settlement in a rectangle, for the roads.
pub fn boxes_in(places: impl Iterator<Item = PVillage>, seed: u32) -> Vec<(i32, i32, i32, i32)> {
    places.filter_map(|v| farm_of(&v, seed)).flat_map(|f| f.boxes()).collect()
}

/// The farms of settlements inside a rectangle.
pub fn farms_in(x0: i32, y0: i32, x1: i32, y1: i32, seed: u32) -> Vec<Arc<Farm>> {
    let mut out: Vec<Arc<Farm>> = world::villages_in_rect(x0 - REACH, y0 - REACH, x1 + REACH, y1 + REACH, seed)
        .iter()
        .filter_map(|v| farm_of(v, seed))
        .filter(|f| f.bbox.0 <= x1 && f.bbox.2 >= x0 && f.bbox.1 <= y1 && f.bbox.3 >= y0)
        .collect();
    out.sort_by_key(|f| f.town);
    out.dedup_by_key(|f| f.town);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::World;

    const SEED: u32 = 0xDEAD_BEEF;

    fn sample(seed: u32) -> Vec<Arc<Farm>> {
        farms_in(-900, -1100, 900, -60, seed)
    }

    /// Where the farms are on the default seed, for `dump_view`.
    #[test]
    #[ignore]
    fn find_farms() {
        for f in sample(SEED) {
            let (x0, y0, x1, y1) = f.rect;
            println!(
                "farm of {} {:?} {:?}: fence {x0},{y0}..{x1},{y1}, {} fields, {} tiles, {} farmers, hut door {:?}, store {:?}, {:?}, {:?}, yield {}/wk",
                f.name(),
                f.town,
                if f.hamlet { "hamlet" } else { "town" },
                f.fields.len(),
                f.area(),
                f.farmers,
                f.hut.door,
                (f.store.x0, f.store.y0),
                f.biome,
                ledger::terms(&f),
                life::weekly_yield(&f)
            );
        }
    }

    /// Every town and hamlet in the sample has a farm, and a big town
    /// a big one.
    #[test]
    fn towns_have_big_farms() {
        let vs: Vec<PVillage> = world::villages_in_rect(-900, -1100, 900, -60, SEED)
            .into_iter()
            .filter(|v| v.kind != VillageKind::Floating)
            .collect();
        let farms = sample(SEED);
        let towns = vs.iter().filter(|v| v.kind == VillageKind::Town).count();
        let with = farms.iter().filter(|f| !f.hamlet).count();
        println!("{towns} towns, {with} with farms; {} hamlets, {} with", vs.len() - towns, farms.len() - with);
        assert!(with * 10 >= towns * 7, "only {with} of {towns} towns farm");
        for f in farms.iter().filter(|f| !f.hamlet) {
            let (x0, y0, x1, y1) = f.rect;
            assert!((x1 - x0 + 1) * (y1 - y0 + 1) >= 600 || matches!(f.biome, Biome::Desert | Biome::Tundra), "{:?}: {:?}", f.town, f.rect);
            assert!(f.fields.len() >= 3, "{:?}: {} fields", f.town, f.fields.len());
        }
    }

    /// No farm stands in water, on a road, in a settlement or in another
    /// farm, and the world serves what the farm planned.
    #[test]
    fn farms_keep_clear() {
        let world = World::new(SEED);
        let farms = sample(SEED);
        assert!(farms.len() >= 6, "{} farms", farms.len());
        for f in &farms {
            let (bx0, by0, bx1, by1) = f.bbox;
            for y in by0..=by1 {
                for x in bx0..=bx1 {
                    let Some(t) = f.tile(x, y) else { continue };
                    assert!(!wet(x, y, SEED), "{:?}: water at {x},{y}", f.town);
                    assert!(!world::in_settlement(x, y, 0, SEED), "{:?}: in a settlement at {x},{y}", f.town);
                    assert_eq!(world.get(x, y), t, "{:?}: world disagrees at {x},{y}", f.town);
                    if !f.on_track(x, y) {
                        assert!(crate::roads::road_clear(x, y, SEED) > 0.9, "{:?}: road through the farm at {x},{y}", f.town);
                    }
                    for o in farms.iter().filter(|o| o.town != f.town) {
                        assert!(o.tile(x, y).is_none(), "{:?} and {:?} overlap at {x},{y}", f.town, o.town);
                    }
                }
            }
        }
    }

    /// The same farms whichever order the tiles are asked in, on a fresh
    /// thread each time.
    #[test]
    fn farms_ignore_query_order() {
        let seed = 7;
        let vs: Vec<PVillage> = world::villages_in_rect(-700, -900, 700, -60, seed)
            .into_iter()
            .filter(|v| v.kind != VillageKind::Floating)
            .take(8)
            .collect();
        assert!(vs.len() >= 4);
        let scan = |vs: Vec<PVillage>, rev: bool| {
            std::thread::spawn(move || {
                let mut out = Vec::new();
                for v in vs {
                    let r = REACH;
                    let mut ys: Vec<i32> = (v.ay - r..=v.ay + r).step_by(3).collect();
                    let mut xs: Vec<i32> = (v.ax - r..=v.ax + r).step_by(3).collect();
                    if rev {
                        ys.reverse();
                        xs.reverse();
                    }
                    for &y in &ys {
                        for &x in &xs {
                            if let Some(t) = tile_at(x, y, seed) {
                                out.push((x, y, t as u8));
                            }
                        }
                    }
                }
                out.sort_unstable();
                out.dedup();
                out
            })
            .join()
            .unwrap()
        };
        let a = scan(vs.clone(), false);
        let b = scan(vs.iter().rev().copied().collect(), true);
        assert!(!a.is_empty());
        assert_eq!(a, b);
        for v in &vs {
            let fresh = plan(v, seed).map(|f| (f.rect, f.track.clone(), (f.store.x0, f.store.y0)));
            let cached = farm_of(v, seed).map(|f| (f.rect, f.track.clone(), (f.store.x0, f.store.y0)));
            assert_eq!(fresh, cached, "farm of {:?}", (v.ax, v.ay));
        }
    }

    /// From the farm hut's door, on foot, to the settlement's well, to
    /// the crop store and into every field.
    #[test]
    fn every_farm_is_reachable_on_foot() {
        let world = World::new(SEED);
        for f in sample(SEED) {
            let (bx0, by0, bx1, by1) = f.bbox;
            let (tx, ty) = f.town;
            let b = (bx0.min(tx - 40) - 4, by0.min(ty - 40) - 4, bx1.max(tx + 40) + 4, by1.max(ty + 40) + 4);
            let well = [(tx + 1, ty), (tx - 1, ty), (tx, ty + 1), (tx, ty - 1)];
            let walk = |x: i32, y: i32| world.get(x, y).walkable() || matches!(world.get(x, y), Tile::Field);
            let p = bfs(f.door_step, |p| well.contains(&p), walk, b);
            assert!(p.is_some(), "farm of {:?}: no walk from the hut door {:?} to the well", f.town, f.door_step);
            assert!(bfs(f.door_step, |p| p == f.store_step, walk, b).is_some(), "farm of {:?}: store cut off", f.town);
            for fl in &f.fields {
                let c = fl.order[0];
                assert!(bfs(f.door_step, |p| p == c, |x, y| f.walkway(x, y) || p_eq(x, y, c), b).is_some(), "farm of {:?}: field at {:?} cut off", f.town, fl.rect);
            }
        }
    }

    fn p_eq(x: i32, y: i32, c: (i32, i32)) -> bool {
        (x, y) == c
    }

    /// A field is one rectangle and its order visits each tile once,
    /// stepping to a neighbour every time.
    #[test]
    fn fields_are_worked_in_rows() {
        for f in sample(SEED) {
            for fl in &f.fields {
                for w in fl.order.windows(2) {
                    let (a, b) = (w[0], w[1]);
                    assert_eq!((a.0 - b.0).abs() + (a.1 - b.1).abs(), 1, "{:?}: {a:?} to {b:?}", fl.rect);
                }
                for (k, &(x, y)) in fl.order.iter().enumerate() {
                    assert_eq!(fl.index_of(x, y), Some(k));
                    assert_eq!(f.cell(x, y), Some(Cell::Field(f.fields.iter().position(|o| o.rect == fl.rect).unwrap() as u8)));
                }
            }
        }
    }
}
