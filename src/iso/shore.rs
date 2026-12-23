//! The edge of the water: where the ground meets a lake, a river or the
//! sea, and what shape the land takes on its way down to it.
//!
//! The tile grid says which tiles are water and nothing more, and a
//! shoreline read straight off it is a staircase. So the shore is a
//! field instead: a signed distance to the water, solved per tile,
//! smoothed, and pinned so every tile centre keeps its side. The
//! waterline is where that field crosses zero, which curves through
//! tiles instead of running along their sides, and the land is shaped by
//! the same field:
//!
//! - against a river, a dock, a wall or rock the bank is cut: the ground
//!   keeps its height right to the line and drops straight down;
//! - against a lake, a pond or the sea it is graded: the ground comes
//!   down to the water over a few tiles, wider for more open water.
//!
//! The two blend through `steep`, so a river mouth runs from one into the
//! other. The ground mesh cuts each facet the line crosses and stands a
//! face along the cut wherever the land is higher than the water.

use super::{fbm, r01, smoothab, Cam, Mesh, Tile, V3};

/// Mean water level everywhere on the surface.
pub(super) const LEVEL: f32 = 0.08;
/// Distances past this are just "far from the shore".
const CAP: f32 = 9.0;
/// How far inside its own side every tile centre is kept.
const PIN: f32 = 0.14;
/// Amplitude of the slow wander laid along a graded shore. Below `PIN`,
/// so it can never carry a tile centre across the line.
const WANDER: f32 = 0.12;

/// Curvature of the shoreline, in 1/tiles, that counts as a full bend.
const BEND: f32 = 0.16;
/// Face share and shoulder width of a cut bank on a straight reach, at
/// a full bend, and against masonry or rock (a sheer drop).
const LIP: f32 = 0.6;
const LIP_BEND: f32 = 0.35;
const SW: f32 = 0.45;
const SW_BEND: f32 = 1.2;
const SW_HARD: f32 = 0.05;

/// The shore field over a tile window.
#[derive(Default)]
pub(super) struct Field {
    span: usize,
    radius: i32,
    org: (i32, i32),
    /// Signed distance to the waterline in tiles, positive on the water.
    sd: Vec<f32>,
    /// 0 for a graded shore, 1 for a cut bank.
    steep: Vec<f32>,
    /// Width of a graded shore, in tiles.
    width: Vec<f32>,
    /// Height of the land the shore is graded from.
    base: Vec<f32>,
    /// Water level of the nearest water.
    lvl: Vec<f32>,
    /// Share of a cut bank's height that stands as a face at the line.
    lip: Vec<f32>,
    /// Width of the rounded shoulder above a cut bank's face, in tiles.
    sw: Vec<f32>,
    /// Colour of the nearest land and of the nearest water.
    lcol: Vec<[f32; 3]>,
    wcol: Vec<[f32; 3]>,
    /// Index of the nearest water tile.
    near_w: Vec<u32>,
}

/// The field at one point.
#[derive(Clone, Copy, Default, Debug)]
pub(super) struct Pt {
    pub sd: f32,
    pub steep: f32,
    pub width: f32,
    pub base: f32,
    pub lvl: f32,
    pub lip: f32,
    pub sw: f32,
}

/// Whether a tile wants a cut bank beside it: masonry, a road, a jetty,
/// rock.
fn hard(t: Tile, h: f32) -> bool {
    h > 0.9
        || matches!(
            t,
            Tile::Wall
                | Tile::LandmarkWall
                | Tile::Roof
                | Tile::DoorHouse
                | Tile::DoorRod
                | Tile::DoorSchool
                | Tile::LandmarkDoor
                | Tile::Path
                | Tile::Dock
        )
}

/// Two-pass chamfer distance to the nearest `src` cell, with the index of
/// that cell; `u32::MAX` where there is none in reach.
fn chamfer(span: usize, src: &[bool], cap: f32) -> (Vec<f32>, Vec<u32>) {
    const D: f32 = std::f32::consts::SQRT_2;
    // Worked on a grid padded by one cell of `cap`, which never wins.
    let p = span + 2;
    let mut d = vec![cap; p * p];
    let mut l = vec![u32::MAX; p * p];
    for j in 0..span {
        for i in 0..span {
            if src[j * span + i] {
                d[(j + 1) * p + i + 1] = 0.0;
                l[(j + 1) * p + i + 1] = (j * span + i) as u32;
            }
        }
    }
    let offs = [(1usize, 1.0f32), (p, 1.0), (p + 1, D), (p - 1, D)];
    for j in 1..=span {
        for i in 1..=span {
            let k = j * p + i;
            for &(o, w) in &offs {
                if d[k - o] + w < d[k] {
                    d[k] = d[k - o] + w;
                    l[k] = l[k - o];
                }
            }
        }
    }
    for j in (1..=span).rev() {
        for i in (1..=span).rev() {
            let k = j * p + i;
            for &(o, w) in &offs {
                if d[k + o] + w < d[k] {
                    d[k] = d[k + o] + w;
                    l[k] = l[k + o];
                }
            }
        }
    }
    let mut dd = Vec::with_capacity(span * span);
    let mut ll = Vec::with_capacity(span * span);
    for j in 1..=span {
        dd.extend_from_slice(&d[j * p + 1..j * p + 1 + span]);
        ll.extend_from_slice(&l[j * p + 1..j * p + 1 + span]);
    }
    (dd, ll)
}

/// One pass of a separable 1-2-1 blur, edges clamped.
fn blur(span: usize, v: &mut [f32]) {
    let mut tmp = vec![0.0f32; v.len()];
    for j in 0..span {
        let r = &v[j * span..(j + 1) * span];
        let o = &mut tmp[j * span..(j + 1) * span];
        for i in 0..span {
            o[i] = (r[i.saturating_sub(1)] + 2.0 * r[i] + r[(i + 1).min(span - 1)]) * 0.25;
        }
    }
    for j in 0..span {
        let (a, b) = (j.saturating_sub(1), (j + 1).min(span - 1));
        for i in 0..span {
            v[j * span + i] = (tmp[a * span + i] + 2.0 * tmp[j * span + i] + tmp[b * span + i]) * 0.25;
        }
    }
}

/// Separable max filter of radius `r` (values are >= 0), by blocks of
/// running maxima (van Herk), so the cost does not grow with `r`.
fn maxf(span: usize, v: &mut [f32], r: usize) {
    // Lines padded with r zeros each side, so every window is whole.
    let w = 2 * r + 1;
    let m = span + 2 * r;
    let (mut e, mut f, mut g, mut line) = (vec![0.0f32; m], vec![0.0f32; m], vec![0.0f32; m], vec![0.0f32; span]);
    let mut run = |line: &mut [f32]| {
        e[r..r + span].copy_from_slice(line);
        for i in 0..m {
            f[i] = if i % w == 0 { e[i] } else { f[i - 1].max(e[i]) };
        }
        for i in (0..m).rev() {
            g[i] = if i % w == w - 1 || i == m - 1 { e[i] } else { g[i + 1].max(e[i]) };
        }
        for i in 0..span {
            line[i] = g[i].max(f[i + 2 * r]);
        }
    };
    for j in 0..span {
        run(&mut v[j * span..(j + 1) * span]);
    }
    for i in 0..span {
        for j in 0..span {
            line[j] = v[j * span + i];
        }
        run(&mut line);
        for j in 0..span {
            v[j * span + i] = line[j];
        }
    }
}

