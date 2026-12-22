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
        let top = lk.head;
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
                me.bx(t, [x0 + 0.006, ya, -hz + 0.006], [x1 - 0.006, yb, hz - 0.006], k(brick, 0.62));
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
        let pot = [0.62, 0.34, 0.22];
        self.pole(t, [0.0, 0.0, 0.0], [0.0, 0.10, 0.0], 0.045, 0.06, pot);
        let green = if var & 1 == 0 { [0.25, 0.44, 0.22] } else { [0.32, 0.48, 0.26] };
        blob(t, self.cam, self.v(0.0, 0.15, 0.0), 0.08, 0.07, 6, h2(self.wx, self.wy, 0x6D01 ^ var), green, self.occ * 0.6, self.shade);
        if var & 2 != 0 {
            // In flower.
            for (dx, dz) in [(0.03f32, 0.04f32), (-0.04, 0.02), (0.0, -0.03)] {
                self.glow(t, dx, 0.21, dz, 0.018, [0.86, 0.30, 0.30], 1.0);
            }
        }
        let _ = lk;
    }

    fn fur_candle(&self, t: &mut Mesh, lk: &Look) {
        self.disc(t, 0.0, 0.003, 0.0, 0.04, 7, lk.copper, 1.0);
        self.pole(t, [0.0, 0.0, 0.0], [0.0, 0.09, 0.0], 0.013, 0.012, [0.90, 0.86, 0.72]);
        if lk.night > 0.3 {
            let fl = 0.85 + 0.15 * (lk.wave * 3.0 + self.wx as f32).sin();
            self.glow(t, 0.0, 0.11, 0.0, 0.014 * fl, [1.0, 0.90, 0.60], 1.0);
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
        let lit = lk.night > 0.3;
        let glass = if lit { [1.0, 0.80, 0.45] } else { [0.50, 0.46, 0.40] };
        self.front(t, -0.035, y - 0.085, 0.035, y + 0.015, z + 0.047, glass);
        if lit {
            self.glow(t, 0.0, y - 0.035, z + 0.06, 0.10, [1.0, 0.72, 0.34], 0.22);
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

    fn fur_sacks(&self, t: &mut Mesh, lk: &Look) {
        let burlap = [0.58, 0.49, 0.34];
        for (i, x) in [-0.15f32, 0.15].iter().enumerate() {
            let c = jit(burlap, self.wx + i as i32, self.wy, 0x7001, 0.08);
            blob(t, self.cam, self.v(*x, 0.14, 0.0), 0.13, 0.15, 6, h2(self.wx + i as i32, self.wy, 0x7002), c, self.occ, self.shade);
            self.pole(t, [*x, 0.26, 0.0], [*x, 0.32, 0.0], 0.03, 0.05, k(c, 0.9));
        }
        let _ = lk;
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
