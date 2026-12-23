//! The way into the mines from above, and the way out from below.
//!
//! Above: a working mine yard round the adit. The generator reserves a
//! 7x5 block round the anchor (`world::mine_entrance_tile_at`): the
//! anchor and a 3x2 frame, a halo of raised `Rock` round that, and the
//! approach lane south of the anchor left open. The yard is laid out on
//! that block, in model space (anchor middle at the origin, +z south):
//!
//! - rows z < -1.5: the hill the drift is cut into, with a small
//!   headframe over an air shaft on its crown;
//! - z -0.5..0.5: the portal on the anchor, cribbing either side;
//! - west halo: a lean-to with the miners' bits, a lantern on a post;
//! - east halo: the spoil heap, with a tip line curving off the main
//!   line up on to it and a cart parked at its end.
//!
//! Nothing stands on the anchor itself or in the lane south of it: the
//! player has to walk in. Rails are flat and do not count.
//!
//! Below: the exit cell is a timbered ladderway going up into a shaft of
//! daylight.

use super::super::{jit, Light, Mesh, Site, V3, TAU};

const TIMBER: [f32; 3] = [0.40, 0.28, 0.17];
const IRON: [f32; 3] = [0.30, 0.29, 0.30];
const LAMP: [f32; 3] = [1.25, 0.80, 0.36];

/// The halo cells the yard builds over instead of the generator's
/// boulders, as offsets from the anchor: the shoulders either side of
/// the portal and the corners south of them.
pub(in crate::iso) fn yard_cell(dx: i32, dy: i32) -> bool {
    (2..=3).contains(&dx.abs()) && (-1..=1).contains(&dy)
}