/// Signed curvature of the shoreline near every cell, from the level sets
/// of a well smoothed `sd` (div of its unit gradient), averaged over the
/// cells near the line and spread a few tiles either side of it. Also
/// returns that smoothed `sd`.
fn curvature(span: usize, sd: &[f32]) -> (Vec<f32>, Vec<f32>) {
    let n = span * span;
    let mut s = sd.to_vec();
    for _ in 0..4 {
        blur(span, &mut s);
    }
    let at = |i: usize, j: usize| s[j * span + i];
    // Unit gradient per cell, central differences.
    let mut nx = vec![0.0f32; n];
    let mut nz = vec![0.0f32; n];
    for j in 1..span - 1 {
        for i in 1..span - 1 {
            let (gx, gz) = (at(i + 1, j) - at(i - 1, j), at(i, j + 1) - at(i, j - 1));
            let l = (gx * gx + gz * gz).sqrt();
            if l > 1e-4 {
                nx[j * span + i] = gx / l;
                nz[j * span + i] = gz / l;
            }
        }
    }
    let mut k = vec![0.0f32; n];
    let mut w = vec![0.0f32; n];
    for j in 2..span - 2 {
        for i in 2..span - 2 {
            let c = j * span + i;
            // Near the line only, and not on a ridge (the middle of a
            // channel or a spit) where the gradient flips.
            let ridge = nx[c - 1] * nx[c + 1] + nz[c - 1] * nz[c + 1] < 0.5
                || nx[c - span] * nx[c + span] + nz[c - span] * nz[c + span] < 0.5;
            if s[c].abs() < 0.9 && !ridge {
                k[c] = 0.5 * (nx[c + 1] - nx[c - 1] + nz[c + span] - nz[c - span]);
                w[c] = 1.0;
            }
        }
    }
    // Spread along the line, but not far enough to meet the far bank of
    // a river, whose curvature has the other sign.
    rayon::join(
        || {
            blur(span, &mut k);
            blur(span, &mut k);
        },
        || {
            blur(span, &mut w);
            blur(span, &mut w);
        },
    );
    let mut out: Vec<f32> = (0..n).map(|c| if w[c] > 0.05 { k[c] / w[c] } else { 0.0 }).collect();
    blur(span, &mut out);
    (out, s)
}

/// Refill a buffer in place, keeping its allocation across window builds.
fn refill<T>(v: &mut Vec<T>, it: impl Iterator<Item = T>) {
    v.clear();
    v.extend(it);
}

impl Field {
    /// Solve the field over a window `span` tiles across, centred on the
    /// tile `org`. `river(k)` says whether water tile `k` is running.
    pub(super) fn build(
        &mut self,
        span: usize,
        org: (i32, i32),
        hgt: &[f32],
        tiles: &[Tile],
        river: impl Fn(usize) -> bool,
        col: &[[f32; 3]],
    ) {
        let n = span * span;
        self.span = span;
        self.radius = (span as i32 - 1) / 2;
        self.org = org;
        let wet: Vec<bool> = hgt.iter().map(|&h| h < 0.2).collect();
        if !wet.iter().any(|&w| w) {
            // No water in the window: every read is far inland.
            refill(&mut self.sd, (0..n).map(|_| -CAP));
            refill(&mut self.steep, (0..n).map(|_| 0.0));
            refill(&mut self.width, (0..n).map(|_| 0.8));
            refill(&mut self.base, hgt.iter().copied());
            refill(&mut self.lvl, (0..n).map(|_| LEVEL));
            refill(&mut self.lip, (0..n).map(|_| 1.0));
            refill(&mut self.sw, (0..n).map(|_| SW_HARD));
            refill(&mut self.lcol, col.iter().copied());
            refill(&mut self.wcol, col.iter().copied());
            refill(&mut self.near_w, (0..n).map(|_| u32::MAX));
            return;
        }
        // The independent passes run side by side: the build is on the
        // walking frame's critical path.
        let dry: Vec<bool> = wet.iter().map(|&w| !w).collect();
        let ((dd, nd), (dw, nw)) = rayon::join(|| chamfer(span, &dry, CAP + 1.0), || chamfer(span, &wet, CAP + 1.0));
        let runs: Vec<bool> = (0..n).map(|k| wet[k] && river(k)).collect();
        let ((sd, bend), (steep, width)) = rayon::join(
            || {
                let mut sd: Vec<f32> =
                    (0..n).map(|k| if wet[k] { (dd[k] - 0.5).min(CAP) } else { -(dw[k] - 0.5).min(CAP) }).collect();
                let pin = |sd: &mut [f32]| {
                    for k in 0..n {
                        sd[k] = if wet[k] { sd[k].max(PIN) } else { sd[k].min(-PIN) };
                    }
                };
                blur(span, &mut sd);
                blur(span, &mut sd);
                pin(&mut sd);
                blur(span, &mut sd);
                pin(&mut sd);
                // How hard the shoreline bends, signed: + where the land
                // bulges into the water (inside of a river bend), - where
                // the water bites into the land (outside).
                let (kap, soft) = curvature(span, &sd);
                let bend: Vec<f32> = kap.iter().map(|&c| (c / BEND).clamp(-1.0, 1.0)).collect();
                // Bends are also rounder in plan: the line there is read
                // off the further smoothed field, pinned again.
                for k in 0..n {
                    let v = sd[k] + (soft[k] - sd[k]) * 0.8 * bend[k].abs();
                    sd[k] = if wet[k] { v.max(PIN) } else { v.min(-PIN) };
                }
                (sd, bend)
            },
            || {
                rayon::join(
                    || {
                        // Running water, read off the nearest water, then
                        // softened so a river mouth grades from a cut bank
                        // into a beach over a few tiles rather than at one.
                        let mut riv: Vec<f32> = (0..n)
                            .map(|k| {
                                let w = if wet[k] { k as u32 } else { nw[k] };
                                if w != u32::MAX && runs[w as usize] {
                                    1.0
                                } else {
                                    0.0
                                }
                            })
                            .collect();
                        blur(span, &mut riv);
                        blur(span, &mut riv);
                        let mut hd: Vec<f32> = (0..n).map(|k| if hard(tiles[k], hgt[k]) { 1.0 } else { 0.0 }).collect();
                        maxf(span, &mut hd, 1);
                        blur(span, &mut hd);
                        let hd: Vec<f32> = hd.iter().map(|&h| smoothab(0.15, 0.7, h)).collect();
                        (riv, hd)
                    },
                    || {
                        // How much open water is near: the widest the water
                        // gets within a few tiles. A puddle has a narrow
                        // strand, a lake a beach.
                        let mut reach: Vec<f32> = (0..n).map(|k| if wet[k] { dd[k].min(CAP) } else { 0.0 }).collect();
                        maxf(span, &mut reach, 8);
                        // The land takes the width of the water it faces,
                        // so the whole strand is graded to one width.
                        let mut width: Vec<f32> = (0..n)
                            .map(|k| {
                                let w = if wet[k] { k as u32 } else { nw[k] };
                                let r = if w == u32::MAX { 0.0 } else { reach[w as usize] };
                                (0.42 * r - 0.2).clamp(0.8, 3.4)
                            })
                            .collect();
                        blur(span, &mut width);
                        width
                    },
                )
            },
        );
        let (riv, hd) = steep;
        // The inside of a bend is a graded point bar, the outside stays a
        // cut bank but lower and rounder; a straight reach is the crispest.
        refill(&mut self.steep, (0..n).map(|k| (riv[k] * (1.0 - 0.85 * smoothab(0.15, 0.7, bend[k]))).max(hd[k])));
        refill(&mut self.lip, (0..n).map(|k| {
            let l = LIP - (LIP - LIP_BEND) * bend[k].abs();
            l + (1.0 - l) * hd[k]
        }));
        refill(&mut self.sw, (0..n).map(|k| {
            let w = SW + (SW_BEND - SW) * bend[k].abs();
            w + (SW_HARD - w) * hd[k]
        }));
        // A point bar is a wider strand than the river alone would give.
        refill(&mut self.width, (0..n).map(|k| width[k] + 1.2 * smoothab(0.15, 0.8, bend[k])));
        let near = |l: u32, own: usize| if l == u32::MAX { own } else { l as usize };
        refill(&mut self.base, (0..n).map(|k| if !wet[k] { hgt[k] } else if nd[k] == u32::MAX { 0.56 } else { hgt[nd[k] as usize] }));
        refill(&mut self.lvl, (0..n).map(|k| if wet[k] { hgt[k] } else if nw[k] == u32::MAX { LEVEL } else { hgt[nw[k] as usize] }));
        refill(&mut self.lcol, (0..n).map(|k| col[near(nd[k], k)]));
        refill(&mut self.wcol, (0..n).map(|k| col[near(nw[k], k)]));
        self.sd = sd;
        self.near_w = nw;
    }

