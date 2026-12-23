//! Farms as drawn: furrowed soil and crops in rows, the yard's props,
//! the beasts, the crop store filling up and what a farmer carries.
//!
//! Everything here is a function of `farms::life` at the world's farm
//! clock, read per cell in the object pass, which is rebuilt every
//! frame. A crop is a few camera-facing blades and boxes: a tile of
//! wheat is about thirty triangles, which is why the rows can be drawn
//! at all across a field of a thousand tiles.

use super::*;
use crate::farms::life::{self, Act, Gear, Stage};
use crate::farms::{Cell, Farm, Prop};
use crate::crops::{Crop, Form};
use std::sync::Arc;

/// The farms near the player for one frame and the clock they run on.
pub(super) struct Yard {
    pub farms: Vec<Arc<Farm>>,
    pub clock: f64,
    pub seed: u32,
    pub wind: f32,
    /// Units taken from each store over the store's memory, for how
    /// full it looks.
    pub taken: Arc<Vec<((i32, i32), u64, u32)>>,
}

impl Yard {
    pub fn new(world: &World, player: (i32, i32), radius: i32, wind: f32) -> Yard {
        #[cfg(test)]
        let off = std::env::var_os("FISHCLI_NO_FARMS").is_some();
        #[cfg(not(test))]
        let off = false;
        let farms = if world.dim == Dimension::Surface && !off {
            crate::farmers::farms_round(player, world.seed)
                .into_iter()
                .filter(|f| {
                    let b = f.bbox;
                    b.0 <= player.0 + radius && b.2 >= player.0 - radius && b.1 <= player.1 + radius && b.3 >= player.1 - radius
                })
                .collect()
        } else {
            Vec::new()
        };
        Yard { farms, clock: world.farm_clock, seed: world.seed, wind, taken: world.farm_taken.clone() }
    }

    pub fn at(&self, x: i32, y: i32) -> Option<&Arc<Farm>> {
        self.farms.iter().find(|f| {
            let b = f.bbox;
            x >= b.0 && x <= b.2 && y >= b.1 && y <= b.3 && f.cell(x, y).is_some()
        })
    }

    fn day(&self) -> i64 {
        (self.clock / life::DAY).floor() as i64
    }
}

/// The figure's tool, off a farmer's chore. FARM HOOK for `walker_folk`.
/// `Kit::Held` is an empty working hand that `gear` fills.
pub(super) fn farmer_kit(chore: u16) -> Kit {
    let (act, gear) = life::unchore(chore);
    match (act, gear) {
        (Act::Plant, _) => Kit::Wares,
        (Act::Hoe | Act::Harrow | Act::Scythe | Act::Dig | Act::Manure, _) => Kit::Broom,
        (Act::Thresh | Act::Poles | Act::Mend, _) => Kit::Hammer,
        (Act::Water | Act::Fill | Act::Broadcast | Act::Plough | Act::Shoo | Act::Stook, _) => Kit::Held,
        (_, Gear::Can | Gear::Basket | Gear::Sack | Gear::Barrow | Gear::Bucket) => Kit::Held,
        (Act::Pick | Act::Cut | Act::Pull | Act::Cart | Act::Deposit | Act::Feed, _) => Kit::Held,
        _ => Kit::None,
    }
}

/// The work phase for a farmer's figure: a swing for the jobs that
/// move the arm, nothing for a hand that only carries.
pub(super) fn farmer_work(w: &crate::wayfarer::Walker) -> f32 {
    let (act, _) = life::unchore(w.chore);
    match farmer_kit(w.chore) {
        Kit::Held if !matches!(act, Act::Broadcast | Act::Shoo) => 0.0,
        Kit::Held => w.walked * 3.4,
        _ => w.walked * 2.6,
    }
}

// ---- small parts -----------------------------------------------------------

const SOIL: [f32; 3] = [0.33, 0.24, 0.16];
const WET_SOIL: [f32; 3] = [0.20, 0.14, 0.10];
const STRAW: [f32; 3] = [0.74, 0.63, 0.36];
const CLOVER: [f32; 3] = [0.30, 0.46, 0.22];
const WOOD: [f32; 3] = [0.42, 0.30, 0.19];
const DARK_WOOD: [f32; 3] = [0.30, 0.21, 0.14];
const WATER: [f32; 3] = [0.30, 0.42, 0.50];

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let t = t.clamp(0.0, 1.0);
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

fn scale(c: [f32; 3], k: f32) -> [f32; 3] {
    [c[0] * k, c[1] * k, c[2] * k]
}

impl<SH, G> Site<'_, SH, G>
where
    SH: Fn(V3, [f32; 3], f32) -> [f32; 3],
    G: Fn(f32, f32) -> f32,
{
    /// A camera-facing blade from the ground at `(x, z)`: half-width `w`
    /// at the foot, `h` tall, the tip pushed by `(lx, lz)`.
    #[allow(clippy::too_many_arguments)]
    fn blade(&self, t: &mut Mesh, x: f32, z: f32, w: f32, h: f32, lx: f32, lz: f32, col: [f32; 3]) {
        let g = self.g(x, z);
        let w = w.max(PX * 0.5);
        let a = self.p(x - WRIGHT.x * w, g, z - WRIGHT.z * w);
        let b = self.p(x + WRIGHT.x * w, g, z + WRIGHT.z * w);
        let c = self.p(x + lx, g + h, z + lz);
        t.tri(a, b, c, (self.shade)(V3::new(0.0, 0.75, 0.66), col, self.occ));
    }

    /// A camera-facing quad stood on the ground, `w` half-wide.
    fn card(&self, t: &mut Mesh, x: f32, y0: f32, z: f32, w: f32, h: f32, col: [f32; 3]) {
        let w = w.max(PX * 0.5);
        t.quad(
            [
                self.p(x - WRIGHT.x * w, y0 + h, z - WRIGHT.z * w),
                self.p(x + WRIGHT.x * w, y0 + h, z + WRIGHT.z * w),
                self.p(x + WRIGHT.x * w, y0, z + WRIGHT.z * w),
                self.p(x - WRIGHT.x * w, y0, z - WRIGHT.z * w),
            ],
            (self.shade)(V3::new(0.0, 0.4, 0.92), col, self.occ),
        );
    }

    /// A flat quad lying on the ground over `(x0, z0)..(x1, z1)`, lifted
    /// by `lift`.
    fn mat(&self, t: &mut Mesh, x0: f32, z0: f32, x1: f32, z1: f32, lift: f32, col: [f32; 3]) {
        t.quad(
            [
                self.p(x0, self.g(x0, z0) + lift, z0),
                self.p(x1, self.g(x1, z0) + lift, z0),
                self.p(x1, self.g(x1, z1) + lift, z1),
                self.p(x0, self.g(x0, z1) + lift, z1),
            ],
            (self.shade)(V3::new(0.0, 1.0, 0.0), col, self.occ),
        );
    }

    fn mat_blend(&self, t: &mut Mesh, x0: f32, z0: f32, x1: f32, z1: f32, lift: f32, col: [f32; 3], a: f32) {
        t.quad_blend(
            [
                self.p(x0, self.g(x0, z0) + lift, z0),
                self.p(x1, self.g(x1, z0) + lift, z0),
                self.p(x1, self.g(x1, z1) + lift, z1),
                self.p(x0, self.g(x0, z1) + lift, z1),
            ],
            col,
            a,
        );
    }

    /// A box sat on the ground at `(x, z)`.
    fn lump(&self, t: &mut Mesh, x: f32, z: f32, hw: f32, hd: f32, h: f32, col: [f32; 3]) {
        let g = self.g(x, z);
        self.bx(t, [x - hw, g, z - hd], [x + hw, g + h, z + hd], col);
    }

    /// One ridge of tilled soil along the row: its top and the side the
    /// camera sees.
    fn ridge(&self, t: &mut Mesh, along_x: bool, c: f32, half: f32, h: f32, col: [f32; 3]) {
        let (x0, z0, x1, z1) = if along_x { (-0.5, c - half, 0.5, c + half) } else { (c - half, -0.5, c + half, 0.5) };
        let gy = |x: f32, z: f32| self.g(x, z);
        t.quad(
            [
                self.p(x0, gy(x0, z0) + h, z0),
                self.p(x1, gy(x1, z0) + h, z0),
                self.p(x1, gy(x1, z1) + h, z1),
                self.p(x0, gy(x0, z1) + h, z1),
            ],
            (self.shade)(V3::new(0.0, 1.0, 0.0), scale(col, 1.06), self.occ),
        );
        if along_x {
            t.quad(
                [
                    self.p(x0, gy(x0, z1) + h, z1),
                    self.p(x1, gy(x1, z1) + h, z1),
                    self.p(x1, gy(x1, z1 + half * 0.6), z1 + half * 0.6),
                    self.p(x0, gy(x0, z1 + half * 0.6), z1 + half * 0.6),
                ],
                (self.shade)(V3::new(0.0, 0.5, 0.86), scale(col, 0.92), self.occ),
            );
        } else {
            t.quad(
                [
                    self.p(x1, gy(x1, z0) + h, z0),
                    self.p(x1, gy(x1, z1) + h, z1),
                    self.p(x1 + half * 0.6, gy(x1 + half * 0.6, z1), z1),
                    self.p(x1 + half * 0.6, gy(x1 + half * 0.6, z0), z0),
                ],
                (self.shade)(V3::new(0.86, 0.5, 0.0), scale(col, 0.92), self.occ),
            );
        }
    }

    /// Lean of a stalk `h` tall at `(x, z)` in the wind.
    fn sway(&self, wind: f32, x: f32, z: f32, h: f32) -> (f32, f32) {
        let gust = (self.wave * 1.25 + (self.wx as f32 + x) * 0.8 + (self.wy as f32 + z) * 0.55).sin();
        let k = (0.03 + 0.07 * wind) * h * (0.6 + 0.4 * gust);
        (k * 0.8, k * 0.3)
    }
}

