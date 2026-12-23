//! Furniture meshes, one builder per `interior::Furn`.
//!
//! Every builder draws one piece in its own frame: origin at the middle
//! of its footprint on the floor it stands on, +z out of its front (the
//! way `Item::face` points), +x to its right as seen from the front,
//! y up, all in tiles. `Site::turn` does the rotation, so a builder never
//! thinks about which wall it is against. Half the footprint is
//! `Furn::size() / SUB / 2` across and deep, and the back of a piece
//! against a wall is at `z = -hz`.
//!
//! Scale: a person is `FOLK_H` (1.08) tall, so a tile is about a metre
//! and a half and a cell half a metre. A table top is at 0.46, a chair
//! seat at 0.26, a bed's mattress at 0.27.
//!
//! To add a piece: a variant in `interior::Furn` (its size, height and
//! words there), a method here, an arm in `Site::furnish`.

use super::*;
use crate::interior::{Furn, Item, BED_TOP, SEAT, STAND_TOP, SUB, TABLE_TOP};

// ---- trade ----
mod trade;
// ---- end trade ----
// ---- fishing trade ----
mod fishing;

/// A house's colours for its furniture, rolled once per house.
#[derive(Clone, Copy)]
pub(crate) struct Look {
    pub oak: [f32; 3],
    pub dark: [f32; 3],
    pub pine: [f32; 3],
    pub linen: [f32; 3],
    pub quilt: [[f32; 3]; 2],
    pub rag: [[f32; 3]; 3],
    pub iron: [f32; 3],
    pub copper: [f32; 3],
    pub crock: [f32; 3],
    pub plate: [f32; 3],
    pub straw: [f32; 3],
    pub brick: [f32; 3],
    pub stone: [f32; 3],
    /// Wall head over the floor, for anything that runs up to it.
    pub head: f32,
    /// 0 by day, 1 at night: candles are lit after dark.
    pub night: f32,
    pub wave: f32,
}

impl Look {
    pub fn new(key: u32, x: i32, y: i32, brick: [f32; 3], stone: [f32; 3], head: f32, night: f32, wave: f32) -> Self {
        let r = |s: u32| r01(x, y, key ^ s);
        let pick = |s: u32, v: &[[f32; 3]]| v[((r(s) * v.len() as f32) as usize).min(v.len() - 1)];
        const QUILTS: [[f32; 3]; 6] = [
            [0.62, 0.24, 0.20],
            [0.26, 0.33, 0.54],
            [0.70, 0.55, 0.26],
            [0.34, 0.46, 0.31],
            [0.55, 0.36, 0.50],
            [0.72, 0.68, 0.58],
        ];
        let q0 = pick(0x11, &QUILTS);
        let mut q1 = pick(0x12, &QUILTS);
        if q1 == q0 {
            q1 = [0.82, 0.78, 0.68];
        }
        Look {
            oak: jit([0.45, 0.31, 0.19], x, y, key ^ 0x21, 0.10),
            dark: jit([0.29, 0.19, 0.12], x, y, key ^ 0x22, 0.10),
            pine: jit([0.64, 0.49, 0.32], x, y, key ^ 0x23, 0.08),
            linen: [0.84, 0.81, 0.72],
            quilt: [q0, q1],
            rag: [pick(0x31, &QUILTS), pick(0x32, &QUILTS), pick(0x33, &QUILTS)],
            iron: [0.17, 0.17, 0.19],
            copper: [0.70, 0.42, 0.24],
            crock: jit([0.66, 0.50, 0.36], x, y, key ^ 0x24, 0.08),
            plate: [0.86, 0.86, 0.84],
            straw: [0.74, 0.63, 0.38],
            brick,
            stone,
            head,
            night,
            wave,
        }
    }
}

fn k(c: [f32; 3], s: f32) -> [f32; 3] {
    [c[0] * s, c[1] * s, c[2] * s]
}