    /// Window index of the water tile a local point belongs to: its own
    /// tile when that is water, else the nearest water. Water drawn past
    /// the edge of its tile reads its current and its ice from here.
    pub(super) fn water_tile(&self, fx: f32, fz: f32) -> usize {
        let k = self.idx(fx.floor() as i32, fz.floor() as i32);
        match self.near_w.get(k) {
            Some(&w) if w != u32::MAX => w as usize,
            _ => k,
        }
    }

    #[inline]
    fn idx(&self, i: i32, j: i32) -> usize {
        let r = self.radius;
        ((j.clamp(-r, r) + r) as usize) * self.span + (i.clamp(-r, r) + r) as usize
    }

    /// The field at a local point, `(0, 0)` being the corner of the
    /// window's centre tile.
    pub(super) fn at(&self, fx: f32, fz: f32) -> Pt {
        if self.sd.is_empty() {
            return Pt { sd: -CAP, steep: 1.0, width: 1.0, base: 0.56, lvl: LEVEL, lip: 1.0, sw: SW_HARD };
        }
        let (gx, gz) = (fx - 0.5, fz - 0.5);
        let (i0, j0) = (gx.floor() as i32, gz.floor() as i32);
        let (u, v) = (gx - i0 as f32, gz - j0 as f32);
        let k = [self.idx(i0, j0), self.idx(i0 + 1, j0), self.idx(i0, j0 + 1), self.idx(i0 + 1, j0 + 1)];
        let w = [(1.0 - u) * (1.0 - v), u * (1.0 - v), (1.0 - u) * v, u * v];
        let bl = |a: &[f32]| a[k[0]] * w[0] + a[k[1]] * w[1] + a[k[2]] * w[2] + a[k[3]] * w[3];
        let mut p = Pt {
            sd: bl(&self.sd),
            steep: bl(&self.steep),
            width: bl(&self.width),
            base: bl(&self.base),
            lvl: bl(&self.lvl),
            lip: bl(&self.lip),
            sw: bl(&self.sw),
        };
        // Near the line the distance is read through a Catmull-Rom patch
        // rather than bilinearly: it still passes through every tile
        // centre, so the pins hold, but its slope is continuous across
        // tile edges, so the waterline does not kink at each one.
        if p.sd.abs() < 2.0 {
            let cr = |t: f32| {
                let (t2, t3) = (t * t, t * t * t);
                [
                    0.5 * (-t3 + 2.0 * t2 - t),
                    0.5 * (3.0 * t3 - 5.0 * t2 + 2.0),
                    0.5 * (-3.0 * t3 + 4.0 * t2 + t),
                    0.5 * (t3 - t2),
                ]
            };
            let (wu, wv) = (cr(u), cr(v));
            let mut s = 0.0f32;
            for (b, wb) in wv.iter().enumerate() {
                for (a, wa) in wu.iter().enumerate() {
                    s += self.sd[self.idx(i0 - 1 + a as i32, j0 - 1 + b as i32)] * wa * wb;
                }
            }
            // A cell whose four corners agree keeps their side whatever the
            // ring round it does.
            let c = [self.sd[k[0]], self.sd[k[1]], self.sd[k[2]], self.sd[k[3]]];
            if c.iter().all(|&x| x > 0.0) {
                s = s.max(0.25 * c.iter().fold(f32::MAX, |m, &x| m.min(x)));
            } else if c.iter().all(|&x| x <= 0.0) {
                s = s.min(0.25 * c.iter().fold(f32::MIN, |m, &x| m.max(x)));
            }
            // Eased back into the bilinear read away from the line, so the
            // grading has no seam where one read hands over to the other.
            p.sd += (s - p.sd) * smoothab(2.0, 1.4, p.sd.abs());
        }
        if p.sd.abs() < 2.5 && p.steep < 0.99 {
            let (wx, wz) = (self.org.0 as f32 + fx, self.org.1 as f32 + fz);
            p.sd += (fbm(wx * 0.21, wz * 0.21, 0x5D01, 2) - 0.5) * 2.0 * WANDER * (1.0 - p.steep);
        }
        p
    }

    /// Colour of the nearest land and of the nearest water at a point:
    /// what a point takes when none of its four tiles is on its side.
    pub(super) fn cols(&self, fx: f32, fz: f32) -> ([f32; 3], [f32; 3]) {
        if self.sd.is_empty() {
            return ([0.30, 0.27, 0.20], [0.13, 0.23, 0.38]);
        }
        let k = self.idx(fx.floor() as i32, fz.floor() as i32);
        (self.lcol[k], self.wcol[k])
    }
}

/// Tiles either side of a tile that `walk_ground` solves the field over:
/// enough that every input the renderer's own field reads at the tile's
/// centre (distances, the open-water reach and the blurs over them) is
/// inside it, so the two agree.
const LOCAL: i32 = 21;

thread_local! {
    static WALK: std::cell::RefCell<std::collections::HashMap<(i32, i32, u32, u64, u8), f32>> = Default::default();
}

/// The field over the `LOCAL` window round one tile, solved from the
/// world exactly as the renderer solves it from its tile window.
pub(super) fn local(world: &crate::world::World, x: i32, y: i32) -> Field {
    let span = (2 * LOCAL + 1) as usize;
    let n = span * span;
    let (mut hgt, mut tiles, mut riv) = (vec![0.0f32; n], vec![Tile::Grass; n], vec![false; n]);
    for j in 0..span {
        for i in 0..span {
            let (wx, wy) = (x - LOCAL + i as i32, y - LOCAL + j as i32);
            let t = world.get_cached(wx, wy);
            let k = j * span + i;
            hgt[k] = super::tile_h(t, wx, wy);
            tiles[k] = t;
            riv[k] = world.dim == crate::world::Dimension::Surface
                && hgt[k] < 0.2
                && super::tile_look(t).2 == super::Surf::Water
                && crate::world::hydro_at(wx, wy, world.seed).river()
                && !crate::world::lake_at(wx, wy, world.seed);
        }
    }
    let mut f = Field::default();
    f.build(span, (x, y), &hgt, &tiles, |k| riv[k], &vec![[0.0; 3]; n]);
    f
}