// ---- a crop tile -------------------------------------------------------------

/// Plant positions on one tile: two rows across the tile, three plants
/// in each, or a broadcast stand of three rows for small grain.
fn spots(along_x: bool, broadcast: bool) -> impl Iterator<Item = (f32, f32, usize)> {
    let rows: &[f32] = if broadcast { &[-0.30, 0.0, 0.30] } else { &[-0.24, 0.24] };
    let cols: &[f32] = if broadcast { &[-0.36, -0.06, 0.24] } else { &[-0.32, 0.0, 0.32] };
    rows.iter().enumerate().flat_map(move |(r, &v)| {
        cols.iter().enumerate().map(move |(c, &u)| {
            let u = u + if broadcast && r % 2 == 1 { 0.13 } else { 0.0 };
            let (x, z) = if along_x { (u, v) } else { (v, u) };
            (x, z, r * 4 + c)
        })
    })
}

fn draw_crop<SH, G>(s: &Site<SH, G>, t: &mut Mesh, sh: &mut Mesh, y: &Yard, c: &Crop, grow: f32, ripe: bool, along_x: bool)
where
    SH: Fn(V3, [f32; 3], f32) -> [f32; 3],
    G: Fn(f32, f32) -> f32,
{
    let leaf = if ripe { c.ripe } else { mix(c.leaf, c.ripe, ((grow - 0.6) / 0.4).max(0.0)) };
    let h = c.tall * (0.15 + 0.85 * grow);
    let broadcast = c.form == Form::Cereal;
    if matches!(c.form, Form::Cereal | Form::Paddy) && grow > 0.35 {
        // A standing crop reads as one canopy: a mat at about two thirds
        // of its height, the blades poking through it.
        let k = ((grow - 0.35) / 0.4).min(1.0);
        s.mat_blend(t, -0.5, -0.5, 0.5, 0.5, h * 0.62, scale(leaf, 0.86), 0.55 + 0.4 * k);
    }
    for (x, z, k) in spots(along_x, broadcast) {
        let jit = r01(s.wx * 7 + k as i32, s.wy * 5, 0xC201);
        let (x, z) = (x + (jit - 0.5) * 0.06, z + (r01(s.wx, s.wy * 3 + k as i32, 0xC202) - 0.5) * 0.06);
        let hh = h * (0.85 + 0.3 * jit);
        let (lx, lz) = s.sway(y.wind, x, z, hh);
        let col = jit_col(leaf, s.wx, s.wy, k as u32);
        match c.form {
            Form::Cereal | Form::Paddy | Form::Flax => {
                s.blade(t, x - 0.04, z, 0.035, hh, lx - 0.03, lz, col);
                s.blade(t, x + 0.04, z, 0.035, hh * 0.92, lx + 0.03, lz, scale(col, 0.9));
                if grow > 0.7 {
                    let head = if c.form == Form::Flax { c.fruit } else { mix(col, c.fruit, (grow - 0.7) / 0.3) };
                    let g = s.g(x, z);
                    s.card(t, x + lx, g + hh * 0.86, z + lz, 0.035, hh * 0.18, head);
                }
            }
            Form::Maize | Form::Tall => {
                let g = s.g(x, z);
                if k % 2 == 1 && c.form == Form::Tall {
                    continue;
                }
                s.limb(t, [x, g, z], [x + lx, g + hh, z + lz], 0.5, scale(col, 0.85));
                s.blade(t, x, z, 0.05, hh * 0.6, lx + 0.12, lz, col);
                s.blade(t, x, z, 0.05, hh * 0.5, lx - 0.12, lz, scale(col, 0.9));
                if grow > 0.65 {
                    if c.form == Form::Tall {
                        // A sunflower's face, turned to the camera.
                        s.card(t, x + lx, g + hh * 0.92, z + lz, 0.09 * grow, 0.15 * grow, c.fruit);
                        s.card(t, x + lx, g + hh * 0.96, z + lz + 0.01, 0.035, 0.06, [0.28, 0.18, 0.08]);
                    } else {
                        s.card(t, x + lx * 0.6 + 0.04, g + hh * 0.5, z + lz * 0.6, 0.03, 0.12, mix(col, c.fruit, grow));
                    }
                }
            }
            Form::Root | Form::Bulb => {
                let n = if c.form == Form::Bulb { 3 } else { 4 };
                for b in 0..n {
                    let a = b as f32 / n as f32 * TAU + jit;
                    let (dx, dz) = (a.cos() * 0.05, a.sin() * 0.05);
                    let w = if c.form == Form::Bulb { 0.016 } else { 0.03 };
                    s.blade(t, x + dx * 0.3, z + dz * 0.3, w, hh * (0.8 + 0.2 * (b % 2) as f32), lx + dx, lz + dz, scale(col, 0.9 + 0.1 * (b % 2) as f32));
                }
                if grow > 0.6 {
                    // The shoulder of the root, showing at the soil.
                    s.lump(t, x, z, 0.04, 0.04, 0.03 * grow, c.fruit);
                }
            }
            Form::Rosette => {
                let r = 0.05 + 0.055 * grow;
                s.lump(t, x, z, r, r, hh * 0.8, col);
                if grow > 0.5 {
                    s.lump(t, x, z, r * 0.6, r * 0.6, hh, mix(col, c.fruit, grow));
                }
            }
            Form::Vine | Form::Berry => {
                let r = 0.08 + 0.12 * grow;
                let g = s.g(x, z);
                s.bx(t, [x - r, g, z - r * 0.7], [x + r, g + hh * 0.5, z + r * 0.7], col);
                if grow > 0.6 {
                    let f = if c.form == Form::Vine { 0.04 + 0.07 * grow } else { 0.022 };
                    s.lump(t, x + 0.05, z + r * 0.6, f, f, f * 1.6, c.fruit);
                }
            }
            Form::Bush => {
                let r = 0.05 + 0.08 * grow;
                let g = s.g(x, z);
                s.limb(t, [x, g, z], [x, g + hh * 0.4, z], 0.5, DARK_WOOD);
                s.bx(t, [x - r + lx, g + hh * 0.3, z - r], [x + r + lx, g + hh, z + r], col);
                if grow > 0.7 {
                    for d in [-0.5f32, 0.5] {
                        s.lump(t, x + d * r + lx, z + r, 0.02, 0.02, 0.0, c.fruit);
                        let gg = s.g(x, z);
                        s.bx(t, [x + d * r - 0.02 + lx, gg + hh * 0.55, z + r - 0.01], [x + d * r + 0.02 + lx, gg + hh * 0.65, z + r + 0.02], c.fruit);
                    }
                }
            }
            Form::Pole => {
                // The vine climbs the pole as it grows; `pole_tile` drew
                // the pole.
                let g = s.g(x, z);
                if k % 2 == 1 {
                    continue;
                }
                let top = 1.1 * grow.max(0.1);
                for b in 0..3 {
                    let u = (b as f32 + 0.5) / 3.0 * top;
                    let a = b as f32 * 2.1 + jit * TAU;
                    s.card(t, x + a.cos() * 0.05 + lx * u, g + u - 0.08, z + a.sin() * 0.05 + 0.03, 0.05, 0.14, scale(col, 0.9 + 0.05 * b as f32));
                }
                if grow > 0.7 {
                    s.card(t, x + 0.05, g + top * 0.6, z + 0.05, 0.02, 0.12, c.fruit);
                }
            }
        }
    }
    // A low shade under a tall stand reads as height from the camera.
    if h > 0.35 {
        s.lozenge(sh, 0.0, 0.0, 0.42, h * 0.7, 0.36, 0.35);
    }
}

