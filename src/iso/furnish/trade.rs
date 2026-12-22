//! Furniture for the trade buildings: the smithy, the tavern and the
//! mill. Same conventions as `furnish`: origin at the middle of the
//! footprint on the floor, +z out of the front, y up, tiles.

use super::*;
use crate::interior::BAR_TOP;

const SOOT: [f32; 3] = [0.07, 0.06, 0.06];
const EMBER: [f32; 3] = [1.0, 0.46, 0.12];
const HOT: [f32; 3] = [1.0, 0.82, 0.42];
/// The forge lights a smithy harder than a hearth lights a kitchen.
const FORGE_LIGHT: [f32; 3] = [1.75, 0.80, 0.30];
const LEATHER: [f32; 3] = [0.34, 0.22, 0.14];
const STEEL: [f32; 3] = [0.52, 0.54, 0.58];
const PEWTER: [f32; 3] = [0.62, 0.63, 0.64];
const MEAL: [f32; 3] = [0.90, 0.88, 0.82];

impl<SH, G> Site<'_, SH, G>
where
    SH: Fn(V3, [f32; 3], f32) -> [f32; 3],
    G: Fn(f32, f32) -> f32,
{
    /// An unshaded quad facing the camera's way up: glowing things.
    fn hot_top(&self, t: &mut Mesh, x0: f32, z0: f32, x1: f32, z1: f32, y: f32, col: [f32; 3]) {
        t.quad([self.p(x0, y, z0), self.p(x1, y, z0), self.p(x1, y, z1), self.p(x0, y, z1)], col);
    }

    /// Brick laid in courses over a box, front and side faces jittered
    /// brick by brick.
    fn coursed(&self, t: &mut Mesh, a: [f32; 3], b: [f32; 3], brick: [f32; 3], salt: i32) {
        let (x0, y0, z0) = (a[0], a[1], a[2]);
        let (x1, y1, z1) = (b[0], b[1], b[2]);
        let n = ((y1 - y0) / 0.07).ceil().max(1.0) as i32;
        for r in 0..n {
            let ya = y0 + (y1 - y0) * r as f32 / n as f32;
            let yb = y0 + (y1 - y0) * (r + 1) as f32 / n as f32;
            self.bx(t, [x0 + 0.006, ya, z0 + 0.006], [x1 - 0.006, yb, z1 - 0.006], k(brick, 0.60));
            let bw = 0.11;
            let mut x = x0 - if r % 2 == 0 { 0.0 } else { bw * 0.5 };
            let mut i = 0;
            while x < x1 - 0.005 {
                let (xa, xb) = (x.max(x0), (x + bw).min(x1));
                let c = jit(brick, self.wx * 7 + r * 13 + i + salt, self.wy, 0x7611, 0.16);
                self.bx(t, [xa + 0.004, ya + 0.008, z0], [xb - 0.004, yb, z1], c);
                x += bw;
                i += 1;
            }
        }
    }

    // ---- smithy ---------------------------------------------------------

    /// The forge: a brick hearth waist high with a firebed of coke on
    /// it, glowing; a fireback, a hood over it and the flue up to the
    /// head; the tuyere in from the bellows' side, tongs in the fire.
    pub(super) fn fur_forge(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look, var: u32) {
        let brick = k(lk.brick, 0.92);
        let bed = 0.44;
        self.coursed(t, [-hx, 0.0, -hz], [hx, bed - 0.04, hz], brick, 0);
        // The curb of the firebed, stone, and the coke on it.
        self.bx(t, [-hx - 0.01, bed - 0.04, -hz], [hx + 0.01, bed, hz + 0.01], k(lk.stone, 0.62));
        self.top(t, -hx + 0.05, -hz + 0.06, hx - 0.05, hz - 0.05, bed + 0.003, [0.11, 0.10, 0.10]);
        // Heaped coke, lumps catching the glow toward the heart.
        for i in 0..14 {
            let (u, v) = (r01(self.wx + i, self.wy, 0x7701 ^ var), r01(self.wx, self.wy + i, 0x7702 ^ var));
            let (x, z) = (-hx + 0.08 + (2.0 * hx - 0.16) * u, -hz + 0.08 + (2.0 * hz - 0.14) * v);
            let near = 1.0 - ((x / 0.22).powi(2) + ((z - 0.02) / 0.16).powi(2)).min(1.0);
            let c = if near > 0.3 { [0.55 + 0.4 * near, 0.20 + 0.2 * near, 0.06] } else { [0.13, 0.12, 0.12] };
            self.bx(t, [x - 0.03, bed, z - 0.025], [x + 0.03, bed + 0.025 + 0.02 * u, z + 0.025], c);
        }
        // The heart of the fire: raw colour, so it glows by day too.
        let fl = 0.82 + 0.18 * (lk.wave * 2.3 + var as f32 * 0.1).sin();
        self.hot_top(t, -0.15, -0.10, 0.15, 0.12, bed + 0.012, k(EMBER, 0.9));
        self.hot_top(t, -0.08, -0.05, 0.09, 0.07, bed + 0.016, HOT);
        self.glow(t, 0.0, bed + 0.04, 0.01, 0.13, EMBER, 0.95);
        self.glow(t, 0.02, bed + 0.06 + 0.02 * fl, 0.02, 0.06 * fl, HOT, 0.95);
        self.glow(t, 0.0, bed + 0.10, 0.03, 0.34, [1.0, 0.45, 0.15], 0.16 * fl);
        self.flame(t, 0.0, bed + 0.14, hz + 0.10, FORGE_LIGHT, 4.5);
        // Fireback behind the fire, sooted.
        self.bx(t, [-hx + 0.04, bed, -hz], [hx - 0.04, 0.86, -hz + 0.08], k(brick, 0.55));
        self.front(t, -0.26, bed, 0.26, 0.82, -hz + 0.081, k(SOOT, 1.6));
        // Hood: a brick canopy on iron brackets, the flue above it.
        let hood = 0.88;
        for x in [-hx + 0.04, hx - 0.04] {
            self.pole(t, [x, bed, hz - 0.04], [x, hood, hz - 0.02], 0.012, 0.012, lk.iron);
        }
        self.bx(t, [-hx - 0.02, hood, -hz], [hx + 0.02, hood + 0.06, hz + 0.02], k(lk.iron, 1.5));
        self.face(
            t,
            [[-hx - 0.02, hood + 0.06, hz + 0.02], [hx + 0.02, hood + 0.06, hz + 0.02], [0.30, 1.22, -hz + 0.30], [-0.30, 1.22, -hz + 0.30]],
            V3::new(0.0, 0.6, 0.8).norm(),
            k(brick, 0.80),
            false,
        );
        self.coursed(t, [-0.30, 1.22, -hz], [0.30, lk.head, -hz + 0.30], brick, 5);
        // Soot round the hood's lip.
        self.front(t, -hx, hood - 0.02, hx, hood, hz + 0.025, SOOT);
        // The tuyere in from the bellows' side.
        let sx = if var & 1 == 1 { 1.0 } else { -1.0 };
        self.pole(t, [sx * (hx + 0.02), bed - 0.08, -0.06], [sx * 0.18, bed - 0.01, -0.04], 0.03, 0.022, k(lk.iron, 1.2));
        // Tongs and a poker in the fire, handles out over the curb.
        self.limb(t, [-0.02, bed + 0.02, -0.02], [-0.18, bed + 0.10, hz + 0.16], 0.6, k(lk.iron, 1.3));
        self.limb(t, [0.03, bed + 0.02, -0.01], [-0.12, bed + 0.12, hz + 0.18], 0.6, k(lk.iron, 1.3));
        self.limb(t, [0.10, bed + 0.02, 0.0], [0.32, bed + 0.06, hz + 0.12], 0.6, k(lk.iron, 1.1));
        // The glow on the floor in front.
        t.quad_blend([self.p(-hx, 0.006, hz), self.p(hx, 0.006, hz), self.p(hx + 0.2, 0.006, hz + 0.55), self.p(-hx - 0.2, 0.006, hz + 0.55)], [1.0, 0.55, 0.22], 0.10 * fl);
    }

    /// The great bellows, laid on a frame at the forge's side, the lever
    /// over them on a post to pull it by.
    pub(super) fn fur_bellows(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look, var: u32) {
        let w = lk.dark;
        // Toward the forge is -x when bit 0 is set (the forge is on the
        // bellows' -x side), +x otherwise.
        let sx = if var & 1 == 1 { -1.0 } else { 1.0 };
        self.legs(t, hx - 0.06, hz - 0.08, 0.34, 0.025, k(w, 0.8));
        let (bl, br) = (-0.26f32, 0.24f32);
        let (zb, zf) = (-hz + 0.08, hz - 0.08);
        // Bottom board, the leather between, the top board, all a
        // teardrop narrowing to the nozzle.
        let board = |me: &Self, t: &mut Mesh, y: f32, col: [f32; 3]| {
            let n = sx * 0.30;
            me.face(t, [[-n, y, zb], [n * 0.55, y, zb + 0.06], [n * 0.55, y, zf - 0.06], [-n, y, zf]], V3::new(0.0, 1.0, 0.0), col, false);
        };
        let _ = (bl, br);
        self.bx(t, [-0.28, 0.34, zb + 0.02], [0.28, 0.37, zf - 0.02], k(w, 0.9));
        let puff = 0.5 + 0.5 * (lk.wave * 1.4 + var as f32).sin();
        let lt = 0.46 + 0.05 * puff;
        self.bx(t, [-0.25, 0.37, zb + 0.04], [0.20, lt - 0.01, zf - 0.04], LEATHER);
        for y in [0.40f32, lt - 0.04] {
            self.front(t, -0.25, y, 0.20, y + 0.008, zf - 0.039, k(LEATHER, 0.7));
        }
        self.bx(t, [-0.29, lt - 0.01, zb], [0.29, lt + 0.02, zf], k(w, 1.1));
        board(self, t, lt + 0.021, k(w, 1.2));
        // Nozzle to the forge.
        self.pole(t, [sx * 0.24, 0.40, 0.0], [sx * (hx + 0.06), 0.38, -0.04], 0.04, 0.025, k(lk.iron, 1.2));
        // The post and the lever, a chain down to the top board, a
        // cow's horn handle on the end.
        let px = -sx * 0.20;
        self.pole(t, [px, 0.0, -hz + 0.05], [px, 1.02, -hz + 0.05], 0.03, 0.026, w);
        let tip = [px * 0.6, 0.86 - 0.08 * puff, hz + 0.18];
        self.pole(t, [px, 1.00, -hz - 0.04], tip, 0.018, 0.014, k(w, 1.1));
        self.limb(t, [px * 0.8, 0.98, -0.05], [px * 0.8, lt + 0.02, -0.02], 0.5, lk.iron);
        self.pole(t, tip, [tip[0], tip[1] - 0.12, tip[2] + 0.02], 0.012, 0.010, [0.78, 0.72, 0.58]);
    }

    /// An anvil on an elm stump, a bar glowing on its face by day.
    pub(super) fn fur_anvil(&self, t: &mut Mesh, lk: &Look) {
        let elm = jit([0.42, 0.30, 0.20], self.wx, self.wy, 0x7721, 0.08);
        self.pole(t, [0.0, 0.0, 0.0], [0.0, 0.25, 0.0], 0.14, 0.13, elm);
        self.disc(t, 0.0, 0.251, 0.0, 0.125, 9, k(elm, 1.25), 1.0);
        for y in [0.06f32, 0.18] {
            self.pole(t, [0.0, y, 0.0], [0.0, y + 0.02, 0.0], 0.141, 0.136, k(lk.iron, 1.1));
        }
        let iron = [0.20, 0.20, 0.22];
        let face = [0.50, 0.51, 0.54];
        self.bx(t, [-0.13, 0.25, -0.085], [0.11, 0.28, 0.085], k(iron, 0.9));
        self.bx(t, [-0.07, 0.28, -0.05], [0.06, 0.33, 0.05], iron);
        self.bx(t, [-0.15, 0.33, -0.065], [0.12, 0.37, 0.065], iron);
        self.top(t, -0.15, -0.065, 0.12, 0.065, 0.371, face);
        // Horn and heel.
        self.pole(t, [0.12, 0.355, 0.0], [0.27, 0.368, 0.0], 0.05, 0.008, iron);
        self.top(t, -0.13, -0.02, -0.11, 0.02, 0.372, [0.05, 0.05, 0.05]);
        if lk.night < 0.5 {
            // The work: a bar at yellow heat on the face.
            self.hot_top(t, -0.06, -0.015, 0.10, 0.015, 0.378, HOT);
            self.glow(t, 0.04, 0.39, 0.0, 0.05, EMBER, 0.6);
            self.pole(t, [-0.06, 0.375, 0.0], [-0.30, 0.40, 0.10], 0.010, 0.010, k(lk.iron, 1.2));
        } else {
            // Left for the morning: a hammer laid on the face.
            self.pole(t, [-0.10, 0.38, 0.02], [0.06, 0.38, 0.05], 0.010, 0.010, [0.36, 0.26, 0.16]);
            self.bx(t, [0.05, 0.37, 0.02], [0.09, 0.41, 0.08], iron);
        }
    }

    /// The slack tub: a stone trough of black water, tongs in it.
    pub(super) fn fur_quench(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look) {
        let st = k(lk.stone, 0.72);
        self.bx(t, [-hx + 0.03, 0.0, -hz + 0.02], [hx - 0.03, 0.30, hz - 0.02], st);
        self.top(t, -hx + 0.07, -hz + 0.06, hx - 0.07, hz - 0.06, 0.301, [0.08, 0.10, 0.11]);
        self.top(t, -hx + 0.12, -hz + 0.07, -0.02, -0.01, 0.302, [0.20, 0.24, 0.26]);
        self.limb(t, [0.10, 0.29, 0.0], [0.24, 0.52, -0.06], 0.6, lk.iron);
        self.limb(t, [0.13, 0.29, 0.02], [0.27, 0.51, -0.04], 0.6, lk.iron);
    }

    /// Hammers and tongs hung on a rack on the wall.
    pub(super) fn fur_tools(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look, var: u32) {
        let z = -hz + 0.01;
        let y = 0.98;
        self.bx(t, [-hx + 0.04, y - 0.03, -hz], [hx - 0.04, y, -hz + 0.07], lk.dark);
        let n = 7;
        let ash = [0.40, 0.29, 0.18];
        let iron = [0.22, 0.22, 0.24];
        for i in 0..n {
            let x = -hx + 0.08 + (2.0 * hx - 0.16) * i as f32 / (n - 1) as f32;
            let r = r01(self.wx + i, self.wy, 0x7731 ^ var);
            if i % 2 == 0 {
                // A hammer, head up on the rail, haft down.
                let len = 0.20 + 0.10 * r;
                self.limb(t, [x, y - 0.02, z + 0.05], [x, y - 0.02 - len, z + 0.05], 0.6, ash);
                self.bx(t, [x - 0.03 - 0.02 * r, y, z + 0.03], [x + 0.03 + 0.02 * r, y + 0.035, z + 0.07], iron);
            } else {
                // Tongs hung by the jaws, the reins splayed.
                let len = 0.30 + 0.08 * r;
                self.limb(t, [x, y + 0.01, z + 0.05], [x - 0.025, y - len, z + 0.05], 0.6, iron);
                self.limb(t, [x, y + 0.01, z + 0.05], [x + 0.025, y - len, z + 0.05], 0.6, iron);
            }
        }
    }

    /// A heavy bench with a leg vise at its end, files and work on it.
    pub(super) fn fur_vise(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look, var: u32) {
        let w = lk.oak;
        let y = TABLE_TOP;
        self.legs(t, hx - 0.03, hz - 0.02, y - 0.05, 0.035, k(w, 0.78));
        self.bx(t, [-hx + 0.04, 0.10, -hz + 0.03], [hx - 0.04, 0.13, hz - 0.03], k(w, 0.8));
        self.bx(t, [-hx + 0.01, y - 0.06, -hz], [hx - 0.01, y, hz], k(w, 0.95));
        // Scrap and offcuts on the shelf.
        for i in 0..4 {
            let x = -hx + 0.1 + 0.18 * i as f32;
            self.bx(t, [x, 0.13, -0.05], [x + 0.10, 0.15, 0.02], k(lk.iron, 1.3 + 0.2 * (i % 2) as f32));
        }
        // The leg vise: its leg down to the floor at the front, the
        // jaws over the edge and the screw bar.
        let vx = hx - 0.12;
        let iron = [0.24, 0.24, 0.26];
        self.bx(t, [vx - 0.025, 0.0, hz - 0.01], [vx + 0.025, y + 0.06, hz + 0.04], iron);
        self.bx(t, [vx - 0.05, y, hz - 0.05], [vx + 0.05, y + 0.07, hz + 0.05], iron);
        self.limb(t, [vx - 0.10, y - 0.02, hz + 0.06], [vx + 0.10, y - 0.02, hz + 0.06], 0.6, k(iron, 1.4));
        // Half a hinge in the jaws.
        self.bx(t, [vx - 0.01, y + 0.07, hz - 0.03], [vx + 0.012, y + 0.13, hz + 0.03], [0.30, 0.29, 0.30]);
        // Files, a hammer, a chisel.
        for (i, x) in [-0.36f32, -0.30, -0.24].iter().enumerate() {
            self.limb(t, [*x, y + 0.005, -0.08], [*x + 0.02, y + 0.005, 0.09], 0.6, if i == 1 { [0.40, 0.29, 0.18] } else { STEEL });
        }
        if var & 1 == 0 {
            self.limb(t, [0.0, y + 0.01, -0.06], [0.16, y + 0.01, 0.06], 0.6, [0.40, 0.29, 0.18]);
            self.bx(t, [-0.03, y, -0.09], [0.03, y + 0.04, -0.03], iron);
        }
        // Horseshoe blanks.
        self.bx(t, [0.06, y, -0.10], [0.18, y + 0.01, -0.02], k(lk.iron, 1.5));
    }

    /// A grindstone: a sandstone wheel in a trough on a frame, crank
    /// handle toward the front.
    pub(super) fn fur_grindstone(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look) {
        let w = lk.oak;
        self.bx(t, [-hx + 0.04, 0.0, -hz + 0.03], [-hx + 0.08, 0.30, hz - 0.03], k(w, 0.85));
        self.bx(t, [hx - 0.08, 0.0, -hz + 0.03], [hx - 0.04, 0.30, hz - 0.03], k(w, 0.85));
        self.bx(t, [-hx + 0.04, 0.10, -0.03], [hx - 0.04, 0.14, 0.03], k(w, 0.75));
        // The water trough under it.
        self.bx(t, [-0.14, 0.14, -0.09], [0.14, 0.24, 0.09], k(w, 0.7));
        self.top(t, -0.12, -0.07, 0.12, 0.07, 0.241, [0.18, 0.22, 0.24]);
        // The wheel, standing in the frame's plane.
        let sand = jit([0.70, 0.62, 0.48], self.wx, self.wy, 0x7741, 0.06);
        self.disc_v(t, [0.0, 0.36, 0.035], 0.19, sand);
        self.disc_v(t, [0.0, 0.36, 0.037], 0.17, k(sand, 0.9));
        self.disc_v(t, [0.0, 0.36, 0.040], 0.03, lk.iron);
        // Axle to the frame and a crank.
        self.limb(t, [-hx + 0.06, 0.36, 0.0], [hx - 0.06, 0.36, 0.0], 0.6, lk.iron);
        self.limb(t, [hx - 0.04, 0.36, 0.0], [hx + 0.02, 0.30, 0.06], 0.6, lk.iron);
        self.pole(t, [hx + 0.02, 0.30, 0.06], [hx + 0.02, 0.30, 0.14], 0.012, 0.012, w);
    }

    /// A plank bin heaped with coal and coke, the shovel in it.
    pub(super) fn fur_coalbin(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look) {
        let w = k(lk.dark, 0.85);
        self.bx(t, [-hx + 0.02, 0.0, -hz + 0.01], [hx - 0.02, 0.24, hz - 0.01], w);
        for y in [0.08f32, 0.16] {
            self.front(t, -hx + 0.02, y, hx - 0.02, y + 0.006, hz - 0.008, k(w, 0.7));
        }
        for i in 0..3 {
            let x = -0.18 + 0.18 * i as f32;
            blob(t, self.cam, self.v(x, 0.25, 0.0), 0.12, 0.06, 6, h2(self.wx + i, self.wy, 0x7751), [0.10, 0.10, 0.11], self.occ, self.shade);
        }
        self.limb(t, [0.10, 0.27, 0.0], [0.20, 0.62, -0.10], 0.6, [0.40, 0.29, 0.18]);
        self.bx(t, [0.06, 0.24, -0.02], [0.14, 0.30, 0.06], STEEL);
    }

    /// Iron bars, flat and round, leaning in a rack.
    pub(super) fn fur_barstock(&self, t: &mut Mesh, hz: f32, lk: &Look, var: u32) {
        self.bx(t, [-0.14, 0.0, -0.02], [0.14, 0.12, 0.12], k(lk.dark, 0.9));
        self.bx(t, [-0.13, 0.12, 0.0], [0.13, 0.14, 0.11], k(lk.dark, 0.7));
        for i in 0..7 {
            let x = -0.11 + 0.035 * i as f32;
            let r = r01(self.wx + i, self.wy, 0x7761 ^ var);
            let c = if r < 0.4 { [0.40, 0.25, 0.16] } else { k(lk.iron, 1.3 + 0.6 * r) };
            self.pole(t, [x, 0.04, 0.06], [x + 0.01, 0.78 + 0.12 * r, -hz + 0.03], 0.010, 0.010, c);
        }
    }

    /// Finished work hung on a board: horseshoes, blades, a sickle, a
    /// round shield, hinges.
    pub(super) fn fur_ironwork(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look, var: u32) {
        let z = -hz + 0.01;
        self.front(t, -hx + 0.04, 0.50, hx - 0.04, 1.02, z, k(lk.dark, 1.1));
        self.front(t, -hx + 0.04, 1.00, hx - 0.04, 1.02, z + 0.005, k(lk.dark, 0.7));
        let fz = z + 0.02;
        let bright = [0.62, 0.64, 0.68];
        // Horseshoes, a row of them.
        for i in 0..4 {
            let x = -hx + 0.12 + 0.09 * i as f32;
            let y = 0.88;
            let c = k(lk.iron, 1.6 + 0.2 * (i % 2) as f32);
            self.limb(t, [x - 0.03, y + 0.04, fz], [x - 0.035, y - 0.01, fz], 0.6, c);
            self.limb(t, [x + 0.03, y + 0.04, fz], [x + 0.035, y - 0.01, fz], 0.6, c);
            self.limb(t, [x - 0.035, y - 0.01, fz], [x + 0.035, y - 0.01, fz], 0.6, c);
        }
        // Two blades, point down, the hilts dark.
        for (i, x) in [-0.06f32, 0.02].iter().enumerate() {
            let top = 0.96 - 0.03 * i as f32;
            self.face(t, [[*x - 0.012, top - 0.06, fz], [*x + 0.012, top - 0.06, fz], [*x + 0.006, 0.58, fz], [*x - 0.006, 0.58, fz]], V3::new(0.0, 0.0, 1.0), bright, false);
            self.limb(t, [*x - 0.04, top - 0.06, fz + 0.005], [*x + 0.04, top - 0.06, fz + 0.005], 0.6, [0.55, 0.45, 0.25]);
            self.limb(t, [*x, top - 0.06, fz + 0.005], [*x, top, fz + 0.005], 0.6, LEATHER);
        }
        // A round shield with a boss, painted.
        let paint = [[0.55, 0.18, 0.16], [0.20, 0.30, 0.52], [0.30, 0.44, 0.26]][(var as usize >> 2) % 3];
        self.disc_v(t, [0.24, 0.76, fz], 0.15, k(lk.dark, 1.2));
        self.disc_v(t, [0.24, 0.76, fz + 0.003], 0.135, paint);
        self.disc_v(t, [0.24, 0.76, fz + 0.006], 0.035, bright);
        // A sickle and hinges low down.
        let mut prev = [-hx + 0.10, 0.64, fz];
        for i in 1..6 {
            let a = i as f32 / 5.0 * 2.6;
            let p = [-hx + 0.18 - 0.08 * a.cos(), 0.64 + 0.08 * a.sin(), fz];
            self.limb(t, prev, p, 0.6, bright);
            prev = p;
        }
        for x in [0.08f32, 0.12] {
            self.bx(t, [x, 0.56, fz - 0.01], [x + 0.025, 0.66, fz + 0.005], k(lk.iron, 1.6));
        }
    }

    /// A leather apron hung on a peg.
    pub(super) fn fur_apron(&self, t: &mut Mesh, hz: f32, lk: &Look) {
        let z = -hz + 0.02;
        self.pole(t, [0.0, 0.98, -hz], [0.0, 0.98, z + 0.04], 0.012, 0.012, lk.dark);
        let c = jit(LEATHER, self.wx, self.wy, 0x7771, 0.08);
        self.face(t, [[-0.07, 0.96, z + 0.03], [0.07, 0.96, z + 0.03], [0.11, 0.52, z + 0.02], [-0.11, 0.52, z + 0.02]], V3::new(0.0, 0.0, 1.0), c, false);
        self.limb(t, [-0.06, 0.96, z + 0.035], [0.0, 1.00, z + 0.04], 0.5, k(c, 0.7));
        self.limb(t, [0.06, 0.96, z + 0.035], [0.0, 1.00, z + 0.04], 0.5, k(c, 0.7));
        // Scorch marks.
        self.front(t, -0.03, 0.66, 0.02, 0.70, z + 0.032, k(c, 0.55));
        self.front(t, 0.04, 0.78, 0.07, 0.80, z + 0.032, k(c, 0.55));
    }

    /// A swage block on a stand, the cone mandrel standing by it.
    pub(super) fn fur_swage(&self, t: &mut Mesh, lk: &Look) {
        let iron = [0.20, 0.20, 0.22];
        self.bx(t, [-0.10, 0.0, -0.10], [0.0, 0.22, 0.10], k(lk.dark, 0.9));
        self.bx(t, [-0.11, 0.22, -0.09], [0.01, 0.30, 0.09], iron);
        for z in [-0.05f32, 0.0, 0.05] {
            self.top(t, -0.07, z - 0.012, -0.03, z + 0.012, 0.301, [0.05, 0.05, 0.05]);
        }
        self.pole(t, [0.08, 0.0, 0.02], [0.08, 0.42, 0.02], 0.07, 0.012, iron);
    }

    /// A cart wheel leaning on the wall, its old tyre off.
    pub(super) fn fur_wheel_cart(&self, t: &mut Mesh, hz: f32, lk: &Look) {
        let w = jit([0.50, 0.38, 0.24], self.wx, self.wy, 0x7781, 0.08);
        let (cy, r, z) = (0.33, 0.30, -hz + 0.08);
        let n = 14;
        for i in 0..n {
            let a0 = i as f32 * TAU / n as f32;
            let a1 = (i + 1) as f32 * TAU / n as f32;
            self.pole(t, [a0.cos() * r, cy + a0.sin() * r, z], [a1.cos() * r, cy + a1.sin() * r, z], 0.03, 0.03, w);
            if i % 2 == 0 {
                self.limb(t, [0.0, cy, z + 0.01], [a0.cos() * r, cy + a0.sin() * r, z + 0.01], 0.8, k(w, 0.85));
            }
        }
        self.pole(t, [0.0, cy, z - 0.05], [0.0, cy, z + 0.07], 0.06, 0.06, k(w, 0.8));
        // The old tyre on the floor beside it.
        self.pole(t, [0.30, 0.0, 0.06], [0.30, 0.03, 0.06], 0.16, 0.16, k(lk.iron, 1.4));
        self.disc(t, 0.30, 0.031, 0.06, 0.14, 10, [0.18, 0.15, 0.13], 1.0);
    }

    /// Scrap iron in a heap: old shoes, chain, a broken blade.
    pub(super) fn fur_scrap(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look, var: u32) {
        let rust = [0.42, 0.25, 0.16];
        blob(t, self.cam, self.v(0.0, 0.06, 0.0), hx * 0.8, 0.10, 7, h2(self.wx, self.wy, 0x7791 ^ var), k(rust, 0.8), self.occ, self.shade);
        for i in 0..10 {
            let (u, v) = (r01(self.wx + i, self.wy, 0x7792 ^ var), r01(self.wx, self.wy + i, 0x7793 ^ var));
            let (x, z) = (-hx * 0.8 + 1.6 * hx * u, -hz * 0.6 + 1.2 * hz * v);
            let a = u * 7.0;
            let c = if i % 3 == 0 { k(lk.iron, 1.5) } else { rust };
            self.limb(t, [x, 0.08 + 0.06 * v, z], [x + a.cos() * 0.10, 0.10 + 0.04 * u, z + a.sin() * 0.06], 0.7, c);
        }
    }

    // ---- tavern ---------------------------------------------------------

    /// A length of bar: a boarded front, a top proud of it, the brass
    /// foot rail along the bottom.
    pub(super) fn fur_bar(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look, var: u32) {
        let w = lk.dark;
        let y = BAR_TOP;
        self.bx(t, [-hx, 0.0, -hz + 0.04], [hx, y - 0.04, hz - 0.02], k(w, 0.92));
        // Vertical boards on the front, panelled.
        let n = 6;
        for i in 0..n {
            let x0 = -hx + 2.0 * hx * i as f32 / n as f32;
            let x1 = x0 + 2.0 * hx / n as f32;
            let c = jit(w, self.wx * 3 + i, self.wy, 0x7801 ^ var, 0.08);
            self.front(t, x0 + 0.006, 0.05, x1 - 0.006, y - 0.07, hz - 0.019, c);
        }
        self.front(t, -hx, 0.0, hx, 0.05, hz - 0.018, k(w, 0.6));
        // The top, polished, and its edge.
        self.bx(t, [-hx, y - 0.04, -hz], [hx, y, hz + 0.03], k(lk.oak, 1.05));
        self.top(t, -hx, hz - 0.02, hx, hz + 0.03, y + 0.001, k(lk.oak, 1.25));
        // Foot rail.
        self.pole(t, [-hx, 0.07, hz + 0.05], [hx, 0.07, hz + 0.05], 0.012, 0.012, [0.74, 0.58, 0.30]);
        // A cloth or a puddle.
        if var & 2 != 0 {
            self.top(t, -0.20, -0.05, -0.06, 0.06, y + 0.002, [0.80, 0.78, 0.70]);
        }
    }

    /// Casks lying on a stillage, a tap in each head, a second tier over.
    pub(super) fn fur_taps(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look) {
        let w = lk.dark;
        // The stillage: two rails on posts.
        for x in [-hx + 0.05, hx - 0.05] {
            self.bx(t, [x - 0.03, 0.0, -hz + 0.02], [x + 0.03, 0.70, -hz + 0.08], k(w, 0.8));
        }
        for y in [0.06f32, 0.40] {
            self.bx(t, [-hx + 0.02, y, -hz + 0.02], [hx - 0.02, y + 0.04, hz - 0.02], k(w, 0.85));
        }
        let cask = |me: &Self, t: &mut Mesh, x: f32, y: f32, r: f32, salt: i32| {
            let st = jit(lk.oak, me.wx + salt, me.wy, 0x7811, 0.10);
            me.pole(t, [x, y, -hz + 0.03], [x, y, hz - 0.03], r * 0.94, r * 0.94, st);
            me.pole(t, [x, y, -hz + 0.06], [x, y, -hz + 0.08], r, r, lk.iron);
            me.pole(t, [x, y, hz - 0.08], [x, y, hz - 0.06], r, r, lk.iron);
            me.disc_v(t, [x, y, hz - 0.03], r * 0.90, k(st, 1.15));
            me.disc_v(t, [x, y, hz - 0.028], r * 0.15, k(st, 0.7));
            // The tap.
            me.pole(t, [x, y - r * 0.55, hz - 0.03], [x, y - r * 0.55, hz + 0.04], 0.012, 0.012, [0.74, 0.58, 0.30]);
            me.pole(t, [x, y - r * 0.55, hz + 0.04], [x, y - r * 0.55 - 0.04, hz + 0.04], 0.010, 0.008, [0.74, 0.58, 0.30]);
            me.bx(t, [x - 0.01, y - r * 0.55, hz + 0.035], [x + 0.01, y - r * 0.55 + 0.04, hz + 0.045], [0.74, 0.58, 0.30]);
        };
        for (i, x) in [-0.32f32, 0.0, 0.32].iter().enumerate() {
            cask(self, t, *x, 0.24, 0.15, i as i32);
        }
        for (i, x) in [-0.16f32, 0.16].iter().enumerate() {
            cask(self, t, *x, 0.58, 0.13, 7 + i as i32);
        }
        // Drip bucket.
        self.pole(t, [0.15, 0.0, hz + 0.02], [0.15, 0.08, hz + 0.02], 0.05, 0.055, lk.oak);
    }

    /// Two shelves of bottles over the bar, mugs on hooks under them.
    pub(super) fn fur_bottles(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look, var: u32) {
        let back = -hz;
        let glass = [[0.20, 0.36, 0.22], [0.42, 0.28, 0.14], [0.55, 0.58, 0.52], [0.30, 0.20, 0.30]];
        for (si, y) in [0.86f32, 1.06].iter().enumerate() {
            self.bx(t, [-hx + 0.02, *y - 0.025, back], [hx - 0.02, *y, back + 0.12], lk.dark);
            for x in [-hx + 0.06, hx - 0.06] {
                self.bx(t, [x - 0.012, *y - 0.10, back], [x + 0.012, *y - 0.025, back + 0.03], lk.dark);
            }
            let n = 6;
            for i in 0..n {
                let x = -hx + 0.07 + (2.0 * hx - 0.14) * i as f32 / (n - 1) as f32;
                let r = r01(self.wx + i + si as i32 * 9, self.wy, 0x7821 ^ var);
                let c = glass[((r * 4.0) as usize).min(3)];
                let h = 0.09 + 0.04 * r;
                self.pole(t, [x, *y, back + 0.06], [x, *y + h, back + 0.06], 0.022, 0.022, c);
                self.pole(t, [x, *y + h, back + 0.06], [x, *y + h + 0.04, back + 0.06], 0.008, 0.008, k(c, 0.8));
            }
        }
        // Pewter mugs on hooks under the low shelf.
        for i in 0..4 {
            let x = -hx + 0.10 + (2.0 * hx - 0.20) * i as f32 / 3.0;
            self.pole(t, [x, 0.74, back + 0.05], [x, 0.80, back + 0.05], 0.025, 0.025, PEWTER);
        }
    }

    /// The great hearth: wide enough to stand in, a fire of logs on the
    /// dogs, a joint on the spit with its crank, a cauldron on a crane,
    /// pewter on the mantel.
    pub(super) fn fur_spit(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look, var: u32) {
        let brick = lk.brick;
        let top = lk.head;
        let (ow, oh) = (0.34, 0.58);
        self.coursed(t, [-hx, 0.0, -hz], [-ow, oh, hz], brick, 0);
        self.coursed(t, [ow, 0.0, -hz], [hx, oh, hz], brick, 3);
        self.coursed(t, [-hx, oh, -hz], [hx, top, hz], brick, 6);
        // A timber bressumer over the opening.
        self.bx(t, [-ow - 0.06, oh - 0.07, hz - 0.08], [ow + 0.06, oh + 0.01, hz + 0.01], lk.dark);
        self.front(t, -ow, 0.0, ow, oh - 0.07, -hz + 0.12, SOOT);
        self.face(t, [[-ow, oh, -hz + 0.12], [-ow, oh, hz], [-ow, 0.0, hz], [-ow, 0.0, -hz + 0.12]], V3::new(1.0, 0.0, 0.0), [0.10, 0.08, 0.07], true);
        self.top(t, -ow, -hz + 0.12, ow, hz, 0.012, [0.22, 0.19, 0.17]);
        self.bx(t, [-hx - 0.05, 0.0, hz], [hx + 0.05, 0.025, hz + 0.18], k(lk.stone, 0.8));
        // Mantel with pewter plates and a pair of candlesticks.
        self.bx(t, [-hx - 0.04, oh + 0.06, hz - 0.02], [hx + 0.04, oh + 0.10, hz + 0.09], lk.dark);
        for (i, x) in [-0.36f32, -0.18, 0.18, 0.36].iter().enumerate() {
            if i % 3 == 0 {
                self.pole(t, [*x, oh + 0.10, hz + 0.04], [*x, oh + 0.18, hz + 0.04], 0.02, 0.015, [0.74, 0.58, 0.30]);
            } else {
                self.disc_v(t, [*x, oh + 0.17, hz - 0.01], 0.065, PEWTER);
            }
        }
        // Logs on the fire dogs, burning.
        let lz = -hz + 0.30;
        for x in [-0.20f32, 0.20] {
            self.bx(t, [x - 0.015, 0.0, lz - 0.10], [x + 0.015, 0.14, lz + 0.12], lk.iron);
        }
        self.pole(t, [-0.24, 0.07, lz], [0.22, 0.08, lz + 0.04], 0.04, 0.035, [0.28, 0.18, 0.10]);
        self.pole(t, [-0.18, 0.10, lz + 0.06], [0.24, 0.10, lz - 0.02], 0.035, 0.032, [0.24, 0.15, 0.09]);
        let fl = 0.80 + 0.20 * (lk.wave * 1.6 + var as f32).sin();
        self.glow(t, 0.0, 0.10, lz + 0.10, 0.13, [1.0, 0.55, 0.18], 0.95);
        self.glow(t, -0.06, 0.18 + 0.03 * fl, lz + 0.11, 0.07 * fl, [1.0, 0.82, 0.40], 0.95);
        self.glow(t, 0.08, 0.16, lz + 0.11, 0.05, [1.0, 0.72, 0.30], 0.85 * fl);
        self.glow(t, 0.0, 0.16, lz + 0.14, 0.30, [1.0, 0.50, 0.18], 0.16 * fl);
        self.flame(t, 0.0, 0.22, hz + 0.08, FIRE_LIGHT, 4.5);
        // The spit across on the dogs' hooks, a joint on it, the crank.
        let sy = 0.24;
        let sz = lz + 0.16;
        self.limb(t, [-ow - 0.02, sy, sz], [ow + 0.06, sy, sz], 0.6, lk.iron);
        blob(t, self.cam, self.v(0.02, sy, sz), 0.11, 0.07, 6, h2(self.wx, self.wy, 0x7831), [0.52, 0.30, 0.16], self.occ, self.shade);
        self.glow(t, 0.04, sy + 0.03, sz + 0.06, 0.03, [0.86, 0.60, 0.36], 0.5);
        self.limb(t, [ow + 0.06, sy, sz], [ow + 0.08, sy - 0.08, sz + 0.04], 0.6, lk.iron);
        // The cauldron on its crane, off the left jamb.
        self.pole(t, [-ow + 0.02, oh - 0.10, lz - 0.02], [-0.16, oh - 0.10, lz - 0.02], 0.012, 0.012, lk.iron);
        self.limb(t, [-0.16, oh - 0.10, lz - 0.02], [-0.16, 0.34, lz - 0.02], 0.5, lk.iron);
        self.pole(t, [-0.16, 0.24, lz - 0.02], [-0.16, 0.34, lz - 0.02], 0.08, 0.09, [0.14, 0.14, 0.15]);
        self.disc(t, -0.16, 0.341, lz - 0.02, 0.07, 9, [0.46, 0.34, 0.20], 1.0);
        // A pair of bellows and the fire irons by the jambs.
        self.pole(t, [ow + 0.08, 0.0, hz + 0.06], [ow + 0.04, 0.34, hz + 0.02], 0.01, 0.01, lk.iron);
        self.bx(t, [-ow - 0.14, 0.0, hz + 0.02], [-ow - 0.04, 0.16, hz + 0.08], LEATHER);
    }

    /// A dartboard on the wall, two darts in it, a slate for the score.
    pub(super) fn fur_dartboard(&self, t: &mut Mesh, hz: f32, lk: &Look) {
        let z = -hz + 0.015;
        let (x, y) = (0.0, 0.80);
        self.disc_v(t, [x, y, z], 0.10, [0.12, 0.11, 0.10]);
        self.disc_v(t, [x, y, z + 0.002], 0.085, [0.80, 0.74, 0.58]);
        self.disc_v(t, [x, y, z + 0.004], 0.065, [0.62, 0.18, 0.16]);
        self.disc_v(t, [x, y, z + 0.006], 0.050, [0.80, 0.74, 0.58]);
        self.disc_v(t, [x, y, z + 0.008], 0.030, [0.20, 0.42, 0.24]);
        self.disc_v(t, [x, y, z + 0.010], 0.012, [0.66, 0.18, 0.16]);
        for (dx, dy) in [(0.03f32, 0.04f32), (-0.02, -0.03)] {
            self.limb(t, [x + dx, y + dy, z + 0.01], [x + dx + 0.01, y + dy + 0.01, z + 0.07], 0.5, [0.74, 0.58, 0.30]);
        }
        self.front(t, -0.08, 0.52, 0.08, 0.66, z, [0.14, 0.15, 0.16]);
        self.front(t, -0.06, 0.60, 0.04, 0.61, z + 0.002, [0.78, 0.78, 0.74]);
        let _ = lk;
    }

    /// A pike mounted on a board, a brass plate under it.
    pub(super) fn fur_trophy(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look) {
        let z = -hz + 0.012;
        self.front(t, -hx + 0.06, 0.70, hx - 0.06, 0.98, z, k(lk.dark, 1.2));
        self.front(t, -hx + 0.08, 0.72, hx - 0.08, 0.96, z + 0.002, k(lk.oak, 1.1));
        let fz = z + 0.03;
        let body = [0.36, 0.42, 0.24];
        let belly = [0.70, 0.66, 0.44];
        self.face(t, [[-0.24, 0.86, fz], [0.16, 0.89, fz], [0.20, 0.84, fz], [-0.24, 0.81, fz]], V3::new(0.0, 0.0, 1.0), body, false);
        self.face(t, [[-0.22, 0.82, fz + 0.002], [0.16, 0.85, fz + 0.002], [0.18, 0.835, fz + 0.002], [-0.22, 0.81, fz + 0.002]], V3::new(0.0, 0.0, 1.0), belly, false);
        // Spots, the snout and the tail.
        for i in 0..5 {
            let x = -0.18 + 0.07 * i as f32;
            self.front(t, x, 0.855, x + 0.015, 0.865, fz + 0.004, [0.62, 0.62, 0.40]);
        }
        self.face(t, [[0.16, 0.89, fz], [0.30, 0.86, fz], [0.29, 0.84, fz], [0.20, 0.84, fz]], V3::new(0.0, 0.0, 1.0), k(body, 1.1), false);
        self.face(t, [[-0.24, 0.86, fz], [-0.31, 0.91, fz], [-0.30, 0.78, fz], [-0.24, 0.81, fz]], V3::new(0.0, 0.0, 1.0), k(body, 0.8), false);
        self.glow(t, 0.21, 0.865, fz + 0.01, 0.008, [0.9, 0.8, 0.3], 1.0);
        self.front(t, -0.06, 0.735, 0.06, 0.765, z + 0.004, [0.74, 0.58, 0.30]);
    }

    /// The musician's corner: a low dais, a stool, a drum, a fiddle and
    /// its bow against the wall, a hat on the boards for the coins.
    pub(super) fn fur_music(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look) {
        let w = lk.oak;
        self.bx(t, [-hx + 0.01, 0.0, -hz + 0.01], [hx - 0.01, 0.06, hz - 0.01], k(w, 0.9));
        for i in 1..4 {
            let x = -hx + 2.0 * hx * i as f32 / 4.0;
            self.top(t, x - 0.004, -hz + 0.01, x + 0.004, hz - 0.01, 0.061, k(w, 0.6));
        }
        // The stool, where the fiddler sits.
        let (sx, sz) = (0.0, -0.07);
        for a in 0..3 {
            let ang = a as f32 * TAU / 3.0 + 0.5;
            let (x, z) = (sx + ang.cos() * 0.07, sz + ang.sin() * 0.07);
            self.pole(t, [x, 0.06, z], [sx + ang.cos() * 0.05, SEAT, sz + ang.sin() * 0.05], 0.016, 0.016, k(lk.pine, 0.8));
        }
        self.disc(t, sx, SEAT + 0.01, sz, 0.10, 9, lk.pine, 1.0);
        // The drum.
        self.pole(t, [0.20, 0.06, -0.18], [0.20, 0.26, -0.18], 0.09, 0.09, [0.56, 0.24, 0.18]);
        self.disc(t, 0.20, 0.262, -0.18, 0.085, 9, [0.86, 0.80, 0.66], 1.0);
        for y in [0.08f32, 0.24] {
            self.pole(t, [0.20, y, -0.18], [0.20, y + 0.015, -0.18], 0.094, 0.094, [0.74, 0.58, 0.30]);
        }
        // The fiddle against the wall and its bow.
        let fid = [0.58, 0.30, 0.14];
        self.face(t, [[-0.22, 0.10, -hz + 0.05], [-0.14, 0.10, -hz + 0.05], [-0.15, 0.30, -hz + 0.03], [-0.21, 0.30, -hz + 0.03]], V3::new(0.0, 0.2, 1.0).norm(), fid, false);
        self.limb(t, [-0.18, 0.30, -hz + 0.03], [-0.18, 0.44, -hz + 0.02], 0.6, [0.18, 0.12, 0.08]);
        self.limb(t, [-0.10, 0.08, -hz + 0.06], [-0.08, 0.46, -hz + 0.02], 0.5, [0.76, 0.70, 0.56]);
        // The hat, a few coins in it.
        self.pole(t, [0.14, 0.06, 0.18], [0.14, 0.10, 0.18], 0.07, 0.06, [0.28, 0.22, 0.18]);
        self.disc(t, 0.14, 0.062, 0.18, 0.10, 9, [0.22, 0.18, 0.14], 1.0);
        self.glow(t, 0.15, 0.10, 0.19, 0.012, [0.95, 0.78, 0.35], 1.0);
    }

    /// The cellar hatch: boards in a frame, iron straps and a ring.
    pub(super) fn fur_hatch(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look) {
        let y = 0.006;
        let (ax, az) = (hx - 0.06, hz - 0.06);
        self.top(t, -ax - 0.03, -az - 0.03, ax + 0.03, az + 0.03, y, k(lk.dark, 0.6));
        for i in 0..5 {
            let x0 = -ax + 2.0 * ax * i as f32 / 5.0;
            let x1 = x0 + 2.0 * ax / 5.0;
            let c = jit(lk.oak, self.wx + i, self.wy, 0x7841, 0.08);
            self.top(t, x0 + 0.006, -az, x1 - 0.006, az, y + 0.001, c);
        }
        for z in [-az + 0.06, az - 0.06] {
            self.top(t, -ax, z - 0.015, ax, z + 0.015, y + 0.002, lk.iron);
        }
        self.disc(t, 0.0, y + 0.004, 0.0, 0.04, 8, lk.iron, 1.0);
        self.disc(t, 0.0, y + 0.005, 0.0, 0.028, 8, k(lk.oak, 0.8), 1.0);
    }

    /// Pewter mugs and a jug, on a table or the bar.
    pub(super) fn fur_mugs(&self, t: &mut Mesh, lk: &Look, var: u32) {
        let n = 2 + (var % 2) as i32;
        for i in 0..n {
            let a = i as f32 * 2.1 + (var % 7) as f32;
            let (x, z) = (a.cos() * 0.07, a.sin() * 0.06);
            let c = if i == 2 { lk.crock } else { PEWTER };
            self.pole(t, [x, 0.0, z], [x, 0.07, z], 0.026, 0.026, c);
            self.disc(t, x, 0.071, z, 0.022, 7, if i == 2 { k(c, 0.6) } else { [0.80, 0.62, 0.30] }, 1.0);
        }
    }

    // ---- mill -----------------------------------------------------------

    /// The stones: the hurst frame, the tun round the stones, the horse
    /// and the hopper of grain over it, the shoe, the spout down to a
    /// sack; the stone spindle up to its nut, which the spur wheel
    /// drives, turning.
    pub(super) fn fur_millstones(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look, var: u32) {
        let w = lk.oak;
        // The hurst: a heavy frame the stones sit on.
        self.bx(t, [-hx + 0.02, 0.0, -hz + 0.02], [hx - 0.02, 0.24, hz - 0.02], k(w, 0.72));
        for x in [-hx + 0.02, hx - 0.06] {
            self.bx(t, [x, 0.0, hz - 0.03], [x + 0.04, 0.24, hz - 0.015], k(w, 0.55));
        }
        // The tun, staves and hoops.
        let r = 0.38;
        let tun = jit(lk.oak, self.wx, self.wy, 0x7851, 0.06);
        self.pole(t, [0.0, 0.24, 0.0], [0.0, 0.48, 0.0], r, r, tun);
        self.pole(t, [0.0, 0.30, 0.0], [0.0, 0.32, 0.0], r + 0.005, r + 0.005, lk.iron);
        self.pole(t, [0.0, 0.43, 0.0], [0.0, 0.45, 0.0], r + 0.005, r + 0.005, lk.iron);
        self.disc(t, 0.0, 0.481, 0.0, r - 0.01, 12, k(tun, 1.15), 1.0);
        // Meal on the lid.
        self.disc(t, 0.0, 0.483, 0.0, 0.10, 9, MEAL, 0.8);
        // The horse and the hopper on it: a square funnel of boards.
        for (x, z) in [(-0.24f32, -0.24f32), (0.24, -0.24), (-0.24, 0.24), (0.24, 0.24)] {
            self.limb(t, [x, 0.48, z], [x * 0.6, 0.78, z * 0.6], 0.8, k(w, 0.85));
        }
        let (h0, h1, y0, y1) = (0.06, 0.24, 0.74, 0.98);
        let hop = k(lk.pine, 0.9);
        let side = |me: &Self, t: &mut Mesh, a: [f32; 2], b: [f32; 2], n: V3| {
            me.face(t, [[a[0] * h1, y1, a[1] * h1], [b[0] * h1, y1, b[1] * h1], [b[0] * h0, y0, b[1] * h0], [a[0] * h0, y0, a[1] * h0]], n, hop, true);
        };
        side(self, t, [-1.0, 1.0], [1.0, 1.0], V3::new(0.0, 0.3, 1.0).norm());
        side(self, t, [1.0, 1.0], [1.0, -1.0], V3::new(1.0, 0.3, 0.0).norm());
        side(self, t, [1.0, -1.0], [-1.0, -1.0], V3::new(0.0, 0.3, -1.0).norm());
        side(self, t, [-1.0, -1.0], [-1.0, 1.0], V3::new(-1.0, 0.3, 0.0).norm());
        self.top(t, -h1 + 0.02, -h1 + 0.02, h1 - 0.02, h1 - 0.02, y1 - 0.03, [0.78, 0.64, 0.36]);
        // The shoe from the hopper to the eye, and the damsel.
        self.limb(t, [0.0, y0, 0.0], [0.10, 0.52, 0.08], 1.0, hop);
        let spin = lk.wave * 1.7 + (var % 31) as f32;
        let sp = [0.0, 0.48, 0.0];
        self.pole(t, sp, [0.0, 1.46, 0.0], 0.025, 0.025, lk.iron);
        // The stone nut, a lantern pinion of staves between two discs.
        let ny = 1.30;
        let nr = 0.17;
        let ring = |me: &Self, t: &mut Mesh, y: f32, c: [f32; 3]| {
            for i in 0..10 {
                let a0 = i as f32 * TAU / 10.0;
                let a1 = (i + 1) as f32 * TAU / 10.0;
                me.pole(t, [a0.cos() * nr, y, a0.sin() * nr], [a1.cos() * nr, y, a1.sin() * nr], 0.02, 0.02, c);
            }
        };
        ring(self, t, ny - 0.02, k(w, 0.7));
        ring(self, t, ny + 0.12, k(w, 0.7));
        for i in 0..8 {
            let a = spin + i as f32 * TAU / 8.0;
            let (x, z) = (a.cos() * (nr - 0.01), a.sin() * (nr - 0.01));
            self.pole(t, [x, ny - 0.02, z], [x, ny + 0.12, z], 0.014, 0.014, k(w, 1.2));
        }
        // The meal spout to a sack on the front.
        self.pole(t, [0.06, 0.30, r - 0.02], [0.12, 0.20, hz - 0.04], 0.04, 0.035, k(w, 0.8));
        blob(t, self.cam, self.v(0.14, 0.12, hz - 0.06), 0.09, 0.12, 6, h2(self.wx, self.wy, 0x7852), MEAL, self.occ, self.shade);
        // Flour on everything.
        self.top(t, -hx + 0.04, hz - 0.12, hx - 0.04, hz - 0.03, 0.241, k(MEAL, 0.92));
    }

    /// The main shaft up the middle of the floor and the great spur
    /// wheel on it overhead, cogs round its rim, turning. Bits 8.. of
    /// `var` are the wheel's radius in hundredths of a tile.
    pub(super) fn fur_shaft(&self, t: &mut Mesh, lk: &Look, var: u32) {
        let w = lk.oak;
        let top = lk.head;
        let spin = -(lk.wave * 1.7 + (var % 31) as f32) * 0.3;
        // An eight-sided oak shaft with iron bands.
        self.pole(t, [0.0, 0.0, 0.0], [0.0, top, 0.0], 0.10, 0.10, k(w, 0.85));
        for i in 0..4 {
            let a = spin + i as f32 * TAU / 4.0;
            let (x, z) = (a.cos() * 0.098, a.sin() * 0.098);
            self.limb(t, [x, 0.05, z], [x, top - 0.02, z], 0.5, k(w, 0.65));
        }
        for y in [0.20f32, 0.95, 1.55] {
            self.pole(t, [0.0, y, 0.0], [0.0, y + 0.03, 0.0], 0.105, 0.105, lk.iron);
        }
        // The footstep bearing.
        self.bx(t, [-0.15, 0.0, -0.15], [0.15, 0.06, 0.15], k(lk.stone, 0.7));
        // The great spur wheel.
        let rr = ((var >> 8) & 0xFF) as f32 / 100.0;
        let rr = if rr < 0.2 { 0.70 } else { rr };
        let y = 1.32;
        let n = 20;
        let pt = |a: f32, r: f32, y: f32| [a.cos() * r, y, a.sin() * r];
        for i in 0..n {
            let a0 = spin + i as f32 * TAU / n as f32;
            let a1 = spin + (i + 1) as f32 * TAU / n as f32;
            self.pole(t, pt(a0, rr - 0.05, y), pt(a1, rr - 0.05, y), 0.05, 0.05, k(w, 0.62));
        }
        // Arms: two pairs crossing the shaft.
        for i in 0..4 {
            let a = spin + i as f32 * TAU / 4.0;
            self.pole(t, pt(a, 0.10, y), pt(a, rr - 0.06, y), 0.04, 0.035, k(w, 0.55));
        }
        // Cogs standing up off the rim.
        let cogs = 36;
        for i in 0..cogs {
            let a = spin + i as f32 * TAU / cogs as f32;
            let p = pt(a, rr - 0.02, y + 0.04);
            self.pole(t, p, [p[0], y + 0.12, p[2]], 0.018, 0.015, k(w, 1.25));
        }
    }

    /// The sack trap: an opening in the floor, its two flaps propped
    /// open, the hoist rope coming down through it with a sack on the
    /// chain.
    pub(super) fn fur_sack_hoist(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look, var: u32) {
        let (a, b) = (hx - 0.10, hz - 0.10);
        self.top(t, -a - 0.03, -b - 0.03, a + 0.03, b + 0.03, 0.006, k(lk.dark, 0.8));
        self.top(t, -a, -b, a, b, 0.007, [0.03, 0.03, 0.03]);
        // The flaps, hinged on the two sides and leaning open.
        let fl = k(lk.oak, 1.0);
        let (ox, oy) = (0.09, 0.09);
        self.face(t, [[-a, 0.01, -b], [-a, 0.01, b], [-a - ox, oy, b], [-a - ox, oy, -b]], V3::new(0.6, 0.8, 0.0).norm(), fl, false);
        self.face(t, [[a, 0.01, -b], [a, 0.01, b], [a + ox, oy, b], [a + ox, oy, -b]], V3::new(-0.6, 0.8, 0.0).norm(), k(fl, 0.9), false);
        for sx in [-1.0f32, 1.0] {
            self.limb(t, [sx * (a + ox * 0.5), oy * 0.5 + 0.005, -b * 0.6], [sx * (a + ox * 0.5), oy * 0.5 + 0.005, b * 0.6], 0.5, lk.iron);
        }
        // A rail round it, so nobody steps in.
        for (x, z) in [(-hx + 0.04, -hz + 0.04), (hx - 0.04, -hz + 0.04), (-hx + 0.04, hz - 0.04), (hx - 0.04, hz - 0.04)] {
            self.pole(t, [x, 0.0, z], [x, 0.46, z], 0.015, 0.015, lk.dark);
        }
        self.limb(t, [-hx + 0.04, 0.44, hz - 0.04], [hx - 0.04, 0.44, hz - 0.04], 0.6, lk.dark);
        self.limb(t, [-hx + 0.04, 0.44, -hz + 0.04], [-hx + 0.04, 0.44, hz - 0.04], 0.6, lk.dark);
        self.limb(t, [hx - 0.04, 0.44, -hz + 0.04], [hx - 0.04, 0.44, hz - 0.04], 0.6, lk.dark);
        // The rope from above, swaying, a sack on the chain.
        let sw = 0.02 * (lk.wave * 0.9 + var as f32).sin();
        let sy = 0.62;
        self.limb(t, [0.0, lk.head, 0.0], [sw, sy + 0.16, 0.0], 0.8, [0.66, 0.56, 0.38]);
        self.limb(t, [sw, sy + 0.16, 0.0], [sw, sy + 0.10, 0.0], 0.6, lk.iron);
        blob(t, self.cam, self.v(sw, sy, 0.0), 0.10, 0.12, 6, h2(self.wx, self.wy, 0x7861), [0.62, 0.52, 0.36], self.occ, self.shade);
    }

    /// A ladder up the wall to the stone floor, through its trap.
    pub(super) fn fur_mill_ladder(&self, t: &mut Mesh, hz: f32, lk: &Look) {
        let top = lk.head;
        let w = lk.pine;
        let (zb, zt) = (hz - 0.06, -hz + 0.02);
        for x in [-0.13f32, 0.13] {
            self.pole(t, [x, 0.0, zb], [x, top + 0.05, zt], 0.022, 0.022, k(w, 0.9));
        }
        let n = 9;
        for i in 1..n {
            let f = i as f32 / n as f32;
            let (y, z) = (top * f, zb + (zt - zb) * f);
            self.limb(t, [-0.13, y, z], [0.13, y, z], 0.8, k(w, 1.1));
        }
    }

    /// Beam scales on a post, weights stacked on the base, a sack on
    /// the hook.
    pub(super) fn fur_scales(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look) {
        let w = lk.dark;
        self.bx(t, [-hx + 0.04, 0.0, -hz + 0.02], [hx - 0.04, 0.06, hz - 0.02], k(w, 0.9));
        self.pole(t, [-0.10, 0.06, 0.0], [-0.10, 0.78, 0.0], 0.025, 0.022, w);
        // The beam, the pan on one end, the poise on the other.
        self.limb(t, [-0.30, 0.76, 0.0], [0.18, 0.76, 0.0], 0.9, lk.iron);
        self.bx(t, [-0.13, 0.73, -0.02], [-0.07, 0.80, 0.02], lk.iron);
        self.limb(t, [0.16, 0.76, 0.0], [0.16, 0.44, 0.0], 0.5, lk.iron);
        self.disc(t, 0.16, 0.42, 0.0, 0.11, 10, [0.74, 0.58, 0.30], 1.0);
        blob(t, self.cam, self.v(0.16, 0.50, 0.0), 0.08, 0.07, 6, h2(self.wx, self.wy, 0x7871), MEAL, self.occ, self.shade);
        self.limb(t, [-0.28, 0.76, 0.0], [-0.28, 0.62, 0.0], 0.5, lk.iron);
        self.bx(t, [-0.31, 0.56, -0.03], [-0.25, 0.62, 0.03], [0.20, 0.20, 0.22]);
        // Weights by size on the base.
        for (i, s) in [0.05f32, 0.04, 0.03].iter().enumerate() {
            let x = 0.06 + 0.10 * i as f32;
            self.bx(t, [x - s, 0.06, 0.06 - s], [x + s, 0.06 + s * 1.4, 0.06 + s], [0.22, 0.22, 0.24]);
        }
    }

    /// The bolter: a box on a trestle, a sieve leaning on it.
    pub(super) fn fur_sieve(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look) {
        let w = lk.pine;
        self.legs(t, hx - 0.05, hz - 0.03, 0.30, 0.02, k(w, 0.8));
        self.bx(t, [-hx + 0.03, 0.30, -hz + 0.02], [hx - 0.03, 0.48, hz - 0.02], k(w, 0.95));
        self.top(t, -hx + 0.06, -hz + 0.05, hx - 0.06, hz - 0.05, 0.481, MEAL);
        // A riddle leaning on the front.
        self.disc_v(t, [0.16, 0.30, hz + 0.02], 0.13, k(w, 1.1));
        self.disc_v(t, [0.16, 0.30, hz + 0.022], 0.11, [0.70, 0.66, 0.56]);
        // Flour sifted to the floor under it.
        t.quad_blend([self.p(-hx, 0.005, -hz), self.p(hx, 0.005, -hz), self.p(hx + 0.05, 0.005, hz + 0.08), self.p(-hx - 0.05, 0.005, hz + 0.08)], MEAL, 0.35);
    }

    /// The miller's desk: a sloped top, the ledger open on it, ink and a
    /// quill, a tally stick.
    pub(super) fn fur_mill_desk(&self, t: &mut Mesh, hx: f32, hz: f32, lk: &Look) {
        let w = lk.oak;
        let y = TABLE_TOP;
        self.legs(t, hx - 0.03, hz - 0.02, y - 0.04, 0.022, k(w, 0.8));
        self.bx(t, [-hx + 0.01, y - 0.05, -hz], [hx - 0.01, y, hz], w);
        self.bx(t, [-hx + 0.01, y, -hz], [hx - 0.01, y + 0.05, -hz + 0.06], k(w, 0.9));
        // The ledger: two pages, ruled.
        let (lx0, lx1, lz0, lz1) = (-0.20, 0.12, -0.08, 0.10);
        self.top(t, lx0 - 0.01, lz0 - 0.01, lx1 + 0.01, lz1 + 0.01, y + 0.003, [0.36, 0.20, 0.14]);
        self.top(t, lx0, lz0, -0.045, lz1, y + 0.006, [0.88, 0.84, 0.72]);
        self.top(t, -0.035, lz0, lx1, lz1, y + 0.006, [0.86, 0.82, 0.70]);
        for i in 0..4 {
            let z = lz0 + 0.03 + 0.04 * i as f32;
            self.top(t, lx0 + 0.02, z, -0.06, z + 0.006, y + 0.007, [0.30, 0.28, 0.30]);
        }
        self.pole(t, [0.20, y, -0.06], [0.20, y + 0.04, -0.06], 0.02, 0.02, [0.12, 0.12, 0.14]);
        self.limb(t, [0.20, y + 0.04, -0.06], [0.26, y + 0.14, -0.10], 0.5, [0.90, 0.88, 0.84]);
    }

    /// Flour sacks, filled and tied, stood together.
    pub(super) fn fur_flour(&self, t: &mut Mesh, lk: &Look) {
        for (i, (x, z, s)) in [(-0.16f32, 0.0f32, 1.0f32), (0.16, 0.01, 0.95), (0.0, -0.02, 0.85)].iter().enumerate() {
            let c = jit(MEAL, self.wx + i as i32, self.wy, 0x7881, 0.04);
            let y = if i == 2 { 0.30 } else { 0.15 };
            blob(t, self.cam, self.v(*x, y, *z), 0.13 * s, 0.15 * s, 6, h2(self.wx + i as i32, self.wy, 0x7882), c, self.occ, self.shade);
            self.pole(t, [*x, y + 0.13 * s, *z], [*x, y + 0.19 * s, *z], 0.03, 0.05, k(c, 0.9));
            self.limb(t, [*x - 0.03, y + 0.14 * s, *z + 0.02], [*x + 0.03, y + 0.14 * s, *z + 0.02], 0.5, [0.52, 0.40, 0.26]);
        }
        let _ = lk;
    }

    /// Flour fallen and trodden on the boards.
    pub(super) fn fur_dust(&self, t: &mut Mesh, hx: f32, hz: f32, var: u32) {
        for i in 0..9 {
            let (u, v) = (r01(self.wx + i, self.wy, 0x7891 ^ var), r01(self.wx, self.wy + i, 0x7892 ^ var));
            let (x, z) = (-hx + 2.0 * hx * u, -hz + 2.0 * hz * v);
            let r = 0.06 + 0.12 * r01(i, self.wx, 0x7893);
            t.quad_blend([self.p(x - r, 0.0055, z - r * 0.6), self.p(x + r, 0.0055, z - r * 0.7), self.p(x + r * 0.8, 0.0055, z + r * 0.6), self.p(x - r * 0.9, 0.0055, z + r * 0.7)], MEAL, 0.22);
        }
    }
}