/// Height of the ground at the middle of a dry tile, the shore's grading
/// included but not the fine relief: the tile-level height the picker
/// and the camp lens stand things on. `h` is the tile's own height.
pub(super) fn walk_ground(world: &crate::world::World, x: i32, y: i32, h: f32) -> f32 {
    if h < 0.2 {
        return h;
    }
    let key = (x, y, world.seed, crate::world::world_get_gen(), world.dim as u8);
    if let Some(v) = WALK.with(|c| c.borrow().get(&key).copied()) {
        return v;
    }
    let th = |wx: i32, wy: i32| super::tile_h(world.get_cached(wx, wy), wx, wy);
    let near = (-5..=5).any(|dy| (-5..=5).any(|dx| th(x + dx, y + dy) < 0.2));
    let v = if !near { h } else { land_h(&local(world, x, y).at(0.5, 0.5), h) };
    WALK.with(|c| {
        let mut m = c.borrow_mut();
        if m.len() > 8192 {
            m.clear();
        }
        m.insert(key, v);
    });
    v
}

/// How far up from the water toward its own height the land stands, 0 at
/// the waterline of a graded shore and 1 inland. Carried on past the line
/// into the water, so it can be interpolated across it.
#[inline]
pub(super) fn rise(p: &Pt) -> f32 {
    let ease = |w: f32| {
        let t = (-p.sd / w).min(1.0);
        t * (2.0 - t)
    };
    // A cut bank: a face of `lip` of the height, then a rounded shoulder.
    let cut = p.lip + (1.0 - p.lip) * ease(p.sw.max(0.05));
    cut * p.steep + (1.0 - p.steep) * ease(p.width.max(0.3))
}

/// Land height at a point, graded from the height `base` of the land
/// behind it.
#[inline]
pub(super) fn land_h(p: &Pt, base: f32) -> f32 {
    p.lvl + (base - p.lvl) * rise(p)
}

/// How much of the land's own relief survives: none at the foot of a
/// beach, most of it on top of a cut bank. Read as if on land whichever
/// side the point is on.
#[inline]
pub(super) fn fade(p: &Pt) -> f32 {
    let sd = p.sd.min(-1e-4);
    let graded = smoothab(0.0, -p.width, sd);
    let cut = 1.0 - 0.55 * smoothab(-1.6, 0.0, sd);
    graded + (cut - graded) * p.steep
}

/// How much of the swell the water carries: it dies on a beach and slaps
/// a bank at full height.
#[inline]
pub(super) fn swell(p: &Pt) -> f32 {
    let g = smoothab(0.0, 0.9, p.sd);
    g + (1.0 - g) * p.steep
}

/// Ground colour on a graded shore: a strand of sand or grit above the
/// water and a damp dark band down at it. `cold` keeps the grit grey in
/// the tundra.
pub(super) fn strand(c: [f32; 3], p: &Pt, cold: f32) -> [f32; 3] {
    if p.sd > 0.0 || p.sd < -4.5 {
        return c;
    }
    let soft = 1.0 - p.steep;
    let open = smoothab(1.0, 2.4, p.width);
    let sand = soft * open * smoothab(-p.width - 0.6, -p.width * 0.5, p.sd) * 0.6;
    let damp = soft * smoothab(-1.3 - 0.15 * p.width, -0.2, p.sd);
    let s_col = [0.56 - 0.12 * cold, 0.50 - 0.06 * cold, 0.37 + 0.04 * cold];
    let d_col = [0.22 - 0.02 * cold, 0.19, 0.14 + 0.05 * cold];
    let mut o = c;
    for k in 0..3 {
        o[k] += (s_col[k] - o[k]) * sand;
        o[k] += (d_col[k] * 0.6 + o[k] * 0.4 - o[k]) * damp;
    }
    o
}

/// How much of a graded shore a point is on, 0 off it: tufts thin out
/// over it.
pub(super) fn beachy(p: &Pt) -> f32 {
    if p.sd > 0.0 {
        return 1.0;
    }
    (1.0 - p.steep) * smoothab(-p.width - 0.2, -p.width * 0.3, p.sd)
}

/// Water colour over a graded shore: the bed showing through the first
/// tile or two, lighter and greener, deepening to the water's own.
pub(super) fn shallows(c: [f32; 3], p: &Pt) -> [f32; 3] {
    if p.sd <= 0.0 {
        return c;
    }
    let soft = (1.0 - p.steep) * (1.0 - p.steep);
    let k = soft * (-p.sd / (0.35 + 0.30 * p.width)).exp() * 0.5;
    let bed = [0.30, 0.40, 0.37];
    [c[0] + (bed[0] - c[0]) * k, c[1] + (bed[1] - c[1]) * k, c[2] + (bed[2] - c[2]) * k]
}

/// What the ground is at one point: its height on its own side of the
/// waterline, the land's and the water's heights either side of it, its
/// colour and cover, and the shore field there.
#[derive(Clone, Copy)]
pub(super) struct Samp {
    pub h: f32,
    pub hl: f32,
    /// The land's height right at the waterline, for a point near it.
    pub hl0: f32,
    pub hw: f32,
    pub c: [f32; 3],
    pub gra: f32,
    pub st: f32,
    /// How much of the swell the point takes: 0 on land.
    pub wet: f32,
    pub p: Pt,
}

/// One corner of a ground facet, as the cut sees it.
#[derive(Clone, Copy, Default)]
pub(super) struct Corner {
    pub x: f32,
    pub z: f32,
    pub hl: f32,
    /// Its land height carried to the waterline: what a crossing on one
    /// of its edges stands at, so a beach meets the water exactly.
    pub hl0: f32,
    pub hw: f32,
    pub sd: f32,
    pub col: [f32; 3],
}

/// A piece of a cut facet: up to six points with their colours.
#[derive(Clone, Copy, Default)]
pub(super) struct Poly {
    pub pts: [(f32, f32, f32); 6],
    pub cols: [[f32; 3]; 6],
    pub n: usize,
    pub water: bool,
}

impl Poly {
    fn push(&mut self, p: (f32, f32, f32), c: [f32; 3]) {
        self.pts[self.n] = p;
        self.cols[self.n] = c;
        self.n += 1;
    }
}

/// A run of bank between two points on the waterline, each as
/// `(x, z, land height, water height)`, and which way the water lies.
#[derive(Clone, Copy, Default)]
pub(super) struct Face {
    pub a: (f32, f32, f32, f32),
    pub b: (f32, f32, f32, f32),
    pub nx: f32,
    pub nz: f32,
}

/// A facet the waterline crosses, cut along it.
#[derive(Default)]
pub(super) struct Cut {
    pub polys: [Poly; 3],
    pub np: usize,
    pub faces: [Face; 2],
    pub nf: usize,
}

