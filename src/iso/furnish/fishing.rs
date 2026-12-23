//! Furniture for the fishing trade: the rod shop and the school. Same
//! conventions as `furnish`: origin at the middle of the footprint on
//! the floor, +z out of the front, y up, tiles.

use super::*;
use crate::interior::fishing::COUNTER_TOP;

const CANE: [f32; 3] = [0.74, 0.58, 0.31];
const BRASS: [f32; 3] = [0.74, 0.58, 0.30];
const CORK: [f32; 3] = [0.66, 0.50, 0.32];
const SLATE: [f32; 3] = [0.13, 0.15, 0.14];
const CHALK: [f32; 3] = [0.86, 0.86, 0.82];
const WATER: [f32; 3] = [0.22, 0.38, 0.44];
/// Float and lure paint.
const PAINT: [[f32; 3]; 5] = [[0.78, 0.20, 0.14], [0.92, 0.76, 0.22], [0.24, 0.44, 0.30], [0.86, 0.84, 0.78], [0.22, 0.34, 0.60]];

impl<SH, G> Site<'_, SH, G>
where
    SH: Fn(V3, [f32; 3], f32) -> [f32; 3],
    G: Fn(f32, f32) -> f32,
{
    /// A reel: a short drum seen side on, a handle knob.
    fn reel(&self, t: &mut Mesh, x: f32, y: f32, z: f32, r: f32, col: [f32; 3]) {
        self.pole(t, [x - 0.025, y, z], [x + 0.025, y, z], r, r, col);
        self.disc_v(t, [x, y, z + r * 0.2], r * 0.55, k(col, 0.7));
        self.pole(t, [x + 0.03, y + r * 0.4, z], [x + 0.05, y + r * 0.4, z], 0.008, 0.008, [0.10, 0.09, 0.08]);
    }

    /// The shop counter: panelled front, a top, a brass till at one end,
    /// a spring balance and a reel half rewound, line spools.
    pub(super) fn fur_shop_counter(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look, var: u32) {
        let w = lk.oak;
        let y = COUNTER_TOP;
        self.bx(t, [-hx, 0.0, -hz + 0.03], [hx, y - 0.04, hz - 0.02], k(w, 0.9));
        for i in 0..3 {
            let x0 = -hx + 0.04 + (2.0 * hx - 0.08) * i as f32 / 3.0;
            let x1 = x0 + (2.0 * hx - 0.08) / 3.0;
            self.front(t, x0 + 0.02, 0.07, x1 - 0.02, y - 0.09, hz - 0.015, k(w, 1.08));
        }
        self.front(t, -hx, 0.0, hx, 0.05, hz - 0.012, k(w, 0.55));
        self.bx(t, [-hx - 0.01, y - 0.04, -hz], [hx + 0.01, y, hz + 0.02], k(lk.dark, 1.1));
        // The till, at the end by var.
        let tx = if var & 1 == 0 { -hx + 0.16 } else { hx - 0.16 };
        self.bx(t, [tx - 0.09, y, -0.10], [tx + 0.09, y + 0.10, 0.04], BRASS);
        self.face(t, [[tx - 0.09, y + 0.10, 0.04], [tx + 0.09, y + 0.10, 0.04], [tx + 0.08, y + 0.17, -0.06], [tx - 0.08, y + 0.17, -0.06]], V3::new(0.0, 0.6, 0.8).norm(), k(BRASS, 1.15), false);
        for i in 0..3 {
            let x = tx - 0.05 + 0.05 * i as f32;
            self.bx(t, [x - 0.012, y + 0.10, 0.02], [x + 0.012, y + 0.12, 0.05], [0.90, 0.88, 0.80]);
        }
        // A reel on its side and a spool of line.
        let rx = -tx * 0.3;
        self.reel(t, rx, y + 0.05, 0.0, 0.05, [0.28, 0.26, 0.24]);
        self.pole(t, [rx + 0.18, y, 0.02], [rx + 0.18, y + 0.04, 0.02], 0.03, 0.03, PAINT[(var as usize >> 1) % 5]);
        // A rod laid along the front edge for a buyer to try.
        self.pole(t, [-hx + 0.08, y + 0.015, 0.10], [hx - 0.06, y + 0.01, 0.13], 0.012, 0.005, CANE);
        self.pole(t, [-hx + 0.08, y + 0.015, 0.10], [-hx + 0.30, y + 0.015, 0.105], 0.017, 0.016, CORK);
    }

    /// Rods standing in a floor rack: a slotted rail at the foot and a
    /// notched bar at shoulder height, eight to ten rods, a price tag on
    /// some.
    pub(super) fn fur_rod_rack(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look, var: u32) {
        let w = lk.dark;
        let back = -hz;
        let top = (lk.head - 0.10).max(1.0);
        for x in [-hx + 0.03, hx - 0.03] {
            self.bx(t, [x - 0.02, 0.0, back], [x + 0.02, 0.86, back + 0.05], w);
        }
        self.bx(t, [-hx + 0.02, 0.06, back], [hx - 0.02, 0.12, back + 0.14], k(w, 1.1));
        self.bx(t, [-hx + 0.02, 0.80, back], [hx - 0.02, 0.84, back + 0.08], k(w, 1.1));
        let n = 8 + (var % 3) as i32;
        for i in 0..n {
            let x = -hx + 0.08 + (2.0 * hx - 0.16) * i as f32 / (n - 1) as f32;
            let r = r01(self.wx + i, self.wy, 0x9A01 ^ var);
            let h = top - 0.25 * r;
            let shade = [CANE, [0.42, 0.28, 0.16], [0.30, 0.34, 0.30]][((r * 7.0) as usize) % 3];
            self.pole(t, [x, 0.10, back + 0.08], [x, h, back + 0.05], 0.014, 0.005, shade);
            self.pole(t, [x, 0.10, back + 0.08], [x, 0.34, back + 0.075], 0.020, 0.019, CORK);
            // A reel seat on some.
            if r > 0.5 {
                self.reel(t, x, 0.24, back + 0.11, 0.035, [0.24, 0.23, 0.22]);
            }
            if r < 0.3 {
                self.bx(t, [x + 0.01, 0.56, back + 0.08], [x + 0.05, 0.60, back + 0.09], [0.90, 0.86, 0.72]);
            }
        }
    }

    /// Shelves to the ceiling: reels in boxes, jars of floats, spools of
    /// line on cards, tins of hooks.
    pub(super) fn fur_tackle_shelf(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look, var: u32) {
        let w = lk.pine;
        let back = -hz;
        let top = (lk.head - 0.08).max(1.1);
        for x in [-hx + 0.02, hx - 0.05] {
            self.bx(t, [x, 0.0, back], [x + 0.03, top, hz - 0.02], k(w, 0.85));
        }
        self.front(t, -hx + 0.02, 0.0, hx - 0.02, top, back + 0.002, k(w, 0.6));
        let shelves = [0.04f32, top * 0.28, top * 0.52, top * 0.76, top - 0.03];
        for (si, y) in shelves.iter().enumerate() {
            self.bx(t, [-hx + 0.02, *y - 0.025, back], [hx - 0.02, *y, hz - 0.02], w);
            if si + 1 == shelves.len() {
                break;
            }
            let room = shelves[si + 1] - *y - 0.05;
            let mut x = -hx + 0.06;
            let mut i = 0;
            while x < hx - 0.08 {
                let r = r01(self.wx * 3 + i, self.wy + si as i32, 0x9A11 ^ var);
                let c = PAINT[((r * 31.0) as usize) % PAINT.len()];
                match (r * 4.0) as i32 {
                    0 => {
                        // A boxed reel.
                        self.bx(t, [x, *y, -0.06], [x + 0.10, *y + room.min(0.12), 0.06], jit([0.62, 0.52, 0.36], i, si as i32, 0x9A12, 0.12));
                        x += 0.13;
                    }
                    1 => {
                        // A jar of floats.
                        self.pole(t, [x + 0.05, *y, 0.0], [x + 0.05, *y + room.min(0.14), 0.0], 0.045, 0.045, [0.70, 0.78, 0.76]);
                        for j in 0..3 {
                            self.bx(t, [x + 0.02 + 0.025 * j as f32, *y + 0.03, 0.03], [x + 0.04 + 0.025 * j as f32, *y + 0.08, 0.05], PAINT[(i as usize + j) % 5]);
                        }
                        x += 0.12;
                    }
                    2 => {
                        // Spools of line on cards.
                        for j in 0..2 {
                            self.pole(t, [x + 0.04 + 0.07 * j as f32, *y, 0.0], [x + 0.04 + 0.07 * j as f32, *y + 0.05, 0.0], 0.03, 0.03, k(c, 0.9));
                        }
                        x += 0.15;
                    }
                    _ => {
                        // Hook tins, stacked.
                        for j in 0..2 {
                            let yy = *y + 0.035 * j as f32;
                            if yy + 0.03 < *y + room {
                                self.bx(t, [x, yy, -0.04], [x + 0.08, yy + 0.03, 0.05], [0.56, 0.58, 0.60]);
                            }
                        }
                        x += 0.10;
                    }
                }
                i += 1;
            }
        }
    }

    /// A glass-topped case on legs, lures and flies in rows on the felt.
    pub(super) fn fur_lure_case(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look, var: u32) {
        let w = lk.dark;
        let y = 0.44;
        self.legs(t, hx - 0.02, hz - 0.02, y - 0.10, 0.02, k(w, 0.8));
        self.bx(t, [-hx + 0.01, y - 0.12, -hz + 0.01], [hx - 0.01, y - 0.02, hz - 0.01], w);
        self.top(t, -hx + 0.04, -hz + 0.04, hx - 0.04, hz - 0.04, y - 0.015, [0.20, 0.34, 0.24]);
        for i in 0..12 {
            let (u, v) = ((i % 6) as f32 / 5.0, (i / 6) as f32);
            let x = -hx + 0.10 + (2.0 * hx - 0.20) * u;
            let z = -hz + 0.10 + (2.0 * hz - 0.20) * v;
            let c = PAINT[(i as usize + var as usize) % 5];
            if i % 3 == 0 {
                // A spoon, silver.
                self.top(t, x - 0.02, z - 0.035, x + 0.02, z + 0.035, y - 0.012, [0.80, 0.80, 0.82]);
            } else {
                self.top(t, x - 0.03, z - 0.012, x + 0.03, z + 0.012, y - 0.012, c);
            }
        }
        // The glass and its frame.
        t.quad_blend([self.p(-hx + 0.02, y, -hz + 0.02), self.p(hx - 0.02, y, -hz + 0.02), self.p(hx - 0.02, y, hz - 0.02), self.p(-hx + 0.02, y, hz - 0.02)], [0.80, 0.90, 0.92], 0.18);
        for (a, b) in [([-hx, y - 0.02, -hz], [hx, y + 0.01, -hz + 0.03]), ([-hx, y - 0.02, hz - 0.03], [hx, y + 0.01, hz])] {
            self.bx(t, a, b, k(w, 1.2));
        }
    }

    /// A blackboard on the wall in a wooden frame, a chalk ledge, and
    /// knots or a cast drawn on it.
    pub(super) fn fur_chalkboard(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look, var: u32) {
        let z = -hz + 0.012;
        let (y0, y1) = (0.62, 1.20_f32.min(lk.head - 0.06));
        self.front(t, -hx + 0.02, y0 - 0.03, hx - 0.02, y1 + 0.03, z, k(lk.oak, 0.9));
        self.front(t, -hx + 0.05, y0, hx - 0.05, y1, z + 0.003, SLATE);
        self.bx(t, [-hx + 0.04, y0 - 0.04, z], [hx - 0.04, y0 - 0.02, z + 0.05], k(lk.oak, 1.1));
        self.bx(t, [-0.10, y0 - 0.02, z + 0.02], [-0.06, y0, z + 0.035], CHALK);
        let fz = z + 0.006;
        let c = |x: f32, y: f32| [x, y, fz];
        match var % 3 {
            0 => {
                // A clinch knot in three steps: loops round a standing line.
                for s in 0..3 {
                    let x0 = -hx + 0.14 + (2.0 * hx - 0.28) * s as f32 / 3.0;
                    let xm = x0 + 0.12;
                    self.limb(t, c(x0, (y0 + y1) * 0.5), c(x0 + 0.26, (y0 + y1) * 0.5), 0.5, CHALK);
                    for k in 0..(s + 2) {
                        let x = xm - 0.04 + 0.03 * k as f32;
                        self.limb(t, c(x, (y0 + y1) * 0.5 - 0.05), c(x + 0.02, (y0 + y1) * 0.5 + 0.05), 0.5, CHALK);
                    }
                    self.limb(t, c(x0 + 0.04, y1 - 0.08), c(x0 + 0.08, y1 - 0.12), 0.5, CHALK);
                }
            }
            1 => {
                // An overhead cast: a figure, the rod at three angles,
                // the line looping out.
                let (fx, fy) = (-hx + 0.20, y0 + 0.08);
                self.limb(t, c(fx, fy), c(fx, fy + 0.18), 0.5, CHALK);
                self.limb(t, c(fx - 0.03, fy + 0.22), c(fx + 0.03, fy + 0.22), 0.5, CHALK);
                for (ang, l) in [(1.9f32, 0.26f32), (1.57, 0.28), (1.0, 0.26)] {
                    self.limb(t, c(fx + 0.03, fy + 0.14), c(fx + 0.03 + ang.cos() * l, fy + 0.14 + ang.sin() * l), 0.5, CHALK);
                }
                let n = 8;
                for i in 0..n {
                    let a = i as f32 / n as f32;
                    let b = (i + 1) as f32 / n as f32;
                    let px = |u: f32| fx + 0.17 + u * (2.0 * hx - 0.50);
                    let py = |u: f32| y1 - 0.12 - 0.20 * u * u + 0.05 * (u * 6.0).sin();
                    self.limb(t, c(px(a), py(a)), c(px(b), py(b)), 0.5, CHALK);
                }
            }
            _ => {
                // Lines of writing, and a fish with its weight.
                for r in 0..4 {
                    let y = y1 - 0.08 - 0.10 * r as f32;
                    let l = 0.45 + 0.35 * r01(self.wx + r, self.wy, 0x9A21);
                    self.limb(t, c(-hx + 0.12, y), c(-hx + 0.12 + l * (hx - 0.1), y), 0.5, k(CHALK, 0.85));
                }
                let (fx, fy) = (hx - 0.32, y0 + 0.14);
                self.limb(t, c(fx - 0.12, fy), c(fx + 0.08, fy + 0.04), 0.5, CHALK);
                self.limb(t, c(fx - 0.12, fy), c(fx + 0.08, fy - 0.04), 0.5, CHALK);
                self.limb(t, c(fx + 0.08, fy + 0.04), c(fx + 0.14, fy - 0.03), 0.5, CHALK);
                self.limb(t, c(fx + 0.08, fy - 0.04), c(fx + 0.14, fy + 0.03), 0.5, CHALK);
            }
        }
    }

    /// A board of real knots tied in cord, a label under each.
    pub(super) fn fur_knot_board(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look) {
        let z = -hz + 0.012;
        let (y0, y1) = (0.74, 1.08);
        self.front(t, -hx + 0.04, y0, hx - 0.04, y1, z, k(lk.pine, 1.05));
        self.front(t, -hx + 0.04, y0, hx - 0.04, y0 + 0.02, z + 0.002, k(lk.pine, 0.7));
        let cord = [0.84, 0.78, 0.62];
        for i in 0..4 {
            let x = -hx + 0.12 + (2.0 * hx - 0.24) * i as f32 / 3.0;
            let yk = y1 - 0.12;
            self.limb(t, [x, y1 - 0.03, z + 0.01], [x, yk + 0.03, z + 0.01], 0.6, cord);
            self.bx(t, [x - 0.025, yk - 0.025, z], [x + 0.025, yk + 0.025, z + 0.03], k(cord, 0.85));
            self.limb(t, [x, yk - 0.03, z + 0.01], [x + 0.02 * (i as f32 - 1.5), y0 + 0.10, z + 0.01], 0.6, cord);
            self.front(t, x - 0.04, y0 + 0.03, x + 0.04, y0 + 0.06, z + 0.004, [0.92, 0.90, 0.82]);
        }
    }

    /// The practice tank: a low timbered box of water, cork rings
    /// floating on it, a duck decoy for the bold.
    pub(super) fn fur_cast_tank(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look, var: u32) {
        let w = lk.oak;
        let y = 0.24;
        self.bx(t, [-hx + 0.02, 0.0, -hz + 0.02], [hx - 0.02, y, hz - 0.02], k(w, 0.85));
        for i in 0..3 {
            let yy = 0.02 + 0.075 * i as f32;
            self.front(t, -hx + 0.02, yy, hx - 0.02, yy + 0.005, hz - 0.019, k(w, 0.6));
        }
        // The rim and the water in it.
        self.bx(t, [-hx, y - 0.02, -hz], [hx, y + 0.02, -hz + 0.06], k(w, 1.1));
        self.bx(t, [-hx, y - 0.02, hz - 0.06], [hx, y + 0.02, hz], k(w, 1.1));
        self.bx(t, [-hx, y - 0.02, -hz], [-hx + 0.06, y + 0.02, hz], k(w, 1.1));
        self.bx(t, [hx - 0.06, y - 0.02, -hz], [hx, y + 0.02, hz], k(w, 1.1));
        self.top(t, -hx + 0.06, -hz + 0.06, hx - 0.06, hz - 0.06, y - 0.01, jit(WATER, self.wx, self.wy, 0x9A31, 0.05));
        // A ripple that moves.
        let ph = lk.wave * 0.8 + var as f32 * 0.01;
        let rx = (ph.sin() * 0.5) * (hx - 0.2);
        t.quad_blend([self.p(rx - 0.12, y - 0.005, -0.08), self.p(rx + 0.12, y - 0.005, -0.08), self.p(rx + 0.12, y - 0.005, 0.02), self.p(rx - 0.12, y - 0.005, 0.02)], [0.80, 0.90, 0.95], 0.12);
        // The target rings.
        for i in 0..3 {
            let x = -hx + 0.30 + (2.0 * hx - 0.60) * i as f32 / 2.0;
            let z = -0.10 + 0.14 * ((i as f32 + var as f32 * 0.3).sin());
            self.disc(t, x, y - 0.002, z, 0.09, 10, PAINT[i % 2], 1.0);
            self.disc(t, x, y - 0.001, z, 0.06, 10, jit(WATER, i as i32, 1, 0x9A32, 0.05), 1.0);
        }
        // A practice plug floating near one, its line over the rim.
        self.bx(t, [0.10, y - 0.01, 0.16], [0.16, y + 0.02, 0.19], PAINT[0]);
        self.limb(t, [0.13, y + 0.02, 0.18], [0.20, y + 0.03, hz], 0.4, [0.90, 0.90, 0.86]);
    }

    /// The teacher's desk: a register, copybooks, a reel taken apart and
    /// a jar of chalk.
    pub(super) fn fur_teach_desk(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look) {
        let w = lk.dark;
        let y = TABLE_TOP;
        // A closed front toward the class.
        self.bx(t, [-hx + 0.01, 0.0, hz - 0.06], [hx - 0.01, y - 0.04, hz - 0.02], k(w, 0.95));
        self.legs(t, hx - 0.02, hz - 0.02, y - 0.04, 0.022, k(w, 0.8));
        self.bx(t, [-hx, y - 0.05, -hz], [hx, y, hz], k(w, 1.1));
        // Register open.
        self.top(t, -0.30, -0.08, -0.08, 0.08, y + 0.008, [0.90, 0.87, 0.78]);
        self.top(t, -0.30, -0.085, -0.08, -0.075, y + 0.010, [0.40, 0.22, 0.16]);
        // Copybooks stacked.
        for j in 0..3 {
            let yy = y + 0.01 * (j + 1) as f32;
            self.bx(t, [0.02, yy - 0.01, -0.08], [0.18, yy, 0.06], PAINT[(j as usize + 2) % 5]);
        }
        // A reel in pieces and the chalk jar.
        self.reel(t, 0.30, y + 0.04, 0.0, 0.04, [0.30, 0.28, 0.26]);
        self.disc(t, 0.22, y + 0.006, 0.10, 0.03, 8, [0.30, 0.28, 0.26], 1.0);
        self.pole(t, [-0.02, y, 0.0], [-0.02, y + 0.08, 0.0], 0.025, 0.025, [0.70, 0.78, 0.76]);
        self.bx(t, [-0.03, y + 0.06, -0.005], [-0.01, y + 0.10, 0.005], CHALK);
    }
}
