//! River bridges, by kind: logs over a stream, a timber trestle over a
//! river, an arched masonry bridge over a big one, and the wreck of any
//! of them. `hydro` stamps where each tile sits along its span; this
//! turns that into a deck height and a model.
//!
//! Everything is built in span coordinates: `a` runs along the deck
//! across the tile (0 to 1, in the direction the span counts up), `c`
//! across it (0 to 1, lane 0's outer rail at 0), and `y` is world
//! height. Both orientations then share one model.

use super::{jit, r01, Cam, Mesh, V3, DECK_RISE, PX, WRIGHT};
use crate::hydro::{HTile, BRIDGE_END, BRIDGE_EW, BRIDGE_GAP, BRIDGE_KIND, BRIDGE_LOG, BRIDGE_STONE, BRIDGE_TIMBER};

/// The water a bridge stands in: `tile_h` of a deck tile.
pub(super) const WATER: f32 = 0.08;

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
        let len = if h.bridge & BRIDGE_KIND == BRIDGE_STONE { 1.1 } else { 0.5 };
        return lip + (g - lip) * (d / len).min(1.0);
    }
    g
}

/// Masonry openings of a stone span, as (centre, half-width) in `u`.
/// One arch for an ordinary crossing, three on piers for a long one.
fn openings(hl: u8) -> ([(f32, f32); 3], usize) {
    let e = hl as f32 - 1.3;
    if hl < 6 {
        return ([(0.0, e), (0.0, 0.0), (0.0, 0.0)], 1);
    }
    let w0 = e * 0.40;
    let p = w0 + PIER;
    let ws = (e - p - PIER) * 0.5;
    ([(0.0, w0), (-(p + PIER + ws), ws), (p + PIER + ws, ws)], 3)
}

/// Half-thickness of a stone pier.
const PIER: f32 = 0.26;
/// Parapet height over a stone deck.
const PAR: f32 = 0.30;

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
}