/// Cut a facet whose corners, in order round it, are not all on one side
/// of the waterline. The crossing on each edge is interpolated from that
/// edge's two corners alone, so the facet across the edge finds the same
/// point and the mesh stays closed.
pub(super) fn cut(v: &[Corner; 4]) -> Cut {
    let wet = |c: &Corner| c.sd > 0.0;
    let mut xs: [Option<(f32, f32, f32, f32)>; 4] = [None; 4];
    for k in 0..4 {
        let (a, b) = (&v[k], &v[(k + 1) % 4]);
        if wet(a) != wet(b) {
            let t = (a.sd / (a.sd - b.sd)).clamp(0.0, 1.0);
            let hw = a.hw + (b.hw - a.hw) * t;
            // Land never dips under the water it meets: where a beach
            // runs out under a swell the two just join. A lip too low to
            // read as a bank joins too, rather than leave a crack.
            let hl = a.hl0 + (b.hl0 - a.hl0) * t;
            let hl = if hl - hw < 0.04 { hw } else { hl };
            xs[k] = Some((a.x + (b.x - a.x) * t, a.z + (b.z - a.z) * t, hl, hw));
        }
    }
    let nwet = v.iter().filter(|c| wet(c)).count();
    let saddle = nwet == 2 && wet(&v[0]) == wet(&v[2]);
    let mean = v.iter().map(|c| c.sd).sum::<f32>() * 0.25;
    let joined_wet = !saddle || mean > 0.0;
    let mut out = Cut::default();
    let face = |p: (f32, f32, f32, f32), q: (f32, f32, f32, f32), tx: f32, tz: f32| {
        let (dx, dz) = (q.0 - p.0, q.1 - p.1);
        let (mut nx, mut nz) = (dz, -dx);
        let (mx, mz) = ((p.0 + q.0) * 0.5, (p.1 + q.1) * 0.5);
        if nx * (tx - mx) + nz * (tz - mz) < 0.0 {
            nx = -nx;
            nz = -nz;
        }
        let l = (nx * nx + nz * nz).sqrt().max(1e-6);
        Face { a: p, b: q, nx: nx / l, nz: nz / l }
    };
    let y = |side: bool, l: f32, w: f32| if side { w } else { l };
    // The side that stays in one piece walks the whole rim; on a saddle
    // the other side is two corners cut off it, one triangle each.
    for side in [false, true] {
        if !saddle || side == joined_wet {
            let mut p = Poly { water: side, ..Default::default() };
            for k in 0..4 {
                let c = &v[k];
                if wet(c) == side {
                    p.push((c.x, y(side, c.hl, c.hw), c.z), c.col);
                }
                if let Some(x) = xs[k] {
                    let own = if wet(c) == side { c } else { &v[(k + 1) % 4] };
                    p.push((x.0, y(side, x.2, x.3), x.1), own.col);
                }
            }
            if p.n >= 3 {
                out.polys[out.np] = p;
                out.np += 1;
            }
        } else {
            for k in 0..4 {
                let c = &v[k];
                if wet(c) != side {
                    continue;
                }
                let (Some(xp), Some(xn)) = (xs[(k + 3) % 4], xs[k]) else { continue };
                let mut p = Poly { water: side, ..Default::default() };
                p.push((xp.0, y(side, xp.2, xp.3), xp.1), c.col);
                p.push((c.x, y(side, c.hl, c.hw), c.z), c.col);
                p.push((xn.0, y(side, xn.2, xn.3), xn.1), c.col);
                out.polys[out.np] = p;
                out.np += 1;
            }
        }
    }
    if !saddle {
        let w = v.iter().find(|c| wet(c)).copied().unwrap_or_default();
        let mut it = xs.iter().flatten();
        if let (Some(&p), Some(&q)) = (it.next(), it.next()) {
            out.faces[0] = face(p, q, w.x, w.z);
            out.nf = 1;
        }
    } else {
        for k in 0..4 {
            let c = &v[k];
            if wet(c) == joined_wet {
                continue;
            }
            if let (Some(xp), Some(xn)) = (xs[(k + 3) % 4], xs[k]) {
                // Toward the water: the corner if it is the wet one cut
                // off, away from it if it is land.
                let (tx, tz) = if wet(c) { (c.x, c.z) } else { (xp.0 + xn.0 - c.x, xp.1 + xn.1 - c.z) };
                out.faces[out.nf] = face(xp, xn, tx, tz);
                out.nf += 1;
            }
        }
    }
    out
}

/// Stand the bank up along one stretch of waterline: a face of earth from
/// the land's edge down to the water, a band of turf along its top and a
/// dark wet line along its foot. Nothing where the land comes down to
/// the water, which is every beach.
#[allow(clippy::too_many_arguments)]
pub(super) fn bank(
    t: &mut Mesh,
    cam: &Cam,
    f: &Face,
    land: [f32; 3],
    cold: f32,
    shade: &impl Fn(V3, [f32; 3], f32) -> [f32; 3],
    occ: f32,
    wx: f32,
    wz: f32,
) {
    let (a, b) = (f.a, f.b);
    let (ha, hb) = (a.2 - a.3, b.2 - b.3);
    if ha.max(hb) < 0.005 {
        return;
    }
    let n = V3::new(f.nx, 0.0, f.nz);
    // Earth, greyer in the cold, with the odd darker clod or stone.
    let grain = 0.86 + 0.24 * r01((wx * 3.0).floor() as i32, (wz * 3.0).floor() as i32, 0x5D11);
    let earth = [0.42 - 0.07 * cold, 0.33 + 0.01 * cold, 0.23 + 0.11 * cold];
    let face = [
        (earth[0] * 0.65 + land[0] * 0.35) * grain,
        (earth[1] * 0.65 + land[1] * 0.35) * grain,
        (earth[2] * 0.65 + land[2] * 0.35) * grain,
    ];
    let p = |x: f32, y: f32, z: f32| cam.project(V3::new(x, y, z));
    let lip = |h: f32| 0.045f32.min(h * 0.3);
    let foot = |h: f32| 0.05f32.min(h * 0.3);
    let (ya1, yb1) = (a.2 - lip(ha), b.2 - lip(hb));
    let (ya2, yb2) = (a.3 + foot(ha), b.3 + foot(hb));
    let mut band = |y0a: f32, y0b: f32, y1a: f32, y1b: f32, c: [f32; 3]| {
        t.quad([p(a.0, y0a, a.1), p(b.0, y0b, b.1), p(b.0, y1b, b.1), p(a.0, y1a, a.1)], shade(n, c, occ));
    };
    band(a.2, b.2, ya1, yb1, [land[0] * 0.78, land[1] * 0.80, land[2] * 0.74]);
    band(ya1, yb1, ya2, yb2, face);
    band(ya2, yb2, a.3, b.3, [face[0] * 0.42, face[1] * 0.44, face[2] * 0.50]);
}

#[cfg(test)]
mod tests {
    use crate::world::{Biome, Tile, World};

    fn wet(t: Tile) -> bool {
        super::super::tile_look(t).2 == super::super::Surf::Water
    }

    /// Frame time on shore-heavy views and a dry one, standing (tile
    /// window kept) and walking (window rebuilt every frame). Median of
    /// `n` warm frames at 1500x1000. `FISHCLI_N` overrides `n`,
    /// `FISHCLI_VIEWS` ("name:x,y;...") the views.
    #[test]
    #[ignore]
    fn shore_frame_cost() {
        use super::super::{render, Air, Marks};
        let world = World::new(0xDEAD_BEEF);
        let n: usize = std::env::var("FISHCLI_N").ok().and_then(|s| s.parse().ok()).unwrap_or(9);
        let sun = (1.0, 1.0, 1.0);
        let views = std::env::var("FISHCLI_VIEWS").unwrap_or_else(|_| "lake:140,-110;river:-123,-893;sea:0,8".into());
        let views: Vec<(String, (i32, i32))> = views.split(';').filter(|s| !s.is_empty()).map(|v| {
            let (name, at) = v.split_once(':').unwrap();
            let (x, y) = at.split_once(',').unwrap();
            (name.to_string(), (x.trim().parse().unwrap(), y.trim().parse().unwrap()))
        }).collect();
        for (name, p) in views {
            for walking in [false, true] {
                let mut ts = Vec::new();
                for i in 0..n + 3 {
                    let at = if walking { (p.0 + i as i32, p.1) } else { p };
                    let start = std::time::Instant::now();
                    let _ = render(&world, at, 1500, 1000, sun, 13.0, i as f64 * 0.37, Air::wind(0.35), Marks::default());
                    if i >= 3 {
                        ts.push(start.elapsed().as_secs_f64() * 1000.0);
                    }
                }
                ts.sort_by(|a, b| a.partial_cmp(b).unwrap());
                println!("cost {name} {} median {:.2} ms min {:.2} n {n}", if walking { "walk" } else { "stand" }, ts[n / 2], ts[0]);
            }
        }
    }