impl<SH, G> Site<'_, SH, G>
where
    SH: Fn(V3, [f32; 3], f32) -> [f32; 3],
    G: Fn(f32, f32) -> f32,
{
    /// A plank or a beam between two model points, square-ish.
    fn timber(&self, t: &mut Mesh, a: [f32; 3], b: [f32; 3], r: f32, col: [f32; 3]) {
        self.pole(t, a, b, r, r, col);
    }

    /// The mine yard: see the top of this file.
    pub(in crate::iso) fn adit_yard(&self, t: &mut Mesh, sh: &mut Mesh, gl: &mut Mesh) {
        self.hill(t, sh);
        self.adit_portal(t, sh, gl);
        self.track(t, sh);
        self.spoil(t, sh);
        self.lean_to(t, sh);
        self.headframe(t, sh);
        self.post_lamp(t, sh);
    }

    /// The bank the drift is driven into: overlapping rock masses with
    /// turf on their crowns, high enough behind the mouth to hide the
    /// view down the drift.
    fn hill(&self, t: &mut Mesh, sh: &mut Mesh) {
        let rock = [0.36, 0.33, 0.30];
        let masses: [(f32, f32, f32, f32); 13] = [
            (0.0, -1.55, 1.30, 2.30),
            (-1.15, -1.05, 0.80, 1.70),
            (1.15, -1.05, 0.80, 1.75),
            (-2.10, -1.55, 1.00, 1.55),
            (2.15, -1.60, 1.00, 1.60),
            (-0.95, -2.55, 1.10, 2.45),
            (1.05, -2.65, 1.10, 2.25),
            (0.05, -3.05, 1.10, 2.60),
            (-2.70, -2.65, 0.95, 1.65),
            (2.80, -2.55, 0.95, 1.50),
            (-3.10, -1.15, 0.55, 0.95),
            (3.15, -1.05, 0.55, 0.85),
            (-1.85, -3.25, 0.85, 1.90),
        ];
        for (k, &(x, z, r, h)) in masses.iter().enumerate() {
            let k = k as u32;
            let rr = r * (0.9 + 0.2 * self.r(0x10 ^ k));
            let hh = h * (0.9 + 0.2 * self.r(0x11 ^ k));
            self.stone(t, x, z, rr, hh, 0.40, jit(rock, self.wx + k as i32, self.wy, 0xD301, 0.10), 0x5301 ^ k);
            // Turf on the crown, and a tuft or two of scrub.
            let gy = self.g(x, z) + hh * 0.92;
            let turf = jit([0.25, 0.36, 0.17], self.wx + k as i32, self.wy, 0xD304, 0.12);
            if k < 8 {
                self.disc(t, x, gy, z, rr * 0.38, 8, turf, 1.0);
            }
            if self.r(0x12 ^ k) < 0.6 {
                let (bx, bz) = (x + (self.r(0x13 ^ k) - 0.5) * rr * 0.6, z + (self.r(0x14 ^ k) - 0.5) * rr * 0.4);
                super::super::boulder(
                    t,
                    self.cam,
                    self.v(bx, gy - 0.02, bz),
                    0.22,
                    0.30,
                    0.2,
                    5,
                    super::super::h2(self.wx, self.wy, 0x5320 ^ k),
                    jit([0.20, 0.30, 0.14], self.wx + k as i32, self.wy, 0xD305, 0.15),
                    self.occ,
                    self.shade,
                );
            }
        }
        self.lozenge(sh, 0.0, -1.8, 2.4, 1.6, 1.6, 0.9);
        self.lozenge(sh, -2.2, -1.8, 1.0, 1.2, 0.9, 0.8);
        self.lozenge(sh, 2.2, -1.8, 1.0, 1.2, 0.9, 0.8);
    }

    /// The portal: a three-piece set with knee braces, cribbing holding
    /// the bank back either side, a nameboard and the drift receding
    /// into the dark behind, with a lamp burning a way in.
    fn adit_portal(&self, t: &mut Mesh, sh: &mut Mesh, gl: &mut Mesh) {
        let hw = 0.46;
        let top = 1.42;
        self.mouth(t, hw, 0.0, top, 0.02, 1.25, [0.30, 0.26, 0.22]);
        // Sets further in, each darker: the drift has length.
        for (k, z, f) in [(0u32, -0.40f32, 0.55f32), (1, -0.80, 0.32)] {
            let c = [TIMBER[0] * f, TIMBER[1] * f, TIMBER[2] * f];
            for sx in [-1.0f32, 1.0] {
                self.bx(t, [sx * (hw - 0.02), 0.0, z - 0.06], [sx * (hw - 0.11), top - 0.05, z + 0.04], c);
            }
            self.bx(t, [-hw, top - 0.15, z - 0.06], [hw, top - 0.04, z + 0.04], c);
            let _ = k;
        }
        // A lamp hung in the drift, which is what says it goes on.
        let flick = 0.85 + 0.15 * (self.wave * 1.3 + self.r(0x15) * TAU).sin();
        self.glow(t, 0.12, 1.05, -0.58, 0.05, [1.0, 0.82, 0.48], 1.0);
        self.glow(gl, 0.12, 1.05, -0.58, 0.16, [1.0, 0.66, 0.28], 0.35 * flick);
        self.disc(gl, 0.12, 0.03, -0.55, 0.38, 10, [0.85, 0.55, 0.25], 0.18 * flick);
        self.flame(t, 0.12, 1.05, -0.40, LAMP, 2.4);

        // The front set: posts battered in a touch, cap proud of both.
        for sx in [-1.0f32, 1.0] {
            let c = jit(TIMBER, self.wx + sx as i32, self.wy, 0xD310, 0.06);
            self.bx(t, [sx * hw, 0.0, -0.04], [sx * (hw + 0.17), top, 0.16], c);
            // Knee brace into the cap.
            self.timber(t, [sx * (hw - 0.01), top - 0.42, 0.10], [sx * (hw - 0.26), top - 0.02, 0.10], 0.035, c);
            // Sill log at the foot.
            self.timber(t, [sx * (hw + 0.08), 0.03, 0.20], [sx * (hw + 0.08), 0.03, -0.05], 0.04, [c[0] * 0.8, c[1] * 0.8, c[2] * 0.8]);
        }
        self.bx(t, [-hw - 0.32, top, -0.06], [hw + 0.32, top + 0.20, 0.20], TIMBER);
        // Lagging over the cap: short planks holding the brow back.
        for k in 0..4 {
            let y = top + 0.20 + 0.10 * k as f32;
            let w = hw + 0.20 - 0.07 * k as f32;
            let c = jit(TIMBER, self.wx + k, self.wy, 0xD302, 0.16);
            self.bx(t, [-w, y, -0.10 - 0.05 * k as f32], [w, y + 0.09, 0.08 - 0.05 * k as f32], c);
        }
        // Nameboard on the cap, with a few pale strokes for lettering.
        let board = [0.22, 0.15, 0.10];
        self.bx(t, [-0.34, top + 0.03, 0.20], [0.34, top + 0.17, 0.23], board);
        for k in 0..6 {
            let x = -0.27 + 0.108 * k as f32;
            let tall = 0.07 + 0.03 * self.r(0x20 ^ k as u32);
            self.bx(t, [x, top + 0.06, 0.23], [x + 0.05, top + 0.06 + tall, 0.24], [0.78, 0.70, 0.52]);
        }
        // Crossed picks over the board.
        for sx in [-1.0f32, 1.0] {
            self.timber(t, [sx * 0.20, top + 0.30, 0.25], [-sx * 0.16, top + 0.62, 0.25], 0.018, [0.45, 0.32, 0.20]);
            self.timber(t, [-sx * 0.23, top + 0.57, 0.25], [-sx * 0.07, top + 0.68, 0.25], 0.022, IRON);
        }
        // Cribbing: horizontal logs stacked against the bank either side.
        for sx in [-1.0f32, 1.0] {
            for k in 0..7 {
                let y = 0.06 + 0.15 * k as f32;
                let x0 = hw + 0.17;
                let x1 = 1.25 - 0.08 * k as f32 + 0.05 * self.r(0x30 ^ k as u32);
                let c = jit(TIMBER, self.wx + k as i32, self.wy + sx as i32, 0xD311, 0.14);
                self.timber(t, [sx * x0, y, 0.02], [sx * x1, y, 0.02], 0.07, c);
            }
        }
        self.slab_shadow(sh, -hw - 0.32, -0.1, hw + 0.32, 0.22, 1.9);
    }

    /// Rails out of the drift and a tip line curving east on to the
    /// spoil heap, with a cart parked at its head.
    fn track(&self, t: &mut Mesh, sh: &mut Mesh) {
        // Main line, straight out of the drift and down the lane.
        self.line(t, &[(0.0, -1.05), (0.0, 0.0), (0.0, 1.45)]);
        // Tip line: off the main line at a gentle bend, then up the heap.
        let tip = [(0.0, 0.35), (0.35, 0.95), (1.0, 1.15), (1.7, 1.05), (2.35, 0.70), (2.75, 0.40)];
        self.line(t, &tip);
        // Buffer stop at the head of the tip.
        let (bx, bz) = (2.95, 0.25);
        let gy = self.g(bx, bz);
        for s in [-1.0f32, 1.0] {
            let (px, pz) = (bx + s * 0.16 * 0.6, bz + s * 0.16 * 0.8);
            self.timber(t, [px, gy, pz], [px, gy + 0.30, pz], 0.04, TIMBER);
        }
        self.timber(t, [bx - 0.18, gy + 0.26, bz - 0.20], [bx + 0.18, gy + 0.26, bz + 0.20], 0.05, [0.55, 0.20, 0.12]);

        // The cart, on the tip line short of the stop, heaped with ore.
        let (cx, cz) = (1.75, 1.03);
        let cy = self.g(cx, cz) + 0.13;
        let rust = [0.58, 0.31, 0.17];
        self.bx(t, [cx - 0.30, cy, cz - 0.22], [cx + 0.30, cy + 0.36, cz + 0.22], rust);
        // Bands round the body.
        for s in [-0.18f32, 0.18] {
            self.bx(t, [cx + s - 0.02, cy - 0.005, cz - 0.225], [cx + s + 0.02, cy + 0.365, cz + 0.225], [0.32, 0.20, 0.14]);
        }
        for k in 0..5 {
            let a = k as f32 / 5.0 * TAU;
            let (ox, oz) = (a.cos() * 0.13, a.sin() * 0.08);
            self.stone(t, cx + ox, cz + oz, 0.11, 0.0, 0.6, jit([0.46, 0.44, 0.46], self.wx + k, self.wy, 0xD320, 0.1), 0x5330 ^ k as u32);
        }
        self.disc(t, cx, cy + 0.38, cz, 0.20, 7, [0.50, 0.48, 0.50], 1.0);
        for sx in [-1.0f32, 1.0] {
            for sz in [-1.0f32, 1.0] {
                self.pole(t, [cx + sx * 0.20, cy - 0.02, cz + sz * 0.20], [cx + sx * 0.20, cy - 0.02, cz + sz * 0.27], 0.085, 0.085, IRON);
            }
        }
        self.lozenge(sh, cx, cz, 0.34, 0.42, 0.30, 0.9);
    }

    /// Two rails on sleepers along a plan polyline, following the ground.
    fn line(&self, t: &mut Mesh, pts: &[(f32, f32)]) {
        let gauge = 0.15;
        let mut carry = 0.0f32;
        for w in pts.windows(2) {
            let ((x0, z0), (x1, z1)) = (w[0], w[1]);
            let (dx, dz) = (x1 - x0, z1 - z0);
            let len = (dx * dx + dz * dz).sqrt().max(1e-4);
            let (ux, uz) = (dx / len, dz / len);
            let (nx, nz) = (-uz, ux);
            // Sleepers every 0.3, carried across segment joins.
            let mut s = carry;
            while s < len {
                let (x, z) = (x0 + ux * s, z0 + uz * s);
                let gy = self.g(x, z) + 0.02;
                let c = jit([0.30, 0.22, 0.15], (x * 10.0) as i32, (z * 10.0) as i32, 0xD303, 0.14);
                self.timber(t, [x - nx * 0.27, gy, z - nz * 0.27], [x + nx * 0.27, gy, z + nz * 0.27], 0.035, c);
                s += 0.30;
            }
            carry = s - len;
            // Rails, in short pieces so they follow the ground.
            let n = (len / 0.25).ceil() as i32;
            for side in [-1.0f32, 1.0] {
                for k in 0..n {
                    let (a, b) = (k as f32 / n as f32 * len, (k + 1) as f32 / n as f32 * len);
                    let p = |s: f32| {
                        let (x, z) = (x0 + ux * s + nx * gauge * side, z0 + uz * s + nz * gauge * side);
                        [x, self.g(x, z) + 0.075, z]
                    };
                    self.timber(t, p(a), p(b), 0.022, [0.46, 0.43, 0.42]);
                }
            }
        }
    }

    /// The spoil heap on the east shoulder: grey waste rock in a cone,
    /// coarse at the toe where tipped stones roll furthest.
    fn spoil(&self, t: &mut Mesh, sh: &mut Mesh) {
        // Paler and warmer than the hill: broken rock fresh from the
        // drift, not weathered bank, so the heap reads as made.
        let waste = [0.52, 0.46, 0.39];
        let (hx, hz) = (2.55, 0.35);
        self.stone(t, hx, hz - 0.15, 0.95, 0.75, 0.10, jit(waste, self.wx, self.wy, 0xD330, 0.05), 0x5340);
        self.stone(t, hx + 0.1, hz - 0.25, 0.55, 1.05, 0.15, jit(waste, self.wx + 1, self.wy, 0xD330, 0.05), 0x5341);
        for k in 0..18u32 {
            let a = self.r(0x40 ^ k) * TAU;
            let rr = 0.45 + 0.70 * self.r(0x41 ^ k);
            let (x, z) = (hx + a.cos() * rr, hz + a.sin() * rr * 0.9);
            // Stay out of the lane.
            if x < 1.55 && z > 0.4 {
                continue;
            }
            let sz = 0.06 + 0.09 * rr;
            let c = jit(if k % 3 == 0 { [0.55, 0.41, 0.28] } else { waste }, self.wx + k as i32, self.wy, 0xD331, 0.12);
            self.stone(t, x, z, sz, sz * 0.9, 0.7, c, 0x5350 ^ k);
        }
        self.lozenge(sh, hx, hz, 0.9, 0.6, 0.8, 0.8);
    }

    /// A lean-to against the west shoulder: plank back and side, a roof
    /// pitched down toward the yard, a bench and the gear of the trade.
    fn lean_to(&self, t: &mut Mesh, sh: &mut Mesh) {
        let (x0, x1, z0, z1) = (-3.35, -1.75, -1.15, 0.75);
        let base = self.g(-2.55, -0.2);
        let (hb, hf) = (base + 1.65, base + 1.15);
        let plank = [0.44, 0.33, 0.21];
        // Corner posts.
        for (x, z, h) in [(x1, z1, hf), (x0, z1, hf), (x1, z0, hb), (x0, z0, hb)] {
            let g = self.g(x, z);
            self.bx(t, [x - 0.05, g, z - 0.05], [x + 0.05, h, z + 0.05], TIMBER);
        }
        // Back wall, planks running across.
        for k in 0..7 {
            let y = base + 0.22 * k as f32;
            let c = jit(plank, self.wx + k, self.wy, 0xD340, 0.12);
            self.bx(t, [x0, y, z0 - 0.04], [x1, y + 0.20, z0 + 0.02], c);
        }
        // West wall, upright boards.
        for k in 0..8 {
            let z = z0 + (z1 - z0) * k as f32 / 8.0;
            let h = hb + (hf - hb) * (k as f32 + 0.5) / 8.0 - 0.05;
            let c = jit(plank, self.wx, self.wy + k, 0xD341, 0.12);
            self.bx(t, [x0 - 0.03, self.g(x0, z), z + 0.01], [x0 + 0.03, h, z + (z1 - z0) / 8.0 - 0.01], c);
        }
        // Roof: boards pitched south, overhanging the front.
        let (ox, oz) = (0.18, 0.28);
        let n = 7;
        for k in 0..n {
            let (a, b) = (x0 - ox + (x1 - x0 + 2.0 * ox) * k as f32 / n as f32, x0 - ox + (x1 - x0 + 2.0 * ox) * (k + 1) as f32 / n as f32 - 0.02);
            let (ya, yb) = (hb + 0.06, hf + 0.06 - oz * (hb - hf) / (z1 - z0));
            let up = V3::new(0.0, z1 - z0 + oz, hb - hf + oz * (hb - hf) / (z1 - z0)).norm();
            let c = jit([0.35, 0.27, 0.19], self.wx + k, self.wy, 0xD342, 0.14);
            self.face(t, [[a, ya, z0 - 0.1], [b, ya, z0 - 0.1], [b, yb, z1 + oz], [a, yb, z1 + oz]], up, c, false);
            // Board ends, seen from the front.
            self.face(t, [[a, yb, z1 + oz], [b, yb, z1 + oz], [b, yb - 0.04, z1 + oz], [a, yb - 0.04, z1 + oz]], V3::new(0.0, 0.0, 1.0), [c[0] * 0.8, c[1] * 0.8, c[2] * 0.8], false);
        }
        // Bench along the back, a crate, a barrel, and tools leaning.
        let by = self.g(-2.55, -0.85);
        self.bx(t, [x0 + 0.1, by + 0.38, z0 + 0.05], [x1 - 0.25, by + 0.44, z0 + 0.38], plank);
        for x in [x0 + 0.2, x1 - 0.35] {
            self.bx(t, [x - 0.03, by, z0 + 0.1], [x + 0.03, by + 0.38, z0 + 0.33], TIMBER);
        }
        // Things on the bench: a lamp, a box, a coil of rope.
        self.bx(t, [-3.0, by + 0.44, z0 + 0.12], [-2.8, by + 0.58, z0 + 0.30], [0.30, 0.25, 0.18]);
        self.disc(t, -2.45, by + 0.47, z0 + 0.22, 0.10, 8, [0.62, 0.55, 0.36], 1.0);
        self.disc(t, -2.45, by + 0.50, z0 + 0.22, 0.05, 6, [0.40, 0.34, 0.22], 1.0);
        // Barrel by the front post.
        let (rx, rz) = (-2.05, 0.45);
        let ry = self.g(rx, rz);
        self.pole(t, [rx, ry, rz], [rx, ry + 0.48, rz], 0.17, 0.15, [0.42, 0.29, 0.17]);
        for y in [0.08, 0.40] {
            self.pole(t, [rx, ry + y, rz], [rx, ry + y + 0.04, rz], 0.175, 0.175, IRON);
        }
        self.disc(t, rx, ry + 0.49, rz, 0.14, 8, [0.10, 0.14, 0.16], 1.0);
        // Crate with a pick and a shovel leaned on it.
        let (kx, kz) = (-3.05, 0.35);
        let ky = self.g(kx, kz);
        self.bx(t, [kx - 0.2, ky, kz - 0.18], [kx + 0.2, ky + 0.34, kz + 0.18], [0.50, 0.38, 0.24]);
        self.timber(t, [kx + 0.28, ky, kz + 0.25], [kx + 0.18, ky + 0.75, kz + 0.10], 0.02, [0.50, 0.36, 0.22]);
        self.timber(t, [kx + 0.08, ky + 0.72, kz + 0.10], [kx + 0.32, ky + 0.80, kz + 0.10], 0.025, IRON);
        self.timber(t, [kx - 0.15, ky + 0.05, kz + 0.30], [kx - 0.05, ky + 0.85, kz + 0.12], 0.02, [0.50, 0.36, 0.22]);
        self.bx(t, [kx - 0.22, ky, kz + 0.26], [kx - 0.08, ky + 0.18, kz + 0.32], IRON);
        // A stack of pit props by the hut, waiting to go in.
        for k in 0..6 {
            let (row, col) = (k / 3, k % 3);
            let (z, y) = (0.30 + 0.13 * col as f32 + 0.065 * row as f32, 0.07 + 0.12 * row as f32);
            let g = self.g(-1.45, z);
            let c = jit([0.55, 0.42, 0.27], self.wx + k, self.wy, 0xD343, 0.10);
            self.timber(t, [-1.65, g + y, z], [-0.85, g + y, z], 0.06, c);
            // Cut ends, pale.
            self.glow(t, -0.85, g + y, z, 0.04, [0.70, 0.58, 0.40], 1.0);
        }
        self.slab_shadow(sh, x0 - ox, z0, x1 + ox, z1 + oz, (hb + hf) * 0.5 - base);
    }

    /// A small headframe over an air shaft on the crown of the hill: two
    /// legs, a back stay, a sheave wheel and a rope down the collar.
    fn headframe(&self, t: &mut Mesh, sh: &mut Mesh) {
        let (fx, fz) = (1.75, -2.2);
        let base = self.g(fx, fz) + 1.55;
        let apex = base + 2.1;
        // Collar.
        let c = [0.34, 0.24, 0.15];
        for (a, b) in [
            ([fx - 0.35, base, fz - 0.35], [fx + 0.35, base + 0.16, fz - 0.22]),
            ([fx - 0.35, base, fz + 0.22], [fx + 0.35, base + 0.16, fz + 0.35]),
            ([fx - 0.35, base, fz - 0.22], [fx - 0.22, base + 0.16, fz + 0.22]),
            ([fx + 0.22, base, fz - 0.22], [fx + 0.35, base + 0.16, fz + 0.22]),
        ] {
            self.bx(t, a, b, c);
        }
        self.disc(t, fx, base + 0.15, fz, 0.2, 8, [0.03, 0.03, 0.03], 1.0);
        // Legs, a cross tie, and the stay back into the hill.
        for sx in [-1.0f32, 1.0] {
            self.timber(t, [fx + sx * 0.50, base, fz + 0.12], [fx + sx * 0.08, apex, fz], 0.06, TIMBER);
        }
        self.timber(t, [fx - 0.30, base + 0.55, fz + 0.07], [fx + 0.30, base + 0.55, fz + 0.07], 0.035, TIMBER);
        self.timber(t, [fx, base - 0.1, fz - 0.85], [fx, apex - 0.05, fz], 0.04, TIMBER);
        // Sheave: a ring of short poles round a hub.
        let (wy, wr) = (apex + 0.05, 0.30);
        let n = 10;
        for k in 0..n {
            let (a0, a1) = (TAU * k as f32 / n as f32, TAU * (k + 1) as f32 / n as f32);
            let p = |a: f32| [fx + a.cos() * wr * 0.71, wy + a.sin() * wr, fz + a.cos() * wr * 0.71 * 0.0];
            self.timber(t, p(a0), p(a1), 0.022, [0.26, 0.25, 0.26]);
        }
        for k in 0..4 {
            let a = TAU * k as f32 / 8.0;
            self.timber(t, [fx - a.cos() * wr * 0.7, wy - a.sin() * wr, fz], [fx + a.cos() * wr * 0.7, wy + a.sin() * wr, fz], 0.010, [0.26, 0.25, 0.26]);
        }
        // Rope down into the shaft and across to the winch drum.
        self.timber(t, [fx + wr * 0.7, wy, fz], [fx + wr * 0.7, base + 0.1, fz], 0.010, [0.55, 0.48, 0.34]);
        let (dx, dz) = (fx - 0.85, fz + 0.55);
        let dy = self.g(dx, dz) + 0.95;
        self.timber(t, [fx - wr * 0.7, wy, fz], [dx, dy + 0.25, dz], 0.010, [0.55, 0.48, 0.34]);
        // Winch: a drum on two cheeks with a crank.
        for s in [-1.0f32, 1.0] {
            self.bx(t, [dx + s * 0.22 - 0.03, dy, dz - 0.1], [dx + s * 0.22 + 0.03, dy + 0.32, dz + 0.1], TIMBER);
        }
        self.pole(t, [dx - 0.19, dy + 0.25, dz], [dx + 0.19, dy + 0.25, dz], 0.09, 0.09, [0.48, 0.36, 0.22]);
        self.timber(t, [dx + 0.25, dy + 0.25, dz], [dx + 0.25, dy + 0.10, dz + 0.12], 0.015, IRON);
        self.lozenge(sh, fx, fz, 0.3, 1.8, 0.1, 0.6);
    }

    /// A lantern on a post at the mouth of the yard, lit after dark.
    fn post_lamp(&self, t: &mut Mesh, sh: &mut Mesh) {
        let (x, z) = (-1.35, 1.05);
        let g = self.g(x, z);
        let h = 1.30;
        self.bx(t, [x - 0.05, g, z - 0.05], [x + 0.05, g + h, z + 0.05], TIMBER);
        self.timber(t, [x, g + h - 0.05, z], [x + 0.25, g + h - 0.05, z], 0.03, TIMBER);
        let (lx, ly, lz) = (x + 0.25, g + h - 0.24, z + 0.02);
        self.bx(t, [lx - 0.07, ly, lz - 0.07], [lx + 0.07, ly + 0.15, lz + 0.07], [0.20, 0.19, 0.20]);
        let flick = 0.85 + 0.15 * (self.wave * 1.1 + self.r(0x50) * TAU).sin();
        self.glow(t, lx, ly + 0.07, lz + 0.09, 0.06, [1.0, 0.86, 0.52], 1.0);
        let day = 1.0 - self.dusk();
        if day > 0.0 {
            self.glow(t, lx, ly + 0.07, lz + 0.09, 0.16, [1.0, 0.72, 0.32], 0.25 * flick * day);
        }
        self.flame(t, lx, ly + 0.07, lz + 0.09, LAMP, 4.0);
        self.lozenge(sh, x, z, 0.08, h, 0.06, 0.7);
    }

    /// Underneath: the ladderway out. A timbered shaft rising off the
    /// back of the cell into the dark, a ladder up its face, and the day
    /// coming down it in a slanting shaft with dust turning in it.
    pub(in crate::iso) fn exit_shaft(&self, t: &mut Mesh, sh: &mut Mesh, gl: &mut Mesh) {
        let (z0, z1) = (-0.48, -0.12);
        let hw = 0.34;
        let top = 3.4;
        let c = [0.36, 0.26, 0.17];
        // Four corner posts and rings of lagging, fading up into the
        // dark where the light from the cave gives out.
        for (x, z) in [(-hw, z0), (hw, z0), (-hw, z1), (hw, z1)] {
            self.bx(t, [x - 0.05, 0.0, z - 0.05], [x + 0.05, top, z + 0.05], c);
        }
        for k in 0..6 {
            let y = 0.55 + 0.55 * k as f32;
            let f = 1.0 - 0.12 * k as f32;
            let cc = [c[0] * f, c[1] * f, c[2] * f];
            self.bx(t, [-hw - 0.06, y, z1 - 0.04], [hw + 0.06, y + 0.07, z1 + 0.04], cc);
            self.bx(t, [hw - 0.04, y, z0], [hw + 0.04, y + 0.07, z1], cc);
        }
        // Back boards: a dark backing so the ladder reads against it.
        self.bx(t, [-hw, 0.0, z0 - 0.05], [hw, top, z0 - 0.01], [0.10, 0.08, 0.07]);
        // The ladder, on the open south face.
        let lz = z1 + 0.06;
        for s in [-1.0f32, 1.0] {
            self.timber(t, [s * 0.17, 0.0, lz + 0.04], [s * 0.17, top + 0.2, lz - 0.02], 0.022, [0.55, 0.42, 0.26]);
        }
        let mut y = 0.22;
        while y < top {
            self.timber(t, [-0.17, y, lz + 0.03], [0.17, y, lz + 0.03], 0.016, [0.50, 0.38, 0.24]);
            y += 0.24;
        }
        self.slab_shadow(sh, -hw, z0, hw, z1, 1.2);
        // Daylight down the shaft: a slanting column, brighter at its
        // core, a pool where it lands, and motes turning in it.
        let day = [1.0, 0.96, 0.82];
        let (bx, bz) = (0.10, 0.05);
        // Widened along the camera's right, so it is a sheet of light
        // facing the viewer and not a blade seen edge-on.
        let (rx, rz) = (super::super::WRIGHT.x, super::super::WRIGHT.z);
        let (top_x, top_z) = (bx - 0.6, bz - 0.9);
        for (w, a) in [(0.62f32, 0.07f32), (0.40, 0.10), (0.20, 0.14)] {
            let q = [
                self.p(top_x - rx * w * 0.7, 6.0, top_z - rz * w * 0.7),
                self.p(top_x + rx * w * 0.7, 6.0, top_z + rz * w * 0.7),
                self.p(bx + rx * w, 0.02, bz + rz * w),
                self.p(bx - rx * w, 0.02, bz - rz * w),
            ];
            gl.quad_blend(q, day, a);
        }
        self.disc(gl, bx, 0.02, bz, 0.60, 12, day, 0.16);
        self.disc(gl, bx, 0.025, bz, 0.32, 10, day, 0.20);
        for k in 0..9u32 {
            let ph = (self.wave * 0.05 + self.r(0x60 ^ k)).fract();
            let y = 0.2 + 2.6 * (1.0 - ph);
            let s = y / 6.0;
            let (mx, mz) = (bx + (bx - 0.6 - bx) * s + 0.12 * (self.wave * 0.3 + k as f32).sin(), bz + (bz - 0.9 - bz) * s);
            let a = (ph * TAU * 0.5).sin() * 0.8;
            self.glow(gl, mx, y, mz, 0.02, day, a);
        }
        // The light the day throws into the cave round the foot.
        t.light(Light::window(self.v(bx, 1.4, bz), [0.75, 0.72, 0.62], 3.0, (0.0, 0.0)));
    }
}