fn jit_col(c: [f32; 3], x: i32, y: i32, k: u32) -> [f32; 3] {
    jit(c, x, y, 0xC300 ^ k, 0.06)
}

/// A field tile: the soil it is at, what is growing on it, weeds and
/// the wet of the last watering.
fn field_tile<SH, G>(s: &Site<SH, G>, t: &mut Mesh, sh: &mut Mesh, y: &Yard, farm: &Farm, fi: usize)
where
    SH: Fn(V3, [f32; 3], f32) -> [f32; 3],
    G: Fn(f32, f32) -> f32,
{
    let f = &farm.fields[fi];
    let Some(i) = f.index_of(s.wx, s.wy) else { return };
    let look = life::look(farm, fi, i, y.clock, y.seed);
    let soil = mix(SOIL, WET_SOIL, look.wet);
    let along = f.along_x;
    if look.paddy && !matches!(look.stage, Stage::Fallow(_) | Stage::Stubble | Stage::Ploughed | Stage::Manured) {
        // A flooded paddy: the bund round it and standing water.
        s.mat_blend(t, -0.5, -0.5, 0.5, 0.5, 0.03, WATER, 0.62);
    }
    let ridges = |t: &mut Mesh, h: f32, col: [f32; 3]| {
        for c in [-0.24, 0.24] {
            s.ridge(t, along, c, 0.13, h, col);
        }
    };
    match look.stage {
        Stage::Fallow(g) => {
            // Clover through old ground: a scatter of low leaves.
            let n = (2.0 + g * 6.0) as usize;
            for k in 0..n {
                let (u, v) = (r01(s.wx, s.wy, 0xC400 + k as u32) - 0.5, r01(s.wy, s.wx, 0xC480 + k as u32) - 0.5);
                s.blade(t, u * 0.9, v * 0.9, 0.05, 0.05 + 0.07 * g, 0.03, 0.0, jit_col(CLOVER, s.wx, s.wy, k as u32));
            }
        }
        Stage::Stubble => {
            ridges(t, 0.02, soil);
            if look.crop.is_some_and(|c| c.form == Form::Cereal || c.form == Form::Paddy) {
                for (x, z, k) in spots(along, true) {
                    s.blade(t, x, z, 0.03, 0.045, 0.0, 0.0, scale(STRAW, 0.72 + 0.05 * (k % 3) as f32));
                }
            }
        }
        Stage::Manured => {
            ridges(t, 0.015, soil);
            for k in 0..4 {
                let (u, v) = (r01(s.wx, s.wy, 0xC500 + k) - 0.5, r01(s.wy, s.wx, 0xC540 + k) - 0.5);
                s.lump(t, u * 0.8, v * 0.8, 0.06, 0.05, 0.04, [0.20, 0.14, 0.09]);
            }
        }
        Stage::Ploughed => ridges(t, 0.075, scale(soil, 0.95)),
        Stage::Harrowed => ridges(t, 0.045, scale(soil, 1.02)),
        Stage::Sown => {
            ridges(t, 0.05, soil);
            if look.poles {
                pole_tile(s, t, along);
            }
        }
        Stage::Growing(g) => {
            ridges(t, 0.05, soil);
            if look.poles {
                pole_tile(s, t, along);
            }
            if let Some(c) = look.crop {
                draw_crop(s, t, sh, y, c, g, false, along);
            }
        }
        Stage::Ripe => {
            ridges(t, 0.05, soil);
            if look.poles {
                pole_tile(s, t, along);
            }
            if let Some(c) = look.crop {
                draw_crop(s, t, sh, y, c, 1.0, true, along);
            }
        }
        Stage::Cut { stook } => {
            ridges(t, 0.02, soil);
            for (x, z, k) in spots(along, true) {
                s.blade(t, x, z, 0.03, 0.05, 0.0, 0.0, scale(STRAW, 0.85 + 0.05 * (k % 3) as f32));
            }
            if stook {
                stook_at(s, t, sh, look.crop.map(|c| c.ripe).unwrap_or(STRAW));
            }
        }
    }
    if look.weeds > 0.0 {
        let n = (look.weeds * 8.0) as u32;
        for k in 0..n {
            let (u, v) = (r01(s.wx, s.wy, 0xC600 + k) - 0.5, r01(s.wy, s.wx, 0xC640 + k) - 0.5);
            s.blade(t, u * 0.9, v * 0.9, 0.03, 0.10, 0.02, 0.0, [0.36, 0.50, 0.20]);
        }
    }
    if look.wet > 0.05 {
        // Darkened between the rows too, where the can went.
        s.mat_blend(t, -0.5, -0.5, 0.5, 0.5, 0.012, [0.10, 0.07, 0.05], 0.30 * look.wet);
    }
}