    /// The block max filter and the padded chamfer agree with brute force.
    #[test]
    fn the_filters_match_brute_force() {
        let span = 23;
        let n = span * span;
        let v: Vec<f32> = (0..n).map(|k| super::r01(k as i32, 7, 0x77)).collect();
        for r in [1, 3, 8, 30] {
            let mut a = v.clone();
            super::maxf(span, &mut a, r);
            for j in 0..span {
                for i in 0..span {
                    let mut m = 0.0f32;
                    for jj in j.saturating_sub(r)..=(j + r).min(span - 1) {
                        for ii in i.saturating_sub(r)..=(i + r).min(span - 1) {
                            m = m.max(v[jj * span + ii]);
                        }
                    }
                    assert_eq!(a[j * span + i], m, "r {r} at {i},{j}");
                }
            }
        }
        let src: Vec<bool> = v.iter().map(|&x| x > 0.93).collect();
        let (d, l) = super::chamfer(span, &src, 99.0);
        for k in 0..n {
            assert!(src[l[k] as usize]);
            let (i, j) = ((k % span) as f32, (k / span) as f32);
            let e = (0..n).filter(|&s| src[s]).map(|s| (((s % span) as f32 - i).powi(2) + ((s / span) as f32 - j).powi(2)).sqrt()).fold(f32::MAX, f32::min);
            assert!(d[k] >= e - 1e-4 && d[k] <= e * 1.09 + 1e-4, "chamfer {} vs {e} at {k}", d[k]);
        }
    }

    /// Cost of one `Field::build` over a 151-tile window, dry and half wet.
    #[test]
    #[ignore]
    fn field_build_cost() {
        let span = 151;
        let n = span * span;
        let tiles = vec![Tile::Grass; n];
        let col = vec![[0.0; 3]; n];
        for (name, wet) in [("dry", 0usize), ("half", span / 2)] {
            let hgt: Vec<f32> = (0..n).map(|k| if k % span < wet { 0.08 } else { 0.5 }).collect();
            let mut ts = Vec::new();
            let mut f = Field::default();
            for _ in 0..12 {
                let t = std::time::Instant::now();
                f.build(span, (0, 0), &hgt, &tiles, |_| false, &col);
                ts.push(t.elapsed().as_secs_f64() * 1000.0);
            }
            ts.sort_by(|a, b| a.partial_cmp(b).unwrap());
            println!("build {name} median {:.2} ms min {:.2}", ts[6], ts[0]);
        }
    }

    use super::{land_h, local, rise, Field, Pt};

    /// The zero contour of a field's `sd` round the window's middle, by
    /// marching squares at `h` tiles, chained into polylines.
    fn contour(f: &Field, r: f32, h: f32) -> Vec<Vec<(f32, f32, Pt)>> {
        let n = (2.0 * r / h) as i32;
        let pos = |i: i32, j: i32| (0.5 - r + i as f32 * h, 0.5 - r + j as f32 * h);
        let sd: Vec<f32> = (0..=n).flat_map(|j| (0..=n).map(move |i| (i, j))).map(|(i, j)| {
            let (x, z) = pos(i, j);
            f.at(x, z).sd
        }).collect();
        let s = |i: i32, j: i32| sd[(j * (n + 1) + i) as usize];
        // Crossing on an edge, keyed (i, j, axis).
        let cross = |i: i32, j: i32, ax: i32| -> Option<(f32, f32)> {
            let (i2, j2) = if ax == 0 { (i + 1, j) } else { (i, j + 1) };
            let (a, b) = (s(i, j), s(i2, j2));
            if (a > 0.0) == (b > 0.0) {
                return None;
            }
            let t = a / (a - b);
            let (p, q) = (pos(i, j), pos(i2, j2));
            Some((p.0 + (q.0 - p.0) * t, p.1 + (q.1 - p.1) * t))
        };
        let mut links: std::collections::HashMap<(i32, i32, i32), Vec<(i32, i32, i32)>> = Default::default();
        for j in 0..n {
            for i in 0..n {
                let es = [(i, j, 0), (i + 1, j, 1), (i, j + 1, 0), (i, j, 1)];
                let hit: Vec<_> = es.iter().copied().filter(|&(a, b, c)| cross(a, b, c).is_some()).collect();
                let pairs: Vec<((i32, i32, i32), (i32, i32, i32))> = match hit.len() {
                    2 => vec![(hit[0], hit[1])],
                    4 => {
                        let m = s(i, j) + s(i + 1, j) + s(i, j + 1) + s(i + 1, j + 1);
                        if (m > 0.0) == (s(i, j) > 0.0) {
                            vec![(es[0], es[1]), (es[2], es[3])]
                        } else {
                            vec![(es[3], es[0]), (es[1], es[2])]
                        }
                    }
                    _ => vec![],
                };
                for (a, b) in pairs {
                    links.entry(a).or_default().push(b);
                    links.entry(b).or_default().push(a);
                }
            }
        }
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        let keys: Vec<_> = links.keys().copied().collect();
        for start in keys {
            if seen.contains(&start) {
                continue;
            }
            // Walk back to an end, then forward along the chain.
            let mut a = start;
            let mut prev = None;
            loop {
                let nx = links[&a].iter().copied().find(|e| Some(*e) != prev);
                match nx {
                    Some(e) if e != start && links[&a].len() == 2 => {
                        prev = Some(a);
                        a = e;
                    }
                    _ => break,
                }
            }
            let mut line = Vec::new();
            let mut prev = None;
            loop {
                seen.insert(a);
                let (x, z) = cross(a.0, a.1, a.2).unwrap();
                line.push((x, z, f.at(x, z)));
                let nx = links[&a].iter().copied().find(|e| Some(*e) != prev && !seen.contains(e));
                match nx {
                    Some(e) => {
                        prev = Some(a);
                        a = e;
                    }
                    None => break,
                }
            }
            out.push(line);
        }
        out
    }

    /// Change of heading over `arc` tiles either side of each point of a
    /// line where `keep` holds, in degrees, with the point.
    fn turns(line: &[(f32, f32, Pt)], arc: f32, keep: impl Fn(f32, f32) -> bool) -> Vec<(f32, f32, f32)> {
        let mut cum = vec![0.0f32];
        for w in line.windows(2) {
            let d = ((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2)).sqrt();
            cum.push(cum.last().unwrap() + d);
        }
        let mut out = Vec::new();
        for i in 0..line.len() {
            if !keep(line[i].0, line[i].1) {
                continue;
            }
            let back = (0..i).rev().find(|&k| cum[i] - cum[k] >= arc);
            let fwd = (i + 1..line.len()).find(|&k| cum[k] - cum[i] >= arc);
            let (Some(b), Some(f)) = (back, fwd) else { continue };
            let a1 = (line[i].1 - line[b].1).atan2(line[i].0 - line[b].0);
            let a2 = (line[f].1 - line[i].1).atan2(line[f].0 - line[i].0);
            let mut d = (a2 - a1).to_degrees().abs() % 360.0;
            if d > 180.0 {
                d = 360.0 - d;
            }
            out.push((d, line[i].0, line[i].1));
        }
        out
    }

    const RIVER: (i32, i32) = (-123, -893);
    const LAKE: (i32, i32) = (140, -110);