impl Span<'_> {
    fn ew(&self) -> bool {
        self.h.bridge & BRIDGE_EW != 0
    }
    fn kind(&self) -> u8 {
        self.h.bridge & BRIDGE_KIND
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
        let (k, j) = (self.k(), self.h.bj as i32);
        if self.ew() {
            (self.wx - k, self.wy - j)
        } else {
            (self.wx - j, self.wy - k)
        }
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

    /// A torch burning at `(a, c, y)`, with a pool of its light on the
    /// ground round it after dark. The flame's core is solid so it is
    /// never lost; the light round it goes to `gl`.
    #[allow(clippy::too_many_arguments)]
    fn torch(&self, t: &mut Mesh, gl: &mut Mesh, a: f32, c: f32, y: f32, floor: &dyn Fn(f32, f32) -> f32) {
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
        if self.lamp > 0.02 {
            // Light on the deck and the paving round the foot.
            const N: i32 = 6;
            const R: f32 = 1.5;
            let st = 2.0 * R / N as f32;
            for i in 0..N {
                for j in 0..N {
                    let (ua, uc) = (-R + st * i as f32, -R + st * j as f32);
                    let (ma, mc) = (ua + st * 0.5, uc + st * 0.5);
                    let d = (ma * ma + mc * mc).sqrt() / R;
                    if d >= 1.0 {
                        continue;
                    }
                    let al = 0.40 * self.lamp * (1.0 - d) * flick;
                    let q = [(ua, uc), (ua + st, uc), (ua + st, uc + st), (ua, uc + st)].map(|(da, dc)| {
                        let (pa, pc) = (a + da, c + dc);
                        self.p(pa, pc, floor(pa, pc) + 0.02)
                    });
                    gl.quad_blend(q, [1.0, 0.66, 0.30], al);
                }
            }
            self.glow(gl, a, c, fy, 0.80, [1.0, 0.55, 0.22], 0.12 * self.lamp * flick);
            self.glow(gl, a, c, fy, 0.36, [1.0, 0.58, 0.22], 0.30 * self.lamp * flick);
        }
        self.glow(gl, a, c, fy + 0.03, 0.16, [1.0, 0.55, 0.16], (0.60 + 0.3 * self.lamp) * flick);
        self.glow(gl, a, c, fy, 0.08, core, 1.0);
    }

    // ---- models --------------------------------------------------------

    /// `gl` takes the torchlight, which goes over the finished props.
    pub fn build(&self, t: &mut Mesh, gl: &mut Mesh) {
        let gap = self.h.bridge & BRIDGE_GAP != 0;
        match (self.kind(), gap) {
            (BRIDGE_LOG, false) => self.logs(t),
            (BRIDGE_LOG, true) => self.logs_fallen(t),
            (BRIDGE_TIMBER, false) => self.timber(t),
            (BRIDGE_TIMBER, true) => self.timber_fallen(t),
            (_, false) => self.stone(t, gl),
            (_, true) => self.stone_fallen(t),
        }
    }

    /// Height to stand a thing on at `(a, c)` near this tile: the deck
    /// where there is one, the ground past its ends.
    fn floor(&self, a: f32, c: f32) -> f32 {
        let u = self.u(a);
        let l = self.hl() as f32 + 0.5;
        if u.abs() <= l && (0.0..=self.wide() as f32).contains(&(c + self.h.bj as f32)) {
            self.yu(u)
        } else {
            // On the approach paving.
            let (x, z) = self.xz(a, c);
            (self.ground)(x, z) + 0.13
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

        // Handrail: a post on every tile, top and middle rails between.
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
                self.beam(t, a0, a1, c0 + 0.01, c1 - 0.01, (self.y(a0) + 0.18, self.y(a1) + 0.18), (self.y(a0) + 0.27, self.y(a1) + 0.27), rail);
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
                self.strut(t, (0.57, 0.06, lowy), (0.57, cw, yb - 0.14), 0.06, n, rail);
                self.strut(t, (0.43, 0.06, yb - 0.14), (0.43, cw, lowy), 0.06, self.n(-1.0, 0.0, 0.0), rail);
            }
            // Sway bracing along the outside, from this bent to the next,
            // unless the span between has fallen.
            let whole = k + 2 < hl
                && (1..=2).all(|s| (self.nb)(s, 0).bridge & BRIDGE_GAP == 0)
                && stub.is_none();
            if whole {
                let yn = self.yu(self.u(2.5)) - 0.30;
                for (on, c, sg) in [(lo, -0.02, -1.0), (hi, 1.02, 1.0)] {
                    if !on {
                        continue;
                    }
                    let n = self.n(0.0, sg, 0.0);
                    let lowy = WATER + 0.08;
                    self.strut(t, (0.5, c, yb - 0.12), (2.5, c, lowy), 0.06, n, rail);
                    self.strut(t, (0.5, c, lowy), (2.5, c, yn), 0.06, n, rail);
                }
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
        let (ops, n) = openings(self.h.bhl);
        for &(m, w) in &ops[..n] {
            let s = (u - m) / w;
            if s.abs() < 1.0 {
                let crown = (self.yu(m) - 0.44).min(WATER + w * 1.1);
                let spring = WATER - 0.06;
                return Some(spring + (crown - spring) * (1.0 - s * s).sqrt());
            }
        }
        None
    }

    /// Centre of the arch over `u`, or a long way off if none.
    fn crown_at(&self, u: f32) -> f32 {
        let (ops, n) = openings(self.h.bhl);
        ops[..n].iter().find(|o| (u - o.0).abs() < o.1).map_or(1e3, |o| o.0)
    }

    fn stone(&self, t: &mut Mesh, gl: &mut Mesh) {
        let (k, hl) = (self.k(), self.hl());
        let stub = self.stub();
        let end = self.h.bridge & BRIDGE_END != 0;
        let (lo, hi) = (self.lo(), self.hi());
        let ashlar = self.tint([0.45, 0.42, 0.37], 0, 0xB301, 0.05);
        let bed = WATER - 0.55;
        const NS: i32 = 6;
        const CH: f32 = 0.19;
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
                let (t0, t1) = (self.y(a0) + PAR, self.y(a1) + PAR);
                let mut r = 0;
                loop {
                    let (ylo, yhi) = (bed + r as f32 * CH, bed + (r + 1) as f32 * CH);
                    if ylo > t0.max(t1) {
                        break;
                    }
                    let (lo0, lo1) = (ylo.max(b0), ylo.max(b1));
                    let (hi0, hi1) = (yhi.min(t0).max(lo0), yhi.min(t1).max(lo1));
                    if hi0 - lo0 > 0.004 || hi1 - lo1 > 0.004 {
                        let bi = ((self.u((a0 + a1) * 0.5) + 20.0) * 3.0 + (r % 2) as f32 * 0.5).floor() as i32;
                        let c = self.tint(ashlar, bi * 41 + r + (sg as i32) * 977, 0xB303, 0.11);
                        self.side(t, cf, sg, a0, a1, hi0, hi1, lo0, lo1, c);
                    }
                    r += 1;
                }
                // Voussoirs, standing a hair proud of the face.
                if let (Some(i0), Some(i1)) = (self.soffit(u0), self.soffit(u1)) {
                    // Paler than the walling, so the curve reads even on
                    // the face out of the sun; the keystone taller still.
                    let v = self.tint([0.76, 0.72, 0.63], s + k * NS, 0xB304, 0.05);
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
                let sc = [ashlar[0] * 1.25, ashlar[1] * 1.25, ashlar[2] * 1.25];
                let c = cf + sg * 0.012;
                let (y0, y1) = (self.y(a0), self.y(a1));
                self.side(t, c, sg, a0, a1, y0 + 0.02, y1 + 0.02, y0 - 0.08, y1 - 0.08, sc);
            }
            // Parapet: the inner face and the coping over it.
            let cp = cf - sg * 0.16;
            let cope = self.tint([0.55, 0.52, 0.46], k, 0xB305, 0.05);
            for s in 0..NS {
                let (a0, a1) = (sl(s), sl(s + 1));
                if !keep((a0 + a1) * 0.5, cp) {
                    continue;
                }
                let (y0, y1) = (self.y(a0), self.y(a1));
                let c = self.tint(ashlar, s + k * NS, 0xB306, 0.08);
                self.side(t, cp, -sg, a0, a1, y0 + PAR, y1 + PAR, y0, y1, c);
                let (ca, cb) = if sg > 0.0 { (cp - 0.02, cf + 0.03) } else { (cf - 0.03, cp + 0.02) };
                self.top(t, a0, a1, ca, cb, y0 + PAR + 0.05, y1 + PAR + 0.05, cope);
                let co = if sg > 0.0 { cb } else { ca };
                self.side(t, co, sg, a0, a1, y0 + PAR + 0.05, y1 + PAR + 0.05, y0 + PAR - 0.01, y1 + PAR - 0.01, cope);
                let ci = if sg > 0.0 { ca } else { cb };
                self.side(t, ci, -sg, a0, a1, y0 + PAR + 0.05, y1 + PAR + 0.05, y0 + PAR - 0.01, y1 + PAR - 0.01, cope);
            }
            // Cutwaters on the piers of a long bridge.
            let (ops, n) = openings(self.h.bhl);
            if n == 3 {
                for pc in [ops[0].1 + PIER, -(ops[0].1 + PIER)] {
                    let ap = pc - k as f32 + 0.5;
                    if !(0.0..1.0).contains(&ap) {
                        continue;
                    }
                    let tip = cf + sg * 0.36;
                    let top = WATER + 0.42;
                    let c = self.tint(ashlar, k * 5, 0xB307, 0.06);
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
        }

        // Paving between the parapets.
        let pc0 = if lo { 0.16 } else { 0.0 };
        let pc1 = if hi { 0.84 } else { 1.0 };
        let flag = [0.40, 0.38, 0.34];
        for s in 0..3 {
            let (a0, a1) = (s as f32 / 3.0, (s + 1) as f32 / 3.0);
            for q in 0..2 {
                let (c0, c1) = (pc0 + (pc1 - pc0) * q as f32 * 0.5, pc0 + (pc1 - pc0) * (q + 1) as f32 * 0.5);
                if !keep((a0 + a1) * 0.5, (c0 + c1) * 0.5) {
                    continue;
                }
                let c = self.tint(flag, (k * 3 + s) * 4 + q + self.h.bj as i32 * 2, 0xB308, 0.10);
                self.top(t, a0, a1, c0, c1, self.y(a0), self.y(a1), c);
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
                let c = self.tint([0.47, 0.44, 0.39], q + k * 4, 0xB30A, 0.08);
                self.end(t, a, sg, c0, c1, top, bot, c);
                self.top(t, a - sg * 0.05, a, c0, c1, top, top, c);
            }
        }

        // Newel posts with torches at both ends, and on the parapet
        // half way over a long bridge.
        let newel = self.tint([0.48, 0.45, 0.40], 7, 0xB30B, 0.04);
        let floor = |a: f32, c: f32| self.floor(a, c);
        if end {
            // Paving first: light is blended without depth, so anything
            // drawn after a torch over its glow would put it out.
            self.approach(t);
            let an = if k < 0 { 0.20 } else { 0.80 };
            for (on, cn) in [(lo, 0.08), (hi, 0.92)] {
                if !on {
                    continue;
                }
                let y = self.y(an);
                self.post(t, an, cn, 0.17, bed, y + 0.78, newel);
                self.beam(t, an - 0.21, an + 0.21, cn - 0.21, cn + 0.21, (y + 0.78, y + 0.78), (y + 0.87, y + 0.87), [newel[0] * 1.15, newel[1] * 1.15, newel[2] * 1.15]);
                self.torch(t, gl, an, cn, y + 0.92, &floor);
            }
        } else if k == 0 && hl >= 6 && stub.is_none() {
            for (on, cn) in [(lo, 0.08), (hi, 0.92)] {
                if on {
                    let y = self.y(0.5) + PAR + 0.05;
                    self.post(t, 0.5, cn, 0.035, y, y + 0.42, [0.16, 0.15, 0.15]);
                    self.torch(t, gl, 0.5, cn, y + 0.46, &floor);
                }
            }
        }
    }

    /// Flagstones leading off the end of a stone bridge, stepping down
    /// from the deck to the road.
    fn approach(&self, t: &mut Mesh) {
        let lip = [0.36, 0.34, 0.30];
        let k = self.k();
        let out = if k < 0 { -1.0 } else { 1.0 };
        let ae = if k < 0 { 0.0 } else { 1.0 };
        let ye = self.y(ae);
        let (lo, hi) = (self.lo(), self.hi());
        const LEN: f32 = 2.4;
        const ROWS: i32 = 6;
        let gnd = |a: f32, c: f32| {
            let (x, z) = self.xz(a, c);
            (self.ground)(x, z)
        };
        let y_at = |a: f32, c: f32| {
            let d = (a - ae) * out;
            // A slab's depth proud of the ground: the road under it is
            // gravelled, and the gravel stands up through anything less.
            let g = gnd(a, c) + 0.19;
            let ramp = ((1.0 - d / 1.1).max(0.0)) * (ye - g).max(0.0);
            g + ramp
        };
        for r in 0..ROWS {
            let (d0, d1) = (LEN * r as f32 / ROWS as f32, LEN * (r + 1) as f32 / ROWS as f32);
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
                let c = self.tint([0.47, 0.44, 0.39], r * 7 + q + self.h.bj as i32 * 31 + k, 0xB30C, 0.10);
                self.quad(t, pts.map(|(a, c)| (a, c, y_at(a, c))), self.n(0.0, 0.0, 1.0), c);
            }
        }
        // The last slab's edge, where the paving meets the road.
        {
            let a = ae + out * (LEN - 0.03);
            let fl = LEN * 0.16;
            let (c0, c1) = (if lo { -0.05 - fl } else { 0.0 }, if hi { 1.05 + fl } else { 1.0 });
            let (y0, y1) = (y_at(a, c0), y_at(a, c1));
            self.quad(t, [(a, c0, y0), (a, c1, y1), (a, c1, y1 - 0.3), (a, c0, y0 - 0.3)], self.n(out, 0.0, 0.0), lip);
        }
        // Kerbs along the outer edges.
        let kerb = [0.42, 0.40, 0.36];
        for (on, sg) in [(lo, -1.0), (hi, 1.0)] {
            if !on {
                continue;
            }
            for r in 0..3 {
                let (d0, d1) = (LEN * r as f32 / 3.0, LEN * (r + 1) as f32 / 3.0 - 0.04);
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
        let n = 3 + (self.r(k * 3 + self.h.bj as i32, 0xB311) * 4.0) as i32;
        for i in 0..n {
            let gi = (k * 8 + i) * 2 + self.h.bj as i32;
            let (a, c) = (0.12 + 0.76 * self.r(gi, 0xB312), 0.12 + 0.76 * self.r(gi, 0xB313));
            let s = 0.10 + 0.13 * self.r(gi, 0xB314);
            let top = WATER + 0.02 + 0.28 * self.r(gi, 0xB315);
            let col = self.tint([0.53, 0.50, 0.44], gi, 0xB316, 0.10);
            self.beam(t, a - s, a + s, c - s * 0.8, c + s * 0.8, (WATER - 0.4, WATER - 0.4), (top, top + 0.04 * (i % 3) as f32), col);
        }
        let (ops, nn) = openings(self.h.bhl);
        if nn == 3 {
            for pc in [ops[0].1 + PIER, -(ops[0].1 + PIER)] {
                let ap = pc - k as f32 + 0.5;
                if (0.0..1.0).contains(&ap) {
                    let col = self.tint([0.53, 0.50, 0.44], k, 0xB317, 0.05);
                    let h = WATER + 0.5 + 0.2 * self.r(k, 0xB318);
                    self.beam(t, ap - PIER, ap + PIER, 0.0, 1.0, (WATER - 0.5, WATER - 0.5), (h, h - 0.15), col);
                }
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
}