/// Bean poles: a tent of two over each pair of rows.
fn pole_tile<SH, G>(s: &Site<SH, G>, t: &mut Mesh, along: bool)
where
    SH: Fn(V3, [f32; 3], f32) -> [f32; 3],
    G: Fn(f32, f32) -> f32,
{
    for u in [-0.32f32, 0.32] {
        let (a, b, top) = if along { ((u, -0.24), (u, 0.24), (u, 0.0)) } else { ((-0.24, u), (0.24, u), (0.0, u)) };
        let g = s.g(top.0, top.1);
        s.limb(t, [a.0, s.g(a.0, a.1), a.1], [top.0, g + 1.15, top.1], 0.5, WOOD);
        s.limb(t, [b.0, s.g(b.0, b.1), b.1], [top.0, g + 1.15, top.1], 0.5, scale(WOOD, 0.9));
    }
}

/// Sheaves stood up in a stook.
fn stook_at<SH, G>(s: &Site<SH, G>, t: &mut Mesh, sh: &mut Mesh, col: [f32; 3])
where
    SH: Fn(V3, [f32; 3], f32) -> [f32; 3],
    G: Fn(f32, f32) -> f32,
{
    let g = s.g(0.0, 0.0);
    let top = s.v(0.0, g + 0.55, 0.0);
    let n = 6;
    for k in 0..n {
        let a0 = k as f32 / n as f32 * TAU;
        let a1 = (k + 1) as f32 / n as f32 * TAU;
        let (x0, z0, x1, z1) = (a0.cos() * 0.2, a0.sin() * 0.2, a1.cos() * 0.2, a1.sin() * 0.2);
        let nrm = V3::new((a0 + a1).cos() * 0.5, 0.6, (a0 + a1).sin() * 0.5);
        if nrm.dot(TOCAM) < -0.1 {
            continue;
        }
        let shade = (s.shade)(nrm.norm(), scale(col, 0.9 + 0.06 * (k % 2) as f32), s.occ);
        t.tri(s.cam.project(top), s.p(x0, s.g(x0, z0), z0), s.p(x1, s.g(x1, z1), z1), shade);
    }
    s.lozenge(sh, 0.0, 0.0, 0.2, 0.55, 0.16, 0.8);
}

// ---- the yard ------------------------------------------------------------------

/// Whatever a farm puts on one of its cells. Called on every farm cell
/// the object pass reaches.
pub(super) fn cell<SH, G>(s: &Site<SH, G>, t: &mut Mesh, sh: &mut Mesh, gl: &mut Mesh, y: &Yard, farm: &Farm)
where
    SH: Fn(V3, [f32; 3], f32) -> [f32; 3],
    G: Fn(f32, f32) -> f32,
{
    let (x, yy) = (s.wx, s.wy);
    #[cfg(test)]
    let n0 = t.v.len();
    match farm.cell(x, yy) {
        Some(Cell::Field(fi)) => field_tile(s, t, sh, y, farm, fi as usize),
        Some(Cell::Prop(p)) => prop(s, t, sh, gl, y, farm, p),
        Some(Cell::Pen) => {
            // Trodden straw, and the beasts from the pen's corner.
            for k in 0..3 {
                let (u, v) = (r01(x, yy, 0xC700 + k) - 0.5, r01(yy, x, 0xC740 + k) - 0.5);
                s.blade(t, u * 0.8, v * 0.8, 0.05, 0.03, 0.04, 0.0, STRAW);
            }
            if (x, yy) == (farm.pen.0, farm.pen.1) {
                beasts(s, t, sh, y, farm);
            }
        }
        Some(Cell::Run) => {
            if (x, yy) == (farm.run.0, farm.run.1) {
                hens(s, t, sh, y, farm);
            }
        }
        _ => {}
    }
    #[cfg(test)]
    {
        use std::sync::atomic::Ordering::Relaxed;
        let kind = usize::from(matches!(farm.cell(x, yy), Some(Cell::Field(_))));
        COUNT[kind * 2].fetch_add(t.v.len() - n0, Relaxed);
        COUNT[kind * 2 + 1].fetch_add(1, Relaxed);
    }
}

/// Triangles and cells drawn by `cell`: `[yard tris, yard cells, field
/// tris, field cells]`, for measuring.
#[cfg(test)]
pub(super) static COUNT: [std::sync::atomic::AtomicUsize; 4] = [const { std::sync::atomic::AtomicUsize::new(0) }; 4];

/// What tool is off the rack: those the farmers are holding now.
fn tools_out(y: &Yard, farm: &Farm) -> Vec<Gear> {
    (0..farm.farmers).filter_map(|k| life::farmer_at(farm, k, y.clock, y.seed).map(|p| p.gear)).collect()
}