impl<SH, G> Site<'_, SH, G>
where
    SH: Fn(V3, [f32; 3], f32) -> [f32; 3],
    G: Fn(f32, f32) -> f32,
{
    /// Draw one placed piece. `self` is already centred on it and
    /// turned to its face.
    pub(super) fn furnish(&self, t: &mut Mesh, it: &Item, lk: &Look) {
        let (a, d) = it.kind.size();
        let (hx, hz) = (a as f32 / SUB as f32 * 0.5, d as f32 / SUB as f32 * 0.5);
        if it.solid && it.lift == 0.0 {
            self.contact(t, hx, hz);
        }
        match it.kind {
            Furn::Bed => self.fur_bed(t, hx, hz, lk, it.var),
            Furn::Cot => self.fur_cot(t, hx, hz, lk, it.var),
            Furn::Pallet => self.fur_pallet(t, hx, hz, lk, it.var),
            Furn::Table => self.fur_table(t, hx, hz, lk, it.var),
            Furn::Chair => self.fur_chair(t, lk, it.var),
            Furn::Stool => self.fur_stool(t, lk),
            Furn::Bench => self.fur_bench(t, hx, lk),
            Furn::Hearth => self.fur_hearth(t, hx, hz, lk, it.var),
            Furn::Stove => self.fur_stove(t, lk),
            Furn::FirePit => self.fur_firepit(t, lk),
            Furn::Cupboard => self.fur_cupboard(t, hx, hz, lk),
            Furn::Dresser => self.fur_dresser(t, hx, hz, lk, it.var),
            Furn::Shelf => self.fur_shelf(t, hx, hz, lk, it.var),
            Furn::Counter => self.fur_counter(t, hx, hz, lk, it.var),
            Furn::Barrel => self.fur_barrel(t, lk, it.var),
            Furn::Chest => self.fur_chest(t, lk),
            Furn::Rug => self.fur_rug(t, hx, hz, lk, it.var),
            Furn::SpinningWheel => self.fur_wheel(t, lk),
            Furn::Loom => self.fur_loom(t, hx, hz, lk),
            Furn::Washtub => self.fur_washtub(t, lk),
            Furn::Washstand => self.fur_washstand(t, lk),
            Furn::Plant => self.fur_plant(t, lk, it.var),
            Furn::Candle => self.fur_candle(t, lk),
            Furn::Lantern => self.fur_lantern(t, hz, lk),
            Furn::Hanging => self.fur_hanging(t, hx, hz, lk, it.var),
            Furn::Herbs => self.fur_herbs(t, hx, hz, lk, it.var),
            Furn::Stairs => self.fur_stairs(t, hx, hz, lk),
            Furn::Basket => self.fur_basket(t, lk),
            Furn::Sacks => self.fur_sacks(t, lk),
            Furn::Broom => self.fur_broom(t, hz, lk),
            Furn::Nets => self.fur_nets(t, hx, hz, lk),
            Furn::Nightstand => self.fur_nightstand(t, lk),
            // ---- sacred ----
            Furn::Pew => self.fur_pew(t, hx, hz, lk, it.var),
            Furn::Altar => self.fur_altar(t, hx, hz, lk, it.var),
            Furn::Dais => self.fur_dais(t, it, lk),
            Furn::AltarRail => self.fur_rail(t, hx, hz, lk),
            Furn::Pulpit => self.fur_pulpit(t, lk),
            Furn::Lectern => self.fur_lectern(t, lk),
            Furn::Font => self.fur_font(t, lk),
            Furn::CandleStand => self.fur_candlestand(t, lk, it.var),
            Furn::BellRope => self.fur_bellrope(t, lk, it.var),
            Furn::Ladder => self.fur_ladder(t, hz, lk),
            Furn::Vestments => self.fur_vestments(t, hx, hz, lk, it.var),
            Furn::Desk => self.fur_desk(t, hx, hz, lk),
            Furn::HymnBoard => self.fur_hymnboard(t, hz, lk, it.var),
            Furn::AlmsBox => self.fur_almsbox(t, lk),
            Furn::Banner => self.fur_banner(t, hx, hz, lk, it.var),
            Furn::Organ => self.fur_organ(t, hx, hz, lk),
            Furn::Harmonium => self.fur_harmonium(t, hx, hz, lk),
            Furn::Runner => self.fur_runner(t, it),
            Furn::Notices => self.fur_notices(t, hz, lk),
            Furn::Idol => self.fur_idol(t, lk, it.var),
            Furn::OfferingTable => self.fur_offering_table(t, hx, hz, lk),
            Furn::OfferingBowl => self.fur_offering_bowl(t, it.var),
            Furn::Incense => self.fur_incense(t, lk),
            Furn::Mat => self.fur_mat(t, hx, hz, lk),
            Furn::ShrineBell => self.fur_shrinebell(t, lk),
            Furn::Votives => self.fur_votives(t, hx, hz, lk, it.var),
            // ---- civic and roman ----
            Furn::Picture => self.fur_picture(t, hz, lk, it.var),
            Furn::Pegs => self.fur_pegs(t, hx, hz, lk, it.var),
            Furn::Boots => self.fur_boots(t, lk, it.var),
            Furn::Woodpile => self.fur_woodpile(t, hx, hz, lk),
            Furn::Cradle => self.fur_cradle(t, hx, hz, lk),
            Furn::Toys => self.fur_toys(t, lk, it.var),
            Furn::Bookshelf => self.fur_bookshelf(t, hx, hz, lk),
            Furn::Clutter => self.fur_clutter(t, lk, it.var),
            Furn::Clock => self.fur_clock(t, hz, lk),
            Furn::Settle => self.fur_settle(t, hx, hz, lk),
            Furn::Couch => self.fur_couch(t, hx, hz, lk, it.var),
            Furn::Mensa => self.fur_mensa(t, lk),
            Furn::Focus => self.fur_focus(t, hx, hz, lk),
            Furn::Quern => self.fur_quern(t, lk),
            Furn::Amphora => self.fur_amphora(t, hz, it.var),
            Furn::Brazier => self.fur_brazier(t, lk),
            Furn::Lararium => self.fur_lararium(t, hx, hz, lk),
            Furn::Fresco => self.fur_fresco(t, hx, hz, lk, it.var),
            Furn::Crates => self.fur_crates(t, hx, hz, lk, it.var),
            Furn::Rack => self.fur_rack(t, hx, hz, lk, it.var),
            Furn::Casks => self.fur_casks(t, hx, lk, it.var),
            Furn::Hoist => self.fur_hoist(t, hx, hz, lk),
            Furn::TallyDesk => self.fur_tally_desk(t, hx, hz, lk),
            Furn::Cart => self.fur_cart(t, hx, hz, lk),
            Furn::Boat => self.fur_boat(t, hx, hz, lk, it.var),
            Furn::Oars => self.fur_oars(t, hx, hz, lk),
            Furn::TarPot => self.fur_tarpot(t, lk),
            Furn::Rope => self.fur_rope(t),
            Furn::Workbench => self.fur_workbench(t, hx, hz, lk),
            Furn::Sail => self.fur_sail(t, hx, hz, lk),
            Furn::Bars => self.fur_bars(t, hx, lk),
            Furn::CellDoor => self.fur_celldoor(t, hx, lk),
            Furn::Bucket => self.fur_bucket(t, lk),
            Furn::WeaponRack => self.fur_weapons(t, hx, hz, lk),
            Furn::Keys => self.fur_keys(t, hz, lk),
            Furn::Shackles => self.fur_shackles(t, hz, lk),
            Furn::Slit => self.fur_slit(t, hz, lk),
            Furn::TrapLadder => self.fur_trap_ladder(t, hx, hz, lk),
            Furn::Horn => self.fur_horn(t, hz, lk),
            Furn::Arrows => self.fur_arrows(t, lk),
            Furn::SpiralStair => self.fur_spiral(t, hx, lk),
            Furn::OilCask => self.fur_oilcask(t, lk),
            Furn::LampBench => self.fur_lampbench(t, hx, hz, lk),
            Furn::Logbook => self.fur_logbook(t),
            // ---- trade ----
            Furn::Forge => self.fur_forge(t, hx, hz, lk, it.var),
            Furn::Bellows => self.fur_bellows(t, hx, hz, lk, it.var),
            Furn::Anvil => self.fur_anvil(t, lk),
            Furn::Quench => self.fur_quench(t, hx, hz, lk),
            Furn::Tools => self.fur_tools(t, hx, hz, lk, it.var),
            Furn::Vise => self.fur_vise(t, hx, hz, lk, it.var),
            Furn::Grindstone => self.fur_grindstone(t, hx, hz, lk),
            Furn::CoalBin => self.fur_coalbin(t, hx, hz, lk),
            Furn::BarStock => self.fur_barstock(t, hz, lk, it.var),
            Furn::Ironwork => self.fur_ironwork(t, hx, hz, lk, it.var),
            Furn::Apron => self.fur_apron(t, hz, lk),
            Furn::Swage => self.fur_swage(t, lk),
            Furn::Wheel => self.fur_wheel_cart(t, hz, lk),
            Furn::Scrap => self.fur_scrap(t, hx, hz, lk, it.var),
            Furn::Bar => self.fur_bar(t, hx, hz, lk, it.var),
            Furn::Taps => self.fur_taps(t, hx, hz, lk),
            Furn::Bottles => self.fur_bottles(t, hx, hz, lk, it.var),
            Furn::Spit => self.fur_spit(t, hx, hz, lk, it.var),
            Furn::Dartboard => self.fur_dartboard(t, hz, lk),
            Furn::Trophy => self.fur_trophy(t, hx, hz, lk),
            Furn::Music => self.fur_music(t, hx, hz, lk),
            Furn::Hatch => self.fur_hatch(t, hx, hz, lk),
            Furn::Mugs => self.fur_mugs(t, lk, it.var),
            Furn::Millstones => self.fur_millstones(t, hx, hz, lk, it.var),
            Furn::Shaft => self.fur_shaft(t, lk, it.var),
            Furn::SackHoist => self.fur_sack_hoist(t, hx, hz, lk, it.var),
            Furn::MillLadder => self.fur_mill_ladder(t, hz, lk),
            Furn::Scales => self.fur_scales(t, hx, hz, lk),
            Furn::Sieve => self.fur_sieve(t, hx, hz, lk),
            Furn::MillDesk => self.fur_mill_desk(t, hx, hz, lk),
            Furn::Flour => self.fur_flour(t, lk),
            Furn::Dust => self.fur_dust(t, hx, hz, it.var),
            // ---- end trade ----
            // ---- farm ----
            Furn::CatBasket => self.fur_cat_basket(t, lk, it.var),
            Furn::FarmTools => self.fur_farm_tools(t, hx, hz, lk),
            Furn::Churn => self.fur_churn(t, lk),
            // ---- fishing trade ----
            Furn::ShopCounter => self.fur_shop_counter(t, hx, hz, lk, it.var),
            Furn::RodRack => self.fur_rod_rack(t, hx, hz, lk, it.var),
            Furn::TackleShelf => self.fur_tackle_shelf(t, hx, hz, lk, it.var),
            Furn::LureCase => self.fur_lure_case(t, hx, hz, lk, it.var),
            Furn::Chalkboard => self.fur_chalkboard(t, hx, hz, lk, it.var),
            Furn::KnotBoard => self.fur_knot_board(t, hx, hz, lk),
            Furn::CastTank => self.fur_cast_tank(t, hx, hz, lk, it.var),
            Furn::TeachDesk => self.fur_teach_desk(t, hx, hz, lk),
        }
    }

    /// The darkening on the floor right under a piece, which is what
    /// stands it on the floor rather than floating over it.
    fn contact(&self, t: &mut Mesh, hx: f32, hz: f32) {
        let (x0, x1, z0, z1) = (-hx - 0.02, hx + 0.02, -hz - 0.02, hz + 0.02);
        t.quad_blend(
            [self.p(x0, 0.004, z0), self.p(x1, 0.004, z0), self.p(x1, 0.004, z1), self.p(x0, 0.004, z1)],
            [0.0; 3],
            0.22,
        );
    }

    /// A flat piece of something lying on a surface at `y`.
    fn top(&self, t: &mut Mesh, x0: f32, z0: f32, x1: f32, z1: f32, y: f32, col: [f32; 3]) {
        self.face(t, [[x0, y, z0], [x1, y, z0], [x1, y, z1], [x0, y, z1]], V3::new(0.0, 1.0, 0.0), col, false);
    }

    /// A thin upright panel on the front (+z) of something at `z`.
    fn front(&self, t: &mut Mesh, x0: f32, y0: f32, x1: f32, y1: f32, z: f32, col: [f32; 3]) {
        self.face(t, [[x0, y1, z], [x1, y1, z], [x1, y0, z], [x0, y0, z]], V3::new(0.0, 0.0, 1.0), col, true);
    }

    /// Four legs under a top.
    fn legs(&self, t: &mut Mesh, hx: f32, hz: f32, y: f32, r: f32, col: [f32; 3]) {
        for (sx, sz) in [(-1.0f32, -1.0f32), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
            let (x, z) = (sx * (hx - r), sz * (hz - r));
            self.bx(t, [x - r, 0.0, z - r], [x + r, y, z + r], col);
        }
    }

    fn fur_bed(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look, var: u32) {
        let wood = if var & 1 == 0 { lk.oak } else { lk.dark };
        let (q0, q1) = (lk.quilt[0], lk.quilt[1]);
        // Frame and the rails along the sides.
        self.bx(t, [-hx + 0.02, 0.0, -hz + 0.04], [hx - 0.02, 0.15, hz - 0.03], k(wood, 0.85));
        // Tick, then the quilt over the lower two thirds, hanging over
        // the sides.
        self.bx(t, [-hx + 0.05, 0.15, -hz + 0.07], [hx - 0.05, BED_TOP - 0.03, hz - 0.05], lk.linen);
        let qz = -hz + 0.40;
        self.bx(t, [-hx + 0.035, 0.11, qz], [hx - 0.035, BED_TOP, hz - 0.035], q0);
        // Patchwork on top: a check of the two colours.
        let (nx, nz) = (4, 4);
        for i in 0..nx {
            for j in 0..nz {
                if (i + j) % 2 == 0 {
                    continue;
                }
                let x0 = -hx + 0.035 + (2.0 * hx - 0.07) * i as f32 / nx as f32;
                let x1 = -hx + 0.035 + (2.0 * hx - 0.07) * (i + 1) as f32 / nx as f32;
                let z0 = qz + (hz - 0.035 - qz) * j as f32 / nz as f32;
                let z1 = qz + (hz - 0.035 - qz) * (j + 1) as f32 / nz as f32;
                self.top(t, x0, z0, x1, z1, BED_TOP + 0.002, q1);
            }
        }
        // The sheet turned down over the top of the quilt.
        self.bx(t, [-hx + 0.03, 0.12, qz - 0.05], [hx - 0.03, BED_TOP + 0.008, qz + 0.04], lk.linen);
        // Pillows: two on a wide bed.
        let n = if hx > 0.4 { 2 } else { 1 };
        for p in 0..n {
            let (x0, x1) = if n == 1 { (-hx + 0.08, hx - 0.08) } else if p == 0 { (-hx + 0.07, -0.03) } else { (0.03, hx - 0.07) };
            self.bx(t, [x0, BED_TOP - 0.03, -hz + 0.09], [x1, BED_TOP + 0.05, -hz + 0.27], [0.90, 0.88, 0.82]);
        }
        // Headboard against the wall, footboard, posts with knobs.
        self.bx(t, [-hx, 0.0, -hz], [hx, 0.56, -hz + 0.05], wood);
        self.bx(t, [-hx + 0.04, 0.30, -hz + 0.05], [hx - 0.04, 0.50, -hz + 0.055], k(wood, 0.78));
        self.bx(t, [-hx, 0.0, hz - 0.05], [hx, 0.36, hz], wood);
        for (x, z, y) in [(-hx + 0.03, -hz + 0.03, 0.66), (hx - 0.03, -hz + 0.03, 0.66), (-hx + 0.03, hz - 0.03, 0.44), (hx - 0.03, hz - 0.03, 0.44)] {
            self.bx(t, [x - 0.03, 0.0, z - 0.03], [x + 0.03, y, z + 0.03], k(wood, 0.92));
            self.bx(t, [x - 0.04, y, z - 0.04], [x + 0.04, y + 0.04, z + 0.04], k(wood, 1.1));
        }
    }

    fn fur_cot(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look, var: u32) {
        let wood = lk.pine;
        self.bx(t, [-hx + 0.04, 0.0, -hz + 0.03], [hx - 0.04, 0.14, hz - 0.03], k(wood, 0.85));
        self.bx(t, [-hx + 0.06, 0.14, -hz + 0.05], [hx - 0.06, 0.21, hz - 0.05], lk.linen);
        let q = lk.quilt[(var as usize >> 3) & 1];
        self.bx(t, [-hx + 0.05, 0.10, -hz + 0.32], [hx - 0.05, 0.225, hz - 0.04], q);
        self.bx(t, [-hx + 0.09, 0.20, -hz + 0.07], [hx - 0.09, 0.27, -hz + 0.23], [0.90, 0.88, 0.82]);
        self.bx(t, [-hx + 0.02, 0.0, -hz], [hx - 0.02, 0.40, -hz + 0.05], wood);
        self.bx(t, [-hx + 0.02, 0.0, hz - 0.05], [hx - 0.02, 0.28, hz], wood);
        if var & 4 != 0 {
            // A rag doll on the pillow.
            self.bx(t, [0.02, 0.27, -hz + 0.12], [0.10, 0.31, -hz + 0.20], lk.rag[0]);
            self.bx(t, [0.03, 0.31, -hz + 0.13], [0.09, 0.35, -hz + 0.19], [0.84, 0.70, 0.56]);
        }
    }

    fn fur_pallet(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look, var: u32) {
        let tick = k(lk.straw, 0.9);
        self.bx(t, [-hx + 0.06, 0.0, -hz + 0.06], [hx - 0.06, 0.08, hz - 0.06], tick);
        // Straw poking out at the seams.
        for i in 0..6 {
            let x = -hx + 0.08 + (2.0 * hx - 0.16) * r01(self.wx + i, self.wy, 0x5501);
            self.bx(t, [x - 0.01, 0.06, hz - 0.08], [x + 0.01, 0.09, hz - 0.03], lk.straw);
        }
        let wool = jit([0.47, 0.40, 0.33], self.wx, self.wy, 0x5502 ^ var, 0.12);
        self.bx(t, [-hx + 0.05, 0.03, -hz + 0.30], [hx - 0.05, 0.11, hz - 0.08], wool);
        self.bx(t, [-hx + 0.10, 0.07, -hz + 0.08], [hx - 0.10, 0.13, -hz + 0.22], k(wool, 1.2));
    }

    fn fur_table(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look, var: u32) {
        let wood = lk.oak;
        let y = TABLE_TOP;
        self.legs(t, hx - 0.03, hz - 0.03, y - 0.05, 0.03, k(wood, 0.78));
        // Apron under the top.
        self.bx(t, [-hx + 0.05, y - 0.10, -hz + 0.05], [hx - 0.05, y - 0.05, hz - 0.05], k(wood, 0.70));
        self.bx(t, [-hx + 0.01, y - 0.05, -hz + 0.01], [hx - 0.01, y, hz - 0.01], wood);
        // Board seams along the length.
        for j in 1..3 {
            let z = -hz + (2.0 * hz) * j as f32 / 3.0;
            self.top(t, -hx + 0.01, z - 0.006, hx - 0.01, z + 0.006, y + 0.001, k(wood, 0.72));
        }
        // What is on it: a loaf and a bowl, or a jug and two mugs.
        if var & 1 == 0 {
            self.bx(t, [-0.30, y, -0.08], [-0.12, y + 0.07, 0.04], [0.68, 0.48, 0.26]);
            self.pole(t, [0.22, y, 0.02], [0.22, y + 0.05, 0.02], 0.07, 0.09, lk.crock);
            self.disc(t, 0.22, y + 0.052, 0.02, 0.07, 8, k(lk.crock, 0.55), 1.0);
        } else {
            self.pole(t, [-0.24, y, 0.0], [-0.24, y + 0.14, 0.0], 0.05, 0.04, lk.crock);
            for x in [0.16f32, 0.30] {
                self.pole(t, [x, y, 0.06], [x, y + 0.06, 0.06], 0.03, 0.03, lk.plate);
            }
        }
    }

    fn fur_chair(&self, t: &mut Mesh, lk: &Look, var: u32) {
        let wood = if var & 2 == 0 { lk.oak } else { lk.pine };
        let s = 0.115;
        self.legs(t, s, s, SEAT - 0.03, 0.022, k(wood, 0.8));
        self.bx(t, [-s, SEAT - 0.03, -s], [s, SEAT, s], k(lk.straw, 0.85));
        // Ladder back behind the sitter, who faces +z.
        for x in [-s + 0.02, s - 0.02] {
            self.bx(t, [x - 0.022, 0.0, -s], [x + 0.022, 0.62, -s + 0.04], wood);
        }
        for y in [0.38f32, 0.47, 0.56] {
            self.bx(t, [-s + 0.02, y, -s + 0.005], [s - 0.02, y + 0.035, -s + 0.035], k(wood, 1.05));
        }
    }

    fn fur_stool(&self, t: &mut Mesh, lk: &Look) {
        let wood = lk.pine;
        for a in 0..3 {
            let ang = a as f32 * TAU / 3.0 + 0.5;
            let (x, z) = (ang.cos() * 0.08, ang.sin() * 0.08);
            self.pole(t, [x * 1.4, 0.0, z * 1.4], [x, SEAT - 0.04, z], 0.018, 0.018, k(wood, 0.8));
        }
        self.pole(t, [0.0, SEAT - 0.05, 0.0], [0.0, SEAT - 0.01, 0.0], 0.11, 0.11, wood);
        self.disc(t, 0.0, SEAT - 0.008, 0.0, 0.11, 9, k(wood, 1.12), 1.0);
    }

    fn fur_bench(&self, t: &mut Mesh, hx: f32, lk: &Look) {
        let wood = lk.oak;
        for x in [-hx + 0.10, hx - 0.10] {
            self.bx(t, [x - 0.03, 0.0, -0.10], [x + 0.03, SEAT - 0.04, 0.10], k(wood, 0.78));
        }
        self.bx(t, [-hx + 0.03, SEAT - 0.04, -0.12], [hx - 0.03, SEAT, 0.12], wood);
    }

    /// The chimney breast: masonry from the floor to the wall head with
    /// a fire in an arched opening on its front, a pot on a crane, a
    /// mantel shelf with crocks.
    fn fur_hearth(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look, var: u32) {
        let brick = lk.brick;
        // A hair under the wall head, whose top face it would share.
        let top = lk.head - 0.004;
        let (ow, oh) = (0.20, 0.44);
        // Jambs and the breast above the opening, laid in courses.
        // Each course a box a touch shallower than the last is deep, so
        // a line of mortar shadow shows between them, and the bricks of
        // a course told apart by colour.
        let course = |me: &Self, t: &mut Mesh, x0: f32, y0: f32, x1: f32, y1: f32| {
            let n = ((y1 - y0) / 0.07).ceil().max(1.0) as i32;
            for r in 0..n {
                let ya = y0 + (y1 - y0) * r as f32 / n as f32;
                let yb = y0 + (y1 - y0) * (r + 1) as f32 / n as f32;
                // Mortar top under the brick tops: coplanar, they z-fight.
                me.bx(t, [x0 + 0.006, ya, -hz + 0.006], [x1 - 0.006, yb - 0.006, hz - 0.006], k(brick, 0.62));
                let bw = 0.11;
                let mut x = x0 - if r % 2 == 0 { 0.0 } else { bw * 0.5 };
                let mut i = 0;
                while x < x1 - 0.005 {
                    let (a, b) = (x.max(x0), (x + bw).min(x1));
                    let c = jit(brick, me.wx * 7 + r * 13 + i, me.wy, 0x6611, 0.16);
                    me.bx(t, [a + 0.004, ya + 0.008, -hz], [b - 0.004, yb, hz], c);
                    x += bw;
                    i += 1;
                }
            }
        };
        course(self, t, -hx, 0.0, -ow, oh);
        course(self, t, ow, 0.0, hx, oh);
        course(self, t, -hx, oh, hx, top);
        // A plain arch over the fire: a darker soldier course.
        self.front(t, -ow - 0.02, oh - 0.06, ow + 0.02, oh, hz + 0.003, k(brick, 0.72));
        // The firebox: soot black, a back wall, the hearthstone.
        let soot = [0.06, 0.05, 0.05];
        self.front(t, -ow, 0.0, ow, oh, -hz + 0.16, soot);
        self.face(t, [[-ow, oh, -hz + 0.16], [-ow, oh, hz], [-ow, 0.0, hz], [-ow, 0.0, -hz + 0.16]], V3::new(1.0, 0.0, 0.0), [0.10, 0.08, 0.07], true);
        self.top(t, -ow, -hz + 0.16, ow, hz, 0.012, [0.20, 0.18, 0.17]);
        // Hearthstone apron in front.
        self.bx(t, [-hx - 0.04, 0.0, hz], [hx + 0.04, 0.025, hz + 0.16], k(lk.stone, 0.8));
        // Mantel shelf, and what is kept on it.
        self.bx(t, [-hx - 0.04, oh + 0.04, hz - 0.02], [hx + 0.04, oh + 0.08, hz + 0.08], lk.dark);
        for (i, x) in [-0.22f32, -0.05, 0.16].iter().enumerate() {
            let c = if i == 1 { lk.copper } else { lk.crock };
            self.pole(t, [*x, oh + 0.08, hz + 0.03], [*x, oh + 0.17 - 0.03 * i as f32, hz + 0.03], 0.035, 0.03, c);
        }
        // Logs and the fire.
        let lz = -hz + 0.30;
        self.pole(t, [-0.14, 0.04, lz], [0.12, 0.05, lz + 0.04], 0.035, 0.03, [0.28, 0.18, 0.10]);
        self.pole(t, [-0.10, 0.05, lz + 0.06], [0.15, 0.06, lz], 0.032, 0.03, [0.24, 0.15, 0.09]);
        let fl = 0.80 + 0.20 * (lk.wave * 1.7 + var as f32).sin();
        let fz = lz + 0.10;
        self.glow(t, 0.0, 0.08, fz, 0.09, [1.0, 0.55, 0.18], 0.95);
        self.glow(t, -0.03, 0.14 + 0.02 * fl, fz + 0.01, 0.05 * fl, [1.0, 0.82, 0.40], 0.95);
        self.glow(t, 0.05, 0.12, fz + 0.01, 0.04, [1.0, 0.72, 0.30], 0.85 * fl);
        self.glow(t, 0.0, 0.12, fz + 0.04, 0.20, [1.0, 0.50, 0.18], 0.18 * fl);
        self.flame(t, 0.0, 0.16, hz + 0.05, FIRE_LIGHT, 4.2);
        // The pot, hung from a crane off the left jamb.
        let iron = lk.iron;
        self.pole(t, [-ow + 0.02, oh - 0.08, lz + 0.04], [0.02, oh - 0.08, lz + 0.04], 0.012, 0.012, iron);
        self.pole(t, [0.0, oh - 0.08, lz + 0.04], [0.0, 0.22, lz + 0.04], 0.008, 0.008, iron);
        self.pole(t, [0.0, 0.12, lz + 0.04], [0.0, 0.22, lz + 0.04], 0.065, 0.075, iron);
        // Fire irons leaning by the right jamb.
        self.pole(t, [ow + 0.06, 0.0, hz + 0.05], [ow + 0.03, 0.30, hz + 0.02], 0.01, 0.01, iron);
    }

    fn fur_stove(&self, t: &mut Mesh, lk: &Look) {
        let iron = lk.iron;
        self.legs(t, 0.22, 0.12, 0.07, 0.02, iron);
        self.bx(t, [-0.24, 0.07, -0.13], [0.24, 0.40, 0.12], k(iron, 1.2));
        self.bx(t, [-0.26, 0.40, -0.14], [0.26, 0.43, 0.13], k(iron, 1.5));
        // Fire door with the glow showing round it.
        self.front(t, -0.10, 0.14, 0.10, 0.30, 0.122, [0.10, 0.09, 0.09]);
        self.front(t, -0.08, 0.16, 0.08, 0.19, 0.124, [1.0, 0.52, 0.18]);
        self.flame(t, 0.0, 0.2, 0.18, FIRE_LIGHT, 3.2);
        // Pipe up to the wall head, and the kettle.
        self.pole(t, [0.14, 0.43, -0.06], [0.14, lk.head, -0.06], 0.04, 0.04, k(iron, 1.3));
        self.pole(t, [-0.10, 0.43, 0.0], [-0.10, 0.53, 0.0], 0.06, 0.045, lk.copper);
    }

    fn fur_firepit(&self, t: &mut Mesh, lk: &Look) {
        let n = 9;
        for i in 0..n {
            let a = i as f32 * TAU / n as f32;
            let c = jit(k(lk.stone, 0.8), self.wx + i, self.wy, 0x6701, 0.12);
            self.stone_at(t, a.cos() * 0.22, 0.0, a.sin() * 0.22, 0.055, 0.06, 0.5, c, 0x6702 + i as u32);
        }
        self.disc(t, 0.0, 0.01, 0.0, 0.18, 10, [0.18, 0.16, 0.15], 1.0);
        self.pole(t, [-0.12, 0.03, -0.04], [0.12, 0.04, 0.05], 0.03, 0.03, [0.28, 0.18, 0.10]);
        self.pole(t, [-0.08, 0.04, 0.10], [0.10, 0.05, -0.08], 0.03, 0.03, [0.24, 0.15, 0.09]);
        let fl = 0.8 + 0.2 * (lk.wave * 1.9).sin();
        self.glow(t, 0.0, 0.08, 0.0, 0.09, [1.0, 0.55, 0.18], 0.95);
        self.glow(t, 0.0, 0.15 * fl + 0.02, 0.01, 0.05, [1.0, 0.82, 0.40], 0.9);
        self.glow(t, 0.0, 0.12, 0.02, 0.24, [1.0, 0.50, 0.18], 0.16 * fl);
        self.flame(t, 0.0, 0.18, 0.0, FIRE_LIGHT, 4.0);
        // A tripod and a pot over it.
        for a in [0.3f32, 2.4, 4.5] {
            self.pole(t, [a.cos() * 0.26, 0.0, a.sin() * 0.26], [0.0, 0.48, 0.0], 0.012, 0.01, lk.dark);
        }
        self.pole(t, [0.0, 0.48, 0.0], [0.0, 0.30, 0.0], 0.006, 0.006, lk.iron);
        self.pole(t, [0.0, 0.20, 0.0], [0.0, 0.30, 0.0], 0.07, 0.08, lk.iron);
    }

    fn fur_cupboard(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look) {
        let w = lk.dark;
        let h = 0.98;
        self.bx(t, [-hx + 0.02, 0.0, -hz], [hx - 0.02, h, hz - 0.03], w);
        self.bx(t, [-hx, h, -hz], [hx, h + 0.05, hz - 0.01], k(w, 1.15));
        // Two doors, panelled, and their knobs.
        let z = hz - 0.028;
        for (x0, x1) in [(-hx + 0.05, -0.01), (0.01, hx - 0.05)] {
            self.front(t, x0, 0.08, x1, h - 0.06, z, k(w, 1.18));
            self.front(t, x0 + 0.03, 0.12, x1 - 0.03, h - 0.10, z + 0.002, k(w, 0.95));
        }
        for x in [-0.04f32, 0.04] {
            self.bx(t, [x - 0.012, 0.50, z], [x + 0.012, 0.53, z + 0.02], lk.copper);
        }
    }

    fn fur_dresser(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look, var: u32) {
        let w = if var & 1 == 0 { lk.oak } else { lk.pine };
        let base = 0.44;
        // The cupboard base and its top.
        self.bx(t, [-hx + 0.02, 0.0, -hz], [hx - 0.02, base - 0.03, hz - 0.01], k(w, 0.9));
        self.bx(t, [-hx, base - 0.03, -hz], [hx, base, hz + 0.02], w);
        for i in 0..3 {
            let x0 = -hx + 0.05 + (2.0 * hx - 0.10) * i as f32 / 3.0;
            let x1 = -hx + 0.05 + (2.0 * hx - 0.10) * (i + 1) as f32 / 3.0 - 0.02;
            self.front(t, x0, 0.06, x1, base - 0.07, hz - 0.008, k(w, 1.08));
            self.bx(t, [(x0 + x1) * 0.5 - 0.01, 0.30, hz - 0.01], [(x0 + x1) * 0.5 + 0.01, 0.32, hz + 0.01], lk.iron);
        }
        // The rack: a back board, sides, two shelves of plates and jugs.
        let top = 1.06;
        let back = -hz + 0.03;
        self.bx(t, [-hx + 0.02, base, -hz], [hx - 0.02, top, back], k(w, 0.72));
        for x in [-hx + 0.02, hx - 0.05] {
            self.bx(t, [x, base, -hz], [x + 0.03, top, -hz + 0.13], w);
        }
        self.bx(t, [-hx, top, -hz], [hx, top + 0.04, -hz + 0.15], k(w, 1.1));
        for (si, y) in [0.66f32, 0.86].iter().enumerate() {
            self.bx(t, [-hx + 0.05, *y - 0.02, -hz], [hx - 0.05, *y, -hz + 0.12], w);
            // Plates stood on edge, leaning on the back board.
            let n = 4;
            for p in 0..n {
                let x = -hx + 0.14 + (2.0 * hx - 0.28) * p as f32 / (n - 1) as f32;
                let col = if (p + si) % 2 == 0 { lk.plate } else { [0.36, 0.48, 0.66] };
                self.disc_v(t, [x, *y + 0.075, back + 0.01], 0.072, col);
                self.disc_v(t, [x, *y + 0.075, back + 0.012], 0.05, k(col, 0.9));
            }
        }
        // Jugs on the worktop.
        for (i, x) in [-hx + 0.16, 0.0, hx - 0.18].iter().enumerate() {
            let c = if i == 1 { lk.copper } else { lk.crock };
            self.pole(t, [*x, base, 0.02], [*x, base + 0.13, 0.02], 0.045, 0.035, c);
        }
    }

    fn fur_shelf(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look, var: u32) {
        let y = 0.92;
        let back = -hz;
        self.bx(t, [-hx + 0.03, y - 0.025, back], [hx - 0.03, y, back + 0.13], lk.dark);
        for x in [-hx + 0.08, hx - 0.08] {
            self.bx(t, [x - 0.015, y - 0.12, back], [x + 0.015, y - 0.025, back + 0.03], lk.dark);
        }
        for i in 0..4 {
            let x = -hx + 0.10 + (2.0 * hx - 0.20) * i as f32 / 3.0;
            let h = 0.07 + 0.05 * r01(self.wx + i, self.wy, 0x6801 ^ var);
            let c = if i % 2 == 0 { lk.crock } else { lk.plate };
            self.pole(t, [x, y, back + 0.065], [x, y + h, back + 0.065], 0.04, 0.034, c);
        }
    }

    fn fur_counter(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look, var: u32) {
        let w = lk.pine;
        let y = TABLE_TOP;
        self.legs(t, hx - 0.02, hz - 0.01, y - 0.04, 0.025, k(w, 0.8));
        // A pot shelf low down, with a crock on it.
        self.bx(t, [-hx + 0.04, 0.08, -hz + 0.02], [hx - 0.04, 0.10, hz - 0.03], k(w, 0.85));
        self.pole(t, [-0.2, 0.10, 0.0], [-0.2, 0.22, 0.0], 0.07, 0.06, lk.crock);
        self.bx(t, [-hx + 0.01, y - 0.04, -hz], [hx - 0.01, y, hz - 0.005], w);
        // Board, knife, bowl, onions.
        self.bx(t, [-0.28, y, -0.06], [-0.04, y + 0.02, 0.09], k(w, 1.15));
        self.bx(t, [-0.20, y + 0.02, 0.0], [-0.08, y + 0.03, 0.02], [0.75, 0.76, 0.78]);
        self.pole(t, [0.20, y, 0.0], [0.20, y + 0.06, 0.0], 0.07, 0.09, if var & 1 == 0 { lk.crock } else { [0.38, 0.44, 0.52] });
        for (dx, dz) in [(0.04f32, 0.04f32), (0.08, -0.03), (0.0, -0.05)] {
            self.disc(t, dx, y + 0.03, dz, 0.025, 6, [0.72, 0.55, 0.30], 1.0);
        }
    }

    fn fur_barrel(&self, t: &mut Mesh, lk: &Look, var: u32) {
        let staves = jit(lk.oak, self.wx, self.wy, 0x6901, 0.08);
        let (r, h) = (0.125, 0.44);
        self.pole(t, [0.0, 0.0, 0.0], [0.0, h * 0.5, 0.0], r * 0.92, r, staves);
        self.pole(t, [0.0, h * 0.5, 0.0], [0.0, h, 0.0], r, r * 0.92, staves);
        for y in [0.06f32, h - 0.08] {
            self.pole(t, [0.0, y, 0.0], [0.0, y + 0.025, 0.0], r * 0.97, r * 0.97, lk.iron);
        }
        self.disc(t, 0.0, h, 0.0, r * 0.9, 10, k(staves, 1.15), 1.0);
        if var & 1 == 0 {
            // A water butt: a dipper laid across the lid.
            self.pole(t, [-0.10, h + 0.01, -0.02], [0.08, h + 0.02, 0.04], 0.008, 0.008, lk.dark);
        }
    }

    fn fur_chest(&self, t: &mut Mesh, lk: &Look) {
        let w = lk.oak;
        self.bx(t, [-0.30, 0.0, -0.14], [0.30, 0.22, 0.13], w);
        // Lid, slightly proud, and iron bands over it.
        self.bx(t, [-0.31, 0.22, -0.15], [0.31, 0.29, 0.14], k(w, 1.1));
        for x in [-0.20f32, 0.20] {
            self.bx(t, [x - 0.02, 0.0, 0.13], [x + 0.02, 0.29, 0.142], lk.iron);
            self.top(t, x - 0.02, -0.15, x + 0.02, 0.14, 0.292, lk.iron);
        }
        self.bx(t, [-0.035, 0.15, 0.13], [0.035, 0.23, 0.145], [0.55, 0.48, 0.30]);
    }

    fn fur_rug(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look, var: u32) {
        let y = 0.006;
        let (ax, az) = (hx - 0.05, hz - 0.08);
        let c0 = lk.rag[0];
        self.top(t, -ax, -az, ax, az, y, k(c0, 0.75));
        // Bands of rag in the house's colours, like a braided rug laid
        // out flat.
        let n = 5;
        for i in 0..n {
            let z0 = -az + 0.04 + (2.0 * az - 0.08) * i as f32 / n as f32;
            let z1 = -az + 0.04 + (2.0 * az - 0.08) * (i + 1) as f32 / n as f32;
            let c = lk.rag[(i as usize + var as usize) % 3];
            self.top(t, -ax + 0.04, z0, ax - 0.04, z1, y + 0.001, jit(c, self.wx + i, self.wy, 0x6A01, 0.10));
        }
        // Fringe at the two ends.
        for z in [-az, az] {
            for i in 0..8 {
                let x = -ax + 0.03 + (2.0 * ax - 0.06) * i as f32 / 7.0;
                let s = z.signum();
                self.top(t, x - 0.008, z, x + 0.008, z + s * 0.035, y, [0.80, 0.76, 0.66]);
            }
        }
    }

    fn fur_wheel(&self, t: &mut Mesh, lk: &Look) {
        let w = lk.oak;
        // A slanted bench on three legs, the wheel at its high end.
        self.pole(t, [-0.24, 0.0, 0.08], [-0.20, 0.22, 0.02], 0.016, 0.016, k(w, 0.8));
        self.pole(t, [-0.24, 0.0, -0.08], [-0.20, 0.22, -0.02], 0.016, 0.016, k(w, 0.8));
        self.pole(t, [0.24, 0.0, 0.0], [0.18, 0.28, 0.0], 0.016, 0.016, k(w, 0.8));
        self.bx(t, [-0.26, 0.20, -0.05], [0.22, 0.25, 0.05], w);
        // Uprights carrying the axle.
        let (cx, cy, r) = (-0.02, 0.44, 0.19);
        for z in [-0.035f32, 0.035] {
            self.bx(t, [cx - 0.015, 0.22, z - 0.012], [cx + 0.015, cy + 0.02, z + 0.012], k(w, 0.9));
        }
        // The wheel: rim, spokes, hub.
        let n = 12;
        for i in 0..n {
            let a0 = i as f32 * TAU / n as f32;
            let a1 = (i + 1) as f32 * TAU / n as f32;
            self.pole(t, [cx + a0.cos() * r, cy + a0.sin() * r, 0.0], [cx + a1.cos() * r, cy + a1.sin() * r, 0.0], 0.012, 0.012, w);
            if i % 2 == 0 {
                self.limb(t, [cx, cy, 0.0], [cx + a0.cos() * r, cy + a0.sin() * r, 0.0], 0.5, k(w, 0.75));
            }
        }
        self.pole(t, [cx, cy, -0.04], [cx, cy, 0.04], 0.02, 0.02, k(w, 0.7));
        // Distaff with a hank of wool, at the low end.
        self.pole(t, [0.18, 0.25, 0.0], [0.20, 0.62, 0.0], 0.008, 0.008, k(w, 0.8));
        blob(t, self.cam, self.v(0.20, 0.56, 0.0), 0.05, 0.06, 6, h2(self.wx, self.wy, 0x6B01), [0.86, 0.83, 0.74], self.occ, self.shade);
        // Treadle.
        self.bx(t, [-0.10, 0.02, 0.06], [0.06, 0.035, 0.16], k(w, 0.85));
    }

    fn fur_loom(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look) {
        let w = lk.oak;
        let h = 1.0;
        for x in [-hx + 0.04, hx - 0.04] {
            for z in [-hz + 0.04, hz - 0.08] {
                self.bx(t, [x - 0.03, 0.0, z - 0.03], [x + 0.03, if z < 0.0 { h } else { 0.56 }, z + 0.03], k(w, 0.85));
            }
            self.bx(t, [x - 0.025, 0.50, -hz + 0.02], [x + 0.025, 0.56, hz - 0.06], w);
            self.bx(t, [x - 0.025, h - 0.06, -hz + 0.02], [x + 0.025, h, -hz + 0.10], w);
        }
        // Beams across, the warp running from the back beam forward to
        // the breast beam, and the cloth already woven.
        self.bx(t, [-hx + 0.02, h - 0.08, -hz + 0.02], [hx - 0.02, h - 0.02, -hz + 0.08], k(w, 1.1));
        self.bx(t, [-hx + 0.02, 0.50, hz - 0.12], [hx - 0.02, 0.56, hz - 0.06], k(w, 1.1));
        let cloth = lk.rag[1];
        let (z0, z1) = (-hz + 0.06, hz - 0.10);
        for i in 0..10 {
            let x = -hx + 0.10 + (2.0 * hx - 0.20) * i as f32 / 9.0;
            self.limb(t, [x, h - 0.06, z0], [x, 0.54, z1 - 0.18], 0.5, [0.80, 0.76, 0.66]);
        }
        self.face(
            t,
            [[-hx + 0.08, 0.545, z1 - 0.18], [hx - 0.08, 0.545, z1 - 0.18], [hx - 0.08, 0.56, z1], [-hx + 0.08, 0.56, z1]],
            V3::new(0.0, 1.0, 0.3).norm(),
            cloth,
            false,
        );
        // Bench in front.
        self.bx(t, [-0.24, 0.0, hz - 0.02], [0.24, SEAT, hz + 0.10], k(w, 0.9));
    }

    fn fur_washtub(&self, t: &mut Mesh, lk: &Look) {
        let w = jit(lk.pine, self.wx, self.wy, 0x6C01, 0.06);
        self.pole(t, [-0.10, 0.0, 0.0], [-0.10, 0.18, 0.0], 0.15, 0.17, w);
        self.pole(t, [-0.10, 0.05, 0.0], [-0.10, 0.075, 0.0], 0.162, 0.162, lk.iron);
        self.disc(t, -0.10, 0.16, 0.0, 0.14, 10, [0.42, 0.50, 0.56], 1.0);
        // Washboard leaning on the wall beside it.
        self.face(t, [[0.12, 0.40, -0.14], [0.28, 0.40, -0.14], [0.28, 0.0, -0.02], [0.12, 0.0, -0.02]], V3::new(0.0, 0.3, 1.0).norm(), lk.pine, false);
        for i in 0..5 {
            let y = 0.08 + 0.06 * i as f32;
            let z = -0.02 - 0.12 * y / 0.40;
            self.limb(t, [0.13, y, z + 0.004], [0.27, y, z + 0.004], 0.5, k(lk.pine, 0.75));
        }
    }

    fn fur_washstand(&self, t: &mut Mesh, lk: &Look) {
        let w = lk.pine;
        self.legs(t, 0.12, 0.11, STAND_TOP + 0.04, 0.018, k(w, 0.85));
        self.bx(t, [-0.13, STAND_TOP + 0.04, -0.12], [0.13, STAND_TOP + 0.07, 0.11], w);
        self.pole(t, [0.0, STAND_TOP + 0.07, 0.0], [0.0, STAND_TOP + 0.11, 0.0], 0.06, 0.09, lk.plate);
        self.pole(t, [0.03, STAND_TOP + 0.08, -0.03], [0.03, STAND_TOP + 0.22, -0.03], 0.04, 0.03, [0.82, 0.84, 0.88]);
    }

    fn fur_plant(&self, t: &mut Mesh, lk: &Look, var: u32) {
        // A small terracotta pot, a rim, a clump of leaves; in flower,
        // a few specks of colour among them. Lit like everything else
        // (no glows): a glow is floored at a whole pixel and three of
        // them made a flat pink slab in every window.
        let pot = [0.58, 0.33, 0.21];
        self.pole(t, [0.0, 0.0, 0.0], [0.0, 0.075, 0.0], 0.034, 0.045, pot);
        self.pole(t, [0.0, 0.070, 0.0], [0.0, 0.085, 0.0], 0.050, 0.050, k(pot, 1.12));
        let green = [[0.24, 0.40, 0.20], [0.30, 0.45, 0.24], [0.22, 0.36, 0.24]][(var % 3) as usize];
        let h = h2(self.wx, self.wy, 0x6D01 ^ var);
        blob(t, self.cam, self.v(0.0, 0.13, 0.0), 0.075, 0.060, 6, h, green, self.occ * 0.6, self.shade);
        blob(t, self.cam, self.v(0.03, 0.17, 0.01), 0.045, 0.040, 5, h ^ 0x55, k(green, 1.15), self.occ * 0.6, self.shade);
        if var & 2 != 0 {
            let flower = [[0.80, 0.42, 0.44], [0.86, 0.74, 0.36], [0.82, 0.80, 0.86], [0.58, 0.46, 0.72]][((var >> 2) % 4) as usize];
            for (dx, dz) in [(0.035f32, 0.03f32), (-0.04, 0.01)] {
                blob(t, self.cam, self.v(dx, 0.19, dz), 0.022, 0.020, 4, h ^ 0x77, flower, 0.0, self.shade);
            }
        }
        let _ = lk;
    }

    fn fur_candle(&self, t: &mut Mesh, lk: &Look) {
        self.disc(t, 0.0, 0.003, 0.0, 0.04, 7, lk.copper, 1.0);
        self.pole(t, [0.0, 0.0, 0.0], [0.0, 0.09, 0.0], 0.013, 0.012, [0.90, 0.86, 0.72]);
        if lk.night > 0.2 {
            let fl = 0.85 + 0.15 * (lk.wave * 3.0 + self.wx as f32).sin();
            self.glow(t, 0.0, 0.11, 0.0, 0.014 * fl, [1.0, 0.84, 0.50], 1.0);
            self.glow(t, 0.0, 0.11, 0.0, 0.06, [1.0, 0.72, 0.36], 0.20 * fl);
            self.flame(t, 0.0, 0.12, 0.02, LAMP_LIGHT, 2.4);
        }
    }

    fn fur_lantern(&self, t: &mut Mesh, hz: f32, lk: &Look) {
        let y = 0.98;
        let z = -hz + 0.10;
        self.pole(t, [0.0, y + 0.10, -hz], [0.0, y + 0.10, z], 0.008, 0.008, lk.iron);
        self.pole(t, [0.0, y + 0.10, z], [0.0, y + 0.03, z], 0.006, 0.006, lk.iron);
        self.bx(t, [-0.045, y - 0.10, z - 0.045], [0.045, y + 0.03, z + 0.045], k(lk.iron, 1.4));
        // Lit from dusk: a warm pane, a bright flame in it and a soft
        // pool of light on the wall round it.
        let lit = lk.night > 0.2;
        let glass = if lit { [1.0, 0.80, 0.45] } else { [0.50, 0.46, 0.40] };
        self.front(t, -0.035, y - 0.085, 0.035, y + 0.015, z + 0.047, glass);
        if lit {
            self.glow(t, 0.0, y - 0.035, -hz + 0.01, 0.22, [1.0, 0.70, 0.34], 0.16);
            self.glow(t, 0.0, y - 0.035, z + 0.06, 0.10, [1.0, 0.72, 0.34], 0.30);
            self.glow(t, 0.0, y - 0.035, z + 0.065, 0.02, [1.0, 0.88, 0.56], 1.0);
            self.flame(t, 0.0, y - 0.035, z + 0.08, LAMP_LIGHT, 3.4);
        }
    }

    fn fur_hanging(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look, var: u32) {
        let z = -hz + 0.004;
        let (x0, x1, y0, y1) = (-hx + 0.10, hx - 0.10, 0.52, 0.96);
        if var & 1 == 0 {
            // A sampler: a framed square of linen with rows of stitching.
            self.front(t, x0 + 0.06, y0 + 0.04, x1 - 0.06, y1, z, lk.dark);
            self.front(t, x0 + 0.09, y0 + 0.07, x1 - 0.09, y1 - 0.03, z + 0.002, [0.86, 0.82, 0.72]);
            for i in 0..4 {
                let y = y0 + 0.12 + 0.07 * i as f32;
                let c = lk.rag[i % 3];
                self.front(t, x0 + 0.12, y, x1 - 0.12, y + 0.02, z + 0.004, c);
            }
        } else {
            // A woven hanging on a rod.
            self.pole(t, [x0 - 0.03, y1 + 0.01, z + 0.02], [x1 + 0.03, y1 + 0.01, z + 0.02], 0.01, 0.01, lk.dark);
            self.front(t, x0, y0 - 0.06, x1, y1, z + 0.01, lk.rag[1]);
            self.front(t, x0 + 0.04, y0 - 0.02, x1 - 0.04, y1 - 0.04, z + 0.012, lk.rag[2]);
            self.front(t, x0 + 0.10, y0 + 0.06, x1 - 0.10, y1 - 0.12, z + 0.014, lk.rag[0]);
        }
    }

    fn fur_herbs(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look, var: u32) {
        let y = 1.08;
        let z = -hz + 0.12;
        self.pole(t, [-hx + 0.04, y, z], [hx - 0.04, y, z], 0.01, 0.01, lk.dark);
        for (x, z0) in [(-hx + 0.04, -hz), (hx - 0.04, -hz)] {
            self.pole(t, [x, y, z0], [x, y, z], 0.008, 0.008, lk.iron);
        }
        let n = 6;
        for i in 0..n {
            let x = -hx + 0.12 + (2.0 * hx - 0.24) * i as f32 / (n - 1) as f32;
            let r = r01(self.wx + i, self.wy, 0x6E01 ^ var);
            let (c, len) = if i % 3 == 2 { ([0.72, 0.56, 0.34], 0.10) } else { ([0.30 + 0.12 * r, 0.42, 0.22], 0.16 + 0.06 * r) };
            self.limb(t, [x, y, z], [x, y - 0.04, z], 0.5, [0.45, 0.38, 0.25]);
            self.bx(t, [x - 0.025, y - 0.04 - len, z - 0.02], [x + 0.025, y - 0.04, z + 0.02], c);
        }
    }

    /// A straight flight against the wall, climbing toward the model's
    /// +x end, from the floor to the wall head.
    fn fur_stairs(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look) {
        let top = lk.head;
        let n = 8;
        let run = 2.0 * hx / n as f32;
        let w = lk.oak;
        for i in 0..n {
            let x0 = -hx + run * i as f32;
            let y = top * (i + 1) as f32 / n as f32;
            // Solid under each tread, so the flight reads as a mass with
            // a string down its open side.
            self.bx(t, [x0, 0.0, -hz + 0.02], [x0 + run, y - 0.03, hz - 0.02], k(lk.stone, 0.72));
            self.bx(t, [x0 - 0.01, y - 0.03, -hz + 0.01], [x0 + run, y, hz - 0.01], jit(w, self.wx + i, self.wy, 0x6F01, 0.08));
        }
        // String and handrail on the open side.
        let z = hz - 0.02;
        for i in 0..=n / 2 {
            let x = -hx + run * (i * 2) as f32 + run * 0.5;
            let y = top * ((i * 2) as f32 + 1.0) / n as f32;
            self.bx(t, [x - 0.015, y, z - 0.015], [x + 0.015, y + 0.34, z + 0.015], lk.dark);
        }
        self.limb(t, [-hx, top / n as f32 + 0.34, z], [hx, top + 0.34, z], 0.8, lk.dark);
    }

    fn fur_basket(&self, t: &mut Mesh, lk: &Look) {
        self.pole(t, [0.0, 0.0, 0.0], [0.0, 0.13, 0.0], 0.10, 0.12, k(lk.straw, 0.85));
        for i in 0..5 {
            let a = i as f32 * 1.3;
            self.pole(t, [a.cos() * 0.05, 0.08, a.sin() * 0.05], [a.cos() * 0.08, 0.22, a.sin() * 0.06], 0.012, 0.01, [0.40, 0.30, 0.20]);
        }
    }

    /// Two sacks standing against each other: a bellied body, the
    /// shoulders slumped, the neck tied off.
    fn fur_sacks(&self, t: &mut Mesh, lk: &Look) {
        let burlap = [0.70, 0.60, 0.42];
        for (i, x) in [-0.15f32, 0.15].iter().enumerate() {
            let c = jit(burlap, self.wx + i as i32, self.wy, 0x7001, 0.08);
            let lean = if i == 0 { 0.02 } else { -0.02 };
            let h = 0.30 + 0.05 * r01(self.wx + i as i32, self.wy, 0x7002);
            self.bx(t, [x - 0.12, 0.0, -0.10], [x + 0.12, h * 0.55, 0.10], c);
            self.bx(t, [x - 0.11 + lean, h * 0.55, -0.09], [x + 0.11 + lean, h * 0.85, 0.09], k(c, 1.05));
            self.bx(t, [x - 0.07 + lean * 2.0, h * 0.85, -0.06], [x + 0.07 + lean * 2.0, h * 0.95, 0.06], k(c, 0.95));
            self.pole(t, [x + lean * 2.0, h * 0.95, 0.0], [x + lean * 3.0, h + 0.06, 0.0], 0.035, 0.05, k(c, 0.85));
            self.pole(t, [x + lean * 2.0, h * 0.95, 0.0], [x + lean * 2.0, h * 0.95 + 0.02, 0.0], 0.04, 0.04, [0.40, 0.30, 0.18]);
            // A stencilled stripe.
            self.front(t, x - 0.10, h * 0.25, x + 0.10, h * 0.32, 0.102, k(c, 0.72));
        }
        let _ = lk;
    }

    // ---- farm ----

    fn fur_cat_basket(&self, t: &mut Mesh, lk: &Look, var: u32) {
        self.pole(t, [0.0, 0.0, 0.0], [0.0, 0.09, 0.0], 0.13, 0.15, k(lk.straw, 0.80));
        self.pole(t, [0.0, 0.07, 0.0], [0.0, 0.10, 0.0], 0.12, 0.12, lk.quilt[0]);
        let fur = match var % 3 {
            0 => [0.78, 0.46, 0.20],
            1 => [0.12, 0.11, 0.12],
            _ => [0.52, 0.50, 0.46],
        };
        // Curled: a round back, the head tucked on it, ears up, the tail round.
        self.pole(t, [0.0, 0.10, 0.0], [0.0, 0.17, 0.0], 0.085, 0.06, fur);
        self.bx(t, [0.03, 0.12, 0.02], [0.10, 0.18, 0.09], k(fur, 1.05));
        for x in [0.04f32, 0.085] {
            self.bx(t, [x - 0.012, 0.18, 0.045], [x + 0.012, 0.21, 0.06], k(fur, 0.9));
        }
        self.bx(t, [-0.10, 0.10, 0.04], [0.02, 0.125, 0.09], k(fur, 0.85));
    }

    fn fur_farm_tools(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look) {
        let wall = -hz + 0.03;
        let shaft = k(lk.oak, 0.75);
        let n = 4;
        for i in 0..n {
            let x = -hx + 0.12 + i as f32 * (2.0 * hx - 0.24) / (n - 1) as f32;
            let (foot, top) = ([x, 0.0, wall + 0.16], [x + 0.03, 0.95, wall]);
            self.pole(t, foot, top, 0.012, 0.012, shaft);
            match i {
                // Hoe: a blade square to the shaft at the floor.
                0 => self.bx(t, [x - 0.05, 0.0, wall + 0.15], [x + 0.05, 0.06, wall + 0.19], lk.iron),
                // Rake: a head of tines.
                1 => {
                    self.bx(t, [x - 0.08, 0.02, wall + 0.14], [x + 0.08, 0.04, wall + 0.18], lk.dark);
                    for j in 0..5 {
                        let tx = x - 0.07 + j as f32 * 0.035;
                        self.bx(t, [tx - 0.005, 0.0, wall + 0.17], [tx + 0.005, 0.02, wall + 0.20], lk.dark);
                    }
                }
                // Scythe: the blade hung high, curving out along the wall.
                2 => {
                    self.bx(t, [x - 0.02, 0.86, wall + 0.01], [x + 0.30, 0.89, wall + 0.04], lk.iron);
                    self.bx(t, [x + 0.24, 0.82, wall + 0.01], [x + 0.32, 0.86, wall + 0.04], lk.iron);
                }
                // Spade, blade down.
                _ => self.bx(t, [x - 0.045, 0.0, wall + 0.14], [x + 0.045, 0.14, wall + 0.17], lk.iron),
            }
        }
        // The spare straw hat on a peg over them.
        let (px, py) = (0.0, 1.05);
        self.pole(t, [px, py, wall - 0.02], [px, py, wall + 0.05], 0.01, 0.01, lk.dark);
        self.pole(t, [px, py - 0.12, wall + 0.06], [px, py - 0.10, wall + 0.06], 0.16, 0.16, k(lk.straw, 1.05));
        self.pole(t, [px, py - 0.10, wall + 0.06], [px, py - 0.02, wall + 0.06], 0.08, 0.075, lk.straw);
        self.pole(t, [px, py - 0.10, wall + 0.06], [px, py - 0.08, wall + 0.06], 0.082, 0.082, [0.62, 0.22, 0.18]);
    }

    fn fur_churn(&self, t: &mut Mesh, lk: &Look) {
        self.pole(t, [0.0, 0.0, 0.0], [0.0, 0.42, 0.0], 0.10, 0.075, lk.oak);
        for y in [0.08f32, 0.30] {
            self.pole(t, [0.0, y, 0.0], [0.0, y + 0.02, 0.0], 0.10 - y * 0.06 + 0.006, 0.10 - y * 0.06 + 0.006, lk.iron);
        }
        self.pole(t, [0.0, 0.42, 0.0], [0.0, 0.44, 0.0], 0.065, 0.065, k(lk.oak, 0.8));
        self.pole(t, [0.0, 0.40, 0.0], [0.01, 0.70, 0.0], 0.012, 0.012, lk.pine);
    }

    fn fur_broom(&self, t: &mut Mesh, hz: f32, lk: &Look) {
        let b = -hz + 0.04;
        self.pole(t, [0.0, 0.10, b + 0.10], [0.02, 0.82, b], 0.012, 0.012, lk.pine);
        self.pole(t, [0.0, 0.0, b + 0.12], [0.0, 0.14, b + 0.10], 0.06, 0.03, [0.62, 0.52, 0.30]);
    }

    fn fur_nets(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look) {
        let z = -hz + 0.02;
        for x in [-hx + 0.08, hx - 0.08] {
            self.pole(t, [x, 0.95, -hz], [x, 0.95, z + 0.04], 0.012, 0.012, lk.dark);
        }
        let net = [0.40, 0.36, 0.28];
        t.quad_blend(
            [self.p(-hx + 0.06, 0.96, z + 0.03), self.p(hx - 0.06, 0.96, z + 0.03), self.p(hx - 0.14, 0.10, z + 0.06), self.p(-hx + 0.14, 0.10, z + 0.06)],
            net,
            0.65,
        );
        for i in 0..5 {
            let x = -hx + 0.12 + (2.0 * hx - 0.24) * i as f32 / 4.0;
            self.glow(t, x, 0.40 + 0.05 * (i % 2) as f32, z + 0.07, 0.025, [0.80, 0.62, 0.36], 1.0);
        }
    }

    fn fur_nightstand(&self, t: &mut Mesh, lk: &Look) {
        let w = lk.oak;
        self.bx(t, [-0.12, 0.0, -0.12], [0.12, STAND_TOP - 0.03, 0.12], k(w, 0.9));
        self.bx(t, [-0.13, STAND_TOP - 0.03, -0.13], [0.13, STAND_TOP, 0.13], w);
        self.front(t, -0.09, 0.18, 0.09, 0.27, 0.121, k(w, 1.15));
        self.bx(t, [-0.012, 0.215, 0.12], [0.012, 0.235, 0.135], lk.copper);
    }

    // ---- sacred ---------------------------------------------------------

    /// A candle flame: lit after dark, or always for a votive.
    fn wick(&self, t: &mut Mesh, x: f32, y: f32, z: f32, lk: &Look, always: bool, light: bool) {
        if !(always || lk.night > 0.3) {
            return;
        }
        let fl = 0.85 + 0.15 * (lk.wave * 3.1 + x * 17.0 + self.wx as f32).sin();
        self.glow(t, x, y + 0.012, z, 0.010 * fl, [1.0, 0.86, 0.50], 1.0);
        if lk.night > 0.3 {
            self.glow(t, x, y + 0.012, z, 0.045, [1.0, 0.74, 0.36], 0.18 * fl * lk.night);
        }
        if light && lk.night > 0.3 {
            self.flame(t, x, y + 0.02, z + 0.02, LAMP_LIGHT, 1.7);
        }
    }

    fn fur_pew(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look, var: u32) {
        let w = lk.dark;
        // Bench ends with a rounded top, the seat, the back, and the
        // book ledge on the back for the pew behind.
        for x in [-hx + 0.01, hx - 0.05] {
            self.bx(t, [x, 0.0, -hz + 0.005], [x + 0.04, 0.54, hz - 0.01], k(w, 0.92));
            self.bx(t, [x - 0.005, 0.54, -hz + 0.02], [x + 0.045, 0.59, hz - 0.06], k(w, 1.08));
        }
        self.bx(t, [-hx + 0.04, SEAT - 0.035, -hz + 0.04], [hx - 0.04, SEAT, hz - 0.015], k(w, 1.12));
        self.bx(t, [-hx + 0.05, SEAT - 0.09, hz - 0.05], [hx - 0.05, SEAT - 0.035, hz - 0.03], k(w, 0.8));
        self.bx(t, [-hx + 0.04, SEAT, -hz + 0.01], [hx - 0.04, 0.60, -hz + 0.045], w);
        self.bx(t, [-hx + 0.03, 0.60, -hz], [hx - 0.03, 0.63, -hz + 0.055], k(w, 1.2));
        // Panels down the back, as the camera sees it from the aisle.
        for i in 0..4 {
            let x0 = -hx + 0.06 + (2.0 * hx - 0.12) * i as f32 / 4.0;
            let x1 = x0 + (2.0 * hx - 0.12) / 4.0 - 0.02;
            self.front(t, x0, SEAT + 0.05, x1, 0.56, -hz + 0.046, k(w, 0.84));
        }
        self.bx(t, [-hx + 0.05, 0.46, -hz - 0.07], [hx - 0.05, 0.48, -hz], k(w, 1.05));
        // Hymn books on the ledge and a hassock or two on the floor.
        let books = [[0.20, 0.26, 0.42], [0.42, 0.14, 0.14], [0.16, 0.15, 0.15]];
        for i in 0..3 {
            if (var >> i) & 1 == 0 {
                continue;
            }
            let x = -hx + 0.14 + (2.0 * hx - 0.28) * i as f32 / 2.0;
            self.bx(t, [x - 0.04, 0.48, -hz - 0.065], [x + 0.04, 0.50, -hz - 0.01], books[i]);
        }
        for i in 0..2 {
            if (var >> (3 + i)) & 1 == 0 {
                continue;
            }
            let x = if i == 0 { -hx * 0.45 } else { hx * 0.45 };
            let c = jit([0.52, 0.20, 0.18], self.wx + i, self.wy, 0x7A01, 0.12);
            self.bx(t, [x - 0.07, 0.0, hz - 0.01], [x + 0.07, 0.05, hz + 0.07], c);
        }
    }

    fn fur_altar(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look, var: u32) {
        let stone = k(lk.stone, 1.05);
        let y = crate::interior::ALTAR_TOP;
        self.bx(t, [-hx + 0.04, 0.0, -hz + 0.02], [hx - 0.04, y - 0.03, hz - 0.02], stone);
        self.bx(t, [-hx + 0.01, y - 0.035, -hz], [hx - 0.01, y, hz + 0.01], k(stone, 1.1));
        // The frontal in the colour of the season, a gold orphrey down
        // it and a cross on it.
        let season = [[0.22, 0.42, 0.26], [0.62, 0.14, 0.14], [0.36, 0.20, 0.44], [0.86, 0.84, 0.78]][(var as usize >> 2) % 4];
        let gold = [0.86, 0.68, 0.30];
        let fz = hz - 0.015;
        self.front(t, -hx + 0.05, 0.04, hx - 0.05, y - 0.05, fz, season);
        self.front(t, -hx + 0.05, y - 0.11, hx - 0.05, y - 0.08, fz + 0.002, gold);
        for x in [-hx * 0.55, hx * 0.55] {
            self.front(t, x - 0.025, 0.04, x + 0.025, y - 0.11, fz + 0.002, gold);
        }
        self.front(t, -0.016, 0.14, 0.016, 0.40, fz + 0.003, gold);
        self.front(t, -0.08, 0.30, 0.08, 0.33, fz + 0.003, gold);
        // Fair linen over the top, hanging at the ends.
        let linen = [0.93, 0.92, 0.88];
        self.bx(t, [-hx - 0.01, y, -hz + 0.01], [hx + 0.01, y + 0.008, hz + 0.012], linen);
        for x in [-hx - 0.012, hx + 0.002] {
            self.bx(t, [x, y - 0.20, -hz + 0.02], [x + 0.01, y + 0.008, hz + 0.01], linen);
        }
        // The gradine at the back, and on it the cross between two
        // candlesticks, as the steeple carries it.
        let g = y + 0.06;
        self.bx(t, [-hx + 0.06, y, -hz + 0.005], [hx - 0.06, g, -hz + 0.10], k(stone, 0.92));
        let brass = [0.88, 0.70, 0.34];
        let cz = -hz + 0.05;
        self.bx(t, [-0.05, g, cz - 0.03], [0.05, g + 0.03, cz + 0.03], k(brass, 0.8));
        self.bx(t, [-0.024, g + 0.03, cz - 0.016], [0.024, g + 0.52, cz + 0.016], brass);
        self.bx(t, [-0.13, g + 0.34, cz - 0.016], [0.13, g + 0.385, cz + 0.016], brass);
        for x in [-hx + 0.16, hx - 0.16] {
            self.disc(t, x, g + 0.004, cz, 0.04, 8, k(brass, 0.85), 1.0);
            self.pole(t, [x, g, cz], [x, g + 0.17, cz], 0.016, 0.012, brass);
            self.disc(t, x, g + 0.17, cz, 0.028, 8, brass, 1.0);
            self.pole(t, [x, g + 0.17, cz], [x, g + 0.29, cz], 0.012, 0.011, [0.94, 0.92, 0.84]);
            self.wick(t, x, g + 0.29, cz, lk, false, true);
        }
        // A missal on its stand at the north end.
        self.face(t, [[hx - 0.34, y + 0.07, -0.02], [hx - 0.16, y + 0.07, -0.02], [hx - 0.16, y + 0.02, 0.07], [hx - 0.34, y + 0.02, 0.07]], V3::new(0.0, 0.8, 0.6).norm(), [0.90, 0.87, 0.78], false);
        self.bx(t, [hx - 0.255, y + 0.005, -0.03], [hx - 0.245, y + 0.075, 0.08], [0.62, 0.12, 0.12]);
    }

    /// The sanctuary step, at any size: a slab of dressed stone with a
    /// nosing on its front, and a strip of carpet up the middle.
    fn fur_dais(&self, t: &mut Mesh, it: &Item, lk: &Look) {
        let (a, d) = if matches!(it.face, crate::interior::Side::N | crate::interior::Side::S) { (it.w, it.h) } else { (it.h, it.w) };
        let (hx, hz) = (a as f32 / SUB as f32 * 0.5, d as f32 / SUB as f32 * 0.5);
        let y = crate::interior::DAIS_H;
        let st = mix3(lk.stone, [0.80, 0.78, 0.72], 0.4);
        self.bx(t, [-hx, 0.0, -hz], [hx, y, hz], k(st, 0.9));
        self.bx(t, [-hx, y - 0.015, hz - 0.03], [hx, y + 0.004, hz + 0.01], k(st, 1.12));
        // Flags on the step, a broken bond.
        for j in 0..(2.0 * hx / 0.22) as i32 + 1 {
            let x0 = -hx + j as f32 * 0.22;
            let c = jit(st, self.wx + j, self.wy, 0x7A11, 0.08);
            self.top(t, x0 + 0.01, -hz + 0.01, (x0 + 0.21).min(hx - 0.01), hz - 0.04, y + 0.001, c);
        }
        self.top(t, -0.12, -hz + 0.02, 0.12, hz - 0.02, y + 0.003, [0.56, 0.14, 0.14]);
    }

    fn fur_rail(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look) {
        let w = lk.dark;
        let z = -hz + 0.06;
        for x in [-hx + 0.02, hx - 0.04] {
            self.bx(t, [x, 0.0, z - 0.02], [x + 0.03, 0.36, z + 0.02], w);
        }
        self.bx(t, [-hx, 0.36, z - 0.04], [hx, 0.40, z + 0.05], k(w, 1.2));
        for i in 0..3 {
            let x = -hx + 0.08 + (2.0 * hx - 0.16) * i as f32 / 2.0;
            self.pole(t, [x, 0.04, z], [x, 0.36, z], 0.012, 0.012, k(w, 0.9));
        }
        self.bx(t, [-hx, 0.02, z - 0.02], [hx, 0.05, z + 0.02], k(w, 0.85));
        // The kneeler along its front.
        self.bx(t, [-hx, 0.0, z + 0.06], [hx, 0.06, hz + 0.02], [0.50, 0.17, 0.16]);
    }

    fn fur_pulpit(&self, t: &mut Mesh, lk: &Look) {
        let w = lk.dark;
        // A round drum of dark oak on a stone stem, set to the front of
        // its footprint, the stair curling up behind it.
        let (cz, r) = (0.06, 0.19);
        self.pole(t, [0.0, 0.0, cz], [0.0, 0.06, cz], 0.17, 0.17, k(lk.stone, 0.9));
        self.pole(t, [0.0, 0.06, cz], [0.0, 0.46, cz], 0.07, 0.10, k(lk.stone, 1.02));
        self.pole(t, [0.0, 0.46, cz], [0.0, 0.52, cz], 0.10, r + 0.01, k(w, 0.9));
        self.pole(t, [0.0, 0.52, cz], [0.0, 0.92, cz], r, r, w);
        self.pole(t, [0.0, 0.92, cz], [0.0, 0.95, cz], r + 0.02, r + 0.02, k(w, 1.25));
        // Linenfold panels picked out on its face.
        for x in [-0.11f32, 0.0, 0.11] {
            let zf = cz + (r * r - x * x).max(0.0).sqrt() + 0.004;
            self.front(t, x - 0.035, 0.58, x + 0.035, 0.86, zf, k(w, 1.22));
        }
        // The fall from the book rest, gold cross on green, and the book.
        self.front(t, -0.07, 0.70, 0.07, 0.95, cz + r + 0.012, [0.22, 0.40, 0.24]);
        self.front(t, -0.010, 0.76, 0.010, 0.90, cz + r + 0.014, [0.86, 0.68, 0.30]);
        self.front(t, -0.045, 0.83, 0.045, 0.85, cz + r + 0.014, [0.86, 0.68, 0.30]);
        self.face(t, [[-0.10, 0.99, cz + 0.08], [0.10, 0.99, cz + 0.08], [0.10, 0.95, cz + 0.18], [-0.10, 0.95, cz + 0.18]], V3::new(0.0, 0.8, 0.6).norm(), [0.90, 0.87, 0.78], false);
        // Steps up from behind, inside the footprint.
        for i in 0..4 {
            let y = 0.12 * (i + 1) as f32;
            let x0 = 0.30 - 0.12 * i as f32;
            self.bx(t, [x0 - 0.12, 0.0, -0.32], [x0, y, -0.14], k(w, 0.85 + 0.05 * i as f32));
        }
        self.pole(t, [0.31, 0.0, -0.30], [0.31, 0.62, -0.30], 0.012, 0.012, k(w, 0.8));
    }

    fn fur_lectern(&self, t: &mut Mesh, lk: &Look) {
        let brass = [0.86, 0.68, 0.32];
        self.disc(t, 0.0, 0.006, 0.0, 0.12, 8, k(brass, 0.7), 1.0);
        for a in [0.4f32, 2.5, 4.6] {
            self.pole(t, [a.cos() * 0.11, 0.0, a.sin() * 0.11], [0.0, 0.10, 0.0], 0.014, 0.012, k(brass, 0.75));
        }
        self.pole(t, [0.0, 0.0, 0.0], [0.0, 0.62, 0.0], 0.022, 0.016, brass);
        self.disc(t, 0.0, 0.30, 0.0, 0.035, 8, k(brass, 1.1), 1.0);
        // The eagle, and the book on its spread wings.
        self.pole(t, [0.0, 0.60, -0.04], [0.0, 0.66, 0.04], 0.045, 0.03, k(brass, 0.95));
        self.pole(t, [0.0, 0.66, 0.05], [0.0, 0.70, 0.08], 0.02, 0.008, brass);
        let (y0, y1) = (0.64, 0.72);
        self.face(t, [[-0.16, y1, -0.06], [0.16, y1, -0.06], [0.16, y0, 0.08], [-0.16, y0, 0.08]], V3::new(0.0, 0.8, 0.6).norm(), k(brass, 0.85), false);
        self.face(t, [[-0.15, y1 + 0.012, -0.05], [-0.005, y1 + 0.012, -0.05], [-0.005, y0 + 0.012, 0.07], [-0.15, y0 + 0.012, 0.07]], V3::new(0.0, 0.8, 0.6).norm(), [0.92, 0.89, 0.80], false);
        self.face(t, [[0.005, y1 + 0.012, -0.05], [0.15, y1 + 0.012, -0.05], [0.15, y0 + 0.012, 0.07], [0.005, y0 + 0.012, 0.07]], V3::new(0.0, 0.8, 0.6).norm(), [0.88, 0.85, 0.76], false);
        self.bx(t, [-0.006, y0 - 0.10, 0.07], [0.006, y0 + 0.012, 0.08], [0.66, 0.12, 0.12]);
        let _ = lk;
    }

    fn fur_font(&self, t: &mut Mesh, lk: &Look) {
        let st = mix3(lk.stone, [0.70, 0.68, 0.62], 0.5);
        self.pole(t, [0.0, 0.0, 0.0], [0.0, 0.06, 0.0], 0.30, 0.30, k(st, 0.85));
        self.pole(t, [0.0, 0.06, 0.0], [0.0, 0.30, 0.0], 0.10, 0.11, st);
        self.pole(t, [0.0, 0.30, 0.0], [0.0, 0.56, 0.0], 0.20, 0.27, k(st, 1.08));
        self.disc(t, 0.0, 0.56, 0.0, 0.27, 8, k(st, 1.15), 1.0);
        // A carved fish on the bowl's face.
        self.face(t, [[-0.08, 0.47, 0.245], [0.06, 0.45, 0.25], [0.06, 0.40, 0.25], [-0.08, 0.42, 0.245]], V3::new(0.0, 0.0, 1.0), k(st, 0.78), false);
        self.face(t, [[0.06, 0.47, 0.25], [0.11, 0.48, 0.25], [0.11, 0.39, 0.25], [0.06, 0.43, 0.25]], V3::new(0.0, 0.0, 1.0), k(st, 0.78), false);
        // The wooden lid and its ring.
        self.pole(t, [0.0, 0.56, 0.0], [0.0, 0.60, 0.0], 0.255, 0.24, lk.dark);
        self.pole(t, [0.0, 0.60, 0.0], [0.0, 0.70, 0.0], 0.10, 0.02, k(lk.dark, 1.2));
        self.pole(t, [0.0, 0.70, 0.0], [0.0, 0.74, 0.0], 0.025, 0.025, lk.iron);
    }

    /// Iron pricket stand: a tray of candles on a stem, some burning.
    fn fur_candlestand(&self, t: &mut Mesh, lk: &Look, var: u32) {
        let iron = k(lk.iron, 1.2);
        for a in [0.3f32, 2.4, 4.5] {
            self.pole(t, [a.cos() * 0.11, 0.0, a.sin() * 0.11], [0.0, 0.12, 0.0], 0.012, 0.012, iron);
        }
        self.pole(t, [0.0, 0.0, 0.0], [0.0, 0.62, 0.0], 0.016, 0.014, iron);
        // A ring of iron with the prickets on it, wax dripped down it.
        self.pole(t, [0.0, 0.60, 0.0], [0.0, 0.63, 0.0], 0.11, 0.12, iron);
        self.disc(t, 0.0, 0.632, 0.0, 0.11, 9, [0.30, 0.26, 0.20], 1.0);
        let n = 5 + (var % 3) as i32;
        for i in 0..n {
            let a = i as f32 * TAU / n as f32 + 0.3;
            let r = if i % 2 == 0 { 0.08 } else { 0.04 };
            let (x, z) = (a.cos() * r, a.sin() * r);
            let hgt = 0.04 + 0.10 * r01(self.wx + i, self.wy, 0x7A21 ^ var);
            self.pole(t, [x, 0.63, z], [x, 0.63 + hgt, z], 0.009, 0.008, [0.90, 0.86, 0.72]);
            // Most of them lit: people light them at any hour.
            if r01(self.wx + i, self.wy, 0x7A22 ^ var) < 0.7 {
                self.wick(t, x, 0.63 + hgt, z, lk, true, i == 0);
            }
        }
    }

    fn fur_bellrope(&self, t: &mut Mesh, lk: &Look, var: u32) {
        let top = lk.head;
        let rope = [0.70, 0.62, 0.44];
        let sally = [[0.66, 0.16, 0.14], [0.90, 0.88, 0.82], [0.20, 0.28, 0.54]];
        self.pole(t, [0.0, top, 0.0], [0.0, 1.22, 0.0], 0.008, 0.008, rope);
        // The sally: striped wool, a hand's breadth thick.
        let (y0, y1) = (0.88, 1.22);
        let n = 6;
        for i in 0..n {
            let a = y0 + (y1 - y0) * i as f32 / n as f32;
            let b = y0 + (y1 - y0) * (i + 1) as f32 / n as f32;
            self.pole(t, [0.0, a, 0.0], [0.0, b, 0.0], 0.028, 0.028, sally[(i as usize + var as usize) % 3]);
        }
        // The tail looped up on a hook.
        self.pole(t, [0.0, y0, 0.0], [0.03, 0.60, 0.02], 0.008, 0.008, rope);
        self.pole(t, [0.03, 0.60, 0.02], [0.05, 0.80, 0.03], 0.008, 0.008, rope);
    }

    fn fur_ladder(&self, t: &mut Mesh, hz: f32, lk: &Look) {
        let top = lk.head;
        let w = lk.pine;
        let (zb, zt) = (-hz + 0.16, -hz + 0.03);
        for x in [-0.12f32, 0.12] {
            self.pole(t, [x, 0.0, zb], [x, top, zt], 0.016, 0.016, k(w, 0.9));
        }
        let n = (top / 0.22) as i32;
        for i in 1..=n {
            let y = i as f32 * 0.22;
            let z = zb + (zt - zb) * y / top;
            self.pole(t, [-0.12, y, z], [0.12, y, z], 0.01, 0.01, w);
        }
    }

    fn fur_vestments(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look, var: u32) {
        let z = -hz + 0.02;
        self.bx(t, [-hx + 0.04, 1.02, -hz], [hx - 0.04, 1.06, z + 0.02], lk.dark);
        // A black cassock, a white surplice, a stole over a peg.
        let cas = [0.12, 0.11, 0.13];
        let x0 = -hx + 0.14;
        self.pole(t, [x0, 1.02, z + 0.04], [x0, 0.98, z + 0.04], 0.01, 0.01, lk.iron);
        self.face(t, [[x0 - 0.08, 0.98, z + 0.05], [x0 + 0.08, 0.98, z + 0.05], [x0 + 0.11, 0.24, z + 0.08], [x0 - 0.11, 0.24, z + 0.08]], V3::new(0.0, 0.0, 1.0), cas, false);
        let x1 = 0.04;
        self.face(t, [[x1 - 0.09, 0.98, z + 0.06], [x1 + 0.09, 0.98, z + 0.06], [x1 + 0.14, 0.52, z + 0.10], [x1 - 0.14, 0.52, z + 0.10]], V3::new(0.0, 0.0, 1.0), [0.90, 0.89, 0.85], false);
        self.face(t, [[x1 - 0.10, 0.88, z + 0.061], [x1 - 0.06, 0.88, z + 0.061], [x1 - 0.06, 0.60, z + 0.09], [x1 - 0.10, 0.60, z + 0.09]], V3::new(0.0, 0.0, 1.0), [0.78, 0.77, 0.73], false);
        let stole = if var & 1 == 0 { [0.62, 0.14, 0.14] } else { [0.24, 0.42, 0.26] };
        let x2 = hx - 0.12;
        for dx in [-0.035f32, 0.035] {
            self.face(t, [[x2 + dx - 0.02, 1.0, z + 0.04], [x2 + dx + 0.02, 1.0, z + 0.04], [x2 + dx * 1.3 + 0.02, 0.58, z + 0.05], [x2 + dx * 1.3 - 0.02, 0.58, z + 0.05]], V3::new(0.0, 0.0, 1.0), stole, false);
        }
    }

    fn fur_desk(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look) {
        let w = lk.oak;
        let y = TABLE_TOP;
        self.legs(t, hx - 0.02, hz - 0.01, y - 0.04, 0.022, k(w, 0.8));
        self.bx(t, [-hx + 0.01, y - 0.10, -hz], [hx - 0.01, y, hz - 0.01], w);
        self.front(t, -0.16, y - 0.085, 0.16, y - 0.02, hz - 0.008, k(w, 1.15));
        // The register open on it, an inkwell, a quill and the sand box.
        self.face(t, [[-0.22, y + 0.012, -0.10], [0.12, y + 0.012, -0.10], [0.12, y + 0.012, 0.10], [-0.22, y + 0.012, 0.10]], V3::new(0.0, 1.0, 0.0), [0.34, 0.20, 0.14], false);
        self.top(t, -0.21, -0.09, -0.05, 0.09, y + 0.022, [0.92, 0.89, 0.80]);
        self.top(t, -0.04, -0.09, 0.11, 0.09, y + 0.022, [0.89, 0.86, 0.77]);
        for i in 0..4 {
            let z = -0.06 + 0.035 * i as f32;
            self.top(t, -0.19, z, -0.07, z + 0.006, y + 0.024, [0.35, 0.32, 0.30]);
        }
        self.pole(t, [0.20, y, -0.06], [0.20, y + 0.05, -0.06], 0.03, 0.026, [0.10, 0.10, 0.12]);
        self.limb(t, [0.20, y + 0.05, -0.06], [0.24, y + 0.20, -0.12], 0.6, [0.92, 0.90, 0.84]);
        self.bx(t, [0.17, y, 0.02], [0.25, y + 0.04, 0.09], k(w, 1.2));
    }

    fn fur_hymnboard(&self, t: &mut Mesh, hz: f32, lk: &Look, var: u32) {
        let z = -hz + 0.01;
        let w = lk.dark;
        let (y0, y1) = (0.78, 1.26);
        self.front(t, -0.13, y0, 0.13, y1, z, w);
        self.front(t, -0.08, y1, 0.08, y1 + 0.05, z, w);
        self.front(t, -0.11, y0 + 0.02, 0.11, y1 - 0.02, z + 0.003, k(w, 1.3));
        // Three numbers, black on white cards.
        for r in 0..3 {
            let ya = y1 - 0.06 - 0.14 * r as f32;
            self.front(t, -0.10, ya - 0.10, 0.10, ya, z + 0.005, [0.92, 0.90, 0.84]);
            let digits = 1 + ((var >> (r * 3)) % 3) as i32;
            for d in 0..digits {
                let x = -0.06 + 0.05 * d as f32;
                self.front(t, x - 0.014, ya - 0.085, x + 0.014, ya - 0.015, z + 0.007, [0.10, 0.10, 0.10]);
            }
        }
    }

    fn fur_almsbox(&self, t: &mut Mesh, lk: &Look) {
        let w = lk.dark;
        self.bx(t, [-0.06, 0.0, -0.06], [0.06, 0.40, 0.06], w);
        self.bx(t, [-0.10, 0.40, -0.09], [0.10, 0.56, 0.09], k(w, 1.15));
        self.bx(t, [-0.11, 0.56, -0.10], [0.11, 0.58, 0.10], k(w, 1.3));
        for y in [0.43f32, 0.53] {
            self.bx(t, [-0.105, y, -0.095], [0.105, y + 0.018, 0.095], lk.iron);
        }
        self.top(t, -0.04, -0.008, 0.04, 0.008, 0.582, [0.05, 0.05, 0.05]);
        self.bx(t, [-0.02, 0.46, 0.09], [0.02, 0.50, 0.10], [0.60, 0.52, 0.30]);
    }

    fn fur_banner(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look, var: u32) {
        let z = -hz + 0.05;
        let (cloth, mark) = match var % 3 {
            0 => ([0.20, 0.30, 0.56], [0.90, 0.86, 0.74]),
            1 => ([0.60, 0.14, 0.14], [0.88, 0.70, 0.30]),
            _ => ([0.24, 0.40, 0.28], [0.88, 0.70, 0.30]),
        };
        let (y0, y1) = (0.66, 1.34);
        let (x0, x1) = (-hx + 0.12, hx - 0.12);
        self.pole(t, [x0 - 0.05, y1 + 0.02, z], [x1 + 0.05, y1 + 0.02, z], 0.012, 0.012, [0.86, 0.68, 0.32]);
        for x in [x0 - 0.05, x1 + 0.05] {
            self.pole(t, [x, y1 + 0.02, -hz], [x, y1 + 0.02, z], 0.008, 0.008, lk.iron);
        }
        self.front(t, x0, y0 + 0.10, x1, y1, z + 0.005, cloth);
        // A swallowtail hem, a fringe, and the guild's mark.
        self.face(t, [[x0, y0 + 0.10, z + 0.005], [0.0, y0 + 0.18, z + 0.005], [0.0, y0 + 0.18, z + 0.005], [x0, y0, z + 0.005]], V3::new(0.0, 0.0, 1.0), cloth, false);
        self.face(t, [[0.0, y0 + 0.18, z + 0.005], [x1, y0 + 0.10, z + 0.005], [x1, y0, z + 0.005], [0.0, y0 + 0.18, z + 0.005]], V3::new(0.0, 0.0, 1.0), cloth, false);
        self.front(t, x0 + 0.02, y1 - 0.05, x1 - 0.02, y1 - 0.03, z + 0.007, mark);
        match var % 3 {
            0 => {
                // A boat: hull and sail.
                self.front(t, -0.10, 0.92, 0.10, 0.97, z + 0.008, mark);
                self.face(t, [[-0.01, 1.16, z + 0.008], [0.06, 0.99, z + 0.008], [0.06, 0.99, z + 0.008], [-0.01, 0.99, z + 0.008]], V3::new(0.0, 0.0, 1.0), mark, false);
            }
            1 => {
                self.front(t, -0.016, 0.86, 0.016, 1.18, z + 0.008, mark);
                self.front(t, -0.08, 1.06, 0.08, 1.09, z + 0.008, mark);
            }
            _ => {
                self.glow(t, 0.0, 1.04, z + 0.01, 0.06, mark, 0.9);
            }
        }
    }

    /// Pipe organ against a wall: an oak case, three towers of tin pipes
    /// in front, the console at its foot. The bench is a `Bench`.
    fn fur_organ(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look) {
        let w = lk.dark;
        let top = (lk.head - 0.10).clamp(1.3, 1.9);
        let back = -hz;
        let cz = -hz + 0.30;
        self.bx(t, [-hx + 0.02, 0.0, back], [hx - 0.02, top, back + 0.26], k(w, 0.85));
        self.bx(t, [-hx, top - 0.05, back], [hx, top, back + 0.30], k(w, 1.1));
        // Pipes: a tall tower in the middle, two flats either side, their
        // mouths a dark notch a quarter of the way up.
        let tin = [0.78, 0.79, 0.82];
        let n = 13;
        for i in 0..n {
            let u = (i as f32 + 0.5) / n as f32 * 2.0 - 1.0;
            let x = u * (hx - 0.08);
            let tower = (u.abs() < 0.2) as i32 as f32;
            let hgt = (top - 0.62) * (0.55 + 0.30 * tower + 0.25 * (1.0 - u.abs()).powf(1.5));
            let r = 0.026 + 0.008 * tower;
            let z = back + 0.30 + 0.02 * tower;
            self.pole(t, [x, 0.62, z], [x, 0.62 + hgt, z], r, r, jit(tin, self.wx + i, self.wy, 0x7A31, 0.05));
            self.pole(t, [x, 0.56, z], [x, 0.62, z], r * 0.3, r, k(tin, 0.85));
            self.front(t, x - r * 0.6, 0.62 + hgt * 0.10, x + r * 0.6, 0.62 + hgt * 0.10 + 0.03, z + r, [0.10, 0.10, 0.12]);
        }
        // Gilded caps on the towers' cornice.
        self.bx(t, [-hx + 0.02, 0.56, back + 0.26], [hx - 0.02, 0.62, cz + 0.06], k(w, 1.15));
        // The console: two manuals, stops either side, the music desk.
        self.bx(t, [-0.32, 0.0, cz], [0.32, 0.40, cz + 0.20], k(w, 0.95));
        for (i, y) in [0.40f32, 0.45].iter().enumerate() {
            let z0 = cz + 0.20 - 0.05 * i as f32;
            self.bx(t, [-0.26, *y, z0 - 0.06], [0.26, *y + 0.025, z0], [0.92, 0.90, 0.84]);
            for j in 0..10 {
                let x = -0.24 + 0.052 * j as f32;
                if j % 7 == 2 || j % 7 == 6 {
                    continue;
                }
                self.bx(t, [x, *y + 0.025, z0 - 0.06], [x + 0.024, *y + 0.04, z0 - 0.03], [0.10, 0.09, 0.09]);
            }
        }
        for x in [-0.30f32, 0.27] {
            for j in 0..3 {
                self.disc_v(t, [x + 0.015, 0.50 + 0.06 * j as f32, cz + 0.12], 0.012, if j % 2 == 0 { [0.90, 0.88, 0.82] } else { [0.62, 0.16, 0.14] });
            }
        }
        self.face(t, [[-0.18, 0.64, cz + 0.04], [0.18, 0.64, cz + 0.04], [0.18, 0.52, cz + 0.10], [-0.18, 0.52, cz + 0.10]], V3::new(0.0, 0.5, 0.86).norm(), [0.90, 0.87, 0.78], false);
        // Pedalboard.
        for j in 0..7 {
            let x = -0.24 + 0.075 * j as f32;
            self.bx(t, [x, 0.0, cz + 0.20], [x + 0.04, 0.03, hz], k(w, 1.2));
        }
    }

    fn fur_harmonium(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look) {
        let w = lk.oak;
        self.bx(t, [-hx + 0.02, 0.0, -hz], [hx - 0.02, 0.50, hz - 0.04], k(w, 0.9));
        self.bx(t, [-hx, 0.50, -hz], [hx, 0.53, hz - 0.02], w);
        self.bx(t, [-hx + 0.02, 0.53, -hz], [hx - 0.02, 0.80, -hz + 0.06], k(w, 0.85));
        self.bx(t, [-hx + 0.04, 0.50, hz - 0.10], [hx - 0.04, 0.53, hz - 0.01], [0.92, 0.90, 0.84]);
        for j in 0..8 {
            let x = -hx + 0.07 + 0.065 * j as f32;
            if j % 3 == 2 {
                continue;
            }
            self.bx(t, [x, 0.53, hz - 0.10], [x + 0.025, 0.545, hz - 0.05], [0.10, 0.09, 0.09]);
        }
        self.face(t, [[-0.14, 0.76, -hz + 0.07], [0.14, 0.76, -hz + 0.07], [0.14, 0.60, -hz + 0.11], [-0.14, 0.60, -hz + 0.11]], V3::new(0.0, 0.5, 0.86).norm(), [0.90, 0.87, 0.78], false);
        self.front(t, -hx + 0.06, 0.08, hx - 0.06, 0.42, hz - 0.035, k(w, 1.12));
        for x in [-0.08f32, 0.04] {
            self.bx(t, [x, 0.02, hz - 0.04], [x + 0.08, 0.05, hz + 0.06], [0.30, 0.22, 0.16]);
        }
    }

    /// A runner down an aisle, at any length: red with a gold border.
    fn fur_runner(&self, t: &mut Mesh, it: &Item) {
        let (a, d) = if matches!(it.face, crate::interior::Side::N | crate::interior::Side::S) { (it.w, it.h) } else { (it.h, it.w) };
        let (hx, hz) = (a as f32 / SUB as f32 * 0.5, d as f32 / SUB as f32 * 0.5);
        let y = 0.007;
        let red = jit([0.52, 0.12, 0.12], self.wx, self.wy, 0x7A41, 0.05);
        let ax = (hx - 0.03).min(0.17);
        self.top(t, -ax, -hz + 0.02, ax, hz - 0.02, y, [0.78, 0.60, 0.28]);
        self.top(t, -ax + 0.025, -hz + 0.045, ax - 0.025, hz - 0.045, y + 0.001, red);
        // Worn paler down the middle where the feet go.
        self.top(t, -0.04, -hz + 0.10, 0.04, hz - 0.10, y + 0.002, k(red, 1.12));
    }

    fn fur_notices(&self, t: &mut Mesh, hz: f32, lk: &Look) {
        let z = -hz + 0.01;
        self.front(t, -0.14, 0.62, 0.14, 1.00, z, lk.dark);
        self.front(t, -0.12, 0.64, 0.12, 0.98, z + 0.002, [0.56, 0.42, 0.28]);
        for (x0, y0, x1, y1, c) in [(-0.10f32, 0.80f32, -0.01f32, 0.95f32, [0.92f32, 0.90f32, 0.82f32]), (0.01, 0.84, 0.10, 0.96, [0.86, 0.84, 0.70]), (-0.08, 0.66, 0.06, 0.78, [0.90, 0.88, 0.86])] {
            self.front(t, x0, y0, x1, y1, z + 0.004, c);
        }
    }

    // ---- shrine ---------------------------------------------------------

    fn fur_idol(&self, t: &mut Mesh, lk: &Look, var: u32) {
        let st = mix3(lk.stone, [0.60, 0.57, 0.51], 0.6);
        // Pedestal in two steps, as outside.
        self.bx(t, [-0.42, 0.0, -0.30], [0.42, 0.12, 0.30], k(st, 0.9));
        self.bx(t, [-0.30, 0.12, -0.22], [0.30, 0.42, 0.22], st);
        self.bx(t, [-0.32, 0.40, -0.24], [0.32, 0.43, 0.24], k(st, 1.1));
        // The figure: small and dark, robed, a fish held to its breast,
        // the stone behind it carved as a wave.
        let fig = [0.33, 0.30, 0.27];
        self.bx(t, [-0.27, 0.43, -0.22], [0.27, 1.22, -0.15], k(st, 0.82));
        self.disc_v(t, [0.0, 1.06, -0.148], 0.18, k(st, 0.98));
        self.pole(t, [0.0, 0.43, 0.0], [0.0, 0.92, 0.0], 0.17, 0.09, fig);
        self.pole(t, [0.0, 0.92, 0.0], [0.0, 0.97, 0.0], 0.06, 0.06, k(fig, 0.9));
        blob(t, self.cam, self.v(0.0, 1.04, 0.0), 0.085, 0.09, 7, h2(self.wx, self.wy, 0x7A51), k(fig, 1.08), self.occ, self.shade);
        // Hands smoothed pale where people touch them, and the fish.
        self.bx(t, [-0.10, 0.74, 0.08], [0.10, 0.79, 0.15], [0.58, 0.56, 0.52]);
        self.face(t, [[-0.12, 0.82, 0.155], [0.09, 0.80, 0.155], [0.09, 0.74, 0.155], [-0.12, 0.77, 0.155]], V3::new(0.0, 0.0, 1.0), [0.66, 0.70, 0.72], false);
        // A garland of flowers at the neck, a string of floats.
        let flowers = [[0.92, 0.70, 0.22], [0.86, 0.30, 0.24], [0.94, 0.90, 0.80]];
        for i in 0..9 {
            let a = std::f32::consts::PI * (i as f32 / 8.0);
            let (x, z) = (a.cos() * 0.09, a.sin() * 0.06 + 0.02);
            self.glow(t, x * 1.3, 0.93 - 0.08 * a.sin(), z * 1.3 + 0.05, 0.026, flowers[(i + var as usize) % 3], 1.0);
        }
        for x in [-0.36f32, -0.18, 0.18, 0.36] {
            self.glow(t, x, 0.13, 0.31, 0.025, [0.86, 0.46, 0.20], 1.0);
        }
        self.limb(t, [-0.40, 0.13, 0.31], [0.40, 0.13, 0.31], 0.5, [0.62, 0.56, 0.40]);
    }

    fn fur_offering_table(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look) {
        let w = lk.dark;
        let y = 0.30;
        self.legs(t, hx - 0.04, hz - 0.02, y - 0.03, 0.025, k(w, 0.85));
        self.bx(t, [-hx + 0.02, y - 0.03, -hz + 0.01], [hx - 0.02, y, hz - 0.01], w);
        // A red cloth laid down its length, hanging over the front.
        let red = [0.64, 0.16, 0.14];
        self.top(t, -hx + 0.10, -hz + 0.02, hx - 0.10, hz - 0.01, y + 0.003, red);
        self.front(t, -0.12, y - 0.12, 0.12, y + 0.003, hz - 0.005, red);
        self.front(t, -0.12, y - 0.13, 0.12, y - 0.11, hz - 0.003, [0.86, 0.68, 0.30]);
    }

    fn fur_offering_bowl(&self, t: &mut Mesh, var: u32) {
        let clay = [0.62, 0.40, 0.26];
        self.pole(t, [0.0, 0.0, 0.0], [0.0, 0.045, 0.0], 0.04, 0.065, clay);
        let fill = match var % 4 {
            0 => [0.92, 0.90, 0.84],
            1 => [0.60, 0.52, 0.36],
            2 => [0.95, 0.95, 0.95],
            _ => [0.84, 0.74, 0.66],
        };
        self.disc(t, 0.0, 0.047, 0.0, 0.058, 8, fill, 1.0);
        if var % 4 == 1 {
            self.face(t, [[-0.05, 0.055, 0.0], [0.04, 0.06, -0.01], [0.04, 0.05, 0.01], [-0.05, 0.05, 0.01]], V3::new(0.0, 1.0, 0.0), [0.70, 0.62, 0.46], false);
        }
    }

    fn fur_incense(&self, t: &mut Mesh, lk: &Look) {
        let bronze = [0.46, 0.40, 0.28];
        self.pole(t, [0.0, 0.0, 0.0], [0.0, 0.03, 0.0], 0.05, 0.05, k(bronze, 0.8));
        self.pole(t, [0.0, 0.03, 0.0], [0.0, 0.08, 0.0], 0.05, 0.07, bronze);
        self.disc(t, 0.0, 0.08, 0.0, 0.06, 8, [0.56, 0.54, 0.50], 1.0);
        for (dx, dz, lean) in [(-0.015f32, 0.0f32, -0.02f32), (0.012, 0.01, 0.015), (0.0, -0.015, 0.0)] {
            let tip = [dx + lean, 0.24, dz];
            self.limb(t, [dx, 0.08, dz], tip, 0.5, [0.42, 0.22, 0.14]);
            self.glow(t, tip[0], tip[1], tip[2], 0.008, [1.0, 0.50, 0.20], 1.0);
        }
        // Smoke climbing, swaying a little.
        for i in 0..5 {
            let y = 0.26 + 0.09 * i as f32;
            let sx = 0.025 * (lk.wave * 0.9 + i as f32 * 0.8).sin();
            self.glow(t, sx, y, 0.0, 0.018 + 0.010 * i as f32, [0.86, 0.86, 0.86], 0.20 - 0.03 * i as f32);
        }
    }

    fn fur_mat(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look) {
        let y = 0.006;
        let (ax, az) = (hx - 0.06, hz - 0.06);
        self.top(t, -ax, -az, ax, az, y, k(lk.straw, 0.82));
        let n = 9;
        for i in 0..n {
            let z0 = -az + 0.03 + (2.0 * az - 0.06) * i as f32 / n as f32;
            let z1 = z0 + (2.0 * az - 0.06) / n as f32 - 0.01;
            self.top(t, -ax + 0.03, z0, ax - 0.03, z1, y + 0.001, jit(lk.straw, self.wx + i, self.wy, 0x7A61, 0.08));
        }
        for x in [-ax + 0.05, ax - 0.08] {
            self.top(t, x, -az + 0.02, x + 0.03, az - 0.02, y + 0.002, [0.58, 0.18, 0.16]);
        }
    }

    fn fur_shrinebell(&self, t: &mut Mesh, lk: &Look) {
        let top = lk.head;
        let bronze = [0.42, 0.50, 0.38];
        self.pole(t, [0.0, top, 0.0], [0.0, 1.42, 0.0], 0.008, 0.008, lk.dark);
        self.pole(t, [0.0, 1.42, 0.0], [0.0, 1.38, 0.0], 0.02, 0.03, k(bronze, 0.9));
        self.pole(t, [0.0, 1.38, 0.0], [0.0, 1.20, 0.0], 0.05, 0.10, bronze);
        self.pole(t, [0.0, 1.20, 0.0], [0.0, 1.18, 0.0], 0.105, 0.105, k(bronze, 0.8));
        // The pull rope, a tassel at its end.
        self.pole(t, [0.0, 1.20, 0.0], [0.0, 0.70, 0.0], 0.007, 0.007, [0.72, 0.18, 0.16]);
        self.pole(t, [0.0, 0.70, 0.0], [0.0, 0.62, 0.0], 0.012, 0.025, [0.72, 0.18, 0.16]);
    }

    fn fur_votives(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look, var: u32) {
        let w = lk.dark;
        let z = -hz + 0.08;
        for x in [-hx + 0.03, hx - 0.03] {
            self.bx(t, [x - 0.025, 0.0, z - 0.025], [x + 0.025, 1.18, z + 0.025], w);
        }
        for y in [0.72f32, 1.12] {
            self.bx(t, [-hx + 0.01, y, z - 0.02], [hx - 0.01, y + 0.035, z + 0.02], k(w, 1.15));
        }
        // Tablets on cords, two rows, each painted.
        let paint = [[0.26, 0.38, 0.60], [0.66, 0.24, 0.20], [0.30, 0.50, 0.36], [0.82, 0.66, 0.28]];
        for row in 0..2 {
            let ry = if row == 0 { 1.12 } else { 0.72 };
            let n = 6;
            for i in 0..n {
                let x = -hx + 0.12 + (2.0 * hx - 0.24) * i as f32 / (n - 1) as f32;
                let r = r01(self.wx + i + row * 11, self.wy, 0x7A71 ^ var);
                let drop = 0.06 + 0.08 * r;
                self.limb(t, [x, ry, z + 0.025], [x, ry - drop, z + 0.03], 0.5, [0.80, 0.74, 0.58]);
                let (ty1, ty0) = (ry - drop, ry - drop - 0.11);
                let wood = jit([0.70, 0.56, 0.38], self.wx + i, self.wy + row, 0x7A72, 0.10);
                self.bx(t, [x - 0.045, ty0, z + 0.025], [x + 0.045, ty1, z + 0.04], wood);
                let c = paint[((r * 7.0) as usize + i as usize) % 4];
                self.front(t, x - 0.03, ty0 + 0.03, x + 0.03, ty0 + 0.05, z + 0.042, c);
                self.front(t, x - 0.004, ty0 + 0.05, x + 0.004, ty1 - 0.02, z + 0.042, [0.30, 0.24, 0.18]);
            }
        }
    }
}