    /// The waterline curves: no stretch of it turns through a right angle
    /// the way a stair step on the tile grid does, on a diagonal river
    /// and round a lake. Measured over 0.4 tiles either side of every
    /// point: a stair step turns 90 degrees there, and a tile grid shore
    /// is made of them. The waterline still has to go round every tile
    /// centre on its own side, so a one-tile notch can bend it hard; it
    /// may not square off, and nearly all of it must read as a curve.
    #[test]
    fn the_waterline_has_no_stair_steps() {
        let world = World::new(0xDEAD_BEEF);
        for (name, at) in [("river", RIVER), ("lake", LAKE)] {
            let f = local(&world, at.0, at.1);
            let lines = contour(&f, 7.0, 0.1);
            let len: usize = lines.iter().map(|l| l.len()).sum();
            assert!(len > 60, "{name}: no shore in view ({len} points)");
            // Away from a bridge or a jetty: where a deck meets the bank the
            // bank turns a square corner on purpose.
            let deck = |x: f32, z: f32| {
                let (tx, tz) = (at.0 + x.floor() as i32, at.1 + z.floor() as i32);
                (-1..=1).any(|dz| (-1..=1).any(|dx| matches!(world.get_cached(tx + dx, tz + dz), Tile::Dock)))
            };
            let mut all: Vec<(f32, f32, f32)> = lines.iter().flat_map(|l| turns(l, 0.4, |x, z| !deck(x, z))).collect();
            all.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
            let (worst, p95, p50) = (all[all.len() - 1], all[all.len() * 95 / 100].0, all[all.len() / 2].0);
            println!("{name}: {} points, median {p50:.1} deg, 95th percentile {p95:.1} deg, worst {:.1} deg", all.len(), worst.0);
            // A stair step turns 90 degrees at every corner and the tile
            // grid shore was nothing but corners.
            assert!(worst.0 < 75.0, "{name}: waterline squares off ({:.0} deg) at {:.1},{:.1}", worst.0, worst.1, worst.2);
            assert!(p95 < 40.0, "{name}: waterline is ragged, 95th percentile turn {p95:.0} deg");
            assert!(p50 < 12.0, "{name}: waterline is ragged, median turn {p50:.0} deg");
        }
    }

    /// A river's bank is cut: a face stands at the waterline, part of the
    /// land's height, and the rest comes down over a rounded shoulder, so
    /// the bank top is not a knife edge.
    #[test]
    fn a_river_bank_is_a_cut_face() {
        let world = World::new(0xDEAD_BEEF);
        let f = local(&world, RIVER.0, RIVER.1);
        let mut n = 0;
        for l in contour(&f, 7.0, 0.1) {
            for (_, _, p) in l {
                if p.steep < 0.95 {
                    continue;
                }
                n += 1;
                let edge = Pt { sd: -1e-3, ..p };
                assert!(rise(&edge) > 0.3, "ramp at a river bank: rise {}", rise(&edge));
                assert!(land_h(&edge, 0.58) - p.lvl > 0.15, "bank face too low");
                // Masonry, roads and decks keep a sheer drop.
                if p.lip < 0.9 {
                    assert!(rise(&Pt { sd: -0.1, ..p }) < 0.97, "bank top is a knife edge");
                }
                assert!(rise(&Pt { sd: -1.5, ..p }) > 0.97, "bank never reaches the land");
            }
        }
        assert!(n > 40, "no river bank found");
    }

    /// A lake's shore is graded: nowhere steeper than a gentle beach.
    #[test]
    fn a_lake_shore_is_graded() {
        let world = World::new(0xDEAD_BEEF);
        let f = local(&world, LAKE.0, LAKE.1);
        let mut n = 0;
        for l in contour(&f, 7.0, 0.2) {
            for (_, _, p) in l {
                if p.steep > 0.05 {
                    continue;
                }
                n += 1;
                assert!(p.width >= 1.5, "lake strand only {} tiles wide", p.width);
                let mut worst = 0.0f32;
                for k in 0..40 {
                    let (a, b) = (-(k as f32) * 0.1, -(k as f32 + 1.0) * 0.1);
                    let s = (land_h(&Pt { sd: b, ..p }, 0.58) - land_h(&Pt { sd: a, ..p }, 0.58)) / 0.1;
                    worst = worst.max(s);
                }
                assert!(worst < 0.5, "lake shore slope {worst:.2}");
            }
        }
        assert!(n > 20, "no graded lake shore found");
    }

    /// Where a figure on a shore tile stands is where the ground is drawn:
    /// the tile-level height the picker uses agrees with the renderer's
    /// own field however the renderer's window sits, and the drawn mesh,
    /// whose vertex near a tile centre is jittered off it, is within a
    /// small step of the ground at the centre.
    #[test]
    fn a_figure_on_the_shore_stands_on_the_ground() {
        let world = World::new(0xDEAD_BEEF);
        let (cx, cy) = (LAKE.0 + 7, LAKE.1 - 5);
        let r = 40i32;
        let span = (2 * r + 1) as usize;
        let n = span * span;
        let (mut hgt, mut tiles, mut riv) = (vec![0.0f32; n], vec![Tile::Grass; n], vec![false; n]);
        for j in 0..span {
            for i in 0..span {
                let (wx, wy) = (cx - r + i as i32, cy - r + j as i32);
                let t = world.get_cached(wx, wy);
                let k = j * span + i;
                hgt[k] = super::super::tile_h(t, wx, wy);
                tiles[k] = t;
                riv[k] = wet(t) && crate::world::hydro_at(wx, wy, world.seed).river() && !crate::world::lake_at(wx, wy, world.seed);
            }
        }
        let mut f = Field::default();
        f.build(span, (cx, cy), &hgt, &tiles, |k| riv[k], &vec![[0.0; 3]; n]);
        let mut checked = 0;
        for dy in -12..=12 {
            for dx in -12..=12 {
                let (x, y) = (cx + dx, cy + dy);
                let t = world.get_cached(x, y);
                let h = super::super::tile_h(t, x, y);
                let c = (dx as f32 + 0.5, dy as f32 + 0.5);
                let p = f.at(c.0, c.1);
                if wet(t) || p.sd < -3.0 || matches!(t, Tile::Dock) {
                    continue;
                }
                checked += 1;
                let drawn = land_h(&p, h);
                let picked = super::walk_ground(&world, x, y, h);
                assert!((drawn - picked).abs() < 1e-3, "tile {x},{y}: picker {picked} vs drawn {drawn}");
                for (jx, jz) in [(0.07, 0.07), (-0.07, 0.07), (0.07, -0.07), (-0.07, -0.07)] {
                    let q = f.at(c.0 + jx, c.1 + jz);
                    let step = (land_h(&q, h) - drawn).abs();
                    assert!(step < 0.05, "tile {x},{y}: mesh {step} off the ground");
                }
            }
        }
        assert!(checked > 30, "too few shore tiles ({checked})");
    }

    /// Which tiles are water and which can be walked on is the world's
    /// business and stays exactly as it was: pinned by a digest over a
    /// large area. It reads only world generation and `tile_look`, which
    /// the shore work leaves alone.
    #[test]
    fn land_and_water_are_unchanged() {
        // `get`, not `get_cached`: the shared cache is keyed by position
        // and seed only, so other tests' worlds leak into it.
        let world = World::new(0xDEAD_BEEF);
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for y in -300..100 {
            for x in -300..300 {
                let t = world.get(x, y);
                let v = (wet(t) as u64) | ((t.walkable() as u64) << 1);
                h = (h ^ v).wrapping_mul(0x100_0000_01b3);
            }
        }
        println!("digest {h:#x}");
        assert_eq!(h, GOLDEN);
    }
    const GOLDEN: u64 = 0xebd8_c509_e9cf_be25;