fn prop<SH, G>(s: &Site<SH, G>, t: &mut Mesh, sh: &mut Mesh, gl: &mut Mesh, y: &Yard, farm: &Farm, p: Prop)
where
    SH: Fn(V3, [f32; 3], f32) -> [f32; 3],
    G: Fn(f32, f32) -> f32,
{
    let g = s.g(0.0, 0.0);
    let _ = gl;
    match p {
        Prop::LeanTo => {
            // Four posts under a pent of thatch, the rack along the back.
            let (h0, h1) = (g + 1.05, g + 0.80);
            for (px, pz, h) in [(-0.42, -0.42, h0), (0.42, -0.42, h0), (-0.42, 0.40, h1), (0.42, 0.40, h1)] {
                s.limb(t, [px, s.g(px, pz), pz], [px, h, pz], 0.6, DARK_WOOD);
            }
            s.face(t, [[-0.52, h0 + 0.04, -0.52], [0.52, h0 + 0.04, -0.52], [0.52, h1, 0.50], [-0.52, h1, 0.50]], V3::new(0.0, 0.9, 0.42), [0.58, 0.48, 0.27], false);
            s.face(t, [[-0.52, h1, 0.50], [0.52, h1, 0.50], [0.52, h1 - 0.06, 0.52], [-0.52, h1 - 0.06, 0.52]], V3::new(0.0, 0.0, 1.0), [0.48, 0.40, 0.22], false);
            // Back board and the tools on it, a gap where one is out.
            s.bx(t, [-0.44, g + 0.15, -0.46], [0.44, g + 0.85, -0.40], WOOD);
            let out = tools_out(y, farm);
            let rack = [Gear::Hoe, Gear::Rake, Gear::Spade, Gear::Fork, Gear::Scythe, Gear::Flail];
            for (k, gear) in rack.iter().enumerate() {
                if out.contains(gear) {
                    continue;
                }
                let px = -0.34 + k as f32 * 0.136;
                s.limb(t, [px, g + 0.12, -0.37], [px + 0.02, g + 0.82, -0.37], 0.5, [0.55, 0.42, 0.27]);
                let head = if matches!(gear, Gear::Spade | Gear::Hoe) { [0.50, 0.50, 0.52] } else { [0.45, 0.38, 0.28] };
                s.bx(t, [px - 0.04, g + 0.10, -0.38], [px + 0.04, g + 0.22, -0.35], head);
            }
            // Can and seed bag on the floor when they are in.
            if !out.contains(&Gear::Can) {
                watering_can(s, t, 0.25, g, 0.12, [0.36, 0.42, 0.40]);
            }
            if !out.contains(&Gear::SeedBag) {
                s.lump(t, -0.22, 0.10, 0.09, 0.08, 0.20, [0.62, 0.55, 0.40]);
            }
            s.slab_shadow(sh, -0.52, -0.52, 0.52, 0.52, h0);
        }
        Prop::Butt => {
            s.pole(t, [0.0, g, 0.0], [0.0, g + 0.62, 0.0], 0.28, 0.30, [0.40, 0.27, 0.16]);
            for hy in [0.12, 0.48] {
                s.pole(t, [0.0, g + hy, 0.0], [0.0, g + hy + 0.04, 0.0], 0.305, 0.305, [0.30, 0.30, 0.32]);
            }
            s.disc(t, 0.0, g + 0.60, 0.0, 0.25, 9, WATER, 1.0);
            s.lozenge(sh, 0.0, 0.0, 0.30, 0.62, 0.30, 0.9);
        }
        Prop::Manure => {
            s.stone(t, 0.0, 0.0, 0.42, 0.34, 0.1, [0.24, 0.17, 0.11], 0xC801);
            s.stone(t, 0.18, 0.14, 0.24, 0.22, 0.2, [0.30, 0.22, 0.14], 0xC802);
            s.plume(t, 0.0, g + 0.36, 0.0, 3, 0.55, [0.70, 0.68, 0.64], 0.16, 0xC803);
        }
        Prop::Hay => {
            // A rick that builds through the summer and is eaten down
            // through the winter.
            let doy = y.day().rem_euclid(280) as f32 / 280.0;
            let full = 0.45 + 0.55 * (1.0 - ((doy - 0.62) * TAU).cos()) * 0.5;
            let h = 0.5 + 0.8 * full;
            // A round rick: a drum, a domed top and a pole through it.
            s.pole(t, [0.0, g, 0.0], [0.0, g + h * 0.62, 0.0], 0.40, 0.42, scale(STRAW, 0.90));
            s.stone(t, 0.0, 0.0, 0.42, h, 0.05, scale(STRAW, 0.98), 0xC810);
            s.limb(t, [0.0, g + h * 0.9, 0.0], [0.0, g + h + 0.22, 0.0], 0.6, DARK_WOOD);
            s.lozenge(sh, 0.0, 0.0, 0.42, h, 0.34, 1.0);
        }
        Prop::Cart => {
            s.bx(t, [-0.44, g + 0.32, -0.30], [0.44, g + 0.50, 0.30], WOOD);
            s.bx(t, [-0.46, g + 0.50, 0.28], [0.46, g + 0.62, 0.32], scale(WOOD, 0.9));
            for wz in [-0.33f32, 0.33] {
                s.face(t, [[-0.20, g + 0.42, wz], [0.20, g + 0.42, wz], [0.20, g, wz], [-0.20, g, wz]], V3::new(0.0, 0.0, wz.signum()), DARK_WOOD, true);
            }
            s.limb(t, [0.44, g + 0.40, 0.0], [0.95, g + 0.25, 0.0], 0.6, WOOD);
            s.slab_shadow(sh, -0.46, -0.32, 0.46, 0.32, 0.62);
        }
        Prop::Trough => {
            s.bx(t, [-0.45, g, -0.18], [0.45, g + 0.30, 0.18], WOOD);
            s.mat(t, -0.40, -0.13, 0.40, 0.13, 0.27, WATER);
        }
        Prop::Coop => {
            for (px, pz) in [(-0.34, -0.30), (0.34, -0.30), (-0.34, 0.30), (0.34, 0.30)] {
                s.limb(t, [px, g, pz], [px, g + 0.25, pz], 0.5, DARK_WOOD);
            }
            s.bx(t, [-0.40, g + 0.25, -0.34], [0.40, g + 0.70, 0.34], [0.52, 0.40, 0.26]);
            s.face(t, [[-0.46, g + 0.70, -0.40], [0.46, g + 0.70, -0.40], [0.46, g + 0.92, 0.0], [-0.46, g + 0.92, 0.0]], V3::new(0.0, 0.8, -0.6), [0.46, 0.33, 0.22], false);
            s.face(t, [[-0.46, g + 0.92, 0.0], [0.46, g + 0.92, 0.0], [0.46, g + 0.70, 0.40], [-0.46, g + 0.70, 0.40]], V3::new(0.0, 0.8, 0.6), [0.50, 0.36, 0.24], false);
            s.bx(t, [-0.08, g + 0.30, 0.34], [0.08, g + 0.48, 0.36], [0.12, 0.09, 0.07]);
            s.limb(t, [0.0, g + 0.02, 0.62], [0.0, g + 0.30, 0.36], 0.6, WOOD);
            s.slab_shadow(sh, -0.46, -0.40, 0.46, 0.40, 0.92);
        }
        Prop::Rack => {
            for px in [-0.40f32, 0.40] {
                s.limb(t, [px, g, 0.0], [px, g + 0.95, 0.0], 0.6, DARK_WOOD);
            }
            for hy in [0.55f32, 0.90] {
                s.limb(t, [-0.42, g + hy, 0.0], [0.42, g + hy, 0.0], 0.5, WOOD);
                // Bundles drying on the rail: onions, herbs, flax.
                for k in 0..5 {
                    let px = -0.32 + k as f32 * 0.16;
                    let col = match (k + (hy * 10.0) as usize) % 3 {
                        0 => [0.70, 0.52, 0.30],
                        1 => [0.44, 0.52, 0.28],
                        _ => [0.66, 0.60, 0.40],
                    };
                    s.card(t, px, g + hy - 0.22, 0.02, 0.04, 0.20, col);
                }
            }
        }
        Prop::Scarecrow => {
            let swing = (s.wave * 1.1 + s.wx as f32).sin() * 0.05 * (0.4 + y.wind);
            s.limb(t, [0.0, g, 0.0], [0.0, g + 1.25, 0.0], 0.6, DARK_WOOD);
            s.limb(t, [-0.40, g + 0.95 + swing, 0.0], [0.40, g + 0.95 - swing, 0.0], 0.6, DARK_WOOD);
            s.bx(t, [-0.13, g + 0.55, -0.07], [0.13, g + 0.98, 0.07], [0.46, 0.22, 0.18]);
            s.bx(t, [-0.08, g + 1.00, -0.07], [0.08, g + 1.16, 0.07], [0.82, 0.74, 0.52]);
            s.bx(t, [-0.20, g + 1.15, -0.18], [0.20, g + 1.18, 0.18], [0.60, 0.50, 0.28]);
            s.bx(t, [-0.09, g + 1.18, -0.08], [0.09, g + 1.28, 0.08], [0.56, 0.47, 0.26]);
            for d in [-1.0f32, 1.0] {
                s.limb(t, [d * 0.40, g + 0.95 - d * swing, 0.0], [d * 0.44, g + 0.84, 0.02], 0.5, STRAW);
            }
            s.lozenge(sh, 0.0, 0.0, 0.18, 1.2, 0.10, 0.6);
        }
    }
}

/// The ox and the cow in the pen. The ox is out at the plough when a
/// farmer is ploughing.
fn beasts<SH, G>(s: &Site<SH, G>, t: &mut Mesh, sh: &mut Mesh, y: &Yard, farm: &Farm)
where
    SH: Fn(V3, [f32; 3], f32) -> [f32; 3],
    G: Fn(f32, f32) -> f32,
{
    let (x0, z0, x1, z1) = farm.pen;
    let (w, d) = ((x1 - x0 + 1) as f32, (z1 - z0 + 1) as f32);
    let ploughing = (0..farm.farmers).any(|k| life::farmer_at(farm, k, y.clock, y.seed).is_some_and(|p| p.act == Act::Plough));
    let slow = (y.clock / 40.0) as f32;
    let ox = [0.46, 0.32, 0.20];
    let cow = [0.80, 0.76, 0.68];
    for (k, col) in [(0u32, ox), (1, cow)] {
        if k == 0 && ploughing {
            continue;
        }
        let a = slow * 0.3 + k as f32 * 2.3 + r01(farm.town.0, farm.town.1, 0xC900 + k) * TAU;
        let (cx, cz) = (w * (0.3 + 0.4 * k as f32) - 0.5, d * 0.5 - 0.5 + (a * 0.5).sin() * d * 0.2);
        beast(s, t, sh, cx, cz, (a.cos(), a.sin()), col, 1.0, s.wave + k as f32);
    }
}