// ---- sacred ----
fn mix3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

// ---- civic and roman --------------------------------------------------------
//
// The pieces the warehouse, boathouse, prison, towers and the Roman house
// are furnished with, and the dressing that tells one plain house from
// another.

impl<SH, G> Site<'_, SH, G>
where
    SH: Fn(V3, [f32; 3], f32) -> [f32; 3],
    G: Fn(f32, f32) -> f32,
{
    /// A triangle in model space, shaded as a face.
    fn tri3(&self, t: &mut Mesh, a: [f32; 3], b: [f32; 3], c: [f32; 3], n: V3, col: [f32; 3]) {
        self.face(t, [a, b, c, c], n, col, false);
    }

    /// A ring of short poles: a hoop, a wheel rim, a key ring. In the
    /// plane through `c` spanned by `u` and `v`.
    #[allow(clippy::too_many_arguments)]
    fn hoop(&self, t: &mut Mesh, c: [f32; 3], u: [f32; 3], v: [f32; 3], r: f32, w: f32, n: usize, col: [f32; 3]) {
        let pt = |a: f32| [c[0] + (u[0] * a.cos() + v[0] * a.sin()) * r, c[1] + (u[1] * a.cos() + v[1] * a.sin()) * r, c[2] + (u[2] * a.cos() + v[2] * a.sin()) * r];
        for i in 0..n {
            let (a0, a1) = (i as f32 * TAU / n as f32, (i + 1) as f32 * TAU / n as f32);
            self.pole(t, pt(a0), pt(a1), w, w, col);
        }
    }

    // ---- house dressing ---------------------------------------------------

    fn fur_picture(&self, t: &mut Mesh, hz: f32, lk: &Look, var: u32) {
        let z = -hz + 0.006;
        let (x0, x1, y0, y1) = (-0.19, 0.19, 0.60, 0.88);
        let frame = if var & 4 != 0 { [0.66, 0.52, 0.24] } else { lk.dark };
        self.front(t, x0, y0, x1, y1, z, frame);
        let (a, b, c, d) = (x0 + 0.03, y0 + 0.03, x1 - 0.03, y1 - 0.03);
        let z = z + 0.003;
        let ym = (b + d) * 0.5;
        match var % 4 {
            0 => {
                // A boat in a storm.
                self.front(t, a, ym, c, d, z, [0.46, 0.50, 0.54]);
                self.front(t, a, b, c, ym, z, [0.18, 0.26, 0.34]);
                self.front(t, -0.05, ym - 0.02, 0.06, ym + 0.01, z + 0.002, [0.32, 0.20, 0.12]);
                self.front(t, -0.01, ym + 0.01, 0.04, ym + 0.08, z + 0.002, [0.86, 0.82, 0.72]);
                self.front(t, a, ym - 0.03, -0.07, ym, z + 0.002, [0.78, 0.82, 0.84]);
            }
            1 => {
                // A stern ancestor.
                self.front(t, a, b, c, d, z, [0.20, 0.16, 0.12]);
                self.front(t, -0.08, b, 0.08, ym - 0.01, z + 0.002, [0.10, 0.10, 0.12]);
                self.front(t, -0.045, ym - 0.01, 0.045, ym + 0.08, z + 0.002, [0.80, 0.66, 0.52]);
                self.front(t, -0.05, ym + 0.06, 0.05, ym + 0.095, z + 0.003, [0.34, 0.30, 0.28]);
            }
            2 => {
                // The harbour: sky, a row of houses, the water.
                self.front(t, a, ym, c, d, z, [0.62, 0.72, 0.82]);
                self.front(t, a, b, c, ym - 0.03, z, [0.26, 0.40, 0.52]);
                for i in 0..5 {
                    let x = a + 0.01 + i as f32 * 0.062;
                    let col = [[0.82, 0.78, 0.66], [0.66, 0.36, 0.28], [0.74, 0.70, 0.52]][i % 3];
                    self.front(t, x, ym - 0.03, x + 0.05, ym + 0.03 + 0.012 * (i % 2) as f32, z + 0.002, col);
                }
            }
            _ => {
                // Pressed flowers on cream.
                self.front(t, a, b, c, d, z, [0.86, 0.82, 0.70]);
                for (i, (fx, fy)) in [(-0.08f32, 0.05f32), (0.02, 0.09), (0.09, 0.03), (-0.02, -0.04), (0.07, -0.06)].iter().enumerate() {
                    let col = [[0.72, 0.30, 0.34], [0.40, 0.46, 0.70], [0.82, 0.66, 0.30]][i % 3];
                    self.front(t, fx - 0.018, ym + fy - 0.018, fx + 0.018, ym + fy + 0.018, z + 0.002, col);
                    self.front(t, fx - 0.004, ym + fy - 0.08, fx + 0.004, ym + fy - 0.018, z + 0.001, [0.34, 0.46, 0.26]);
                }
            }
        }
    }

    fn fur_pegs(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look, var: u32) {
        let z = -hz;
        let y = 0.86;
        self.bx(t, [-hx + 0.04, y - 0.03, z], [hx - 0.04, y + 0.03, z + 0.03], lk.dark);
        let n = 3;
        for i in 0..n {
            let x = -hx + 0.10 + (2.0 * hx - 0.20) * i as f32 / (n - 1) as f32;
            self.pole(t, [x, y, z + 0.03], [x, y + 0.02, z + 0.09], 0.012, 0.012, lk.oak);
        }
        // A coat hanging off the first peg, a hat or a shawl on the last.
        let coat = [[0.30, 0.28, 0.24], [0.42, 0.24, 0.18], [0.24, 0.30, 0.38], [0.46, 0.40, 0.28]][(var % 4) as usize];
        let cx = -hx + 0.10;
        self.bx(t, [cx - 0.09, y - 0.46, z + 0.02], [cx + 0.09, y - 0.02, z + 0.09], coat);
        self.bx(t, [cx - 0.10, y - 0.50, z + 0.03], [cx + 0.10, y - 0.40, z + 0.10], k(coat, 0.9));
        self.bx(t, [cx - 0.04, y - 0.10, z + 0.09], [cx + 0.04, y - 0.02, z + 0.10], k(coat, 0.75));
        let hx2 = hx - 0.10;
        if var & 8 != 0 {
            self.bx(t, [hx2 - 0.08, y - 0.30, z + 0.02], [hx2 + 0.08, y - 0.01, z + 0.06], lk.rag[2]);
        } else {
            self.pole(t, [hx2, y + 0.01, z + 0.06], [hx2, y + 0.08, z + 0.06], 0.07, 0.06, [0.20, 0.18, 0.16]);
            self.disc(t, hx2, y + 0.012, z + 0.06, 0.10, 8, [0.22, 0.20, 0.18], 1.0);
        }
    }

    fn fur_boots(&self, t: &mut Mesh, lk: &Look, var: u32) {
        let leather = if var & 1 == 0 { [0.26, 0.18, 0.12] } else { [0.48, 0.36, 0.22] };
        let _ = lk;
        for (i, x) in [-0.06f32, 0.07].iter().enumerate() {
            let tilt = if i == 1 && var & 2 != 0 { 0.03 } else { 0.0 };
            self.bx(t, [x - 0.035, 0.0, -0.08], [x + 0.035, 0.03, 0.08], k(leather, 0.7));
            self.bx(t, [x - 0.032, 0.03, -0.06 + tilt], [x + 0.032, 0.20, tilt], leather);
            self.bx(t, [x - 0.03, 0.03, 0.0], [x + 0.03, 0.07, 0.07], leather);
        }
    }

    fn fur_woodpile(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look) {
        let bark = [0.34, 0.25, 0.17];
        let end = [0.74, 0.60, 0.42];
        let r = 0.045;
        let mut y = r;
        for row in 0..4 {
            let n = 6 - row;
            for i in 0..n {
                let x = -hx + 0.07 + r * row as f32 + i as f32 * (2.0 * r + 0.01);
                if x > hx - 0.05 {
                    break;
                }
                let c = jit(bark, self.wx + i, self.wy + row, 0x7A01, 0.12);
                self.pole(t, [x, y, -hz + 0.02], [x, y, hz - 0.04], r, r, c);
                self.disc_v(t, [x, y, hz - 0.04], r * 0.9, jit(end, self.wx + i, row, 0x7A02, 0.10));
            }
            y += r * 1.8;
        }
        // A hatchet in the top log.
        self.pole(t, [hx - 0.12, y, 0.0], [hx - 0.04, y + 0.14, 0.02], 0.01, 0.01, lk.pine);
        self.bx(t, [hx - 0.16, y - 0.02, -0.01], [hx - 0.10, y + 0.03, 0.02], lk.iron);
    }

    fn fur_cradle(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look) {
        let w = lk.oak;
        let (ax, az) = (hx - 0.08, hz - 0.03);
        for x in [-ax + 0.03, ax - 0.03] {
            self.face(t, [[x, 0.06, -az], [x, 0.06, az], [x, 0.0, az * 0.6], [x, 0.0, -az * 0.6]], V3::new(1.0, 0.0, 0.0), k(w, 0.8), false);
        }
        self.bx(t, [-ax, 0.06, -az + 0.02], [ax, 0.30, az - 0.02], w);
        self.bx(t, [-ax + 0.03, 0.22, -az + 0.04], [ax - 0.03, 0.305, az - 0.04], lk.linen);
        self.bx(t, [-ax + 0.03, 0.24, -az + 0.06], [ax * 0.3, 0.31, az - 0.05], lk.rag[1]);
        // Hood over the head end.
        self.bx(t, [ax - 0.10, 0.30, -az + 0.02], [ax, 0.44, az - 0.02], k(w, 0.9));
    }

    fn fur_toys(&self, t: &mut Mesh, lk: &Look, var: u32) {
        let pale = [0.82, 0.78, 0.70];
        if var & 1 == 0 {
            // A horse on a wheeled board.
            self.bx(t, [-0.10, 0.02, -0.04], [0.08, 0.035, 0.04], lk.pine);
            for (x, z) in [(-0.08f32, -0.045f32), (0.06, -0.045), (-0.08, 0.045), (0.06, 0.045)] {
                self.disc_v(t, [x, 0.02, z], 0.02, lk.dark);
            }
            self.bx(t, [-0.07, 0.07, -0.025], [0.05, 0.12, 0.025], pale);
            for x in [-0.06f32, 0.04] {
                self.bx(t, [x - 0.01, 0.035, -0.02], [x + 0.01, 0.07, 0.02], pale);
            }
            self.bx(t, [0.04, 0.11, -0.02], [0.09, 0.17, 0.02], pale);
            self.bx(t, [0.03, 0.13, -0.022], [0.05, 0.17, 0.022], [0.30, 0.20, 0.12]);
        } else {
            // A rag ball and a whittled boat.
            blob(t, self.cam, self.v(-0.07, 0.05, 0.03), 0.05, 0.05, 6, h2(self.wx, self.wy, 0x7B01), lk.rag[0], 0.0, self.shade);
            self.bx(t, [0.0, 0.0, -0.06], [0.08, 0.04, 0.06], lk.pine);
            self.pole(t, [0.04, 0.04, 0.0], [0.04, 0.16, 0.0], 0.006, 0.006, lk.dark);
            self.front(t, 0.04, 0.07, 0.10, 0.15, 0.0, lk.linen);
        }
        // Blocks.
        for (i, (x, z)) in [(0.10f32, -0.08f32), (-0.12, -0.10), (0.13, 0.06)].iter().enumerate() {
            self.bx(t, [x - 0.025, 0.0, z - 0.025], [x + 0.025, 0.05, z + 0.025], lk.rag[i % 3]);
        }
    }

    fn fur_bookshelf(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look) {
        let w = lk.dark;
        let top = 1.02;
        let back = -hz;
        self.bx(t, [-hx + 0.02, 0.0, back], [hx - 0.02, top, back + 0.03], k(w, 0.7));
        for x in [-hx + 0.02, hx - 0.05] {
            self.bx(t, [x, 0.0, back], [x + 0.03, top, hz - 0.02], w);
        }
        self.bx(t, [-hx, top, back], [hx, top + 0.04, hz], k(w, 1.1));
        let books = [[0.46, 0.18, 0.14], [0.20, 0.26, 0.40], [0.26, 0.36, 0.22], [0.52, 0.40, 0.22], [0.30, 0.18, 0.24], [0.64, 0.58, 0.46]];
        for (si, y) in [0.04f32, 0.30, 0.56, 0.80].iter().enumerate() {
            self.bx(t, [-hx + 0.05, *y - 0.025, back], [hx - 0.05, *y, hz - 0.02], w);
            let mut x = -hx + 0.06;
            let mut i = 0;
            while x < hx - 0.08 {
                let r = r01(self.wx * 3 + i, self.wy + si as i32, 0x7C01);
                let bw = 0.022 + 0.02 * r;
                let bh = 0.13 + 0.07 * r01(i, si as i32, 0x7C02 ^ self.wx as u32);
                if r < 0.08 {
                    x += 0.04;
                } else {
                    let c = books[((r * 37.0) as usize) % books.len()];
                    self.bx(t, [x, *y, back + 0.04], [x + bw, *y + bh, hz - 0.04], c);
                    x += bw + 0.004;
                }
                i += 1;
            }
        }
    }

    /// What is left on a table. Same order as `Furn::words`.
    fn fur_clutter(&self, t: &mut Mesh, lk: &Look, var: u32) {
        match var % 6 {
            0 => {
                self.pole(t, [0.0, 0.0, 0.0], [0.0, 0.04, 0.0], 0.06, 0.08, lk.crock);
                for (dx, dz, c) in [(-0.03f32, 0.0f32, [0.70, 0.20, 0.16]), (0.03, 0.02, [0.62, 0.66, 0.24]), (0.0, -0.03, [0.74, 0.28, 0.16])] {
                    blob(t, self.cam, self.v(dx, 0.06, dz), 0.028, 0.028, 5, h2(self.wx, self.wy, 0x7D01), c, 0.0, self.shade);
                }
            }
            1 => {
                self.pole(t, [-0.05, 0.0, 0.0], [-0.05, 0.13, 0.0], 0.045, 0.035, lk.crock);
                for x in [0.04f32, 0.09] {
                    self.pole(t, [x, 0.0, 0.03], [x, 0.05, 0.03], 0.025, 0.025, lk.plate);
                }
            }
            2 => {
                self.bx(t, [-0.10, 0.0, -0.06], [0.06, 0.02, 0.06], lk.rag[2]);
                self.pole(t, [0.08, 0.0, -0.02], [0.08, 0.05, -0.02], 0.045, 0.05, k(lk.straw, 0.85));
                blob(t, self.cam, self.v(0.08, 0.06, -0.02), 0.03, 0.025, 5, h2(self.wx, self.wy, 0x7D02), lk.rag[0], 0.0, self.shade);
            }
            3 => {
                self.bx(t, [-0.10, 0.0, -0.06], [0.10, 0.012, 0.07], [0.36, 0.16, 0.12]);
                self.face(t, [[-0.09, 0.03, -0.05], [0.0, 0.015, -0.05], [0.0, 0.015, 0.06], [-0.09, 0.03, 0.06]], V3::new(0.2, 1.0, 0.0).norm(), [0.86, 0.82, 0.70], false);
                self.face(t, [[0.0, 0.015, -0.05], [0.09, 0.03, -0.05], [0.09, 0.03, 0.06], [0.0, 0.015, 0.06]], V3::new(-0.2, 1.0, 0.0).norm(), [0.82, 0.78, 0.66], false);
            }
            4 => {
                self.pole(t, [-0.04, 0.0, 0.0], [-0.04, 0.08, 0.0], 0.035, 0.035, [0.40, 0.46, 0.50]);
                self.pole(t, [0.02, 0.01, 0.02], [0.10, 0.012, 0.03], 0.006, 0.006, lk.dark);
                self.pole(t, [0.02, 0.0, 0.02], [0.02, 0.03, 0.02], 0.014, 0.012, lk.dark);
            }
            _ => {
                self.bx(t, [-0.08, 0.0, -0.05], [0.06, 0.05, 0.05], [0.68, 0.48, 0.26]);
                self.bx(t, [-0.09, 0.03, -0.06], [0.02, 0.055, 0.06], lk.linen);
            }
        }
    }

    fn fur_clock(&self, t: &mut Mesh, hz: f32, lk: &Look) {
        let w = lk.dark;
        let back = -hz;
        self.bx(t, [-0.10, 0.0, back], [0.10, 0.08, back + 0.20], k(w, 0.85));
        self.bx(t, [-0.08, 0.08, back], [0.08, 0.86, back + 0.15], w);
        self.bx(t, [-0.11, 0.86, back], [0.11, 1.12, back + 0.19], w);
        self.bx(t, [-0.12, 1.12, back], [0.12, 1.15, back + 0.20], k(w, 1.15));
        let zf = back + 0.19 + 0.002;
        self.front(t, -0.03, 0.30, 0.03, 0.70, back + 0.152, k(w, 1.2));
        self.disc_v(t, [0.0, 0.99, zf], 0.075, [0.88, 0.85, 0.74]);
        let a = (self.wx as f32 * 0.7).sin() * 2.0;
        self.pole(t, [0.0, 0.99, zf + 0.003], [a.cos() * 0.05, 0.99 + a.sin() * 0.05, zf + 0.003], 0.004, 0.004, [0.1, 0.1, 0.1]);
        self.pole(t, [0.0, 0.99, zf + 0.003], [0.0, 1.05, zf + 0.003], 0.004, 0.004, [0.1, 0.1, 0.1]);
        self.disc_v(t, [0.0, 0.40, back + 0.154], 0.025, [0.78, 0.62, 0.26]);
    }

    fn fur_settle(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look) {
        let w = lk.dark;
        // High back against the wall, arms, a box seat.
        self.bx(t, [-hx + 0.03, 0.0, -hz + 0.02], [hx - 0.03, 0.86, -hz + 0.07], w);
        self.bx(t, [-hx + 0.03, 0.0, -hz + 0.07], [hx - 0.03, SEAT, hz - 0.04], k(w, 0.9));
        self.bx(t, [-hx + 0.02, SEAT - 0.03, -hz + 0.07], [hx - 0.02, SEAT, hz - 0.02], k(w, 1.1));
        for x in [-hx + 0.03, hx - 0.07] {
            self.bx(t, [x, 0.0, -hz + 0.07], [x + 0.04, 0.46, hz - 0.03], w);
        }
        for i in 0..4 {
            let x = -hx + 0.12 + (2.0 * hx - 0.24) * i as f32 / 3.0;
            self.front(t, x - 0.05, 0.36, x + 0.05, 0.80, -hz + 0.072, k(w, 1.15));
        }
        self.bx(t, [-hx + 0.10, SEAT, -hz + 0.10], [0.0, SEAT + 0.05, hz - 0.06], lk.rag[0]);
    }

    // ---- roman --------------------------------------------------------------

    fn fur_couch(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look, var: u32) {
        let wood = if var & 1 == 0 { lk.dark } else { [0.42, 0.24, 0.14] };
        let bronze = [0.62, 0.46, 0.22];
        let (ax, az) = (hx - 0.03, hz - 0.04);
        // Turned legs.
        for (sx, sz) in [(-1.0f32, -1.0f32), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
            let (x, z) = (sx * (ax - 0.04), sz * (az - 0.04));
            self.pole(t, [x, 0.0, z], [x, 0.08, z], 0.025, 0.035, k(wood, 0.8));
            self.pole(t, [x, 0.08, z], [x, 0.15, z], 0.035, 0.022, wood);
        }
        self.bx(t, [-ax, 0.13, -az], [ax, 0.17, az], wood);
        self.front(t, -ax, 0.13, ax, 0.17, az + 0.002, bronze);
        // Mattress under a striped cover.
        let cover = [[0.62, 0.20, 0.16], [0.24, 0.30, 0.48], [0.66, 0.52, 0.24]][(var as usize >> 2) % 3];
        self.bx(t, [-ax + 0.02, 0.17, -az + 0.02], [ax - 0.02, 0.24, az - 0.02], [0.86, 0.82, 0.70]);
        for i in 0..5 {
            let x0 = -ax + 0.04 + (2.0 * ax - 0.08) * i as f32 / 5.0;
            let x1 = x0 + (2.0 * ax - 0.08) / 10.0;
            self.top(t, x0, -az + 0.02, x1, az - 0.02, 0.242, cover);
            self.front(t, x0, 0.17, x1, 0.24, az - 0.018, cover);
        }
        // Fulcrum: the curved headrest at the left end, bronze-capped.
        let ex = -ax + 0.02;
        self.bx(t, [ex, 0.17, -az + 0.02], [ex + 0.05, 0.34, az - 0.02], wood);
        self.pole(t, [ex + 0.03, 0.34, -az + 0.04], [ex + 0.03, 0.34, az - 0.04], 0.03, 0.03, wood);
        self.disc_v(t, [ex + 0.03, 0.34, az - 0.03], 0.035, bronze);
        // A bolster and a cushion.
        self.pole(t, [ex + 0.10, 0.27, -az + 0.05], [ex + 0.10, 0.27, az - 0.05], 0.045, 0.045, lk.rag[1]);
        self.bx(t, [0.05, 0.24, -az + 0.06], [0.22, 0.28, 0.02], lk.rag[2]);
    }

    fn fur_mensa(&self, t: &mut Mesh, lk: &Look) {
        let bronze = [0.56, 0.40, 0.20];
        let y = 0.36;
        for a in [0.4f32, 2.5, 4.6] {
            let (c, s) = (a.cos(), a.sin());
            self.pole(t, [c * 0.12, 0.0, s * 0.12], [c * 0.07, y * 0.5, s * 0.07], 0.016, 0.012, bronze);
            self.pole(t, [c * 0.07, y * 0.5, s * 0.07], [c * 0.10, y - 0.02, s * 0.10], 0.012, 0.012, bronze);
            self.disc(t, c * 0.12, 0.01, s * 0.12, 0.025, 6, k(bronze, 0.8), 1.0);
        }
        self.pole(t, [0.0, y - 0.025, 0.0], [0.0, y, 0.0], 0.15, 0.15, [0.62, 0.60, 0.56]);
        self.disc(t, 0.0, y + 0.001, 0.0, 0.15, 10, [0.78, 0.76, 0.72], 1.0);
        // A wine jug, a bowl of figs.
        self.pole(t, [-0.07, y, 0.03], [-0.07, y + 0.09, 0.03], 0.03, 0.022, [0.60, 0.32, 0.20]);
        self.pole(t, [0.06, y, -0.04], [0.06, y + 0.03, -0.04], 0.035, 0.05, [0.66, 0.40, 0.24]);
        for (dx, dz) in [(0.05f32, -0.05f32), (0.07, -0.03), (0.06, -0.06)] {
            self.disc(t, dx, y + 0.035, dz, 0.014, 5, [0.36, 0.20, 0.28], 1.0);
        }
        let _ = lk;
    }

    fn fur_focus(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look) {
        let plaster = [0.80, 0.74, 0.62];
        let y = 0.42;
        self.bx(t, [-hx + 0.02, 0.0, -hz], [hx - 0.02, y, hz - 0.01], plaster);
        // Arched fuel stores under the bench, logs in them.
        for x in [-0.30f32, 0.05] {
            self.front(t, x, 0.0, x + 0.22, 0.20, hz - 0.008, [0.12, 0.10, 0.09]);
            self.front(t, x + 0.03, 0.20, x + 0.19, 0.24, hz - 0.008, [0.12, 0.10, 0.09]);
            for i in 0..3 {
                self.disc_v(t, [x + 0.05 + 0.06 * i as f32, 0.05, hz - 0.006], 0.025, [0.62, 0.48, 0.32]);
            }
        }
        self.front(t, -hx + 0.02, 0.36, hx - 0.02, 0.38, hz - 0.006, [0.62, 0.26, 0.18]);
        // The charcoal bed and its glow.
        self.top(t, -hx + 0.06, -hz + 0.04, 0.10, hz - 0.05, y + 0.003, [0.10, 0.09, 0.08]);
        let fl = 0.85 + 0.15 * (lk.wave * 1.6).sin();
        for (dx, dz) in [(-0.30f32, -0.02f32), (-0.18, 0.03), (-0.06, -0.03), (0.04, 0.02)] {
            self.glow(t, dx, y + 0.02, dz, 0.025, [1.0, 0.45, 0.14], 0.9 * fl);
        }
        self.glow(t, -0.12, y + 0.05, 0.0, 0.16, [1.0, 0.50, 0.18], 0.14 * fl);
        self.flame(t, -0.12, y + 0.10, 0.04, FIRE_LIGHT, 3.0);
        // A gridiron with a pan on it, a pot on a trivet.
        for i in 0..5 {
            let x = -0.34 + i as f32 * 0.04;
            self.pole(t, [x, y + 0.05, -0.08], [x, y + 0.05, 0.08], 0.006, 0.006, lk.iron);
        }
        self.pole(t, [-0.26, y + 0.055, 0.0], [-0.26, y + 0.09, 0.0], 0.08, 0.08, k(lk.copper, 0.85));
        self.pole(t, [-0.05, y + 0.03, 0.0], [-0.05, y + 0.13, 0.0], 0.07, 0.08, [0.56, 0.32, 0.20]);
        // Cool end: bowls and a jug.
        self.pole(t, [0.24, y, 0.0], [0.24, y + 0.12, 0.0], 0.04, 0.03, [0.60, 0.34, 0.22]);
        self.pole(t, [0.36, y, 0.02], [0.36, y + 0.04, 0.02], 0.04, 0.06, [0.70, 0.46, 0.30]);
    }

    fn fur_quern(&self, t: &mut Mesh, lk: &Look) {
        let stone = [0.50, 0.48, 0.46];
        self.pole(t, [0.0, 0.0, 0.0], [0.0, 0.08, 0.0], 0.15, 0.15, k(lk.oak, 0.8));
        self.disc(t, 0.0, 0.081, 0.0, 0.15, 10, [0.90, 0.88, 0.82], 0.7);
        self.pole(t, [0.0, 0.08, 0.0], [0.0, 0.15, 0.0], 0.13, 0.13, k(stone, 0.9));
        self.pole(t, [0.0, 0.15, 0.0], [0.0, 0.22, 0.0], 0.12, 0.11, stone);
        self.disc(t, 0.0, 0.222, 0.0, 0.03, 6, [0.24, 0.22, 0.20], 1.0);
        self.pole(t, [0.08, 0.22, 0.0], [0.08, 0.34, 0.0], 0.012, 0.012, lk.pine);
    }

    fn fur_amphora(&self, t: &mut Mesh, hz: f32, var: u32) {
        let clay = jit([0.66, 0.40, 0.26], self.wx, self.wy, 0x7E01 ^ var, 0.08);
        let n = if var & 1 == 0 { 2 } else { 1 };
        for i in 0..n {
            let x = if n == 1 { 0.0 } else { -0.07 + 0.14 * i as f32 };
            let (zb, zt) = (-hz + 0.14, -hz + 0.05);
            let c = jit(clay, self.wx + i, self.wy, 0x7E02, 0.06);
            // Toe, belly, shoulder, neck, rim, leaning on the wall.
            self.pole(t, [x, 0.0, zb], [x, 0.08, zb - 0.01], 0.012, 0.05, c);
            self.pole(t, [x, 0.08, zb - 0.01], [x, 0.30, zt + 0.03], 0.05, 0.065, c);
            self.pole(t, [x, 0.30, zt + 0.03], [x, 0.40, zt + 0.01], 0.065, 0.03, k(c, 1.05));
            self.pole(t, [x, 0.40, zt + 0.01], [x, 0.52, zt], 0.022, 0.022, c);
            self.pole(t, [x, 0.52, zt], [x, 0.545, zt], 0.03, 0.03, k(c, 0.9));
            for s in [-1.0f32, 1.0] {
                self.limb(t, [x + s * 0.025, 0.50, zt], [x + s * 0.05, 0.42, zt + 0.01], 0.8, k(c, 0.85));
            }
            if var & 2 != 0 {
                self.disc_v(t, [x, 0.33, zt + 0.10], 0.02, [0.86, 0.82, 0.70]);
            }
        }
    }

    fn fur_brazier(&self, t: &mut Mesh, lk: &Look) {
        let bronze = [0.54, 0.38, 0.20];
        let y = 0.30;
        for a in [0.5f32, 2.6, 4.7] {
            let (c, s) = (a.cos(), a.sin());
            self.pole(t, [c * 0.13, 0.0, s * 0.13], [c * 0.09, y, s * 0.09], 0.012, 0.012, bronze);
            self.disc(t, c * 0.13, 0.012, s * 0.13, 0.025, 6, k(bronze, 0.8), 1.0);
        }
        self.pole(t, [0.0, y, 0.0], [0.0, y + 0.06, 0.0], 0.08, 0.13, bronze);
        self.disc(t, 0.0, y + 0.058, 0.0, 0.11, 9, [0.14, 0.11, 0.10], 1.0);
        let fl = 0.85 + 0.15 * (lk.wave * 2.1 + self.wx as f32).sin();
        for (dx, dz) in [(-0.04f32, 0.02f32), (0.03, -0.03), (0.04, 0.04), (-0.02, -0.05)] {
            self.glow(t, dx, y + 0.07, dz, 0.022, [1.0, 0.46, 0.14], 0.95 * fl);
        }
        self.glow(t, 0.0, y + 0.10, 0.0, 0.14, [1.0, 0.50, 0.18], 0.16 * fl);
        self.flame(t, 0.0, y + 0.14, 0.0, FIRE_LIGHT, 3.4);
    }

    fn fur_lararium(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look) {
        let z = -hz + 0.004;
        let red = [0.62, 0.22, 0.16];
        let (x0, x1, y0, y1) = (-hx + 0.10, hx - 0.10, 0.62, 1.00);
        self.front(t, x0, y0, x1, y1, z, red);
        // The niche, dark, with two little gods in it.
        self.front(t, x0 + 0.06, y0 + 0.06, x1 - 0.06, y1 - 0.04, z + 0.002, [0.16, 0.10, 0.08]);
        for x in [-0.06f32, 0.06] {
            self.pole(t, [x, y0 + 0.07, z + 0.03], [x, y0 + 0.17, z + 0.03], 0.015, 0.012, [0.56, 0.42, 0.20]);
            self.disc_v(t, [x, y0 + 0.19, z + 0.03], 0.016, [0.56, 0.42, 0.20]);
        }
        // Pediment over it, a ledge under it with a lamp.
        self.tri3(t, [x0 - 0.02, y1, z + 0.004], [x1 + 0.02, y1, z + 0.004], [0.0, y1 + 0.12, z + 0.004], V3::new(0.0, 0.0, 1.0), [0.80, 0.74, 0.62]);
        self.bx(t, [x0 - 0.02, y0 - 0.03, z], [x1 + 0.02, y0, z + 0.08], [0.80, 0.74, 0.62]);
        self.pole(t, [0.0, y0, z + 0.05], [0.0, y0 + 0.025, z + 0.05], 0.03, 0.02, [0.66, 0.42, 0.26]);
        if lk.night > 0.3 {
            self.glow(t, 0.03, y0 + 0.04, z + 0.06, 0.012, [1.0, 0.86, 0.50], 1.0);
            self.flame(t, 0.03, y0 + 0.05, z + 0.08, LAMP_LIGHT, 2.0);
        }
        // The painted serpent below, the household's genius.
        let green = [0.30, 0.42, 0.22];
        let mut p = [x0, y0 - 0.16, z + 0.002];
        for i in 1..8 {
            let x = x0 + (x1 - x0) * i as f32 / 7.0;
            let q = [x, y0 - 0.16 + 0.03 * ((i as f32) * 1.7).sin(), z + 0.002];
            self.limb(t, p, q, 1.0, green);
            p = q;
        }
    }

    fn fur_fresco(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look, var: u32) {
        let z = -hz + 0.004;
        // Pompeian red mostly, ochre and black now and then.
        let g = [0, 0, 1, 0, 2, 0][(var % 6) as usize];
        let ground = [[0.60, 0.20, 0.15], [0.74, 0.54, 0.24], [0.14, 0.13, 0.13]][g];
        let line = if g == 2 { [0.66, 0.24, 0.16] } else { [0.10, 0.08, 0.08] };
        let top = (lk.head - 0.10).min(1.20);
        let (x0, x1) = (-hx + 0.01, hx - 0.01);
        // Dado, then the main panel framed by a dark line.
        self.front(t, x0, 0.06, x1, 0.30, z, k(ground, 0.55));
        self.front(t, x0, 0.30, x1, top, z, ground);
        self.front(t, x0, 0.30, x1, 0.33, z + 0.001, line);
        let (a, b, c, d) = (x0 + 0.08, 0.40, x1 - 0.08, top - 0.08);
        for (p, q, r, s) in [(a, b, c, b + 0.012), (a, d - 0.012, c, d), (a, b, a + 0.012, d), (c - 0.012, b, c, d)] {
            self.front(t, p, q, r, s, z + 0.002, line);
        }
        // A little landscape in the middle of the panel.
        let (mx, my) = ((a + c) * 0.5, (b + d) * 0.5);
        self.front(t, mx - 0.12, my - 0.08, mx + 0.12, my + 0.08, z + 0.003, [0.70, 0.74, 0.62]);
        self.front(t, mx - 0.12, my - 0.08, mx + 0.12, my - 0.02, z + 0.004, [0.38, 0.48, 0.30]);
        self.front(t, mx - 0.03, my - 0.02, mx + 0.03, my + 0.04, z + 0.005, [0.86, 0.80, 0.66]);
        self.front(t, mx + 0.05, my - 0.02, mx + 0.07, my + 0.06, z + 0.005, [0.30, 0.38, 0.22]);
    }

    // ---- warehouse ------------------------------------------------------------

    fn fur_crates(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look, var: u32) {
        let wood = jit(lk.pine, self.wx, self.wy, 0x7F01, 0.08);
        #[allow(clippy::too_many_arguments)]
        fn one<SH, G>(me: &Site<'_, SH, G>, t: &mut Mesh, wood: [f32; 3], a: [f32; 3], b: [f32; 3], salt: i32)
        where
            SH: Fn(V3, [f32; 3], f32) -> [f32; 3],
            G: Fn(f32, f32) -> f32,
        {
            let c = jit(wood, me.wx + salt, me.wy, 0x7F02, 0.10);
            me.bx(t, a, b, c);
            let (x0, y0, x1, y1, z1) = (a[0], a[1], b[0], b[1], b[2]);
            // Battens round the face and a merchant's mark.
            let d = k(c, 0.78);
            me.front(t, x0, y1 - 0.03, x1, y1, z1 + 0.002, d);
            me.front(t, x0, y0, x1, y0 + 0.03, z1 + 0.002, d);
            me.front(t, x0, y0, x0 + 0.03, y1, z1 + 0.002, d);
            me.front(t, x1 - 0.03, y0, x1, y1, z1 + 0.002, d);
            let (m, ym) = ((x0 + x1) * 0.5, (y0 + y1) * 0.5);
            me.front(t, m - 0.04, ym - 0.03, m + 0.04, ym + 0.03, z1 + 0.003, [0.18, 0.14, 0.12]);
            me.front(t, m - 0.025, ym - 0.015, m + 0.025, ym + 0.015, z1 + 0.004, c);
        }
        let (ax, az) = (hx - 0.03, hz - 0.03);
        one(self, t, wood, [-ax, 0.0, -az], [-0.01, 0.30, az], 1);
        one(self, t, wood, [0.01, 0.0, -az], [ax, 0.28, az - 0.04], 2);
        one(self, t, wood, [-ax + 0.04, 0.30, -az + 0.04], [-0.03, 0.58, az - 0.06], 3);
        if var & 1 == 0 {
            one(self, t, wood, [0.04, 0.28, -az + 0.02], [ax - 0.03, 0.52, az - 0.10], 4);
        } else {
            // A bale in sacking on top instead.
            blob(t, self.cam, self.v(0.16, 0.38, 0.0), 0.13, 0.10, 6, h2(self.wx, self.wy, 0x7F03), [0.58, 0.49, 0.34], 0.0, self.shade);
        }
    }

    fn fur_rack(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look, var: u32) {
        let w = k(lk.oak, 0.9);
        let top = (lk.head - 0.08).max(1.1);
        let back = -hz;
        for x in [-hx + 0.02, hx - 0.06] {
            self.bx(t, [x, 0.0, back], [x + 0.04, top, back + 0.04], w);
            self.bx(t, [x, 0.0, hz - 0.06], [x + 0.04, top, hz - 0.02], w);
        }
        let shelves = [0.06f32, top * 0.36, top * 0.68, top - 0.04];
        let goods = [[0.58, 0.49, 0.34], [0.36, 0.30, 0.44], [0.62, 0.56, 0.44], [0.44, 0.24, 0.18], [0.30, 0.38, 0.30]];
        for (si, y) in shelves.iter().enumerate() {
            self.bx(t, [-hx + 0.02, *y - 0.03, back], [hx - 0.02, *y, hz - 0.02], k(w, 1.1));
            if si == 3 {
                break;
            }
            let room = shelves[si + 1] - *y - 0.05;
            let mut x = -hx + 0.07;
            let mut i = 0;
            while x < hx - 0.12 {
                let r = r01(self.wx * 5 + i, self.wy + si as i32, 0x8001 ^ var);
                let c = goods[((r * 41.0) as usize) % goods.len()];
                let wdt = 0.10 + 0.10 * r;
                if r < 0.35 {
                    // Bolts of cloth, lying along.
                    for j in 0..2 {
                        let yy = *y + 0.045 + 0.08 * j as f32;
                        if yy + 0.04 < *y + room {
                            self.pole(t, [x, yy, -0.02], [x + wdt, yy, -0.02], 0.04, 0.04, jit(c, i, j, 0x8002, 0.1));
                        }
                    }
                } else if r < 0.7 {
                    self.bx(t, [x, *y, back + 0.03], [x + wdt, *y + room.min(0.24) * (0.6 + 0.4 * r), hz - 0.05], jit(lk.pine, i, si as i32, 0x8003, 0.12));
                } else {
                    blob(t, self.cam, self.v(x + wdt * 0.5, *y + 0.08, 0.0), wdt * 0.5, 0.08, 6, h2(i, si as i32, 0x8004), c, 0.0, self.shade);
                }
                x += wdt + 0.03;
                i += 1;
            }
        }
    }

    fn fur_casks(&self, t: &mut Mesh, hx: f32, lk: &Look, var: u32) {
        let staves = jit([0.60, 0.40, 0.22], self.wx, self.wy, 0x8101, 0.08);
        let r = 0.125;
        // The gantry: two rails along x, the barrels lying across them.
        for z in [-0.10f32, 0.10] {
            self.bx(t, [-hx + 0.02, 0.0, z - 0.03], [hx - 0.02, 0.06, z + 0.03], k(lk.oak, 0.7));
        }
        let n = 3;
        for i in 0..n {
            let x = -hx + (2.0 * hx) * (i as f32 + 0.5) / n as f32;
            let c = jit(staves, self.wx + i, self.wy, 0x8102, 0.08);
            let y = 0.06 + r;
            self.pole(t, [x, y, -0.15], [x, y, 0.0], r * 0.92, r, c);
            self.pole(t, [x, y, 0.0], [x, y, 0.15], r, r * 0.92, c);
            for z in [-0.10f32, 0.10] {
                self.pole(t, [x, y, z], [x, y, z + 0.02], r * 0.99, r * 0.99, lk.iron);
            }
            self.disc_v(t, [x, y, 0.152], r * 0.9, k(c, 1.15));
            if (var >> i) & 1 == 0 {
                self.front(t, x - 0.05, y + 0.02, x + 0.05, y + 0.035, 0.156, [0.86, 0.84, 0.78]);
            }
            self.disc_v(t, [x, y - 0.06, 0.155], 0.015, lk.dark);
        }
        // A second tier nestled in the first.
        for i in 0..n - 1 {
            let x = -hx + (2.0 * hx) * (i as f32 + 1.0) / n as f32;
            let c = jit(staves, self.wx + i + 7, self.wy, 0x8103, 0.08);
            let y = 0.06 + r + r * 1.7;
            self.pole(t, [x, y, -0.14], [x, y, 0.14], r * 0.95, r * 0.95, c);
            self.pole(t, [x, y, 0.08], [x, y, 0.10], r, r, lk.iron);
            self.disc_v(t, [x, y, 0.142], r * 0.86, k(c, 1.15));
        }
    }

    fn fur_hoist(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look) {
        let w = lk.oak;
        let top = lk.head;
        // The windlass: two A-frames and a drum with a crank.
        for x in [-hx + 0.08, hx - 0.08] {
            self.pole(t, [x, 0.0, -0.20], [x, 0.40, 0.0], 0.025, 0.025, k(w, 0.85));
            self.pole(t, [x, 0.0, 0.20], [x, 0.40, 0.0], 0.025, 0.025, k(w, 0.85));
            self.bx(t, [x - 0.02, 0.0, -0.22], [x + 0.02, 0.04, 0.22], k(w, 0.7));
        }
        self.pole(t, [-hx + 0.08, 0.38, 0.0], [hx - 0.08, 0.38, 0.0], 0.07, 0.07, w);
        for i in 0..6 {
            let x = -0.20 + i as f32 * 0.04;
            self.pole(t, [x, 0.38, 0.0], [x + 0.02, 0.38, 0.0], 0.075, 0.075, [0.62, 0.52, 0.34]);
        }
        self.pole(t, [hx - 0.06, 0.38, 0.0], [hx + 0.02, 0.38, 0.0], 0.012, 0.012, lk.iron);
        self.pole(t, [hx + 0.02, 0.38, 0.0], [hx + 0.02, 0.24, 0.08], 0.012, 0.012, lk.iron);
        // A beam out from the wall head with a pulley block, the rope down
        // to a hook and a bale slung from it.
        let by = top + 0.12;
        self.bx(t, [-0.04, by - 0.06, -hz], [0.04, by + 0.04, hz + 0.10], k(w, 0.8));
        self.bx(t, [-0.03, by - 0.18, hz - 0.04], [0.03, by - 0.06, hz + 0.04], lk.dark);
        self.disc_v(t, [0.0, by - 0.13, hz + 0.042], 0.04, k(w, 1.1));
        let rope = [0.62, 0.52, 0.34];
        self.limb(t, [-0.06, 0.42, 0.04], [-0.02, by - 0.13, hz], 0.8, rope);
        let hy = 0.95;
        self.limb(t, [0.03, by - 0.13, hz + 0.04], [0.03, hy, hz + 0.04], 0.8, rope);
        self.pole(t, [0.03, hy, hz + 0.04], [0.03, hy - 0.06, hz + 0.06], 0.01, 0.01, lk.iron);
        blob(t, self.cam, self.v(0.03, hy - 0.20, hz + 0.06), 0.14, 0.13, 6, h2(self.wx, self.wy, 0x8201), [0.58, 0.49, 0.34], 0.0, self.shade);
        for s in [-1.0f32, 1.0] {
            self.limb(t, [0.03, hy - 0.06, hz + 0.06], [0.03 + s * 0.11, hy - 0.16, hz + 0.08], 0.6, rope);
        }
    }

    fn fur_tally_desk(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look) {
        let w = lk.dark;
        let (yb, yf) = (0.56, 0.47);
        self.legs(t, hx - 0.04, hz - 0.03, yf - 0.06, 0.02, k(w, 0.8));
        self.bx(t, [-hx + 0.04, 0.10, -hz + 0.03], [hx - 0.04, 0.12, hz - 0.04], k(w, 0.85));
        self.bx(t, [-hx + 0.02, yf - 0.08, -hz + 0.02], [hx - 0.02, yf - 0.02, hz - 0.02], w);
        let n = V3::new(0.0, 1.0, 0.5).norm();
        self.face(t, [[-hx + 0.01, yb, -hz + 0.01], [hx - 0.01, yb, -hz + 0.01], [hx - 0.01, yf, hz - 0.01], [-hx + 0.01, yf, hz - 0.01]], n, k(w, 1.15), false);
        self.bx(t, [-hx + 0.01, yb - 0.02, -hz], [hx - 0.01, yb + 0.03, -hz + 0.05], k(w, 1.05));
        // An open ledger, ruled, an inkpot and a quill.
        let lift = |z: f32| yb + (yf - yb) * (z + hz) / (2.0 * hz) + 0.004;
        let (z0, z1) = (-0.08, 0.10);
        for (a, b) in [(-0.20f32, -0.01f32), (0.01, 0.20)] {
            self.face(t, [[a, lift(z0), z0], [b, lift(z0), z0], [b, lift(z1), z1], [a, lift(z1), z1]], n, [0.86, 0.82, 0.70], false);
            for j in 0..4 {
                let z = z0 + 0.03 + 0.04 * j as f32;
                self.face(t, [[a + 0.02, lift(z) + 0.001, z], [b - 0.02, lift(z) + 0.001, z], [b - 0.02, lift(z) + 0.001, z + 0.006], [a + 0.02, lift(z) + 0.001, z + 0.006]], n, [0.42, 0.40, 0.44], false);
            }
        }
        self.pole(t, [0.26, yb + 0.03, -hz + 0.025], [0.26, yb + 0.07, -hz + 0.025], 0.02, 0.02, [0.10, 0.10, 0.12]);
        self.limb(t, [0.26, yb + 0.07, -hz + 0.025], [0.20, yb + 0.20, -hz + 0.05], 1.0, [0.88, 0.86, 0.80]);
    }

    fn fur_cart(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look) {
        let w = lk.pine;
        let wheel = k(lk.oak, 0.8);
        let (r, wy) = (0.24, 0.24);
        // The bed, sides and tail.
        let (bx0, bx1, bz0, bz1) = (-hx + 0.12, hx - 0.12, -hz + 0.06, hz - 0.40);
        self.bx(t, [bx0, 0.26, bz0], [bx1, 0.30, bz1], k(w, 0.9));
        for x in [bx0, bx1 - 0.03] {
            self.bx(t, [x, 0.30, bz0], [x + 0.03, 0.46, bz1], w);
        }
        self.bx(t, [bx0, 0.30, bz0], [bx1, 0.46, bz0 + 0.03], w);
        self.bx(t, [bx0, 0.30, bz1 - 0.03], [bx1, 0.42, bz1], w);
        // Wheels outside the sides, on the axle under the middle.
        let az = (bz0 + bz1) * 0.5 + 0.06;
        for s in [-1.0f32, 1.0] {
            let x = s * (hx - 0.06);
            self.hoop(t, [x, wy, az], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], r, 0.022, 12, wheel);
            for i in 0..6 {
                let a = i as f32 * TAU / 6.0;
                self.limb(t, [x, wy, az], [x, wy + a.sin() * r, az + a.cos() * r], 1.0, k(wheel, 0.9));
            }
            self.pole(t, [x - 0.03, wy, az], [x + 0.03, wy, az], 0.04, 0.04, lk.dark);
        }
        self.pole(t, [-hx + 0.06, wy, az], [hx - 0.06, wy, az], 0.02, 0.02, lk.iron);
        // Shafts out of the front, resting on the floor.
        for x in [bx0 + 0.04, bx1 - 0.04] {
            self.pole(t, [x, 0.28, bz1], [x * 0.9, 0.03, hz - 0.02], 0.022, 0.018, w);
        }
        // A leg to stand on at the tail.
        self.pole(t, [0.0, 0.26, bz0 + 0.06], [0.0, 0.0, bz0 + 0.04], 0.02, 0.02, k(w, 0.8));
        // Sacks still in it.
        for (i, (x, z)) in [(-0.14f32, -0.30f32), (0.14, -0.26), (0.0, 0.02)].iter().enumerate() {
            let c = jit([0.58, 0.49, 0.34], self.wx + i as i32, self.wy, 0x8301, 0.08);
            blob(t, self.cam, self.v(*x, 0.40, *z), 0.13, 0.11, 6, h2(self.wx + i as i32, self.wy, 0x8302), c, 0.0, self.shade);
        }
    }

    // ---- boathouse -----------------------------------------------------------

    fn fur_boat(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look, var: u32) {
        // Bow at +z, toward the water. Cross sections down the length,
        // a strake at a time, both sides.
        let paint = [[0.82, 0.80, 0.74], [0.24, 0.38, 0.52], [0.56, 0.22, 0.18], [0.30, 0.44, 0.32]][(var % 4) as usize];
        let sheer = [[0.24, 0.38, 0.52], [0.82, 0.80, 0.74], [0.86, 0.74, 0.40], [0.82, 0.80, 0.74]][(var % 4) as usize];
        let tar = [0.14, 0.12, 0.11];
        let inner = [0.50, 0.38, 0.26];
        let keel = 0.20;
        let gun = 0.56;
        let beam = hx - 0.06;
        let len = hz - 0.04;
        let n = 10;
        let half = |f: f32| -> f32 {
            // f from -1 (stern) to 1 (bow): a transom stern, a fine bow.
            let g = if f > 0.0 { 1.0 - f.powf(1.8) } else { 1.0 - 0.35 * f * f };
            beam * g.max(0.0)
        };
        let rise = |f: f32| if f > 0.6 { (f - 0.6) * 0.20 } else { 0.0 };
        let strakes = 4;
        // Half-width grows toward the gunwale: a round bilge.
        let sw = |w: f32, u: f32| 0.04 + (w - 0.04) * (1.0 - (1.0 - u).powi(2));
        for i in 0..n {
            let (fa, fb) = (-1.0 + 2.0 * i as f32 / n as f32, -1.0 + 2.0 * (i + 1) as f32 / n as f32);
            let (za, zb) = (fa * len, fb * len);
            let (wa, wb) = (half(fa), half(fb));
            for s in 0..strakes {
                let (u0, u1) = (s as f32 / strakes as f32, (s + 1) as f32 / strakes as f32);
                let ya0 = keel + (gun + rise(fa) - keel) * u0;
                let ya1 = keel + (gun + rise(fa) - keel) * u1;
                let yb0 = keel + (gun + rise(fb) - keel) * u0;
                let yb1 = keel + (gun + rise(fb) - keel) * u1;
                let col = if s == strakes - 1 { sheer } else if s == 0 { tar } else { jit(paint, i, s, 0x8401 ^ var, 0.04) };
                let col = if s % 2 == 1 { k(col, 0.92) } else { col };
                for side in [-1.0f32, 1.0] {
                    let q = [[side * sw(wa, u0), ya0, za], [side * sw(wb, u0), yb0, zb], [side * sw(wb, u1), yb1, zb], [side * sw(wa, u1), ya1, za]];
                    self.face(t, q, V3::new(side, -0.3 + 0.6 * u0, 0.0).norm(), col, true);
                    // The inside of the far side, seen over the gunwale.
                    self.face(t, q, V3::new(-side, 0.3, 0.0).norm(), k(inner, 0.8 + 0.1 * u0), true);
                }
            }
            // Bottom boards inside.
            let fy = keel + 0.08;
            let (ia, ib) = (half(fa) * 0.55, half(fb) * 0.55);
            self.face(t, [[-ia, fy, za], [-ib, fy, zb], [ib, fy, zb], [ia, fy, za]], V3::new(0.0, 1.0, 0.0), [0.44, 0.32, 0.21], false);
        }
        // Transom, stem, gunwale rails, thwarts.
        let tw = half(-1.0);
        let tq = [[-tw, gun, -len], [tw, gun, -len], [0.04, keel, -len], [-0.04, keel, -len]];
        self.face(t, tq, V3::new(0.0, 0.0, -1.0), k(paint, 0.85), true);
        self.face(t, tq, V3::new(0.0, 0.2, 1.0).norm(), k(inner, 0.85), true);
        self.pole(t, [0.0, keel, len - 0.02], [0.0, gun + rise(1.0) + 0.06, len + 0.02], 0.02, 0.02, lk.dark);
        for i in 0..n {
            let (fa, fb) = (-1.0 + 2.0 * i as f32 / n as f32, -1.0 + 2.0 * (i + 1) as f32 / n as f32);
            for side in [-1.0f32, 1.0] {
                self.limb(t, [side * half(fa), gun + rise(fa) + 0.01, fa * len], [side * half(fb), gun + rise(fb) + 0.01, fb * len], 1.2, lk.dark);
            }
        }
        for f in [-0.55f32, -0.05, 0.40] {
            let w = half(f) - 0.02;
            self.bx(t, [-w, gun - 0.10, f * len - 0.05], [w, gun - 0.07, f * len + 0.05], lk.pine);
        }
        // Oars shipped along the thwarts.
        for x in [-0.08f32, 0.06] {
            self.pole(t, [x, gun - 0.05, -len * 0.7], [x + 0.02, gun - 0.04, len * 0.5], 0.012, 0.012, lk.pine);
            self.bx(t, [x - 0.025, gun - 0.055, len * 0.3], [x + 0.045, gun - 0.04, len * 0.5], lk.pine);
        }
        // The cradle: two trestles under the hull, and chocks.
        for f in [-0.5f32, 0.45] {
            let z = f * len;
            self.bx(t, [-beam * 0.8, 0.0, z - 0.04], [beam * 0.8, 0.06, z + 0.04], k(lk.oak, 0.7));
            for s in [-1.0f32, 1.0] {
                self.bx(t, [s * beam * 0.55 - 0.03, 0.06, z - 0.03], [s * beam * 0.55 + 0.03, keel + 0.10, z + 0.03], k(lk.oak, 0.8));
            }
            self.bx(t, [-0.05, 0.06, z - 0.035], [0.05, keel, z + 0.035], k(lk.oak, 0.75));
        }
    }

    fn fur_oars(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look) {
        let z = -hz + 0.04;
        for x in [-hx + 0.10, hx - 0.10] {
            for y in [0.62f32, 0.86] {
                self.pole(t, [x, y, -hz], [x, y + 0.02, z + 0.05], 0.012, 0.012, lk.dark);
            }
        }
        for (i, y) in [0.64f32, 0.88].iter().enumerate() {
            let c = jit(lk.pine, self.wx + i as i32, self.wy, 0x8501, 0.08);
            self.pole(t, [-hx + 0.02, y + 0.02, z + 0.02], [hx - 0.20, y + 0.02, z + 0.02], 0.016, 0.016, c);
            self.bx(t, [hx - 0.24, y - 0.02, z], [hx - 0.01, y + 0.06, z + 0.02], c);
            self.bx(t, [-hx + 0.02, *y, z], [-hx + 0.10, y + 0.04, z + 0.035], k(c, 0.8));
        }
    }

    fn fur_tarpot(&self, t: &mut Mesh, lk: &Look) {
        for i in 0..3 {
            let a = i as f32 * TAU / 3.0 + 0.3;
            self.stone_at(t, a.cos() * 0.10, 0.0, a.sin() * 0.10, 0.045, 0.06, 0.4, k(lk.stone, 0.8), 0x8601 + i as u32);
        }
        let fl = 0.8 + 0.2 * (lk.wave * 2.3).sin();
        self.glow(t, 0.0, 0.03, 0.0, 0.05, [1.0, 0.50, 0.16], 0.9 * fl);
        self.flame(t, 0.0, 0.06, 0.04, FIRE_LIGHT, 2.2);
        self.pole(t, [0.0, 0.07, 0.0], [0.0, 0.18, 0.0], 0.08, 0.09, lk.iron);
        self.disc(t, 0.0, 0.181, 0.0, 0.08, 9, [0.05, 0.05, 0.05], 1.0);
        self.pole(t, [0.02, 0.17, 0.0], [0.12, 0.34, -0.04], 0.01, 0.01, lk.pine);
        self.pole(t, [0.0, 0.17, 0.0], [0.03, 0.20, 0.0], 0.02, 0.015, [0.10, 0.08, 0.06]);
    }

    fn fur_rope(&self, t: &mut Mesh) {
        let rope = jit([0.46, 0.36, 0.22], self.wx, self.wy, 0x8701, 0.08);
        for (i, y) in [0.0f32, 0.045, 0.09].iter().enumerate() {
            let r = 0.13 - 0.012 * i as f32;
            self.pole(t, [0.0, *y, 0.0], [0.0, y + 0.045, 0.0], r, r, k(rope, 0.9 + 0.05 * i as f32));
        }
        self.disc(t, 0.0, 0.136, 0.0, 0.11, 10, rope, 1.0);
        self.disc(t, 0.0, 0.138, 0.0, 0.045, 8, [0.12, 0.10, 0.08], 1.0);
        for i in 0..3 {
            let r = 0.06 + 0.02 * i as f32;
            self.hoop(t, [0.0, 0.139, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], r, 0.004, 10, k(rope, 0.7));
        }
        // The free end trailing off.
        self.limb(t, [0.10, 0.13, 0.05], [0.18, 0.0, 0.14], 1.2, rope);
    }

    fn fur_workbench(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look) {
        let w = lk.oak;
        let y = TABLE_TOP;
        self.legs(t, hx - 0.02, hz - 0.01, y - 0.06, 0.03, k(w, 0.8));
        self.bx(t, [-hx + 0.04, 0.10, -hz + 0.02], [hx - 0.04, 0.12, hz - 0.03], k(w, 0.8));
        self.bx(t, [-hx + 0.01, y - 0.06, -hz], [hx - 0.01, y, hz - 0.005], w);
        // A vice at the right end.
        self.bx(t, [hx - 0.14, y - 0.14, hz - 0.01], [hx - 0.02, y + 0.03, hz + 0.04], lk.dark);
        self.pole(t, [hx - 0.08, y - 0.08, hz + 0.04], [hx - 0.08, y - 0.08, hz + 0.12], 0.01, 0.01, lk.iron);
        self.pole(t, [hx - 0.14, y - 0.08, hz + 0.12], [hx - 0.02, y - 0.08, hz + 0.12], 0.008, 0.008, lk.iron);
        // A plane, a mallet, shavings; tools racked on the wall behind.
        self.bx(t, [-0.10, y, -0.04], [0.08, y + 0.05, 0.03], lk.pine);
        self.bx(t, [-0.04, y + 0.05, -0.02], [0.0, y + 0.08, 0.01], lk.dark);
        self.pole(t, [-0.32, y + 0.03, 0.04], [-0.20, y + 0.03, 0.02], 0.03, 0.03, lk.oak);
        self.pole(t, [-0.20, y + 0.03, 0.02], [-0.12, y + 0.02, 0.06], 0.008, 0.008, lk.pine);
        for i in 0..7 {
            let (x, z) = (0.12 + 0.05 * r01(self.wx + i, 0, 0x8801), -0.06 + 0.14 * r01(self.wy + i, 1, 0x8801));
            self.disc(t, x, y + 0.005, z, 0.02, 5, [0.86, 0.76, 0.54], 1.0);
        }
        self.bx(t, [-hx + 0.06, y + 0.30, -hz], [hx - 0.06, y + 0.33, -hz + 0.03], lk.dark);
        for i in 0..5 {
            let x = -hx + 0.14 + i as f32 * 0.14;
            self.pole(t, [x, y + 0.12, -hz + 0.04], [x, y + 0.32, -hz + 0.04], 0.008, 0.008, if i % 2 == 0 { lk.iron } else { lk.pine });
        }
        // A saw hung on the end.
        self.face(t, [[-hx + 0.05, y + 0.40, -hz + 0.01], [-hx + 0.30, y + 0.36, -hz + 0.01], [-hx + 0.30, y + 0.30, -hz + 0.01], [-hx + 0.05, y + 0.32, -hz + 0.01]], V3::new(0.0, 0.0, 1.0), [0.62, 0.64, 0.66], false);
    }

    fn fur_sail(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look) {
        let z = -hz;
        let y = 0.92;
        for x in [-hx + 0.10, hx - 0.10] {
            self.bx(t, [x - 0.02, y - 0.10, z], [x + 0.02, y, z + 0.16], lk.dark);
        }
        let canvas = [0.80, 0.72, 0.58];
        self.pole(t, [-hx + 0.03, y + 0.06, z + 0.10], [hx - 0.03, y + 0.06, z + 0.10], 0.06, 0.06, canvas);
        self.pole(t, [-hx + 0.02, y + 0.06, z + 0.10], [hx - 0.01, y + 0.06, z + 0.10], 0.02, 0.02, lk.pine);
        for i in 0..4 {
            let x = -hx + 0.20 + i as f32 * 0.20;
            self.hoop(t, [x, y + 0.06, z + 0.10], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], 0.065, 0.006, 8, [0.42, 0.34, 0.22]);
        }
        // A patch, and the clew hanging loose.
        self.front(t, -0.10, y + 0.02, 0.02, y + 0.11, z + 0.161, [0.72, 0.42, 0.30]);
        self.face(t, [[hx - 0.20, y + 0.04, z + 0.16], [hx - 0.06, y + 0.04, z + 0.16], [hx - 0.10, y - 0.30, z + 0.10], [hx - 0.16, y - 0.24, z + 0.12]], V3::new(0.0, 0.0, 1.0), k(canvas, 0.92), false);
    }

    // ---- prison and towers ----------------------------------------------------

    fn fur_bars(&self, t: &mut Mesh, hx: f32, lk: &Look) {
        let iron = k(lk.iron, 1.3);
        let top = lk.head;
        for y in [0.08f32, 0.62, top - 0.06] {
            self.bx(t, [-hx, y, -0.02], [hx, y + 0.04, 0.02], iron);
        }
        for i in 0..4 {
            let x = -hx + (2.0 * hx) * (i as f32 + 0.5) / 4.0;
            self.pole(t, [x, 0.0, 0.0], [x, top, 0.0], 0.014, 0.014, iron);
        }
    }

    fn fur_celldoor(&self, t: &mut Mesh, hx: f32, lk: &Look) {
        let iron = k(lk.iron, 1.3);
        let top = (lk.head - 0.06).min(1.05);
        // The frame in the bar line, and the door swung out into the
        // passage on its hinge at the left.
        for x in [-hx, hx - 0.03] {
            self.bx(t, [x, 0.0, -0.025], [x + 0.03, lk.head, 0.025], iron);
        }
        self.bx(t, [-hx, top, -0.02], [hx, top + 0.04, 0.02], iron);
        let (x0, z0) = (-hx + 0.03, 0.02);
        let len = 2.0 * hx - 0.06;
        let (dx, dz) = (-0.17f32, 0.98f32);
        let at = |f: f32| [x0 + dx * f * len, z0 + dz * f * len];
        for y in [0.06f32, 0.50, top - 0.04] {
            let (a, b) = (at(0.0), at(1.0));
            self.pole(t, [a[0], y, a[1]], [b[0], y, b[1]], 0.016, 0.016, iron);
        }
        for i in 0..4 {
            let p = at((i as f32 + 0.5) / 4.0);
            self.pole(t, [p[0], 0.04, p[1]], [p[0], top, p[1]], 0.012, 0.012, iron);
        }
        let l = at(0.9);
        self.bx(t, [l[0] - 0.03, 0.44, l[1] - 0.04], [l[0] + 0.03, 0.56, l[1] + 0.04], k(lk.iron, 1.6));
    }

    fn fur_bucket(&self, t: &mut Mesh, lk: &Look) {
        let w = jit(lk.pine, self.wx, self.wy, 0x8901, 0.08);
        self.pole(t, [0.0, 0.0, 0.0], [0.0, 0.20, 0.0], 0.08, 0.10, w);
        for y in [0.03f32, 0.16] {
            self.pole(t, [0.0, y, 0.0], [0.0, y + 0.02, 0.0], 0.085 + y * 0.1, 0.087 + y * 0.1, lk.iron);
        }
        self.disc(t, 0.0, 0.17, 0.0, 0.09, 9, [0.20, 0.18, 0.12], 1.0);
        self.hoop(t, [0.0, 0.20, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], 0.10, 0.005, 6, lk.iron);
    }

    fn fur_weapons(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look) {
        let w = lk.dark;
        let back = -hz;
        // A rack: a base with holes, a rail at shoulder height.
        self.bx(t, [-hx + 0.02, 0.0, back + 0.04], [hx - 0.02, 0.10, back + 0.18], w);
        self.bx(t, [-hx + 0.02, 0.70, back], [hx - 0.02, 0.75, back + 0.08], w);
        for x in [-hx + 0.02, hx - 0.06] {
            self.bx(t, [x, 0.0, back], [x + 0.04, 0.80, back + 0.04], w);
        }
        let steel = [0.70, 0.72, 0.74];
        // Spears and a halberd upright in it.
        for i in 0..4 {
            let x = -hx + 0.10 + i as f32 * 0.13;
            let tip = 1.28 + 0.06 * (i % 2) as f32;
            self.pole(t, [x, 0.04, back + 0.11], [x, tip, back + 0.06], 0.012, 0.012, lk.oak);
            if i == 2 {
                self.face(t, [[x, tip - 0.14, back + 0.06], [x + 0.10, tip - 0.10, back + 0.06], [x + 0.10, tip - 0.24, back + 0.06], [x, tip - 0.20, back + 0.06]], V3::new(0.0, 0.0, 1.0), steel, false);
            }
            self.tri3(t, [x - 0.02, tip, back + 0.06], [x + 0.02, tip, back + 0.06], [x, tip + 0.10, back + 0.06], V3::new(0.0, 0.0, 1.0), steel);
        }
        // A round shield hung on the rail.
        self.disc_v(t, [hx - 0.14, 0.52, back + 0.10], 0.14, [0.52, 0.22, 0.18]);
        self.disc_v(t, [hx - 0.14, 0.52, back + 0.103], 0.04, [0.62, 0.58, 0.52]);
    }

    fn fur_keys(&self, t: &mut Mesh, hz: f32, lk: &Look) {
        let z = -hz + 0.02;
        let iron = k(lk.iron, 1.5);
        self.pole(t, [0.0, 0.92, -hz], [0.0, 0.92, z + 0.02], 0.01, 0.01, iron);
        self.hoop(t, [0.0, 0.84, z + 0.02], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], 0.06, 0.006, 10, iron);
        for i in 0..5 {
            let a = -1.9 + i as f32 * 0.45;
            let (x, y) = (a.cos() * 0.06, 0.84 + a.sin() * 0.06);
            self.limb(t, [x, y, z + 0.025], [x * 1.3, y - 0.12, z + 0.03], 1.0, iron);
            self.bx(t, [x * 1.3 - 0.012, y - 0.13, z + 0.025], [x * 1.3 + 0.02, y - 0.11, z + 0.035], iron);
        }
    }

    fn fur_shackles(&self, t: &mut Mesh, hz: f32, lk: &Look) {
        let z = -hz + 0.01;
        let iron = k(lk.iron, 1.4);
        for x in [-0.16f32, 0.16] {
            self.bx(t, [x - 0.03, 0.80, -hz], [x + 0.03, 0.86, z + 0.01], iron);
            self.hoop(t, [x, 0.79, z + 0.02], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], 0.025, 0.005, 8, iron);
            let mut p = [x, 0.77, z + 0.02];
            for i in 1..6 {
                let f = i as f32 / 5.0;
                let q = [x * (1.0 - 0.4 * f), 0.77 - 0.34 * f + 0.06 * (f * 3.1).sin(), z + 0.03];
                self.limb(t, p, q, 1.0, iron);
                p = q;
            }
            self.hoop(t, [p[0], p[1] - 0.02, z + 0.035], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], 0.03, 0.008, 8, iron);
        }
    }

    fn fur_slit(&self, t: &mut Mesh, hz: f32, lk: &Look) {
        let z = -hz + 0.002;
        let (y0, y1) = (0.62, 1.12);
        // The splay: lighter reveals narrowing to the slot.
        let reveal = k(lk.stone, 1.1);
        self.front(t, -0.09, y0 - 0.04, 0.09, y1 + 0.04, z, k(lk.stone, 0.62));
        self.face(t, [[-0.09, y1, z + 0.004], [-0.025, y1 - 0.02, z + 0.004], [-0.025, y0 + 0.02, z + 0.004], [-0.09, y0, z + 0.004]], V3::new(0.4, 0.0, 1.0).norm(), reveal, false);
        self.face(t, [[0.025, y1 - 0.02, z + 0.004], [0.09, y1, z + 0.004], [0.09, y0, z + 0.004], [0.025, y0 + 0.02, z + 0.004]], V3::new(-0.4, 0.0, 1.0).norm(), k(reveal, 0.85), false);
        self.face(t, [[-0.09, y0, z + 0.005], [0.09, y0, z + 0.005], [0.03, y0 + 0.03, z + 0.005], [-0.03, y0 + 0.03, z + 0.005]], V3::new(0.0, 1.0, 0.4).norm(), reveal, false);
        let day = 1.0 - lk.night;
        let sky = [0.10 + 0.70 * day, 0.12 + 0.76 * day, 0.18 + 0.78 * day];
        self.front(t, -0.022, y0 + 0.03, 0.022, y1 - 0.03, z + 0.006, sky);
        if day > 0.3 {
            self.glow(t, 0.0, (y0 + y1) * 0.5, z + 0.03, 0.06, [1.0, 0.96, 0.86], 0.10 * day);
        }
    }

    fn fur_trap_ladder(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look) {
        let w = lk.pine;
        let top = lk.head + 0.08;
        let (zb, zt) = (hz - 0.04, -hz + 0.04);
        for x in [-hx + 0.12, hx - 0.12] {
            self.pole(t, [x, 0.0, zb], [x, top + 0.20, zt], 0.022, 0.022, w);
        }
        let n = ((top / 0.16) as i32).max(4);
        for i in 1..=n {
            let f = i as f32 / (n + 1) as f32;
            let (y, z) = (top * f, zb + (zt - zb) * f);
            self.pole(t, [-hx + 0.12, y, z], [hx - 0.12, y, z], 0.012, 0.012, k(w, 0.9));
        }
        // The trap above, open: its frame in the joists and the lid
        // standing up against the wall.
        let y = lk.head;
        self.bx(t, [-hx, y, -hz], [hx, y + 0.06, -hz + 0.05], lk.dark);
        self.bx(t, [-hx, y, hz - 0.05], [hx, y + 0.06, hz], lk.dark);
        self.face(t, [[-hx + 0.02, y + 0.06, -hz], [hx - 0.02, y + 0.06, -hz], [hx - 0.02, y + 0.40, -hz - 0.02], [-hx + 0.02, y + 0.40, -hz - 0.02]], V3::new(0.0, 0.0, 1.0), k(lk.oak, 0.9), false);
    }

    fn fur_horn(&self, t: &mut Mesh, hz: f32, lk: &Look) {
        let z = -hz + 0.05;
        self.pole(t, [0.0, 0.90, -hz], [0.0, 0.90, z], 0.012, 0.012, lk.dark);
        let horn = [0.82, 0.74, 0.58];
        let pts = [[-0.14f32, 0.84f32], [-0.06, 0.78], [0.04, 0.78], [0.12, 0.84], [0.16, 0.92]];
        for i in 0..4 {
            let r0 = 0.012 + 0.012 * i as f32;
            self.pole(t, [pts[i][0], pts[i][1], z], [pts[i + 1][0], pts[i + 1][1], z], r0, r0 + 0.012, if i == 0 { [0.30, 0.24, 0.18] } else { horn });
        }
        self.disc_v(t, [0.16, 0.92, z + 0.01], 0.05, [0.24, 0.20, 0.16]);
        self.limb(t, [-0.12, 0.84, z], [0.0, 0.90, z], 0.8, [0.36, 0.22, 0.12]);
        self.limb(t, [0.12, 0.84, z], [0.0, 0.90, z], 0.8, [0.36, 0.22, 0.12]);
    }

    fn fur_arrows(&self, t: &mut Mesh, lk: &Look) {
        self.pole(t, [0.0, 0.0, 0.0], [0.0, 0.22, 0.0], 0.10, 0.11, jit(lk.oak, self.wx, self.wy, 0x8A01, 0.08));
        self.pole(t, [0.0, 0.18, 0.0], [0.0, 0.20, 0.0], 0.112, 0.112, lk.iron);
        for i in 0..14 {
            let a = r01(self.wx + i, self.wy, 0x8A02) * TAU;
            let r = 0.07 * r01(self.wx, self.wy + i, 0x8A03).sqrt();
            let (x, z) = (a.cos() * r, a.sin() * r);
            let top = [x * 1.8, 0.56 + 0.04 * r01(i, 0, 0x8A04), z * 1.8];
            self.limb(t, [x, 0.10, z], top, 0.7, [0.62, 0.50, 0.32]);
            let c = if i % 3 == 0 { [0.80, 0.78, 0.74] } else { [0.52, 0.22, 0.18] };
            self.limb(t, [top[0], top[1] - 0.08, top[2]], top, 1.6, c);
        }
    }

    fn fur_spiral(&self, t: &mut Mesh, hx: f32, lk: &Look) {
        let stone = lk.stone;
        let top = lk.head;
        let r = hx - 0.02;
        self.pole(t, [0.0, 0.0, 0.0], [0.0, top + 0.1, 0.0], 0.06, 0.06, k(stone, 0.85));
        let n = 12;
        let rise = top / n as f32;
        let da = TAU * 0.85 / n as f32;
        // The first step at the front, climbing round.
        let a0 = std::f32::consts::FRAC_PI_2;
        let p = |ang: f32, rr: f32, yy: f32| [ang.cos() * rr, yy, ang.sin() * rr];
        for i in 0..n {
            let (a, b) = (a0 + da * i as f32, a0 + da * (i + 1) as f32);
            let y = rise * (i + 1) as f32;
            let c = jit(stone, self.wx + i, self.wy, 0x8B01, 0.08);
            self.face(t, [p(a, 0.06, y), p(a, r, y), p(b, r, y), p(b, 0.06, y)], V3::new(0.0, 1.0, 0.0), c, false);
            // Riser, and the soffit under the outer edge so the flight
            // reads as solid.
            self.face(t, [p(a, 0.06, y), p(a, r, y), p(a, r, y - rise), p(a, 0.06, y - rise)], V3::new(-a.sin(), 0.0, a.cos()), k(c, 0.8), false);
            let m = (a + b) * 0.5;
            self.face(t, [p(a, r, y), p(b, r, y), p(b, r, y - rise * 1.6), p(a, r, y - rise * 1.6)], V3::new(m.cos(), 0.0, m.sin()), k(c, 0.7), true);
        }
        // A rope rail up the newel.
        self.limb(t, [0.0, 0.5, 0.07], [0.0, top, 0.07], 0.8, [0.56, 0.44, 0.28]);
    }

    fn fur_oilcask(&self, t: &mut Mesh, lk: &Look) {
        // On its side on a little cradle, a brass tap in its head.
        let staves = jit([0.46, 0.32, 0.18], self.wx, self.wy, 0x8C01, 0.08);
        let r = 0.11;
        for z in [-0.08f32, 0.08] {
            self.bx(t, [-0.10, 0.0, z - 0.025], [0.10, 0.07, z + 0.025], k(lk.oak, 0.7));
        }
        let y = 0.05 + r;
        self.pole(t, [0.0, y, -0.15], [0.0, y, 0.0], r * 0.9, r, staves);
        self.pole(t, [0.0, y, 0.0], [0.0, y, 0.15], r, r * 0.9, staves);
        for z in [-0.11f32, 0.09] {
            self.pole(t, [0.0, y, z], [0.0, y, z + 0.02], r * 0.98, r * 0.98, lk.iron);
        }
        self.disc_v(t, [0.0, y, 0.152], r * 0.85, k(staves, 1.2));
        self.front(t, -0.05, y + 0.02, 0.05, y + 0.04, 0.155, [0.90, 0.88, 0.82]);
        self.pole(t, [0.0, y - 0.04, 0.152], [0.0, y - 0.04, 0.20], 0.012, 0.012, [0.78, 0.62, 0.28]);
        self.pole(t, [0.0, y - 0.04, 0.20], [0.0, y - 0.08, 0.20], 0.01, 0.008, [0.78, 0.62, 0.28]);
        self.pole(t, [0.0, 0.0, 0.20], [0.0, 0.02, 0.20], 0.04, 0.045, [0.40, 0.42, 0.44]);
    }

    fn fur_lampbench(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look) {
        let w = lk.oak;
        let y = TABLE_TOP;
        self.legs(t, hx - 0.02, hz - 0.02, y - 0.04, 0.022, k(w, 0.8));
        self.bx(t, [-hx + 0.01, y - 0.04, -hz], [hx - 0.01, y, hz - 0.01], w);
        let brass = [0.80, 0.64, 0.28];
        let glass = [0.78, 0.86, 0.88];
        // Chimney glasses, a burner, wicks, an oil can, a rag.
        for (i, x) in [-0.22f32, -0.12].iter().enumerate() {
            let z = -0.04 + 0.05 * i as f32;
            self.pole(t, [*x, y, z], [*x, y + 0.16, z], 0.03, 0.022, glass);
        }
        self.pole(t, [0.02, y, 0.0], [0.02, y + 0.05, 0.0], 0.05, 0.04, brass);
        self.pole(t, [0.02, y + 0.05, 0.0], [0.02, y + 0.08, 0.0], 0.025, 0.03, brass);
        self.pole(t, [0.14, y, -0.05], [0.14, y + 0.03, -0.05], 0.035, 0.035, [0.92, 0.90, 0.84]);
        self.pole(t, [0.24, y, 0.03], [0.24, y + 0.08, 0.03], 0.035, 0.035, [0.40, 0.44, 0.46]);
        self.pole(t, [0.24, y + 0.07, 0.03], [0.30, y + 0.12, 0.05], 0.006, 0.004, [0.40, 0.44, 0.46]);
        self.bx(t, [0.06, y, 0.04], [0.16, y + 0.012, 0.10], [0.70, 0.62, 0.50]);
        // A spare lens leaning on the wall behind.
        self.disc_v(t, [-0.02, y + 0.14, -hz + 0.03], 0.11, [0.70, 0.80, 0.82]);
        self.disc_v(t, [-0.02, y + 0.14, -hz + 0.032], 0.07, [0.82, 0.90, 0.92]);
        self.hoop(t, [-0.02, y + 0.14, -hz + 0.034], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], 0.11, 0.006, 12, brass);
    }

    fn fur_logbook(&self, t: &mut Mesh) {
        self.bx(t, [-0.12, 0.0, -0.08], [0.12, 0.015, 0.08], [0.26, 0.18, 0.12]);
        self.face(t, [[-0.11, 0.025, -0.07], [0.0, 0.018, -0.07], [0.0, 0.018, 0.07], [-0.11, 0.025, 0.07]], V3::new(0.1, 1.0, 0.0).norm(), [0.88, 0.84, 0.72], false);
        self.face(t, [[0.0, 0.018, -0.07], [0.11, 0.025, -0.07], [0.11, 0.025, 0.07], [0.0, 0.018, 0.07]], V3::new(-0.1, 1.0, 0.0).norm(), [0.84, 0.80, 0.68], false);
        for j in 0..4 {
            let z = -0.05 + 0.03 * j as f32;
            self.top(t, -0.10, z, -0.02, z + 0.005, 0.027, [0.30, 0.28, 0.34]);
        }
        self.pole(t, [0.15, 0.0, -0.04], [0.15, 0.05, -0.04], 0.02, 0.02, [0.10, 0.10, 0.12]);
        self.limb(t, [0.04, 0.03, 0.02], [0.14, 0.06, 0.06], 1.0, [0.86, 0.84, 0.78]);
    }
}