    /// Shore stills in one go: `FISHCLI_SHOTS="name:x,y,hour;..."`, each
    /// written to `FISHCLI_DUMP/<name>.ppm` at 1500x1000 with the people
    /// out at that hour, under the camp lens at `FISHCLI_ZOOM` if set.
    #[test]
    #[ignore]
    fn dump_shore() {
        use super::super::{render, Air, Marks};
        let mut world = World::new(0xDEAD_BEEF);
        let zoom: f32 = std::env::var("FISHCLI_ZOOM").ok().and_then(|s| s.parse().ok()).unwrap_or(1.0);
        if zoom > 1.0 {
            let mut s = (*world.camp).clone();
            s.zoom = zoom;
            world.camp = std::sync::Arc::new(s);
        }
        let dir = std::env::var("FISHCLI_DUMP").unwrap_or_else(|_| "/tmp".into());
        let shots = std::env::var("FISHCLI_SHOTS").unwrap_or_default();
        let sun_at = |hour: f32| {
            let secs = (hour.rem_euclid(24.0) * 360.0) as u64;
            let (c, a, g) = crate::gametime::sun_light(secs);
            let ch = |c: u8| (255.0 + (c as f32 - 255.0) * a.clamp(0.0, 1.0)) / 255.0 * g.clamp(0.05, 2.0);
            (ch(c.0), ch(c.1), ch(c.2))
        };
        for shot in shots.split(';').filter(|s| !s.is_empty()) {
            let (name, spec) = shot.split_once(':').unwrap();
            let v: Vec<f32> = spec.split(',').map(|t| t.trim().parse().unwrap()).collect();
            let me = (v[0] as i32, v[1] as i32);
            let tick = 7u64;
            let mut people = crate::wayfarer::sample(&world, me, tick);
            let mut town = crate::villagers::Villagers::default();
            let hour_at = |t: u64| (v[2] + (t as f32 - tick as f32) / 7200.0).rem_euclid(24.0);
            town.step(&world, me, tick, &hour_at, |_| false, |_, _| false);
            people.extend_from_slice(&town.now);
            world.people = std::sync::Arc::new(people);
            let (w, h) = (1500, 1000);
            let c = render(&world, me, w, h, sun_at(v[2]), v[2], tick as f64, Air::wind(0.3), Marks::default());
            let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
            out.extend(c.px.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]));
            std::fs::write(format!("{dir}/{name}.ppm"), out).unwrap();
        }
    }

    /// Prints the field round `FISHCLI_AT=x,y`: one row per tile row,
    /// `sd/steep/width` per tile.
    #[test]
    #[ignore]
    fn print_field() {
        let world = World::new(0xDEAD_BEEF);
        let v: Vec<i32> = std::env::var("FISHCLI_AT").unwrap_or("140,-110".into()).split(',').map(|s| s.parse().unwrap()).collect();
        let f = super::local(&world, v[0], v[1]);
        for dy in -6..=6 {
            let mut line = String::new();
            for dx in -6..=6 {
                let p = f.at(dx as f32 + 0.5, dy as f32 + 0.5);
                line += &format!("{:5.1}/{:.1}/{:.1}/{:.2}/{:.1} ", p.sd, p.steep, p.width, p.lip, p.sw);
            }
            println!("{line}");
        }
    }

    /// Prints places worth framing for shore stills: river reaches by
    /// heading, lake shores, a pond, a mouth, a lake village and cold
    /// and swampy water.
    #[test]
    #[ignore]
    fn find_shores() {
        let seed = 0xDEAD_BEEF;
        let world = World::new(seed);
        let mut straight = 0;
        let mut diag = 0;
        let mut mouth = 0;
        let mut bend = 0;
        let mut tundra = 0;
        let mut swamp = 0;
        for y in (-900..0).step_by(7) {
            for x in (-900..900).step_by(7) {
                let h = crate::world::hydro_at(x, y, seed);
                let t = world.get_cached(x, y);
                if h.river() && h.d.abs() < 0.6 && h.hw > 1.2 {
                    let a = h.vz.atan2(h.vx).to_degrees().rem_euclid(90.0);
                    if (a < 6.0 || a > 84.0) && straight < 6 {
                        straight += 1;
                        println!("straight {x},{y} hw {:.1} a {a:.0}", h.hw);
                    }
                    if (a - 45.0).abs() < 6.0 && diag < 6 {
                        diag += 1;
                        println!("diag {x},{y} hw {:.1} a {a:.0}", h.hw);
                    }
                    // Heading change over 6 tiles down the course.
                    let l = (h.vx * h.vx + h.vz * h.vz).sqrt().max(1e-6);
                    let (fx, fz) = (x + (h.vx / l * 6.0).round() as i32, y + (h.vz / l * 6.0).round() as i32);
                    let g = crate::world::hydro_at(fx, fz, seed);
                    if g.river() && bend < 6 && !crate::world::lake_at(x, y, seed) {
                        let turn = (g.vz.atan2(g.vx) - h.vz.atan2(h.vx)).to_degrees().rem_euclid(360.0);
                        let turn = turn.min(360.0 - turn);
                        if turn > 45.0 {
                            bend += 1;
                            println!("bend {x},{y} hw {:.1} turn {turn:.0}", h.hw);
                        }
                    }
                    if mouth < 6 && crate::world::lake_at(x, y, seed) {
                        mouth += 1;
                        println!("mouth {x},{y} hw {:.1}", h.hw);
                    }
                }
                if wet(t) {
                    let b = crate::world::cached_biome_at(x, y, seed);
                    let shore = [(4, 0), (-4, 0), (0, 4), (0, -4)].iter().any(|(a, b)| !wet(world.get_cached(x + a, y + b)));
                    if shore && b == Biome::Tundra && tundra < 4 {
                        tundra += 1;
                        println!("tundra {x},{y} river {}", h.river());
                    }
                    if shore && b == Biome::Swamp && swamp < 4 {
                        swamp += 1;
                        println!("swamp {x},{y} river {}", h.river());
                    }
                }
            }
        }
        // Dry: no water within 40 tiles. Pond: a still water tile whose
        // ring at 6 tiles is all land.
        let (mut dry, mut pond) = (0, 0);
        for y in (-900..0).step_by(37) {
            for x in (-900..900).step_by(37) {
                if dry < 3 && (-40..=40).step_by(4).all(|a| (-40..=40).step_by(4).all(|b| !wet(world.get_cached(x + a, y + b)))) {
                    dry += 1;
                    println!("dry {x},{y}");
                }
            }
        }
        for y in (-600..0).step_by(3) {
            for x in (-600..600).step_by(3) {
                if pond < 4 && wet(world.get_cached(x, y)) && !crate::world::hydro_at(x, y, seed).river()
                    && (-6..=6).all(|a| [(a, -6), (a, 6), (-6, a), (6, a)].iter().all(|(a, b)| !wet(world.get_cached(x + a, y + b))))
                {
                    pond += 1;
                    println!("pond {x},{y}");
                }
            }
        }
        for cy in -8..0 {
            for cx in -8..8 {
                if let Some(v) = crate::world::village_in_cell(cx, cy, seed) {
                    if v.kind == crate::world::VillageKind::Floating {
                        println!("lake village {},{}", v.ax, v.ay);
                    }
                }
            }
        }
    }
}