/// A four-legged beast stood at model `(x, z)`, facing `(fx, fz)`.
#[allow(clippy::too_many_arguments)]
pub(super) fn beast<SH, G>(s: &Site<SH, G>, t: &mut Mesh, sh: &mut Mesh, x: f32, z: f32, face: (f32, f32), col: [f32; 3], size: f32, ph: f32)
where
    SH: Fn(V3, [f32; 3], f32) -> [f32; 3],
    G: Fn(f32, f32) -> f32,
{
    let g = s.g(x, z);
    let (fx, fz) = face;
    let l = fx.hypot(fz).max(1e-3);
    let (fx, fz) = (fx / l, fz / l);
    let k = size;
    let leg = 0.30 * k;
    s.blk(t, [x, g + leg + 0.14 * k, z], [0.15 * k, 0.14 * k, 0.32 * k], (fx, fz), col);
    let (hx, hz) = (x + fx * 0.38 * k, z + fz * 0.38 * k);
    let bob = (ph * 0.7).sin() * 0.03;
    s.blk(t, [hx, g + leg + 0.20 * k + bob, hz], [0.08 * k, 0.08 * k, 0.10 * k], (fx, fz), scale(col, 0.9));
    let (rx, rz) = (-fz, fx);
    for (a, b) in [(1.0f32, 1.0f32), (-1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)] {
        let px = x + rx * a * 0.10 * k + fx * b * 0.22 * k;
        let pz = z + rz * a * 0.10 * k + fz * b * 0.22 * k;
        s.limb(t, [px, s.g(px, pz), pz], [px, g + leg + 0.02, pz], 0.6, scale(col, 0.7));
    }
    s.lozenge(sh, x, z, 0.30 * k, leg + 0.28 * k, 0.16 * k, 0.8);
}

/// Hens scratching about the run.
fn hens<SH, G>(s: &Site<SH, G>, t: &mut Mesh, sh: &mut Mesh, y: &Yard, farm: &Farm)
where
    SH: Fn(V3, [f32; 3], f32) -> [f32; 3],
    G: Fn(f32, f32) -> f32,
{
    let (x0, z0, x1, z1) = farm.run;
    let (w, d) = ((x1 - x0 + 1) as f32, (z1 - z0 + 1) as f32);
    let hour = (y.clock / 60.0).rem_euclid(24.0);
    if !(5.5..20.5).contains(&hour) {
        return; // Shut in the coop.
    }
    let _ = sh;
    for k in 0..life::HENS as u32 {
        let ph = (y.clock / 3.0) as f32 * (0.7 + 0.1 * k as f32) + k as f32 * 1.7;
        let cx = (0.2 + 0.6 * r01(farm.town.0, k as i32, 0xCA00).max(0.0)) * w - 0.5 + (ph * 0.37).sin() * 0.35;
        let cz = (0.2 + 0.6 * r01(farm.town.1, k as i32, 0xCA10)) * d - 0.5 + (ph * 0.29).cos() * 0.35;
        let cx = cx.clamp(0.0, w - 1.0);
        let cz = cz.clamp(0.0, d - 1.0);
        let g = s.g(cx, cz);
        let peck = ((ph * 2.3).sin() > 0.6) as u8 as f32 * 0.05;
        let col = if k % 2 == 0 { [0.62, 0.40, 0.22] } else { [0.88, 0.84, 0.76] };
        let (fx, fz) = ((ph * 0.37).cos(), -(ph * 0.29).sin());
        s.blk(t, [cx, g + 0.10, cz], [0.06, 0.06, 0.08], (fx, fz), col);
        s.blk(t, [cx + fx * 0.08, g + 0.17 - peck, cz + fz * 0.08], [0.035, 0.04, 0.035], (fx, fz), col);
        s.bx(t, [cx + fx * 0.08 - 0.012, g + 0.20 - peck, cz + fz * 0.08 - 0.012], [cx + fx * 0.08 + 0.012, g + 0.23 - peck, cz + fz * 0.08 + 0.012], [0.74, 0.16, 0.12]);
    }
}

fn watering_can<SH, G>(s: &Site<SH, G>, t: &mut Mesh, x: f32, y: f32, z: f32, col: [f32; 3])
where
    SH: Fn(V3, [f32; 3], f32) -> [f32; 3],
    G: Fn(f32, f32) -> f32,
{
    s.bx(t, [x - 0.07, y, z - 0.06], [x + 0.07, y + 0.14, z + 0.06], col);
    s.limb(t, [x + 0.06, y + 0.04, z], [x + 0.18, y + 0.16, z], 0.5, scale(col, 0.9));
    s.limb(t, [x - 0.05, y + 0.14, z], [x + 0.05, y + 0.20, z], 0.5, scale(col, 0.8));
}

// ---- the farmer's kit ------------------------------------------------------------

/// What a farmer carries beyond the figure's own tool, drawn after
/// `person` in the same frame (`f` is the figure just drawn): the can,
/// the seed bag, the basket, the barrow, the ox at the plough and the
/// lantern after dusk. The hat is the figure's own `Hat::Straw`.
/// FARM HOOK for the walkers loop.
pub(super) fn gear<SH, G>(s: &Site<SH, G>, t: &mut Mesh, sh: &mut Mesh, gl: &mut Mesh, w: &crate::wayfarer::Walker, f: &Folk)
where
    SH: Fn(V3, [f32; 3], f32) -> [f32; 3],
    G: Fn(f32, f32) -> f32,
{
    let (act, gear) = life::unchore(w.chore);
    // `person`'s own frame: up in fractions of `tall`, across and fore
    // through `build`, riding the same bob and sway.
    let (ox, oz) = f.off;
    let base = s.g(ox, oz);
    let (hs, ws) = (f.tall, f.tall * f.build);
    let (fx, fz) = f.face;
    let (rx, rz) = (-fz, fx);
    let bob = f.gait * 0.050 * hs * (1.0 - (f.step * 2.0).cos());
    let sway = f.gait * 0.045 * f.step.sin();
    let lean = f.gait * 0.04;
    let at = |a: f32, u: f32, d: f32| {
        let a = (a + if u > 0.12 { sway } else { 0.0 }) * ws;
        let d = (d + lean * u) * ws;
        [ox + rx * a + fx * d, base + bob + u * hs, oz + rz * a + fz * d]
    };
    // The working hand, as `person` places it, and the free one at the
    // other side hanging.
    let (ga, gu, gd) = f.kit.hand(f.work).map(|(a, u, d)| (a, u - 0.09, d + 0.01)).unwrap_or((ARM_OUT, ARM_UP - 0.09, 0.0));
    let grip = at(ga, gu, gd);
    let free = at(-ARM_OUT, ARM_UP - 0.10, 0.03);
    let ground = base;
    match gear {
        Gear::Can => {
            // Hung from the hand; tipped forward and lowered to pour.
            let pour = act == Act::Water;
            let c = at(ga, gu - if pour { 0.12 } else { 0.10 }, gd + if pour { 0.10 } else { 0.04 });
            let col = [0.36, 0.46, 0.44];
            s.bx(t, [c[0] - 0.065, c[1] - 0.07, c[2] - 0.065], [c[0] + 0.065, c[1] + 0.06, c[2] + 0.065], col);
            // Spout forward, rose at its end, handle up to the hand.
            let rose = [c[0] + fx * 0.20, c[1] + if pour { -0.02 } else { 0.08 }, c[2] + fz * 0.20];
            s.limb(t, [c[0] + fx * 0.05, c[1] - 0.03, c[2] + fz * 0.05], rose, 0.5, scale(col, 0.9));
            s.limb(t, [c[0], c[1] + 0.06, c[2]], grip, 0.5, scale(col, 0.8));
            if pour {
                // The rose's spray, falling ahead of him on to the row.
                let ph = (w.walked * 5.0).fract();
                for k in 0..4 {
                    let q = (k as f32 + ph) / 4.0;
                    let p = at(ga + 0.03, (gu - 0.16) * (1.0 - q), gd + 0.30 + 0.10 * q);
                    s.glow(gl, p[0], p[1].max(ground + 0.02), p[2], PX, [0.70, 0.82, 0.92], 0.6);
                }
            }
        }
        Gear::SeedBag => {
            // Slung on the free hip, strap over the far shoulder.
            let c = at(-ARM_OUT - 0.03, 0.26, 0.07);
            s.bx(t, [c[0] - 0.07, c[1] - 0.08, c[2] - 0.06], [c[0] + 0.07, c[1] + 0.07, c[2] + 0.06], [0.64, 0.56, 0.40]);
            s.limb(t, [c[0], c[1] + 0.07, c[2]], at(ARM_OUT * 0.7, 0.46, 0.02), 0.5, [0.40, 0.30, 0.20]);
            if act == Act::Broadcast && f.work.sin() > 0.2 {
                // The cast, a fan of seed off the throwing hand.
                for k in 0..5 {
                    let q = k as f32 / 4.0;
                    let p = at(ga + 0.10 + 0.25 * q, gu - 0.05 - 0.20 * q, gd + 0.20 + 0.15 * (k as f32 * 1.7).sin().abs());
                    s.glow(gl, p[0], p[1], p[2], PX * 0.6, [0.84, 0.76, 0.50], 0.75);
                }
            }
        }
        Gear::Basket | Gear::Sack => {
            // At the hand, low at the hip: a crop picked goes into it.
            let c = at(ga + 0.03, gu - 0.09, gd + 0.04);
            if gear == Gear::Basket {
                s.pole(t, [c[0], c[1] - 0.08, c[2]], [c[0], c[1] + 0.05, c[2]], 0.085, 0.11, [0.50, 0.36, 0.20]);
                s.limb(t, [c[0] - 0.08, c[1] + 0.05, c[2]], [c[0], c[1] + 0.13, c[2]], 0.5, [0.50, 0.38, 0.22]);
                s.limb(t, [c[0], c[1] + 0.13, c[2]], [c[0] + 0.08, c[1] + 0.05, c[2]], 0.5, [0.50, 0.38, 0.22]);
            } else {
                s.bx(t, [c[0] - 0.07, c[1] - 0.09, c[2] - 0.06], [c[0] + 0.07, c[1] + 0.06, c[2] + 0.06], [0.68, 0.61, 0.45]);
            }
        }
        Gear::Bucket => {
            let c = at(ga, gu - 0.12, gd + 0.02);
            s.pole(t, [c[0], c[1] - 0.07, c[2]], [c[0], c[1] + 0.04, c[2]], 0.055, 0.07, [0.44, 0.34, 0.22]);
            s.limb(t, [c[0], c[1] + 0.04, c[2]], grip, 0.5, DARK_WOOD);
        }
        Gear::Barrow => {
            // Both handles at the hands, the tray ahead, wheel in front.
            let h = [at(ARM_OUT, ARM_UP - 0.10, 0.18), at(-ARM_OUT, ARM_UP - 0.10, 0.18)];
            let tip = |a: f32| [h[0][0] + fx * 0.55 + rx * a, ground + 0.30, h[0][2] + fz * 0.55 + rz * a];
            let mid = [(h[0][0] + h[1][0]) * 0.5 + fx * 0.55, ground + 0.22, (h[0][2] + h[1][2]) * 0.5 + fz * 0.55];
            for (i, hp) in h.iter().enumerate() {
                let off = if i == 0 { 0.0 } else { -2.0 * ARM_OUT * ws };
                s.limb(t, *hp, tip(off), 0.6, WOOD);
            }
            s.bx(t, [mid[0] - 0.14, mid[1], mid[2] - 0.14], [mid[0] + 0.14, mid[1] + 0.14, mid[2] + 0.14], WOOD);
            s.bx(t, [mid[0] - 0.11, mid[1] + 0.14, mid[2] - 0.11], [mid[0] + 0.11, mid[1] + 0.18, mid[2] + 0.11], [0.40, 0.30, 0.20]);
            s.lump(t, mid[0] + fx * 0.22, mid[2] + fz * 0.22, 0.05, 0.05, 0.12, DARK_WOOD);
        }
        Gear::Plough => {
            // The ox ahead in the furrow, the plough between them, its
            // stilts in both hands.
            let (bx, bz) = (ox + fx * 1.05, oz + fz * 1.05);
            beast(s, t, sh, bx, bz, f.face, [0.34, 0.22, 0.14], 1.0, w.walked);
            let share = at(0.0, 0.03, 0.40);
            for a in [ARM_OUT, -ARM_OUT] {
                s.limb(t, at(a, ARM_UP - 0.10, 0.16), share, 1.0, DARK_WOOD);
            }
            s.limb(t, share, [bx - fx * 0.32, ground + 0.36, bz - fz * 0.32], 0.9, DARK_WOOD);
            s.limb(t, share, at(0.0, -0.02, 0.56), 1.4, [0.30, 0.30, 0.33]);
        }
        _ => {}
    }
    match act {
        Act::Stook if gear == Gear::None => {
            // A sheaf in the arms.
            let c = at(0.0, ARM_UP - 0.05, 0.18);
            s.limb(t, [c[0], c[1] - 0.14, c[2]], [c[0], c[1] + 0.16, c[2]], 1.6, [0.78, 0.66, 0.36]);
        }
        Act::Shoo => {
            // The birds he put up off the crop, wheeling away.
            for k in 0..4 {
                let ph = (w.walked * 0.9 + k as f32 * 0.25).fract();
                let (bx, bz) = (ox + fx * (0.6 + ph * 1.6) + rx * (k as f32 - 1.5) * 0.3, oz + fz * (0.6 + ph * 1.6) + rz * (k as f32 - 1.5) * 0.3);
                let flap = if (w.walked * 9.0 + k as f32).sin() > 0.0 { 0.05 } else { -0.03 };
                let y = ground + 0.5 + ph * 1.4;
                s.limb(t, [bx - 0.07, y + flap, bz], [bx, y, bz], 0.5, [0.12, 0.11, 0.12]);
                s.limb(t, [bx, y, bz], [bx + 0.07, y + flap, bz], 0.5, [0.12, 0.11, 0.12]);
            }
        }
        _ => {}
    }
    // A lantern after dark in the free hand, unless a barrow or the
    // plough has both.
    if s.dusk() > 0.4 && !matches!(gear, Gear::Barrow | Gear::Plough | Gear::SeedBag) {
        let c = [free[0], free[1] - 0.06, free[2]];
        s.limb(t, free, c, 0.5, [0.20, 0.18, 0.16]);
        s.bx(t, [c[0] - 0.035, c[1] - 0.09, c[2] - 0.035], [c[0] + 0.035, c[1], c[2] + 0.035], [0.95, 0.78, 0.40]);
        s.glow(gl, c[0], c[1] - 0.045, c[2], 0.12, [1.0, 0.80, 0.45], 0.35 * s.dusk());
        s.flame(t, c[0], c[1] - 0.045, c[2], [1.0, 0.75, 0.40], 3.0);
    }
}

// ---- the store -----------------------------------------------------------------

/// The crop store: an open-fronted shed of posts and a pent roof, its
/// floor stacked with crates, sacks and baskets as full as the store is.
/// `site` is centred on the building's door cell.
pub(super) fn store<SH, G>(s: &Site<SH, G>, t: &mut Mesh, sh: &mut Mesh, y: &Yard, b: &crate::world::Build, floor: f32)
where
    SH: Fn(V3, [f32; 3], f32) -> [f32; 3],
    G: Fn(f32, f32) -> f32,
{
    let Some(farm) = y.farms.iter().find(|f| f.store.x0 == b.x0 && f.store.y0 == b.y0) else { return };
    // Model frame: door cell's middle is the origin; the store runs
    // back from it, away from the step.
    let north = b.door.1 == b.y0;
    let dz = if north { 1.0 } else { -1.0 };
    let (w, d) = (b.w() as f32, b.h() as f32);
    let xl = (b.x0 - b.door.0) as f32 - 0.5;
    let xr = xl + w;
    let front = 0.5 * -dz;
    let back = front + dz * d;
    let (z0, z1) = (front.min(back), front.max(back));
    let fl = floor - s.gy;
    let (hf, hb) = (fl + 1.45, fl + 2.25);
    // Plank floor.
    s.bx(t, [xl, fl - 0.05, z0], [xr, fl + 0.06, z1], [0.44, 0.32, 0.20]);
    // Back and side walls of boards; the front stands open. Facing away
    // from the camera, the walls stop at the rail so the stock shows.
    let wall = if north { fl + 0.55 } else { hb };
    let side = if north { fl + 0.55 } else { (hf + hb) * 0.5 };
    s.bx(t, [xl, fl, back - dz * 0.08], [xr, wall, back], [0.46, 0.34, 0.22]);
    s.bx(t, [xl, fl, z0], [xl + 0.08, side, z1], [0.43, 0.31, 0.20]);
    s.bx(t, [xr - 0.08, fl, z0], [xr, side, z1], [0.43, 0.31, 0.20]);
    if north {
        for px in [xl + 0.06, (xl + xr) * 0.5, xr - 0.06] {
            s.limb(t, [px, fl, back - dz * 0.05], [px, hb, back - dz * 0.05], 0.8, DARK_WOOD);
        }
    }
    for px in [xl + 0.06, (xl + xr) * 0.5, xr - 0.06] {
        s.limb(t, [px, fl, front + dz * 0.05], [px, hf, front + dz * 0.05], 0.8, DARK_WOOD);
    }
    // Pent roof, falling to the front.
    let n = if north { V3::new(0.0, 0.9, -0.42) } else { V3::new(0.0, 0.9, 0.42) };
    s.face(t, [[xl - 0.15, hb + 0.05, back + dz * 0.15], [xr + 0.15, hb + 0.05, back + dz * 0.15], [xr + 0.15, hf, front - dz * 0.25], [xl - 0.15, hf, front - dz * 0.25]], n, [0.62, 0.50, 0.28], false);
    s.face(t, [[xl - 0.15, hf, front - dz * 0.25], [xr + 0.15, hf, front - dz * 0.25], [xr + 0.15, hf - 0.08, front - dz * 0.25], [xl - 0.15, hf - 0.08, front - dz * 0.25]], V3::new(0.0, 0.0, -dz), [0.46, 0.38, 0.20], false);
    // A board over the counter with the town's colour.
    s.bx(t, [-0.45, hf - 0.35, front - dz * 0.02], [0.45, hf - 0.12, front + dz * 0.02], [0.62, 0.50, 0.30]);
    // The counter at the door.
    s.bx(t, [-0.42, fl, front + dz * 0.10], [0.42, fl + 0.55, front + dz * 0.40], [0.50, 0.36, 0.22]);
    // Fill: what is in, over what the store holds at most.
    let day = y.day();
    let from = ((day - life::KEEP_DAYS + 1).max(0) as f64 * life::DAY) as u64;
    let got = life::deposited(farm, y.clock, y.seed);
    let taken: u32 = y.taken.iter().filter(|e| e.0 == farm.town && e.1 >= from).map(|e| e.2).sum();
    let have: u32 = got.iter().map(|g| g.1).sum::<u32>().saturating_sub(taken);
    let cap = (life::weekly_yield(farm) * 2).max(1);
    let fill = (have as f32 / cap as f32).clamp(0.0, 1.0);
    let slots = ((w - 1.0) * (d - 1.0) * 2.0) as usize;
    let shown = (fill * slots as f32).round() as usize;
    let mut k = 0;
    'fill: for row in 0..((d - 1.0) as i32 * 2) {
        for col in 0..((w - 1.0) as i32) {
            if k >= shown {
                break 'fill;
            }
            let item = got.get(k % got.len().max(1)).map(|g| g.0).unwrap_or(crate::crops::EGGS);
            let colr = crate::crops::by_id(item).map(|c| c.fruit).unwrap_or([0.86, 0.80, 0.66]);
            let cx = xl + 0.5 + 0.25 + col as f32;
            let cz = back - dz * (0.55 + row as f32 * 0.5);
            let hgt = fl + 0.06;
            match k % 3 {
                0 => {
                    // A crate, heaped.
                    s.bx(t, [cx - 0.20, hgt, cz - 0.17], [cx + 0.20, hgt + 0.28, cz + 0.17], [0.52, 0.38, 0.22]);
                    s.bx(t, [cx - 0.17, hgt + 0.28, cz - 0.14], [cx + 0.17, hgt + 0.34, cz + 0.14], colr);
                }
                1 => {
                    // Sacks, two leaning.
                    s.bx(t, [cx - 0.18, hgt, cz - 0.12], [cx - 0.02, hgt + 0.34, cz + 0.12], [0.70, 0.63, 0.46]);
                    s.bx(t, [cx + 0.01, hgt, cz - 0.12], [cx + 0.18, hgt + 0.30, cz + 0.12], [0.64, 0.57, 0.40]);
                }
                _ => {
                    // A basket brimming.
                    s.pole(t, [cx, hgt, cz], [cx, hgt + 0.20, cz], 0.15, 0.18, [0.62, 0.48, 0.28]);
                    s.disc(t, cx, hgt + 0.21, cz, 0.15, 7, colr, 1.0);
                }
            }
            k += 1;
        }
    }
    s.slab_shadow(sh, xl - 0.15, z0, xr + 0.15, z1, hb);
}

/// The hut's lantern by the door after dark, when the farmer is home.
pub(super) fn hut_lamp<SH, G>(s: &Site<SH, G>, t: &mut Mesh, gl: &mut Mesh, floor: f32)
where
    SH: Fn(V3, [f32; 3], f32) -> [f32; 3],
    G: Fn(f32, f32) -> f32,
{
    if s.dusk() < 0.3 {
        return;
    }
    let y = floor - s.gy + 1.05;
    s.bx(t, [0.32, y - 0.06, 0.52], [0.40, y + 0.06, 0.58], [0.95, 0.78, 0.40]);
    s.glow(gl, 0.36, y, 0.58, 0.14, [1.0, 0.80, 0.45], 0.4 * s.dusk());
    s.flame(t, 0.36, y, 0.58, [1.0, 0.75, 0.40], 4.0);
}
