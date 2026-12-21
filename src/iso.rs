//! Isometric diorama renderer for the overworld surface.
//!
//! This is a small software 3D rasteriser, not a sprite blitter. Every
//! model is generated in code: the terrain is an extruded height field of
//! per-tile boxes, props are assembled from boxes and prisms, and nothing
//! is loaded from disk. The output is an RGBA framebuffer that `kitty`
//! displays in the rectangle `WorldSurface` reserves.
//!
//! Why a rasteriser rather than pre-rendered sprites: sprites cannot cast
//! shadows onto their neighbours, cannot be lit by a moving sun, and only
//! tessellate if their silhouettes are pixel-exact. Real geometry gets all
//! three for free.
//!
//! The look is built from four pieces, in this order:
//!
//! 1. **Geometry** - flat-shaded triangles, z-buffered, orthographic
//!    camera at 45 degrees yaw. Flat shading (one normal per face) is what
//!    gives the faceted low-poly read; smooth normals would look like
//!    plastic.
//! 2. **Light** - one directional sun plus a sky ambient that is tinted
//!    opposite the sun, so unlit faces fall cool while lit faces stay
//!    warm. Shadows are a ray march across the height field in the sun's
//!    direction, which is exact for a tile world and costs a handful of
//!    array lookups per tile.
//! 3. **Resolution** - the scene is rasterised at half the target size
//!    and point-upscaled. That is what produces chunky pixels rather than
//!    a smooth render that merely contains small shapes.
//! 4. **Post** - an ordered Bayer dither against the palette, then a
//!    vignette. The dither is doing real work: it breaks up the banding
//!    that large flat-shaded faces produce under a gradient light.

use crate::world::{Biome, BuildKind, Tile, WallPart, WallTier, World};
use rayon::prelude::*;

mod bridge;
mod fauna;

// ---- camera -----------------------------------------------------------

/// Yaw of the camera around the vertical axis. 45 degrees puts tile edges
/// on the screen diagonal, which is what makes a square grid read as a
/// diamond lattice.
const YAW: f32 = std::f32::consts::FRAC_PI_4;
/// Pitch above the horizon. True isometric is 35.264 degrees; a little
/// lower reads more like a diorama viewed from a table.
const PITCH: f32 = 0.5934; // ~34 degrees

/// Pixels across one tile at 1:1. The half-resolution pass halves it.
const TILE_PX: f32 = 44.0;

/// Vertical world units per unit of tile height.
const HEIGHT_UNIT: f32 = 0.42;

/// Depth push for a backing plane that shares an edge with the surface
/// in front of it. One hundredth of a tile: far above the f32
/// interpolation error that causes the tie, and far below the thickness
/// of anything it could wrongly sink into.
const BACKING_BIAS: f32 = 0.01;

#[derive(Clone, Copy)]
struct V3 {
    x: f32,
    y: f32,
    z: f32,
}

impl V3 {
    fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }
    fn sub(self, o: V3) -> V3 {
        V3::new(self.x - o.x, self.y - o.y, self.z - o.z)
    }
    fn cross(self, o: V3) -> V3 {
        V3::new(
            self.y * o.z - self.z * o.y,
            self.z * o.x - self.x * o.z,
            self.x * o.y - self.y * o.x,
        )
    }
    fn dot(self, o: V3) -> f32 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }
    fn norm(self) -> V3 {
        let l = self.dot(self).sqrt().max(1e-6);
        V3::new(self.x / l, self.y / l, self.z / l)
    }
}

/// Orthographic isometric camera. World space is x east, y up, z south.
#[derive(Clone, Copy)]
struct Cam {
    /// Screen-space basis, premultiplied by the pixel scale.
    rx: V3,
    ry: V3,
    /// View direction, used only as the depth axis.
    rz: V3,
    cx: f32,
    cy: f32,
    origin: V3,
}

impl Cam {
    fn new(w: f32, h: f32, scale: f32, origin: V3) -> Self {
        let (sy, cyw) = YAW.sin_cos();
        let (sp, cp) = PITCH.sin_cos();
        // Right vector lies in the ground plane, perpendicular to the yaw.
        let rx = V3::new(cyw, 0.0, -sy);
        // Up vector is the world up tilted back by the pitch.
        let ry = V3::new(-sy * sp, cp, -cyw * sp);
        // Negated: rx x ry points away from the viewer, so without this
        // raising a point *increased* its depth and anything standing on
        // the ground lost the z-test to the ground itself.
        let c = rx.cross(ry).norm();
        let rz = V3::new(-c.x, -c.y, -c.z);
        Self {
            rx,
            ry,
            rz,
            cx: w * 0.5,
            cy: h * 0.5,
            origin,
        }
        .scaled(scale)
    }

    /// Put the screen centre on the world's pixel grid.
    ///
    /// `origin` is relative to `tile`, the player's tile, and slides
    /// continuously with the walk. Rasterised as is, every world point
    /// lands at a new sub-pixel phase each frame and every edge and
    /// outline flickers. This moves the centre by under half a pixel so
    /// a world point's screen position is `cx + world . r` minus a whole
    /// number, the same phase on every frame. Worked in f64 off the
    /// absolute position: a tile step is 14 and two thirds pixels, so the
    /// phase has to come from where the eye is in the world, not from
    /// the slide alone. Returns that whole-pixel camera offset, which
    /// anchors the dither to the world too.
    fn snap(&mut self, tile: (i32, i32)) -> ((i64, i64), (f32, f32)) {
        let o = [
            tile.0 as f64 + self.origin.x as f64,
            self.origin.y as f64,
            tile.1 as f64 + self.origin.z as f64,
        ];
        let dot = |r: V3| o[0] * r.x as f64 + o[1] * r.y as f64 + o[2] * r.z as f64;
        let (px, py) = (dot(self.rx), dot(self.ry));
        let (fx, fy) = ((px - px.round()) as f32, (py - py.round()) as f32);
        self.cx += fx;
        self.cy -= fy;
        ((px.round() as i64, py.round() as i64), (fx, fy))
    }

    fn scaled(mut self, s: f32) -> Self {
        self.rx = V3::new(self.rx.x * s, self.rx.y * s, self.rx.z * s);
        self.ry = V3::new(self.ry.x * s, self.ry.y * s, self.ry.z * s);
        self
    }

    /// World point to (screen x, screen y, depth). Depth grows away from
    /// the camera, so the z-test is a plain "smaller wins".
    fn project(&self, p: V3) -> (f32, f32, f32) {
        let d = p.sub(self.origin);
        (
            self.cx + d.x * self.rx.x + d.y * self.rx.y + d.z * self.rx.z,
            self.cy - (d.x * self.ry.x + d.y * self.ry.y + d.z * self.ry.z),
            d.x * self.rz.x + d.y * self.rz.y + d.z * self.rz.z,
        )
    }
}

// ---- framebuffer ------------------------------------------------------

pub struct Canvas {
    pub w: i32,
    pub h: i32,
    pub px: Vec<u8>,
}

struct Target {
    w: i32,
    h: i32,
    col: Vec<[f32; 3]>,
    depth: Vec<f32>,
    /// The shadow pass's coverage mask, kept for reuse.
    mask: Vec<(f32, f32)>,
    /// The sky the buffers still owe a clear to. The first `fill` clears
    /// each band just before it draws there, while it is in cache;
    /// anything else that touches the buffers first settles it.
    unclear: Option<[f32; 3]>,
}

type FrameBufs = (Vec<[f32; 3]>, Vec<f32>, Vec<(f32, f32)>);

/// The tile window of the last frame. See its use in `render_into`.
/// A rendering thread's meshes, between frames: ground, scatter, props
/// and prop shadows. Rebuilt in place every frame rather than allocated
/// on the workers and freed on this thread, which was thousands of
/// frees at the end of every frame, serial.
#[derive(Default)]
struct MeshPool {
    g: Vec<Mesh>,
    s: Vec<Mesh>,
    o: Vec<Mesh>,
    sh: Vec<Mesh>,
    gl: Vec<Mesh>,
}

/// `n` meshes, emptied, out of `pool`.
fn meshes(mut pool: Vec<Mesh>, n: usize) -> Vec<Mesh> {
    pool.truncate(n);
    pool.resize_with(n, Mesh::default);
    pool
}

#[derive(Default)]
struct TileWin {
    key: Option<((i32, i32), i32, u32, Dimension, u64)>,
    hgt: Vec<f32>,
    occh: Vec<f32>,
    cragh: Vec<f32>,
    col: Vec<[f32; 3]>,
    surf: Vec<Surf>,
    tiles: Vec<Tile>,
    road: Vec<Option<crate::world::RoadCell>>,
    folk: Vec<Option<&'static crate::npc::Npc>>,
    /// What the hydrography says of each water tile: see `crate::hydro`.
    flow: Vec<crate::hydro::HTile>,
    dist: Vec<f32>,
    expo: Vec<f32>,
    fet: Vec<f32>,
    vbase: Vec<VBase>,
    sbase: Vec<SBase>,
}

/// The static half of a scatter spot, kept with the tile window and
/// filled in lazily like `VBase`.
#[derive(Clone, Copy, Default)]
struct SBase {
    /// 0: nothing yet, 1: position, 2: what it grows, and for a spot
    /// that grows something, its colour and land relief.
    state: u8,
    stone: bool,
    bush: bool,
    tuft: bool,
    /// `land` and `col` are filled in.
    kept: bool,
    fx: f32,
    fz: f32,
    h: f32,
    wet: f32,
    sd: f32,
    arid: f32,
    land: f32,
    col: [f32; 3],
}

/// The static half of a ground vertex, kept with the tile window and
/// filled in lazily, the first frame the vertex is on screen.
#[derive(Clone, Copy, Default)]
struct VBase {
    /// 0: nothing yet, 1: position, 2: position and sample.
    state: u8,
    fx: f32,
    fz: f32,
    h: f32,
    col: [f32; 3],
    wet: f32,
    land: f32,
}

thread_local! {
    /// A rendering thread's framebuffers, between frames. See
    /// `Target::new`.
    static FRAME_BUFS: std::cell::Cell<Option<FrameBufs>> = const { std::cell::Cell::new(None) };
    static TILE_WIN: std::cell::Cell<Option<TileWin>> = const { std::cell::Cell::new(None) };
    static MESH_POOL: std::cell::Cell<Option<MeshPool>> = const { std::cell::Cell::new(None) };
}

impl Drop for Target {
    fn drop(&mut self) {
        let bufs = (
            std::mem::take(&mut self.col),
            std::mem::take(&mut self.depth),
            std::mem::take(&mut self.mask),
        );
        FRAME_BUFS.with(|b| b.set(Some(bufs)));
    }
}

/// Primitives binned by band: `rows` per band, `nb` bands, and per run
/// of meshes the primitives touching each band, in order.
struct Binned<'a> {
    rows: usize,
    nb: usize,
    parts: Vec<Part<'a>>,
}

/// One mesh's primitives in band order.
struct Part<'a> {
    v: &'a [Prim],
    s: std::borrow::Cow<'a, Sealed>,
}

impl<'a> Part<'a> {
    fn band(&self, b: usize) -> impl Iterator<Item = &'a Prim> + '_ {
        let v = self.v;
        self.s.idx[self.s.off[b] as usize..self.s.off[b + 1] as usize]
            .iter()
            .map(move |&i| &v[i as usize])
    }
    fn band_empty(&self, b: usize) -> bool {
        self.s.off[b] == self.s.off[b + 1]
    }
}

/// A mesh's primitives sorted by the framebuffer bands they touch: band
/// `b` is `idx[off[b]..off[b + 1]]`, in mesh order. A counting sort, into
/// one allocation.
#[derive(Clone, Default)]
struct Sealed {
    rows: usize,
    nb: usize,
    off: Vec<u32>,
    idx: Vec<u32>,
    /// Scratch for the sort, kept with the rest.
    at: Vec<u32>,
}

impl Sealed {
    fn of(v: &[Prim], bands: (usize, usize)) -> Self {
        let mut s = Self::default();
        s.refill(v, bands);
        s
    }

    /// `of`, into this one's buffers, so a mesh kept between frames
    /// sorts without allocating.
    fn refill(&mut self, v: &[Prim], (rows, nb): (usize, usize)) {
        let span = |p: &Prim| -> Option<(usize, usize)> {
            let g = p.pen() / 3.0;
            let top = (p.a.1.min(p.b.1).min(p.c.1) - g).floor().max(0.0) as usize / rows;
            if top >= nb {
                return None;
            }
            let bot = ((p.a.1.max(p.b.1).max(p.c.1) + g).ceil().max(0.0) as usize / rows).min(nb - 1);
            Some((top, bot))
        };
        let Self { off, idx, at, .. } = self;
        off.clear();
        off.resize(nb + 1, 0);
        for p in v {
            if let Some((top, bot)) = span(p) {
                for c in &mut off[top + 1..=bot + 1] {
                    *c += 1;
                }
            }
        }
        for b in 0..nb {
            off[b + 1] += off[b];
        }
        at.clear();
        at.extend_from_slice(&off[..nb]);
        idx.clear();
        idx.resize(off[nb] as usize, 0);
        for (i, p) in v.iter().enumerate() {
            if let Some((top, bot)) = span(p) {
                for c in &mut at[top..=bot] {
                    idx[*c as usize] = i as u32;
                    *c += 1;
                }
            }
        }
        (self.rows, self.nb) = (rows, nb);
    }
}

/// A horizontal slice of the framebuffer, and the thing the rasteriser
/// actually writes to.
///
/// Filling is the dominant cost of a frame - more than building the
/// geometry - and it is the one part that cannot be divided by splitting
/// the *work*, because two triangles can land on the same pixel. Splitting
/// the *framebuffer* instead works: a band owns a disjoint run of rows, so
/// bands never contend, and order inside a band is untouched, which is
/// what keeps the blended primitives compositing exactly as a serial fill
/// would.
struct Band<'a> {
    w: i32,
    /// First row this band owns, in framebuffer coordinates.
    y0: i32,
    h: i32,
    col: &'a mut [[f32; 3]],
    depth: &'a mut [f32],
}

impl Target {
    /// Pixels where any of `prims`' opaque triangles is what the frame
    /// actually shows: covered, and at the depth that won. Used to find
    /// the visible silhouette of one object after the whole frame is
    /// drawn, by rebuilding just that object and testing it against the
    /// finished depth buffer.
    fn cover(&self, prims: &[Prim]) -> Vec<bool> {
        debug_assert!(self.unclear.is_none());
        let mut mask = vec![false; (self.w * self.h) as usize];
        for p in prims.iter().filter(|p| p.alpha < 0.0) {
            let (a, b, c) = (p.a, p.b, p.c);
            let min_x = a.0.min(b.0).min(c.0).floor().max(0.0) as i32;
            let max_x = (a.0.max(b.0).max(c.0).ceil() as i32).min(self.w - 1);
            let min_y = a.1.min(b.1).min(c.1).floor().max(0.0) as i32;
            let max_y = (a.1.max(b.1).max(c.1).ceil() as i32).min(self.h - 1);
            let area = (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
            if min_x > max_x || min_y > max_y || area.abs() < 1e-6 {
                continue;
            }
            let inv = 1.0 / area;
            for y in min_y..=max_y {
                let py = y as f32 + 0.5;
                for x in min_x..=max_x {
                    let px = x as f32 + 0.5;
                    let w0 = ((b.0 - a.0) * (py - a.1) - (b.1 - a.1) * (px - a.0)) * inv;
                    let w1 = ((c.0 - b.0) * (py - b.1) - (c.1 - b.1) * (px - b.0)) * inv;
                    let w2 = ((a.0 - c.0) * (py - c.1) - (a.1 - c.1) * (px - c.0)) * inv;
                    if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                        continue;
                    }
                    let d = a.2 * w1 + b.2 * w2 + c.2 * w0 + p.bias;
                    let i = (y * self.w + x) as usize;
                    if d <= self.depth[i] + 1e-3 {
                        mask[i] = true;
                    }
                }
            }
        }
        mask
    }

    /// Paint a one-pixel line round the outside of `mask`.
    fn outline(&mut self, mask: &[bool], rgb: [f32; 3]) {
        self.settle();
        let (w, h) = (self.w as usize, self.h as usize);
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                if mask[i] {
                    continue;
                }
                let near = (x > 0 && mask[i - 1])
                    || (x + 1 < w && mask[i + 1])
                    || (y > 0 && mask[i - w])
                    || (y + 1 < h && mask[i + w]);
                if near {
                    self.col[i] = rgb;
                }
            }
        }
    }

    /// The buffers come out of a per-thread pool and go back on drop.
    /// Allocated fresh, a frame's few megabytes were handed back to the
    /// kernel at the end and faulted in again at the start of the next,
    /// on every core at once, and the page-fault and scheduler locks that
    /// contended over were a fifth of the frame. The clear is deferred:
    /// see `unclear`.
    fn new(w: i32, h: i32, sky: [f32; 3]) -> Self {
        let n = (w.max(0) * h.max(0)) as usize;
        let (mut col, mut depth, mask) = FRAME_BUFS.with(|b| b.take()).unwrap_or_default();
        col.resize(n, sky);
        depth.resize(n, f32::INFINITY);
        Self { w, h, col, depth, mask, unclear: Some(sky) }
    }

    /// Pay a deferred clear, for a caller that is not `fill`.
    fn settle(&mut self) {
        if let Some(sky) = self.unclear.take() {
            self.col.par_chunks_mut(4096).for_each(|c| c.fill(sky));
            self.depth.par_chunks_mut(4096).for_each(|d| d.fill(f32::INFINITY));
        }
    }

    /// The whole framebuffer as one band, for the serial callers.
    fn whole(&mut self) -> Band<'_> {
        self.settle();
        Band {
            w: self.w,
            y0: 0,
            h: self.h,
            col: &mut self.col,
            depth: &mut self.depth,
        }
    }

    fn tri(&mut self, a: (f32, f32, f32), b: (f32, f32, f32), c: (f32, f32, f32), rgb: [f32; 3]) {
        self.whole().tri(a, b, c, rgb);
    }

    fn quad(&mut self, p: [(f32, f32, f32); 4], rgb: [f32; 3]) {
        self.whole().quad(p, rgb);
    }

    fn quad_blend(&mut self, p: [(f32, f32, f32); 4], rgb: [f32; 3], alpha: f32) {
        self.whole().quad_blend(p, rgb, alpha);
    }

    fn quad_behind(&mut self, p: [(f32, f32, f32); 4], rgb: [f32; 3]) {
        self.whole().quad_behind(p, rgb);
    }

    /// The row bands a pass with `per_worker` bands per worker splits
    /// the framebuffer into, as (rows per band, bands).
    ///
    /// `per_worker` bands per worker, so the pool can steal: the geometry
    /// is not spread evenly down the screen - a stand of trees or a wall
    /// puts most of a frame's triangles in a few rows. It is a parameter
    /// because a pass made of large primitives wants few bands: a
    /// primitive is binned once per band it crosses.
    fn bands(&self, per_worker: usize) -> (usize, usize) {
        let threads = rayon::current_num_threads().max(1);
        let rows = (self.h.max(1) as usize).div_ceil(threads * per_worker).max(1);
        (rows, (self.h.max(1) as usize).div_ceil(rows))
    }

    /// Bin the primitives of an ordered list of meshes by the bands they
    /// touch, so a band reads only its own.
    ///
    /// A mesh built for this pass arrives sealed: its builder sorted it
    /// while its primitives were still hot in that worker's cache, and
    /// binning is then free. Anything else is sealed here, in parallel.
    fn bin<'a>(&self, meshes: &'a [Mesh], per_worker: usize) -> Binned<'a> {
        let (rows, nb) = self.bands(per_worker);
        let part = |m: &'a Mesh| match &m.sealed {
            Some(s) if s.rows == rows && s.nb == nb => Part { v: &m.v, s: std::borrow::Cow::Borrowed(s) },
            _ => Part { v: &m.v, s: std::borrow::Cow::Owned(Sealed::of(&m.v, (rows, nb))) },
        };
        let ready = |m: &Mesh| m.sealed.as_ref().is_some_and(|s| s.rows == rows && s.nb == nb);
        let live = |m: &&Mesh| !m.v.is_empty();
        let parts = if meshes.iter().filter(live).all(ready) {
            meshes.iter().filter(live).map(part).collect()
        } else {
            meshes.par_iter().filter(live).map(part).collect()
        };
        Binned { rows, nb, parts }
    }

    /// Fill an ordered list of meshes across the pool, by band.
    fn fill(&mut self, meshes: &[Mesh]) {
        if self.h <= 0 {
            return;
        }
        let Binned { rows, nb, parts } = self.bin(meshes, FILL_PW);
        let w = self.w;
        let chunk = rows * w as usize;
        let unclear = self.unclear.take();
        if unclear.is_some() {
            debug_assert!(nb * chunk >= self.col.len());
        }
        self.col
            .par_chunks_mut(chunk)
            .zip(self.depth.par_chunks_mut(chunk))
            .take(nb)
            .enumerate()
            .for_each(|(bi, (col, depth))| {
                if let Some(sky) = unclear {
                    col.fill(sky);
                    depth.fill(f32::INFINITY);
                }
                let mut band = Band {
                    w,
                    y0: (bi * rows) as i32,
                    h: (col.len() / w as usize) as i32,
                    col,
                    depth,
                };
                for p in parts.iter().flat_map(|part| part.band(bi)) {
                    if p.alpha < 0.0 {
                        band.tri_bias(p.a, p.b, p.c, p.rgb, p.bias);
                    } else {
                        band.tri_blend(p.a, p.b, p.c, p.rgb, p.alpha, p.strict);
                    }
                }
            });
    }

    /// Lay the projected prop shadows over whatever has been drawn so
    /// far.
    ///
    /// Shadows are *unioned*, not composited. Two trees whose shadows
    /// cross throw one shadow, not a black hole where they meet, and a
    /// run of wall throws one shadow rather than one per tile. Alpha
    /// blending cannot say that, because every overlap compounds, so
    /// the footprints go into a coverage mask first and the mask is
    /// folded into the frame once.
    ///
    /// The mask carries two numbers per pixel: how much shadow has
    /// landed on it, and the strongest single footprint that reached
    /// it. Coverage accumulates and is capped at that strongest one,
    /// which is what a plain max cannot do. A footprint arrives as
    /// triangles - a fan for a blob, two per quad for a box - and with
    /// partial edge coverage the two halves of a pixel on a seam
    /// *inside* a footprint each report about half of it. A max would
    /// leave that pixel at half strength, which draws every one of
    /// those internal seams as a pale line through the shadow; adding
    /// them puts the pixel back at full. The cap is what keeps the
    /// union a union, so two whole shadows crossing still make one.
    ///
    /// That pays for itself twice over: it also frees a footprint from
    /// having to be one tidy non-overlapping polygon, which is what
    /// lets a building's shadow be a run of overlapping squares and a
    /// penumbra be a second ring laid over the umbra.
    ///
    /// Called between the ground and the props on purpose. The props
    /// are opaque and drawn afterwards, so they paint over any shadow
    /// that reaches them and a wall is never seen wearing its own.
    fn shadow(&mut self, meshes: &[Mesh], mul: [f32; 3]) {
        self.settle();
        if self.h <= 0 || meshes.iter().all(|m| m.v.is_empty()) {
            return;
        }
        // Two bands a worker, not the eight the opaque fill uses. A
        // shadow is one of the largest primitives in the frame and
        // every band it crosses is another entry in the bin; at the
        // fill's band height a single tree shadow landed in a dozen of
        // them, and binning them - which is serial - cost more than the
        // whole rasterisation it was arranging.
        let Binned { rows, nb, parts } = self.bin(meshes, SHADOW_PW);
        let w = self.w;
        let chunk = rows * w as usize;
        // Coverage and cap interleaved, because every write touches
        // both: two buffers would be two cache lines per pixel. Kept
        // between frames, and cleared band by band below where it is
        // used, rather than allocated and faulted in afresh.
        let mut mask = std::mem::take(&mut self.mask);
        mask.resize((self.w * self.h) as usize, (0.0, 0.0));
        mask.par_chunks_mut(chunk)
            .zip(self.depth.par_chunks(chunk))
            .zip(self.col.par_chunks_mut(chunk))
            .take(nb)
            .enumerate()
            .for_each(|(bi, ((mask, depth), col))| {
                if parts.iter().all(|part| part.band_empty(bi)) {
                    return;
                }
                let y0 = (bi * rows) as i32;
                let h = (mask.len() / w as usize) as i32;
                // Columns this band's footprints can reach. The clear and
                // the fold below are passes over the band, and most bands
                // have shadows in a part of their width, not all of it.
                let (mut lo, mut hi) = (w, 0i32);
                for p in parts.iter().flat_map(|part| part.band(bi)) {
                    let g = p.pen() / 3.0;
                    lo = lo.min((p.a.0.min(p.b.0).min(p.c.0) - g).floor().max(0.0) as i32);
                    hi = hi.max(((p.a.0.max(p.b.0).max(p.c.0) + g).ceil() as i32).min(w - 1));
                }
                if lo > hi {
                    return;
                }
                let (lo, span) = (lo as usize, (hi - lo + 1) as usize);
                for r in 0..h as usize {
                    let row = r * w as usize + lo;
                    mask[row..row + span].fill((0.0, 0.0));
                }
                for p in parts.iter().flat_map(|part| part.band(bi)) {
                    tri_mask(mask, depth, w, y0, h, p.a, p.b, p.c, p.alpha, p.pen());
                }
                // Folded in band by band while the mask is still hot in
                // cache, rather than as a second pass over the frame.
                for r in 0..h as usize {
                    let row = r * w as usize + lo;
                    for (c, m) in col[row..row + span]
                        .iter_mut()
                        .zip(mask[row..row + span].iter())
                    {
                        if m.0 > 0.002 {
                            for k in 0..3 {
                                c[k] *= 1.0 + (mul[k] - 1.0) * m.0;
                            }
                        }
                    }
                }
            });
        self.mask = mask;
    }
}

/// A falling drop or flake, as the two screen points it is drawn
/// between.
#[derive(Clone, Copy)]
struct Fleck {
    a: (f32, f32, f32),
    b: (f32, f32, f32),
    rgb: [f32; 3],
    alpha: f32,
    half: f32,
}

/// A splash ring, as the screen ellipse it projects to.
#[derive(Clone, Copy)]
struct Ring {
    cx: f32,
    cy: f32,
    rx: f32,
    ry: f32,
    d: f32,
    rgb: [f32; 3],
    alpha: f32,
    thick: f32,
}

impl Target {
    /// Lay the weather over the finished frame: the rings where it
    /// landed first, then what is still falling.
    ///
    /// Split by framebuffer rows like `fill`, but without the binning
    /// pass. Binning costs a push per band a primitive crosses and
    /// these are the smallest primitives in the frame - a streak
    /// crosses one band, a ring lives inside one pixel row more often
    /// than not - so a band testing every primitive's row range is
    /// fewer operations than building the bins would be, and it
    /// allocates nothing.
    fn weather(&mut self, rings: &[Ring], flecks: &[Fleck]) {
        self.settle();
        if self.h <= 0 || (rings.is_empty() && flecks.is_empty()) {
            return;
        }
        let want = rayon::current_num_threads().max(1) * 2;
        let rows = (self.h as usize).div_ceil(want).max(1);
        let w = self.w;
        let chunk = rows * w as usize;
        self.col
            .par_chunks_mut(chunk)
            .zip(self.depth.par_chunks_mut(chunk))
            .enumerate()
            .for_each(|(bi, (col, depth))| {
                let y0 = (bi * rows) as i32;
                let h = (col.len() / w as usize) as i32;
                let mut band = Band {
                    w,
                    y0,
                    h,
                    col,
                    depth,
                };
                for r in rings {
                    if r.cy + r.ry + r.thick < y0 as f32
                        || r.cy - r.ry - r.thick > (y0 + h) as f32
                    {
                        continue;
                    }
                    band.ring(r.cx, r.cy, r.rx, r.ry, r.d, r.rgb, r.alpha, r.thick);
                }
                for f in flecks {
                    if f.a.1.max(f.b.1) < y0 as f32 || f.a.1.min(f.b.1) > (y0 + h) as f32 {
                        continue;
                    }
                    band.streak(f.a, f.b, f.rgb, f.alpha, f.half);
                }
            });
    }
}

/// How much nearer than the surface it lands on a shadow footprint may
/// be before it is treated as floating in front of it, in depth units.
///
/// The footprint is a coarse polygon dropped onto the same ground the
/// terrain mesh is built from, so the two agree to within the relief
/// between their vertices and no closer. Too tight and a shadow breaks
/// up into holes over rough ground; too loose and it climbs the front of
/// anything short standing in it.
///
/// Loose enough to take in a grass tuft. Only the ground and the scatter
/// are down when shadows are drawn, and a tuft standing in a shadow is in
/// it: at the tighter figure the tall ones stayed sunlit, as bright green
/// specks across every shadow in a field.
const SHADOW_SLACK: f32 = 0.34;

/// `dst.copy_from_slice(src)`, but with non-temporal stores where it can.
/// The frame goes to shared memory for the terminal to read later, from
/// another process; carried through this core's cache it only evicts the
/// next frame's working set.
fn stream_copy(dst: &mut [u8], src: &[u8]) {
    assert_eq!(dst.len(), src.len());
    #[cfg(target_arch = "x86_64")]
    {
        use std::arch::x86_64::{__m128i, _mm_loadu_si128, _mm_sfence, _mm_stream_si128};
        let head = dst.as_ptr().align_offset(16).min(dst.len());
        dst[..head].copy_from_slice(&src[..head]);
        let body = (dst.len() - head) / 16 * 16;
        // SAFETY: `head` aligns the destination to 16 bytes, both ranges
        // are in bounds, and SSE2 is baseline on x86_64.
        unsafe {
            let (d, s) = (dst.as_mut_ptr().add(head), src.as_ptr().add(head));
            for i in (0..body).step_by(16) {
                _mm_stream_si128(d.add(i).cast::<__m128i>(), _mm_loadu_si128(s.add(i).cast::<__m128i>()));
            }
            _mm_sfence();
        }
        dst[head + body..].copy_from_slice(&src[head + body..]);
    }
    #[cfg(not(target_arch = "x86_64"))]
    dst.copy_from_slice(src);
}

/// The body of `Band::tri_bias`'s row loop, eight pixels at a time, the
/// last group masked to the span; returns how many pixels it covered (all
/// of them, or none without AVX2), and the scalar loop does the rest. Same arithmetic
/// in the same order (a multiply then an add, never fused), so a pixel
/// comes out bit for bit as the scalar loop would make it.
#[allow(clippy::too_many_arguments)]
#[inline]
fn span8(
    dep: &mut [f32],
    col: &mut [[f32; 3]],
    x0: i32,
    w_row: [f32; 3],
    gx: [f32; 3],
    d_row: f32,
    dgx: f32,
    rgb: [f32; 3],
) -> usize {
    #[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
    {
        use std::arch::x86_64::*;
        let n = dep.len();
        // SAFETY: AVX2 is enabled at compile time, and every load and
        // store is masked to lanes k + i < n = dep.len().
        unsafe {
            let lane = _mm256_setr_epi32(0, 1, 2, 3, 4, 5, 6, 7);
            let (r0, r1, r2) = (_mm256_set1_ps(w_row[0]), _mm256_set1_ps(w_row[1]), _mm256_set1_ps(w_row[2]));
            let (g0, g1, g2) = (_mm256_set1_ps(gx[0]), _mm256_set1_ps(gx[1]), _mm256_set1_ps(gx[2]));
            let (dr, dg) = (_mm256_set1_ps(d_row), _mm256_set1_ps(dgx));
            let zero = _mm256_setzero_ps();
            let mut k = 0;
            while k < n {
                let inside = _mm256_cmpgt_epi32(_mm256_set1_epi32((n - k) as i32), lane);
                let fx = _mm256_cvtepi32_ps(_mm256_add_epi32(_mm256_set1_epi32(x0 + k as i32), lane));
                let w0 = _mm256_add_ps(r0, _mm256_mul_ps(g0, fx));
                let w1 = _mm256_add_ps(r1, _mm256_mul_ps(g1, fx));
                let w2 = _mm256_add_ps(r2, _mm256_mul_ps(g2, fx));
                let d = _mm256_add_ps(dr, _mm256_mul_ps(dg, fx));
                let p = dep.as_mut_ptr().add(k);
                let old = _mm256_maskload_ps(p, inside);
                let m = _mm256_and_ps(
                    _mm256_and_ps(_mm256_cmp_ps::<_CMP_GE_OQ>(w0, zero), _mm256_cmp_ps::<_CMP_GE_OQ>(w1, zero)),
                    _mm256_and_ps(_mm256_cmp_ps::<_CMP_GE_OQ>(w2, zero), _mm256_cmp_ps::<_CMP_LT_OQ>(d, old)),
                );
                let m = _mm256_and_ps(m, _mm256_castsi256_ps(inside));
                let mut bits = _mm256_movemask_ps(m) as u32;
                if bits != 0 {
                    _mm256_maskstore_ps(p, _mm256_castps_si256(m), d);
                    while bits != 0 {
                        col[k + bits.trailing_zeros() as usize] = rgb;
                        bits &= bits - 1;
                    }
                }
                k += 8;
            }
            return n;
        }
    }
    #[allow(unreachable_code)]
    {
        let _ = (dep, col, x0, w_row, gx, d_row, dgx, rgb);
        0
    }
}

/// `tri_mask`'s pixel loop, eight pixels at a time: edges, depth and
/// coverage in vectors, then the accumulation, scalar, for the lanes that
/// take any. Same operations in the same order as the scalar loop, so the
/// mask comes out bit for bit the same. Returns how many pixels it
/// covered: all of them, or none without AVX2.
#[allow(clippy::too_many_arguments)]
#[inline]
fn mask8(
    mask: &mut [(f32, f32)],
    depth: &[f32],
    x0: i32,
    w_row: [f32; 3],
    gx: [f32; 3],
    d_row: f32,
    dgx: f32,
    sc: [f32; 3],
    half: [f32; 3],
    amount: f32,
    steps: f32,
) -> usize {
    #[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
    {
        use std::arch::x86_64::*;
        let n = depth.len();
        // SAFETY: AVX2 is enabled at compile time; the depth load is
        // masked to lanes k + i < n, and the scalar writes are indexed
        // only by lanes that passed that mask.
        unsafe {
            let lane = _mm256_setr_epi32(0, 1, 2, 3, 4, 5, 6, 7);
            let r = [_mm256_set1_ps(w_row[0]), _mm256_set1_ps(w_row[1]), _mm256_set1_ps(w_row[2])];
            let g = [_mm256_set1_ps(gx[0]), _mm256_set1_ps(gx[1]), _mm256_set1_ps(gx[2])];
            let s = [_mm256_set1_ps(sc[0]), _mm256_set1_ps(sc[1]), _mm256_set1_ps(sc[2])];
            let hf = [_mm256_set1_ps(half[0]), _mm256_set1_ps(half[1]), _mm256_set1_ps(half[2])];
            let (dr, dg) = (_mm256_set1_ps(d_row), _mm256_set1_ps(dgx));
            let (zero, one, mid) = (_mm256_setzero_ps(), _mm256_set1_ps(1.0), _mm256_set1_ps(0.5));
            let mut covs = [0.0f32; 8];
            let mut k = 0;
            while k < n {
                let inside = _mm256_cmpgt_epi32(_mm256_set1_epi32((n - k) as i32), lane);
                let fx = _mm256_cvtepi32_ps(_mm256_add_epi32(_mm256_set1_epi32(x0 + k as i32), lane));
                let mut full = _mm256_castsi256_ps(_mm256_set1_epi32(-1));
                let mut f = one;
                for j in 0..3 {
                    let e = _mm256_add_ps(r[j], _mm256_mul_ps(g[j], fx));
                    full = _mm256_and_ps(full, _mm256_cmp_ps::<_CMP_GE_OQ>(e, hf[j]));
                    let c = _mm256_add_ps(_mm256_mul_ps(e, s[j]), mid);
                    f = _mm256_min_ps(f, _mm256_min_ps(_mm256_max_ps(c, zero), one));
                }
                if steps > 0.0 {
                    let st = _mm256_set1_ps(steps);
                    let r = _mm256_round_ps::<{ _MM_FROUND_TO_NEAREST_INT | _MM_FROUND_NO_EXC }>(_mm256_mul_ps(f, st));
                    f = _mm256_div_ps(r, st);
                }
                let cov = _mm256_blendv_ps(f, one, full);
                let d = _mm256_add_ps(dr, _mm256_mul_ps(dg, fx));
                let old = _mm256_maskload_ps(depth.as_ptr().add(k), inside);
                let m = _mm256_and_ps(
                    _mm256_and_ps(_mm256_cmp_ps::<_CMP_GT_OQ>(cov, zero), _mm256_cmp_ps::<_CMP_LE_OQ>(d, old)),
                    _mm256_castsi256_ps(inside),
                );
                let mut bits = _mm256_movemask_ps(m) as u32;
                if bits != 0 {
                    _mm256_storeu_ps(covs.as_mut_ptr(), cov);
                    while bits != 0 {
                        let i = bits.trailing_zeros() as usize;
                        let mm = &mut mask[k + i];
                        mm.1 = mm.1.max(amount);
                        mm.0 = (mm.0 + amount * covs[i]).min(mm.1);
                        bits &= bits - 1;
                    }
                }
                k += 8;
            }
            return n;
        }
    }
    #[allow(unreachable_code)]
    {
        let _ = (mask, depth, x0, w_row, gx, d_row, dgx, sc, half, amount, steps);
        0
    }
}

/// Bands per worker for the opaque fill, and for the shadow pass. A
/// shadow is one of the largest primitives in the frame and every band it
/// crosses is another bin entry, so it wants few.
const FILL_PW: usize = 8;
const SHADOW_PW: usize = 2;

/// Triangles at most this many pixels wide skip the per-row span clip.
const NARROW: i32 = 16;

/// Antialiased union rasterisation of one shadow footprint triangle.
///
/// Same half-space walk as `Band::tri_bias`, but it writes coverage
/// rather than colour, and it writes *partial* coverage along the edges.
///
/// A binary mask is what made every shadow edge that is not axis
/// aligned a staircase. The step is one rendered pixel, and at
/// `RES_DIV` that is a three-pixel jump on screen, which on the long
/// shallow diagonal a low sun gives is the most visible edge in the
/// frame. So each edge pixel takes the fraction of its square that
/// falls inside the triangle: the three edge functions are already
/// being carried, and dividing one by the length of its edge turns it
/// into the pixel distance a box filter wants.
///
/// The fraction is the narrowest of the three half-planes rather than
/// the exact area, which is exact wherever one edge crosses the pixel
/// and a little generous at the corners. Nothing here is a thin sliver
/// where that would show.
///
/// `pen` over a pixel widens that box filter to a penumbra `pen` pixels
/// across, centred on the edge and rounded to thirds so it lands as
/// bands. Centred, so the two sides of a seam still add up to whole.
#[allow(clippy::too_many_arguments)]
fn tri_mask(
    mask: &mut [(f32, f32)],
    depth: &[f32],
    w: i32,
    y0: i32,
    h: i32,
    a: (f32, f32, f32),
    b: (f32, f32, f32),
    c: (f32, f32, f32),
    amount: f32,
    pen: f32,
) {
    // Rounded to thirds, coverage is zero from a third of `pen` outside
    // an edge and whole from a third inside, so that is all that is walked.
    let (pen, steps, reach) = if pen > 1.0 { (pen, 3.0, 1.0 / 3.0) } else { (1.0, 0.0, 0.5) };
    let g = if steps > 0.0 { pen / 3.0 } else { 0.0 };
    let min_x = (a.0.min(b.0).min(c.0) - g).floor().max(0.0) as i32;
    let max_x = ((a.0.max(b.0).max(c.0) + g).ceil() as i32).min(w - 1);
    let min_y = ((a.1.min(b.1).min(c.1) - g).floor() as i32).max(y0);
    let max_y = ((a.1.max(b.1).max(c.1) + g).ceil() as i32).min(y0 + h - 1);
    if min_x > max_x || min_y > max_y {
        return;
    }
    let area = (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
    if area.abs() < 1e-6 {
        return;
    }
    let inv = 1.0 / area;
    let ed = [
        (b.0 - a.0, b.1 - a.1, a.0, a.1),
        (c.0 - b.0, c.1 - b.1, b.0, b.1),
        (a.0 - c.0, a.1 - c.1, c.0, c.1),
    ];
    let gx = [-ed[0].1 * inv, -ed[1].1 * inv, -ed[2].1 * inv];
    // Edge function to pixels of perpendicular distance. `w_k` is the
    // sub-triangle's share of the whole area, so the area over the
    // edge's own length is the height of that sub-triangle standing on
    // it, which is the distance wanted. `half` is the same half pixel
    // of slack in edge-function units, for the span clip below.
    let mut sc = [0.0f32; 3];
    let mut half = [0.0f32; 3];
    for k in 0..3 {
        sc[k] = area.abs() / ed[k].0.hypot(ed[k].1).max(1e-6) / pen;
        half[k] = reach / sc[k].max(1e-6);
    }
    let px0 = min_x as f32 + 0.5;
    let dgx = a.2 * gx[1] + b.2 * gx[2] + c.2 * gx[0];
    for y in min_y..=max_y {
        // Each row from scratch rather than stepped from the last, so
        // a row comes out the same whichever band it falls in.
        let py = y as f32 + 0.5;
        let mut w_row = [0.0f32; 3];
        for k in 0..3 {
            w_row[k] = (ed[k].0 * (py - ed[k].3) - ed[k].1 * (px0 - ed[k].2)) * inv;
        }
        let d_row = a.2 * w_row[1] + b.2 * w_row[2] + c.2 * w_row[0] - SHADOW_SLACK;
        let mut lo = min_x;
        let mut hi = max_x;
        // The clip now has to keep the half pixel outside each edge
        // that still takes some coverage, or the fade would be cut off
        // on the outside and the edge would move in by a pixel.
        if max_x - min_x >= NARROW {
            for k in 0..3 {
                if gx[k] > 1e-9 {
                    lo = lo.max(min_x + ((-w_row[k] - half[k]) / gx[k]).floor() as i32 - 1);
                } else if gx[k] < -1e-9 {
                    hi = hi.min(min_x + ((-w_row[k] - half[k]) / gx[k]).ceil() as i32 + 1);
                } else if w_row[k] < -half[k] {
                    lo = max_x + 1;
                }
            }
        }
        if lo <= hi {
            let row = ((y - y0) * w) as usize;
            let span = row + lo as usize..=row + hi as usize;
            let done = mask8(&mut mask[span.clone()], &depth[span], lo - min_x, w_row, gx, d_row, dgx, sc, half, amount, steps);
            for x in lo + done as i32..=hi {
                let fx = (x - min_x) as f32;
                let e = [
                    w_row[0] + gx[0] * fx,
                    w_row[1] + gx[1] * fx,
                    w_row[2] + gx[2] * fx,
                ];
                let d = d_row + dgx * fx;
                // Whole pixels are the common case by a long way - a
                // shadow is an area, its edge is a line - so they skip
                // the coverage arithmetic entirely.
                let cov = if e[0] >= half[0] && e[1] >= half[1] && e[2] >= half[2] {
                    1.0
                } else {
                    let mut f = 1.0f32;
                    for k in 0..3 {
                        f = f.min((e[k] * sc[k] + 0.5).clamp(0.0, 1.0));
                    }
                    if steps > 0.0 {
                        f = (f * steps).round_ties_even() / steps;
                    }
                    f
                };
                if cov > 0.0 {
                    let i = row + x as usize;
                    // Only onto the surface the footprint was dropped
                    // on. Anything standing in front of it - the wall
                    // that cast it, a boulder, the player - owns the
                    // pixel and keeps its own lighting.
                    if d <= depth[i] {
                        let m = &mut mask[i];
                        m.1 = m.1.max(amount);
                        m.0 = (m.0 + amount * cov).min(m.1);
                    }
                }
            }
        }
    }
}

impl Band<'_> {
    /// Flat-shaded, z-buffered triangle.
    ///
    /// Half-space edge walk. The three edge functions and the
    /// interpolated depth are all affine in the pixel centre, so a pixel
    /// costs one multiply-add each from its row's base rather than a
    /// re-derivation from the vertices. Every value is a function of the
    /// pixel alone, never of where a band or a span started, so the frame
    /// does not depend on how the screen was split. They are also
    /// monotone in x, which makes the accepted run on a row a single
    /// interval, so a wide row is entered at its left edge rather than
    /// walked in from the bounding box.
    fn tri(&mut self, a: (f32, f32, f32), b: (f32, f32, f32), c: (f32, f32, f32), rgb: [f32; 3]) {
        self.tri_bias(a, b, c, rgb, 0.0);
    }

    /// `tri` with the depth it writes and tests pushed away from the
    /// camera, in world units.
    ///
    /// A backing plane (the wall's mortar, a deck's fascia) meets the
    /// surface in front of it along a shared edge, where the two depths
    /// are equal in exact arithmetic. They are not equal after
    /// interpolation in f32, so without a tie-break the backing takes
    /// about every other pixel along that edge and stipples a dark
    /// seam. A bias settles it without moving any geometry.
    fn tri_bias(
        &mut self,
        a: (f32, f32, f32),
        b: (f32, f32, f32),
        c: (f32, f32, f32),
        rgb: [f32; 3],
        bias: f32,
    ) {
        let min_x = a.0.min(b.0).min(c.0).floor().max(0.0) as i32;
        let max_x = (a.0.max(b.0).max(c.0).ceil() as i32).min(self.w - 1);
        let min_y = (a.1.min(b.1).min(c.1).floor() as i32).max(self.y0);
        let max_y = (a.1.max(b.1).max(c.1).ceil() as i32).min(self.y0 + self.h - 1);
        if min_x > max_x || min_y > max_y {
            return;
        }
        let area = (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
        if area.abs() < 1e-6 {
            return;
        }
        let inv = 1.0 / area;
        // Edge i as (dx, dy, ox, oy): w_i = (dx*(py-oy) - dy*(px-ox))*inv.
        let ed = [
            (b.0 - a.0, b.1 - a.1, a.0, a.1),
            (c.0 - b.0, c.1 - b.1, b.0, b.1),
            (a.0 - c.0, a.1 - c.1, c.0, c.1),
        ];
        let gx = [-ed[0].1 * inv, -ed[1].1 * inv, -ed[2].1 * inv];
        let px0 = min_x as f32 + 0.5;
        // Barycentric depth. w1 belongs to a, w2 to b, w0 to c.
        let dgx = a.2 * gx[1] + b.2 * gx[2] + c.2 * gx[0];
        // `bias` folds into each row's base depth, so the tie-break costs
        // nothing per pixel.
        for y in min_y..=max_y {
            // Each row from scratch rather than stepped from the last, so
            // a row comes out the same whichever band it falls in.
            let py = y as f32 + 0.5;
            let mut w_row = [0.0f32; 3];
            for k in 0..3 {
                w_row[k] = (ed[k].0 * (py - ed[k].3) - ed[k].1 * (px0 - ed[k].2)) * inv;
            }
            let d_row = a.2 * w_row[1] + b.2 * w_row[2] + c.2 * w_row[0] + bias;
            // Clip the row to where all three edges are inside. One pixel
            // of slack on each side so the per-pixel test below, not this
            // division, decides the boundary. A narrow triangle skips it:
            // testing its few pixels is cheaper than the divisions, and a
            // pixel's value does not depend on where the span starts.
            let mut lo = min_x;
            let mut hi = max_x;
            if max_x - min_x >= NARROW {
                for k in 0..3 {
                    if gx[k] > 1e-9 {
                        lo = lo.max(min_x + (-w_row[k] / gx[k]).floor() as i32 - 1);
                    } else if gx[k] < -1e-9 {
                        hi = hi.min(min_x + (-w_row[k] / gx[k]).ceil() as i32 + 1);
                    } else if w_row[k] < 0.0 {
                        lo = max_x + 1; // the whole row is outside this edge
                    }
                }
            }
            if lo <= hi {
                let row = ((y - self.y0) * self.w) as usize;
                let span = row + lo as usize..=row + hi as usize;
                let (dep, col) = (&mut self.depth[span.clone()], &mut self.col[span]);
                let done = span8(dep, col, lo - min_x, w_row, gx, d_row, dgx, rgb);
                let (dep, col) = (&mut dep[done..], &mut col[done..]);
                for (x, (dp, cp)) in (lo - min_x + done as i32..).zip(dep.iter_mut().zip(col.iter_mut())) {
                    let fx = x as f32;
                    let w = [
                        w_row[0] + gx[0] * fx,
                        w_row[1] + gx[1] * fx,
                        w_row[2] + gx[2] * fx,
                    ];
                    let d = d_row + dgx * fx;
                    if w[0] >= 0.0 && w[1] >= 0.0 && w[2] >= 0.0 && d < *dp {
                        *dp = d;
                        *cp = rgb;
                    }
                }
            }
        }
    }

    fn quad(&mut self, p: [(f32, f32, f32); 4], rgb: [f32; 3]) {
        self.tri(p[0], p[1], p[2], rgb);
        self.tri(p[0], p[2], p[3], rgb);
    }

    /// A quad that must lose every depth tie: see `tri_bias`.
    fn quad_behind(&mut self, p: [(f32, f32, f32); 4], rgb: [f32; 3]) {
        self.tri_bias(p[0], p[1], p[2], rgb, BACKING_BIAS);
        self.tri_bias(p[0], p[2], p[3], rgb, BACKING_BIAS);
    }

    /// Like `tri`, but mixes into whatever is already there and leaves the
    /// z-buffer alone. The renderer is otherwise fully opaque; this is the
    /// one escape hatch, used by smoke and by the tile outlines, both of
    /// which have to read as *over* the world rather than *in* it.
    fn tri_blend(
        &mut self,
        a: (f32, f32, f32),
        b: (f32, f32, f32),
        c: (f32, f32, f32),
        rgb: [f32; 3],
        alpha: f32,
        // Excludes the a->b edge. A quad is two triangles sharing a
        // diagonal, and a pixel centre that lands exactly on it passes
        // both halves - harmless when the fill is opaque, a visible seam
        // when it is blended twice.
        strict: bool,
    ) {
        let min_x = a.0.min(b.0).min(c.0).floor().max(0.0) as i32;
        let max_x = (a.0.max(b.0).max(c.0).ceil() as i32).min(self.w - 1);
        let min_y = (a.1.min(b.1).min(c.1).floor() as i32).max(self.y0);
        let max_y = (a.1.max(b.1).max(c.1).ceil() as i32).min(self.y0 + self.h - 1);
        if min_x > max_x || min_y > max_y {
            return;
        }
        let area = (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
        if area.abs() < 1e-6 {
            return;
        }
        let inv = 1.0 / area;
        for y in min_y..=max_y {
            let py = y as f32 + 0.5;
            let row = ((y - self.y0) * self.w) as usize;
            for x in min_x..=max_x {
                let px = x as f32 + 0.5;
                let w0 = ((b.0 - a.0) * (py - a.1) - (b.1 - a.1) * (px - a.0)) * inv;
                let w1 = ((c.0 - b.0) * (py - b.1) - (c.1 - b.1) * (px - b.0)) * inv;
                let w2 = ((a.0 - c.0) * (py - c.1) - (a.1 - c.1) * (px - c.0)) * inv;
                if w1 < 0.0 || w2 < 0.0 || w0 < 0.0 || (strict && w0 <= 0.0) {
                    continue;
                }
                let d = a.2 * w1 + b.2 * w2 + c.2 * w0;
                let i = row + x as usize;
                if d <= self.depth[i] {
                    for k in 0..3 {
                        self.col[i][k] += (rgb[k] - self.col[i][k]) * alpha;
                    }
                }
            }
        }
    }

    fn quad_blend(&mut self, p: [(f32, f32, f32); 4], rgb: [f32; 3], alpha: f32) {
        self.tri_blend(p[0], p[1], p[2], rgb, alpha, false);
        self.tri_blend(p[0], p[2], p[3], rgb, alpha, true);
    }

    /// One pixel, blended and depth-tested, clipped to the band.
    ///
    /// The escape hatch for the primitives that are not polygons. A
    /// streak and a splash ring are both a pixel wide, and rasterising
    /// either as triangles means a bounding box several times the ink
    /// it contains plus a per-pixel barycentric solve to reject most of
    /// it. They each know their own shape in closed form, so they walk
    /// their own coverage and come through here.
    #[inline]
    fn blend_px(&mut self, x: i32, y: i32, rgb: [f32; 3], alpha: f32, d: f32) {
        if x < 0 || x >= self.w || y < self.y0 || y >= self.y0 + self.h {
            return;
        }
        let i = ((y - self.y0) * self.w + x) as usize;
        if d <= self.depth[i] {
            let c = &mut self.col[i];
            for k in 0..3 {
                c[k] += (rgb[k] - c[k]) * alpha;
            }
        }
    }

    /// An antialiased line segment of a given width, blended and
    /// depth-tested but not depth-writing.
    ///
    /// This exists because a raindrop is the thin feature `PX` warns
    /// about, and the warning is about geometry: a streak drawn as a
    /// quad a fraction of a pixel wide is a scatter of winking dots,
    /// and one widened to a whole pixel of *polygon* still winks,
    /// because whether a pixel centre falls inside a one-pixel-wide
    /// diagonal depends on where the diagonal is between two samples.
    /// Rain moves continuously, so that answer changes every frame and
    /// the field crawls.
    ///
    /// Coverage is the way out. The segment is walked along its major
    /// axis one pixel at a time and each pixel takes the fraction of
    /// its square the segment covers, across its width and along its
    /// length. A streak that is half a pixel wide then arrives as a
    /// continuous line at half strength rather than as half the dots:
    /// dimmer, which is right, and steady, which is the point. Width is
    /// still never allowed below about a pixel, because below that the
    /// line is being drawn in alpha alone and disappears into the
    /// dither.
    fn streak(
        &mut self,
        a: (f32, f32, f32),
        b: (f32, f32, f32),
        rgb: [f32; 3],
        alpha: f32,
        half: f32,
    ) {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        // Walk the longer axis, so one step is at most one pixel of
        // movement on the other. Rain is near vertical even in a gale -
        // a world unit of height is taller on screen than a world unit
        // across is wide - but this is cheap and the alternative is a
        // primitive that silently fails if anything ever leans it over.
        let yaxis = dy.abs() >= dx.abs();
        let (p, q) = if (if yaxis { dy } else { dx }) >= 0.0 {
            (a, b)
        } else {
            (b, a)
        };
        let (u0, u1) = if yaxis { (p.1, q.1) } else { (p.0, q.0) };
        let (v0, v1) = if yaxis { (p.0, q.0) } else { (p.1, q.1) };
        let du = u1 - u0;
        if du < 1e-4 {
            return;
        }
        let slope = (v1 - v0) / du;
        let dd = (q.2 - p.2) / du;
        // Measured across the minor axis, so a leaning streak keeps its
        // perpendicular width: the span a sloped band cuts out of a row
        // is longer than the band is wide by exactly this.
        let hw = (half * (1.0 + slope * slope).sqrt()).max(0.5);
        let k0 = u0.floor() as i32;
        let k1 = u1.ceil() as i32;
        for k in k0..=k1 {
            // How much of this step's length the segment occupies. One
            // in the middle, a fraction at each end, which is what
            // keeps a streak from growing and shrinking by a whole
            // pixel as it slides down the screen.
            let along = ((k as f32 + 1.0).min(u1) - (k as f32).max(u0)).clamp(0.0, 1.0);
            if along <= 0.0 {
                continue;
            }
            let t = (k as f32 + 0.5).clamp(u0, u1) - u0;
            let vc = v0 + slope * t;
            let d = p.2 + dd * t;
            let lo = (vc - hw).floor() as i32;
            let hi = (vc + hw).ceil() as i32;
            for m in lo..=hi {
                let cov = ((m as f32 + 1.0).min(vc + hw) - (m as f32).max(vc - hw)).clamp(0.0, 1.0);
                if cov <= 0.0 {
                    continue;
                }
                let aa = alpha * cov * along;
                if yaxis {
                    self.blend_px(m, k, rgb, aa, d);
                } else {
                    self.blend_px(k, m, rgb, aa, d);
                }
            }
        }
    }

    /// An antialiased ring lying flat on the ground, blended and
    /// depth-tested.
    ///
    /// A horizontal circle projects to an ellipse under this camera -
    /// the same ellipse for every circle, up to scale, because the
    /// camera never turns - so the ring is rasterised from its own
    /// equation rather than approximated by segments. A splash is three
    /// or four pixels across: an eight-segment annulus is sixteen
    /// triangles whose bounding boxes between them cover the ring
    /// several times over, for a shape that two multiplies and a square
    /// root describe exactly.
    ///
    /// `thick` is the ring's width in pixels and is floored at one, for
    /// the reason `streak` spells out.
    #[allow(clippy::too_many_arguments)]
    fn ring(
        &mut self,
        cx: f32,
        cy: f32,
        rx: f32,
        ry: f32,
        d: f32,
        rgb: [f32; 3],
        alpha: f32,
        thick: f32,
    ) {
        let thick = thick.max(1.0);
        let (rx, ry) = (rx.max(0.05), ry.max(0.05));
        // The bound is the outer ellipse grown by half the width, which
        // is an over-estimate on the minor axis and exact on the major.
        let (ex, ey) = (rx + thick, ry + thick);
        let x0 = (cx - ex).floor() as i32;
        let x1 = (cx + ex).ceil() as i32;
        let y0 = (cy - ey).floor() as i32;
        let y1 = (cy + ey).ceil() as i32;
        let half = thick * 0.5;
        for y in y0..=y1 {
            let py = (y as f32 + 0.5 - cy) / ry;
            for x in x0..=x1 {
                let px = (x as f32 + 0.5 - cx) / rx;
                let f = (px * px + py * py).sqrt();
                if f < 1e-4 {
                    continue;
                }
                // `f` is in units of the ellipse's own radius, which is
                // not a distance. Dividing by the gradient converts it
                // to pixels, which is what a width in pixels needs to
                // be compared against; without it a ring would be
                // thicker up the screen than across it by the pitch.
                let gx = px / rx;
                let gy = py / ry;
                let g = (gx * gx + gy * gy).sqrt() / f;
                if g < 1e-6 {
                    continue;
                }
                let dist = ((f - 1.0) / g).abs();
                let cov = (half + 0.5 - dist).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_px(x, y, rgb, alpha * cov, d);
                }
            }
        }
    }
}

// ---- deferred geometry ------------------------------------------------
//
// Building a primitive - sampling the height field, the wave, the noise
// and the lighting - costs several times more than filling it, and it is
// pure: a tile's triangles depend only on the world and on the frame's
// animation phase. So the build runs on rayon workers into these buffers
// and only the z-buffered fill stays serial, in the original
// back-to-front order, which is what keeps the blended passes
// compositing exactly as they did.

#[derive(Clone, Copy)]
struct Prim {
    a: (f32, f32, f32),
    b: (f32, f32, f32),
    c: (f32, f32, f32),
    rgb: [f32; 3],
    /// Negative is an opaque, depth-writing fill. Anything else is the
    /// blend weight for `tri_blend`.
    alpha: f32,
    strict: bool,
    /// Depth push, for a backing plane that would otherwise tie with the
    /// surface in front of it. Zero for everything else.
    bias: f32,
    /// Shadow pass only: width of a stepped penumbra centred on each
    /// edge, in quarter pixels. Zero is the plain antialiased edge. A
    /// byte so it packs beside `strict` and `Prim` stays 60 bytes.
    pen: u8,
}

impl Prim {
    fn pen(&self) -> f32 {
        self.pen as f32 * 0.25
    }
}

/// One terrain lattice point. Array-of-structs because the ground pass
/// reads all of a vertex at once, and because one rayon task per lattice
/// row then owns one contiguous slice of it.
#[derive(Clone, Copy, Default)]
struct Vert {
    pos: (f32, f32, f32),
    col: [f32; 3],
    wet: f32,
    /// False when the point cannot land on screen and was never sampled.
    ok: bool,
}

/// A build buffer with the same surface as `Target`, so the geometry code
/// reads the same whether it draws straight into the framebuffer or into
/// a worker's mesh.
#[derive(Default)]
struct Mesh {
    v: Vec<Prim>,
    /// Band order for one pass, once built: see `Target::bin`.
    sealed: Option<Sealed>,
}

impl Mesh {
    /// Sort for a pass with these bands; see `Target::bands`.
    fn seal(&mut self, bands: (usize, usize)) {
        let mut s = self.sealed.take().unwrap_or_default();
        s.refill(&self.v, bands);
        self.sealed = Some(s);
    }

    /// Empty, keeping every buffer's capacity for the next build.
    fn reset(&mut self) {
        self.v.clear();
    }

    fn tri(&mut self, a: (f32, f32, f32), b: (f32, f32, f32), c: (f32, f32, f32), rgb: [f32; 3]) {
        self.v.push(Prim {
            a,
            b,
            c,
            rgb,
            alpha: -1.0,
            strict: false,
            bias: 0.0,
            pen: 0,
        });
    }

    fn quad(&mut self, p: [(f32, f32, f32); 4], rgb: [f32; 3]) {
        self.tri(p[0], p[1], p[2], rgb);
        self.tri(p[0], p[2], p[3], rgb);
    }

    /// A quad that must lose the depth tie along an edge it shares with
    /// the surface in front of it. See `Band::tri_bias`: without this a
    /// backing plane takes about every other pixel along the joint and
    /// stipples a dark seam.
    fn quad_behind(&mut self, p: [(f32, f32, f32); 4], rgb: [f32; 3]) {
        for t in [[p[0], p[1], p[2]], [p[0], p[2], p[3]]] {
            self.v.push(Prim {
                a: t[0],
                b: t[1],
                c: t[2],
                rgb,
                alpha: -1.0,
                strict: false,
                bias: BACKING_BIAS,
                pen: 0,
            });
        }
    }

    fn tri_blend(
        &mut self,
        a: (f32, f32, f32),
        b: (f32, f32, f32),
        c: (f32, f32, f32),
        rgb: [f32; 3],
        alpha: f32,
        strict: bool,
    ) {
        self.v.push(Prim {
            a,
            b,
            c,
            rgb,
            alpha,
            strict,
            bias: 0.0,
            pen: 0,
        });
    }

    fn quad_blend(&mut self, p: [(f32, f32, f32); 4], rgb: [f32; 3], alpha: f32) {
        self.tri_blend(p[0], p[1], p[2], rgb, alpha, false);
        self.tri_blend(p[0], p[2], p[3], rgb, alpha, true);
    }

    /// A shadow quad whose edges blur over `pen` pixels: see `tri_mask`.
    fn quad_shadow(&mut self, p: [(f32, f32, f32); 4], alpha: f32, pen: f32) {
        let n = self.v.len();
        self.quad_blend(p, [0.0; 3], alpha);
        for q in &mut self.v[n..] {
            q.pen = (pen * 4.0).round().min(255.0) as u8;
        }
    }
}

/// How many lattice cells one worker task covers. Small enough that the
/// pool can still balance a frame whose geometry is bunched into a few
/// rows, large enough that the per-task buffer is not an allocation per
/// tile.
const BLOCK: usize = 48;

type Order = std::sync::Arc<Vec<(i32, i32)>>;

/// Prebaked traversal orders, keyed on the view radius.
///
/// The ground and object walks and the scatter lattice depend on nothing
/// but the radius, which changes only when the terminal is resized, yet
/// they were rebuilt every frame - and the scatter's six thousand points
/// re-sorted every frame. At 20fps that was invisible; at 60 it is not.
fn baked(
    slot: &std::sync::Mutex<Option<(i32, Order)>>,
    key: i32,
    build: impl FnOnce() -> Vec<(i32, i32)>,
) -> Order {
    let mut g = slot.lock().unwrap();
    if let Some((k, v)) = g.as_ref() {
        if *k == key {
            return v.clone();
        }
    }
    let v: Order = std::sync::Arc::new(build());
    *g = Some((key, v.clone()));
    v
}

static GROUND_ORDER: std::sync::Mutex<Option<(i32, Order)>> = std::sync::Mutex::new(None);
static OBJECT_ORDER: std::sync::Mutex<Option<(i32, Order)>> = std::sync::Mutex::new(None);
static SCATTER_SPOTS: std::sync::Mutex<Option<(i32, Order)>> = std::sync::Mutex::new(None);

// ---- surface detail ---------------------------------------------------
//
// Detail here is geometry and per-element colour, never texture maps. A
// wall is a grid of individually coloured bricks with a few chipped out;
// a lawn is a faceted surface with tufts standing up out of it. That is
// what stops a tile reading as one flat lozenge of colour.

// Noise. Value noise plus fbm, and a smoothstep that reads in either
// direction. These, the jittered terrain lattice, the terraced cliff
// profile and the noise-perturbed shoreline below are ported from
// Cinderwatch by kevintngo (MIT), https://github.com/kevintngo/cinderwatch
// - the techniques are what give that game its coastline and rock faces.

/// Smoothstep from `a` to `b`. `a > b` inverts it, which the callers rely
/// on to express "fades out as x grows".
#[inline]
fn smoothab(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Hash to 0..1 on an integer lattice.
#[inline]
fn hf(x: i32, y: i32, s: u32) -> f32 {
    (h2(x, y, s) >> 8) as f32 / 16_777_216.0
}

/// Bilinear value noise with smoothstep interpolation.
fn vnoise(x: f32, y: f32, s: u32) -> f32 {
    let xi = x.floor();
    let yi = y.floor();
    let u = x - xi;
    let v = y - yi;
    let (xi, yi) = (xi as i32, yi as i32);
    let su = u * u * (3.0 - 2.0 * u);
    let sv = v * v * (3.0 - 2.0 * v);
    let a = hf(xi, yi, s);
    let b = hf(xi + 1, yi, s);
    let c = hf(xi, yi + 1, s);
    let d = hf(xi + 1, yi + 1, s);
    let ab = a + (b - a) * su;
    let cd = c + (d - c) * su;
    ab + (cd - ab) * sv
}

/// Fractal sum of value noise.
fn fbm(x: f32, y: f32, s: u32, oct: u32) -> f32 {
    let mut sum = 0.0;
    let mut amp = 1.0;
    let mut n = 0.0;
    let mut f = 1.0;
    for i in 0..oct {
        sum += amp * vnoise(x * f, y * f, s + i * 17);
        n += amp;
        amp *= 0.5;
        f *= 2.03;
    }
    sum / n
}

/// Quantise a height into terraces: flat steps joined by steep risers.
/// A plain smooth blend from land down to water gives a beach ramp; this
/// gives a cliff with a lip, which is what makes a coastline read as rock
/// rather than as a gradient.
#[inline]
fn terrace(h: f32, step: f32) -> f32 {
    if step <= 0.0 {
        return h;
    }
    let v = h / step;
    let f = v.floor();
    (f + smoothab(0.45, 0.9, v - f)) * step
}

#[inline]
fn h2(x: i32, y: i32, s: u32) -> u32 {
    let mut h = (x as u32).wrapping_mul(0x8DA6_B343) ^ (y as u32).wrapping_mul(0xD8163841) ^ s;
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297A_2D39);
    h ^= h >> 15;
    h
}

/// Deterministic 0..1 for a cell and salt.
#[inline]
fn r01(x: i32, y: i32, s: u32) -> f32 {
    (h2(x, y, s) >> 8) as f32 / 16_777_216.0
}

/// Per-element colour jitter: a little value and a little hue drift, so
/// adjacent bricks and grass facets never share an exact colour.
#[inline]
fn jit(c: [f32; 3], x: i32, y: i32, s: u32, amt: f32) -> [f32; 3] {
    let a = (r01(x, y, s) - 0.5) * 2.0 * amt;
    let b = (r01(x, y, s ^ 0x9E37) - 0.5) * amt;
    [
        (c[0] * (1.0 + a + b)).clamp(0.0, 1.0),
        (c[1] * (1.0 + a)).clamp(0.0, 1.0),
        (c[2] * (1.0 + a - b)).clamp(0.0, 1.0),
    ]
}

// ---- prop primitives --------------------------------------------------
//
// Trees and boulders are assembled from four primitives rather than from
// boxes, so every species shares one notion of "a tapered limb" and "a
// lumpy mass", and every per-facet normal that gives the low-poly read
// comes from the same place.

/// Unit vector from the scene toward the camera, for the yaw and pitch
/// above. The rasteriser has no backface test, so the hull builders cull
/// against this themselves: a facet pointing away is fill the z-buffer
/// would only throw away again, and props are the densest geometry in
/// the frame.
const TOCAM: V3 = V3 {
    x: 0.586,
    y: 0.559,
    z: 0.586,
};

/// The facing a model gets when nothing turns it: +z, which is the way
/// the camera looks from. See `Site::turn`.
const SOUTH: (f32, f32) = (0.0, 1.0);

const TAU: f32 = std::f32::consts::TAU;

/// Two unit vectors perpendicular to `d`. Trunks lean and branches point
/// anywhere, so a prism around one cannot be built from fixed x/z offsets
/// the way the old box trunk was.
/// Where a geometry builder puts its triangles.
///
/// The objects pass records into a `Mesh` so the fill can be binned and
/// run on the pool; the overlay passes rasterise straight into the
/// `Target`. The prop builders are shared by both, so they are written
/// against this rather than either one.
trait Sink {
    fn tri(&mut self, a: (f32, f32, f32), b: (f32, f32, f32), c: (f32, f32, f32), rgb: [f32; 3]);
    fn quad(&mut self, p: [(f32, f32, f32); 4], rgb: [f32; 3]);
}

impl Sink for Mesh {
    fn tri(&mut self, a: (f32, f32, f32), b: (f32, f32, f32), c: (f32, f32, f32), rgb: [f32; 3]) {
        Mesh::tri(self, a, b, c, rgb);
    }
    fn quad(&mut self, p: [(f32, f32, f32); 4], rgb: [f32; 3]) {
        Mesh::quad(self, p, rgb);
    }
}

/// Call sites hand these builders a `&mut` they already hold, so the
/// reference itself has to count as a sink.
impl<T: Sink + ?Sized> Sink for &mut T {
    fn tri(&mut self, a: (f32, f32, f32), b: (f32, f32, f32), c: (f32, f32, f32), rgb: [f32; 3]) {
        (**self).tri(a, b, c, rgb);
    }
    fn quad(&mut self, p: [(f32, f32, f32); 4], rgb: [f32; 3]) {
        (**self).quad(p, rgb);
    }
}

impl Sink for Target {
    fn tri(&mut self, a: (f32, f32, f32), b: (f32, f32, f32), c: (f32, f32, f32), rgb: [f32; 3]) {
        Target::tri(self, a, b, c, rgb);
    }
    fn quad(&mut self, p: [(f32, f32, f32); 4], rgb: [f32; 3]) {
        Target::quad(self, p, rgb);
    }
}

fn perp(d: V3) -> (V3, V3) {
    let a = if d.y.abs() > 0.9 {
        V3::new(1.0, 0.0, 0.0)
    } else {
        V3::new(0.0, 1.0, 0.0)
    };
    let u = d.cross(a).norm();
    (u, d.cross(u).norm())
}

/// One outward facet of a hull. Orientation is resolved against the hull
/// centre rather than assumed from vertex order, which leaves the ring
/// builders free to jitter their own winding.
fn facet<S: Sink>(
    t: &mut S,
    cam: &Cam,
    pts: &[V3],
    ctr: V3,
    col: [f32; 3],
    occ: f32,
    shade: &impl Fn(V3, [f32; 3], f32) -> [f32; 3],
) {
    let mut n = pts[1].sub(pts[0]).cross(pts[2].sub(pts[0])).norm();
    if n.dot(pts[0].sub(ctr)) < 0.0 {
        n = V3::new(-n.x, -n.y, -n.z);
    }
    if n.dot(TOCAM) <= 0.0 {
        return;
    }
    let c = shade(n, col, occ);
    let a = cam.project(pts[0]);
    for k in 1..pts.len() - 1 {
        t.tri(a, cam.project(pts[k]), cam.project(pts[k + 1]), c);
    }
}

/// A flat sheet with no inside, which is what a palm frond is. It turns
/// its normal toward the camera instead of culling, because a one-sided
/// leaf that vanishes from half the compass reads as a hole in the tree.
fn sheet<S: Sink>(
    t: &mut S,
    cam: &Cam,
    pts: &[V3],
    col: [f32; 3],
    occ: f32,
    shade: &impl Fn(V3, [f32; 3], f32) -> [f32; 3],
) {
    let mut n = pts[1].sub(pts[0]).cross(pts[2].sub(pts[0])).norm();
    if n.dot(TOCAM) < 0.0 {
        n = V3::new(-n.x, -n.y, -n.z);
    }
    let c = shade(n, col, occ);
    let a = cam.project(pts[0]);
    for k in 1..pts.len() - 1 {
        t.tri(a, cam.project(pts[k]), cam.project(pts[k + 1]), c);
    }
}

/// Tapered prism from `a` to `b`: trunks, forks, boughs, twigs and palm
/// segments are all this one call at different radii.
///
/// The shading normal is tilted upward from the true surface normal. A
/// trunk only ever shows one or two facets at this pixel size, and the
/// honest horizontal normal left every one of them on ambient only, so
/// the woods filled up with blue-grey lampposts. The old box trunk had
/// the same fudge for the same reason.
#[allow(clippy::too_many_arguments)]
fn limb<S: Sink>(
    t: &mut S,
    cam: &Cam,
    a: V3,
    b: V3,
    ra: f32,
    rb: f32,
    sides: usize,
    col: [f32; 3],
    occ: f32,
    shade: &impl Fn(V3, [f32; 3], f32) -> [f32; 3],
) {
    let d = b.sub(a);
    if d.dot(d) < 1e-8 {
        return;
    }
    let (u, v) = perp(d.norm());
    let n = sides.max(3);
    let step = TAU / n as f32;
    for k in 0..n {
        let (s0, c0) = (k as f32 * step).sin_cos();
        let (s1, c1) = ((k + 1) as f32 * step).sin_cos();
        let o = |cc: f32, ss: f32| {
            V3::new(
                u.x * cc + v.x * ss,
                u.y * cc + v.y * ss,
                u.z * cc + v.z * ss,
            )
        };
        let (o0, o1) = (o(c0, s0), o(c1, s1));
        let out = V3::new(
            (o0.x + o1.x) * 0.5,
            (o0.y + o1.y) * 0.5,
            (o0.z + o1.z) * 0.5,
        );
        if out.dot(TOCAM) <= 0.0 {
            continue;
        }
        let nrm = V3::new(out.x, out.y + 0.45, out.z).norm();
        let g = |pp: V3, oo: V3, r: f32| {
            cam.project(V3::new(pp.x + oo.x * r, pp.y + oo.y * r, pp.z + oo.z * r))
        };
        t.quad(
            [g(a, o0, ra), g(a, o1, ra), g(b, o1, rb), g(b, o0, rb)],
            shade(nrm, col, occ),
        );
    }
}

/// Lumpy foliage mass: a jittered ring capped above and below. The radii
/// and the ring heights are deliberately uneven, so several overlapping
/// masses read as one crown instead of a stack of spheres.
#[allow(clippy::too_many_arguments)]
fn blob<S: Sink>(
    t: &mut S,
    cam: &Cam,
    ctr: V3,
    rad: f32,
    hh: f32,
    sides: usize,
    seed: u32,
    col: [f32; 3],
    occ: f32,
    shade: &impl Fn(V3, [f32; 3], f32) -> [f32; 3],
) {
    let n = sides.clamp(4, 7);
    let mut ring = [V3::new(0.0, 0.0, 0.0); 7];
    let step = TAU / n as f32;
    for (k, r) in ring.iter_mut().enumerate().take(n) {
        let ki = k as i32;
        let a = k as f32 * step + (hf(ki, 1, seed) - 0.5) * step * 0.55;
        let rr = rad * (0.80 + 0.38 * hf(ki, 2, seed));
        let (s, c) = a.sin_cos();
        *r = V3::new(
            ctr.x + c * rr,
            ctr.y - hh * 0.08 + (hf(ki, 5, seed) - 0.5) * hh * 0.14,
            ctr.z + s * rr,
        );
    }
    let top = V3::new(
        ctr.x + (hf(0, 3, seed) - 0.5) * rad * 0.30,
        ctr.y + hh,
        ctr.z + (hf(0, 4, seed) - 0.5) * rad * 0.30,
    );
    let bot = V3::new(ctr.x, ctr.y - hh * 0.70, ctr.z);
    for k in 0..n {
        let k1 = (k + 1) % n;
        let tint = jit(col, k as i32, seed as i32, 0x6301, 0.09);
        facet(t, cam, &[ring[k], ring[k1], top], ctr, tint, occ, shade);
        facet(
            t,
            cam,
            &[ring[k], ring[k1], bot],
            ctr,
            [tint[0] * 0.82, tint[1] * 0.85, tint[2] * 0.86],
            occ,
            shade,
        );
    }
}

/// One bough tier of a conifer: a drooping skirt, not a pyramid. The
/// concave profile is the whole point, it is what separates a fir from a
/// traffic cone. `droop` trades the inner ring for a flat cone on far
/// instances.
#[allow(clippy::too_many_arguments)]
fn bough<S: Sink>(
    t: &mut S,
    cam: &Cam,
    ctr: V3,
    rad: f32,
    hh: f32,
    sides: usize,
    seed: u32,
    col: [f32; 3],
    occ: f32,
    droop: bool,
    shade: &impl Fn(V3, [f32; 3], f32) -> [f32; 3],
) {
    let n = sides.clamp(4, 7);
    let step = TAU / n as f32;
    let apex = V3::new(ctr.x, ctr.y + hh, ctr.z);
    let mut rim = [V3::new(0.0, 0.0, 0.0); 7];
    let mut mid = rim;
    for k in 0..n {
        let ki = k as i32;
        let a = k as f32 * step + (hf(ki, 1, seed) - 0.5) * step * 0.6;
        let rr = rad * (0.78 + 0.44 * hf(ki, 2, seed));
        let (s, c) = a.sin_cos();
        // Tips hang below the skirt line, which is the droop.
        rim[k] = V3::new(
            ctr.x + c * rr,
            ctr.y - hh * (0.12 + 0.18 * hf(ki, 3, seed)),
            ctr.z + s * rr,
        );
        mid[k] = V3::new(
            ctr.x + c * rr * 0.50,
            ctr.y + hh * 0.46,
            ctr.z + s * rr * 0.50,
        );
    }
    for k in 0..n {
        let k1 = (k + 1) % n;
        let tint = jit(col, k as i32, seed as i32, 0x6302, 0.12);
        if droop {
            facet(t, cam, &[mid[k], mid[k1], apex], ctr, tint, occ, shade);
            facet(
                t,
                cam,
                &[rim[k], rim[k1], mid[k1], mid[k]],
                ctr,
                [tint[0] * 0.94, tint[1] * 0.96, tint[2] * 0.95],
                occ,
                shade,
            );
        } else {
            facet(t, cam, &[rim[k], rim[k1], apex], ctr, tint, occ, shade);
        }
    }
}

/// Angular boulder: two jittered rings and an off-centre apex, every
/// facet lit by its own normal and tinted from a small palette. `sharp`
/// slides the shape from a water-worn dome to a split block, which is
/// what stops a scree slope reading as a tray of identical pebbles.
#[allow(clippy::too_many_arguments)]
fn boulder<S: Sink>(
    t: &mut S,
    cam: &Cam,
    foot: V3,
    rad: f32,
    hh: f32,
    sharp: f32,
    sides: usize,
    seed: u32,
    col: [f32; 3],
    occ: f32,
    shade: &impl Fn(V3, [f32; 3], f32) -> [f32; 3],
) {
    let n = sides.clamp(4, 8);
    let step = TAU / n as f32;
    let mut low = [V3::new(0.0, 0.0, 0.0); 8];
    let mut high = low;
    // A whole-stone tilt, so a boulder leans instead of standing to
    // attention. Sharp stones lean more; rounded ones have settled.
    let tx = (hf(0, 9, seed) - 0.5) * rad * 0.60 * sharp;
    let tz = (hf(1, 9, seed) - 0.5) * rad * 0.60 * sharp;
    let spread = 0.16 + 0.52 * sharp;
    for k in 0..n {
        let ki = k as i32;
        let a = k as f32 * step + (hf(ki, 0, seed) - 0.5) * step * 0.8;
        let (s, c) = a.sin_cos();
        let rb = rad * (1.0 - spread * 0.5 + spread * hf(ki, 1, seed));
        // Sunk a little, so no sliver of ground shows under the rim.
        low[k] = V3::new(foot.x + c * rb, foot.y - 0.06, foot.z + s * rb);
        // The shoulder ring sits high and stays wide. Dropping it low
        // and pinching it in is what turned the first attempt into a
        // row of shark fins: a boulder has a broken top plate, not a
        // point.
        let sh = hh * (0.60 + 0.22 * (1.0 - sharp) + 0.16 * hf(ki, 2, seed));
        let rs = rb * (0.60 + 0.22 * (1.0 - sharp)) * (0.82 + 0.34 * hf(ki, 3, seed));
        high[k] = V3::new(foot.x + c * rs + tx, foot.y + sh, foot.z + s * rs + tz);
    }
    let apex = V3::new(
        foot.x + tx * 1.4 + (hf(2, 9, seed) - 0.5) * rad * 0.40,
        foot.y + hh * (0.94 + 0.12 * hf(3, 9, seed)),
        foot.z + tz * 1.4 + (hf(4, 9, seed) - 0.5) * rad * 0.40,
    );
    let ctr = V3::new(foot.x, foot.y + hh * 0.35, foot.z);
    // Four tones, not one. Facet normals alone stop short: two facets
    // that happen to face the sun alike then merge into one flat shape,
    // and the stone goes back to looking moulded.
    const TONE: [f32; 4] = [0.98, 0.82, 1.08, 0.90];
    let tint = |j: i32| {
        let g = TONE[(h2(j, seed as i32, 0x5151) % 4) as usize];
        let c = jit(col, j, seed as i32, 0x5152, 0.13);
        [c[0] * g, c[1] * g, c[2] * g]
    };
    for k in 0..n {
        let k1 = (k + 1) % n;
        let ki = k as i32;
        facet(
            t,
            cam,
            &[low[k], low[k1], high[k1], high[k]],
            ctr,
            tint(ki),
            occ,
            shade,
        );
        facet(
            t,
            cam,
            &[high[k], high[k1], apex],
            ctr,
            tint(ki + 32),
            occ,
            shade,
        );
    }
}

/// How far clear of the ground a shadow footprint is laid, in world
/// units. Just enough to win the depth tie with the surface it is lying
/// on without reading as a sheet hovering over it.
const SHADOW_LIFT: f32 = 0.03;

// ---- desert props -----------------------------------------------------
//
// `Tile::Cactus` has existed in the generator all along and the renderer
// never built anything for it: it fell through to a green ground colour
// and a mound of terrain, so a saguaro was a grassy bump. These are the
// three shapes a desert needs to stop reading as a recoloured field.

/// Cactus green. Blue-green rather than a leaf green, because against
/// sand a leaf green reads as a bush that wandered in, and the blue is
/// what says "this one is holding water".
const CACTUS_GREEN: [f32; 3] = [0.17, 0.36, 0.23];

/// Dead wood: sun-bleached grey-brown, the colour the tumbleweed and the
/// dead bushes share because they are the same plant at two ages.
const DEAD_WOOD: [f32; 3] = [0.56, 0.46, 0.33];

/// A cactus, in one of two species picked from `seed`.
///
/// A desert with one silhouette in it reads as a stamp repeated across
/// the ground, so there is a columnar saguaro with elbowed arms and a
/// squat barrel, and the two are different enough in outline to tell
/// apart at a dozen pixels tall.
///
/// Six-sided limbs rather than round ones. At this resolution the facets
/// are what read as the ribs down a cactus, and a smooth column reads as
/// painted pipe.
#[allow(clippy::too_many_arguments)]
fn cactus<S: Sink>(
    t: &mut S,
    cam: &Cam,
    foot: V3,
    tall: f32,
    seed: u32,
    occ: f32,
    shade: &impl Fn(V3, [f32; 3], f32) -> [f32; 3],
) {
    let h = |k: i32| hf(k, 7, seed);
    let col = |k: i32| {
        let j = (hf(k, 11, seed) - 0.5) * 0.16;
        [
            (CACTUS_GREEN[0] + j * 0.5).max(0.0),
            (CACTUS_GREEN[1] + j).max(0.0),
            (CACTUS_GREEN[2] + j * 0.7).max(0.0),
        ]
    };
    // Barrels are the minority. A barrel-only desert has no vertical in
    // it at all and the horizon goes flat.
    if h(0) < 0.32 {
        let rad = tall * (0.30 + 0.12 * h(1));
        blob(
            t,
            cam,
            V3::new(foot.x, foot.y + tall * 0.20, foot.z),
            rad,
            tall * 0.26,
            6,
            seed ^ 0xBA11,
            col(2),
            occ,
            shade,
        );
        return;
    }

    // Saguaro. The trunk tapers a little and leans a little, both small:
    // a cactus is the most upright thing in a desert and that is most of
    // what makes it legible.
    let la = h(3) * TAU;
    let lean = tall * 0.06 * h(4);
    let top = V3::new(
        foot.x + la.cos() * lean,
        foot.y + tall,
        foot.z + la.sin() * lean,
    );
    // Thick. A saguaro at a botanically honest slenderness is three
    // pixels wide at this zoom and disappears into the sand; the shape
    // only reads if the column is heavy.
    let r = tall * (0.15 + 0.04 * h(5));
    limb(t, cam, foot, top, r * 1.12, r * 0.86, 6, col(6), occ, shade);
    // Rounded crown, so the trunk does not end on a flat disc.
    blob(
        t,
        cam,
        V3::new(top.x, top.y - r * 0.2, top.z),
        r * 0.92,
        r * 1.05,
        6,
        seed ^ 0xC40B,
        col(7),
        occ,
        shade,
    );

    // Arms. Each is an elbow: out from the trunk, then straight up, with
    // the upright taller than the reach. Drawn as two limbs and a knuckle
    // rather than one bent tube, because a tube bent at a joint shears
    // open at this facet count.
    let arms = if h(8) < 0.16 {
        0
    } else if h(9) < 0.55 {
        1
    } else {
        2
    };
    for k in 0..arms {
        let a = (h(20 + k) + k as f32 * 0.5) * TAU;
        let (sa, ca) = a.sin_cos();
        // Up the trunk, never near the foot: an arm off the ground reads
        // as a second plant growing through the first.
        let f = 0.26 + 0.20 * h(30 + k);
        let base = V3::new(
            foot.x + (top.x - foot.x) * f + ca * r * 0.6,
            foot.y + tall * f,
            foot.z + (top.z - foot.z) * f + sa * r * 0.6,
        );
        // Long. An arm has to clear the trunk by more than its own
        // width or it reads as a bulge in the column, which is exactly
        // what the first pass at this looked like.
        let reach = tall * (0.42 + 0.20 * h(40 + k));
        let elbow = V3::new(base.x + ca * reach, base.y + reach * 0.45, base.z + sa * reach);
        let rise = tall * (0.34 + 0.24 * h(50 + k));
        let tip = V3::new(elbow.x, elbow.y + rise, elbow.z);
        let ar = r * (0.70 + 0.14 * h(60 + k));
        limb(t, cam, base, elbow, ar, ar * 0.92, 5, col(70 + k), occ, shade);
        limb(t, cam, elbow, tip, ar * 0.96, ar * 0.84, 5, col(80 + k), occ, shade);
        blob(
            t,
            cam,
            V3::new(tip.x, tip.y - ar * 0.2, tip.z),
            ar * 0.88,
            ar,
            5,
            seed ^ (0xA2_0000 + k as u32),
            col(90 + k),
            occ,
            shade,
        );
    }
}

/// A dead bush: a sparse tangle of bleached twigs radiating from a point
/// just above the ground.
///
/// Open rather than solid. A blob in this colour is a lump of mud, and
/// what makes dead scrub read as dead is that you can see ground through
/// it, so this is spokes with gaps between them and no body at all.
#[allow(clippy::too_many_arguments)]
fn dead_bush<S: Sink>(
    t: &mut S,
    cam: &Cam,
    foot: V3,
    rad: f32,
    seed: u32,
    occ: f32,
    shade: &impl Fn(V3, [f32; 3], f32) -> [f32; 3],
) {
    let h = |k: i32| hf(k, 3, seed);
    let n = 4 + (h(0) * 3.0) as i32;
    let hub = V3::new(foot.x, foot.y + rad * 0.22, foot.z);
    for k in 0..n {
        let a = (k as f32 / n as f32 + h(1) * 0.3) * TAU;
        let (sa, ca) = a.sin_cos();
        let l = rad * (0.62 + 0.55 * h(10 + k));
        let up = rad * (0.45 + 0.85 * h(20 + k));
        let tip = V3::new(hub.x + ca * l, hub.y + up, hub.z + sa * l);
        let j = (h(30 + k) - 0.5) * 0.14;
        let c = [
            (DEAD_WOOD[0] + j).max(0.0),
            (DEAD_WOOD[1] + j * 0.9).max(0.0),
            (DEAD_WOOD[2] + j * 0.8).max(0.0),
        ];
        // Twigs are floored rather than scaled all the way down. Below
        // about a pixel a limb stops being a twig and becomes a dark
        // speck, and a scatter of dark specks on sand reads as dirt.
        let tw = (rad * 0.15).max(0.030);
        limb(t, cam, hub, tip, tw, tw * 0.55, 3, c, occ, shade);
        // Every other twig forks, which is the difference between a
        // tangle and a starfish.
        if h(40 + k) > 0.45 {
            let b = a + (h(50 + k) - 0.5) * 1.1;
            let (sb, cb) = b.sin_cos();
            let mid = V3::new(
                hub.x + ca * l * 0.55,
                hub.y + up * 0.55,
                hub.z + sa * l * 0.55,
            );
            let t2 = V3::new(
                mid.x + cb * l * 0.6,
                mid.y + up * (0.3 + 0.5 * h(60 + k)),
                mid.z + sb * l * 0.6,
            );
            limb(t, cam, mid, t2, tw * 0.7, tw * 0.4, 3, c, occ, shade);
        }
    }
}

/// Drop a prop's shadow onto the ground along the sun.
///
/// The caster is stood in for by two balls on a vertical line - a foot
/// and a crown, a base and a cap - and the shadow is roughly the hull of
/// where the sun puts the two of them on the floor: a lozenge that
/// starts under the prop and runs away downsun, as long as the sun is
/// low. That is the whole trick, and it is why the shadow lengthens and
/// swings round on its own over the day: nothing here is keyed on
/// anything but the sun vector and the prop's own size.
///
/// Why not a shadow map: at this canvas a useful one is another few
/// hundred thousand depth samples a frame, for props whose silhouette is
/// already a handful of lumps. A lozenge per lump is a hundredth of the
/// cost and, once the edges are soft, hard to tell apart.
///
/// The floor is not flat, so the lozenge is not laid flat. Every rim
/// point is dropped onto the real ground at its own position - over
/// water, onto the live swell - so a shadow bends over a bank and rides
/// a wave instead of hovering across them.
///
/// Two rings, a wide faint one and a tight dark one, which is the
/// penumbra. They overlap each other and they overlap the neighbours,
/// and neither matters: shadows are unioned with a max, not composited.
#[allow(clippy::too_many_arguments)]
fn footprint<G: Fn(f32, f32) -> f32>(
    m: &mut Mesh,
    cam: &Cam,
    ground: &G,
    throw: Throw,
    foot: (f32, f32),
    foot_r: f32,
    top_y: f32,
    top_r: f32,
    strength: f32,
) {
    use std::f32::consts::TAU;
    if strength < 0.02 || top_y < 0.02 {
        return;
    }
    // Where the sun puts the crown on the floor. The second term is the
    // stretch a ball's shadow gets from being lit from the side, folded
    // into the length rather than carried as a separate axis: the
    // lozenge stays a lozenge and the silhouette is within a few per
    // cent of the real ellipse.
    let len = top_y * throw.reach + top_r * (throw.stretch - 1.0) * 0.5;
    let (ux, uz) = (throw.dx, throw.dz);
    let (vx, vz) = (-throw.dz, throw.dx);
    let mid = (foot.0 + ux * len * 0.5, foot.1 + uz * len * 0.5);
    let my = ground(mid.0, mid.1) + SHADOW_LIFT;
    // Penumbra, carried as a pad on the radius. It widens with the
    // length of the shadow because a real one does: the further the
    // floor is from the thing blocking the light, the softer the edge.
    let pad = (0.10 + 0.085 * len) * (1.0 + 3.2 * throw.soft);
    // A blurred shadow has less of a core as well as more of an edge.
    let strength = strength * (1.0 - 0.30 * throw.soft);
    // Rim points at even angles, with the centre they are measured from
    // sliding between the foot and the crown as the angle sweeps. At
    // zero that is the crown's far side, at a half turn the foot's near
    // side, and at the quarter turns it is the middle of one flank - so
    // the long sides of the lozenge get points of their own rather than
    // being one straight chord each. Both the silhouette and the way it
    // follows the ground depend on that: a chord a tile and a half long
    // cuts corners off the shape and bridges every dip under it.
    const N: usize = 10;
    let mut out = [(0.0f32, 0.0f32, 0.0f32); 10];
    let mut ins = [(0.0f32, 0.0f32, 0.0f32); 10];
    for (i, (o, ip)) in out.iter_mut().zip(ins.iter_mut()).take(N).enumerate() {
        let th = TAU * i as f32 / N as f32;
        let (s, c) = th.sin_cos();
        let f = (c + 1.0) * 0.5;
        let (ex, ez) = (ux * c + vx * s, uz * c + vz * s);
        let (cx, cz) = (foot.0 + ux * len * f, foot.1 + uz * len * f);
        let r = foot_r + (top_r - foot_r) * f;
        let (ox, oz) = (cx + ex * (r + pad), cz + ez * (r + pad));
        // One ground read per rim point, shared by both rings: the two
        // are a tenth of a tile apart and the ground does not move that
        // fast. Sampling it twice doubled the most expensive call here.
        let oy = ground(ox, oz) + SHADOW_LIFT;
        *o = (ox, oy, oz);
        *ip = (cx + ex * r, oy, cz + ez * r);
    }
    let pr = |p: (f32, f32, f32)| cam.project(V3::new(p.0, p.1, p.2));
    // The tight ring is the umbra; the band out to the wide one is the
    // penumbra.
    let core = &ins;
    let mc = pr((mid.0, my, mid.1));
    for i in 0..N {
        let j = (i + 1) % N;
        // The umbra, as a fan off the middle.
        m.tri_blend(
            mc,
            pr(core[i]),
            pr(core[j]),
            [0.0; 3],
            strength,
            false,
        );
        // The penumbra, as the band *between* the two rings rather than
        // as a second disc under the first. The disc is the obvious way
        // to write it and costs the whole area of the shadow over
        // again, for a result the max throws away everywhere except the
        // rim.
        if throw.soft < 0.05 {
            m.tri_blend(pr(ins[i]), pr(out[i]), pr(out[j]), [0.0; 3], strength * 0.40, false);
            m.tri_blend(pr(ins[i]), pr(out[j]), pr(ins[j]), [0.0; 3], strength * 0.40, false);
        } else {
            // A wide penumbra in one flat band is a second, paler shadow
            // with an edge of its own. Stepped down in three it is a blur.
            let at = |p: (f32, f32, f32), q: (f32, f32, f32), f: f32| {
                (p.0 + (q.0 - p.0) * f, p.1 + (q.1 - p.1) * f, p.2 + (q.2 - p.2) * f)
            };
            for (f0, f1, a) in [(0.0, 0.33, 0.68), (0.33, 0.66, 0.40), (0.66, 1.0, 0.16)] {
                let (a0, a1) = (pr(at(ins[i], out[i], f0)), pr(at(ins[i], out[i], f1)));
                let (b0, b1) = (pr(at(ins[j], out[j], f0)), pr(at(ins[j], out[j], f1)));
                m.tri_blend(a0, a1, b1, [0.0; 3], strength * a, false);
                m.tri_blend(a0, b1, b0, [0.0; 3], strength * a, false);
            }
        }
    }
}

// ---- people -----------------------------------------------------------
//
// `grep -c npc src/iso.rs` used to answer zero. The glyph view has had
// villagers since the beginning and the diorama had never been told
// about them, so every settlement in the game was an empty set of
// buildings: you could talk to a blacksmith you could not see.
//
// One shape for everybody, the player included. The player was already
// here as a stack of two boxes, and the temptation was to leave him
// alone and give the villagers something better, which would have put
// two different kinds of human in one street. Instead he was moved on
// to this and everyone is cut from the same figure.

/// Standing height of a person, in tiles.
///
/// A tile is one unit and a house wall is 1.55 of them. 0.95 was two
/// thirds of a wall, which is the right proportion for a cottage and
/// came out at eight rendered pixels tall and four across: that is the
/// entire budget for a face, a head of hair, a beard and a pack, and
/// four of those five do not fit in it.
///
/// Three ways out, and only one of them survives being measured.
/// Halving `RES_DIV` fixes legibility everywhere at once and costs
/// 14.4 ms a frame against 8.6 (measured, `stage_cost`, 1184x752), so
/// it is twice the budget; it also halves the size of a pixel, which
/// is the one thing the look is not allowed to lose. Spending the
/// existing pixels better helps and is done below, but a beard is
/// still one pixel. So the figure grows.
///
/// The ceiling is not taste, it is the door head. A cottage's eave is
/// 1.48 above its floor and the opening is cut to 0.78 of that, so
/// the lintel is at 1.154 and anyone over it walks around town too
/// big for the holes they are meant to walk through. 1.08, times the
/// 1.03 top of the height jitter, times the 1.026 a hat adds, comes
/// to 1.141. It clears, and `a_villager_clears_their_own_front_door`
/// is there so the next person to raise this has to do the sum.
///
/// That is a fifth more height than 0.95 and it buys about two
/// rendered pixels, which is not much on its own; the rest of the
/// gain comes from spending them differently. See `person`: the
/// proportions below are deliberately not a human's. The honest cost
/// is that a villager now stands at nine tenths of their own doorway
/// rather than four fifths of it, which is a slightly dollish world,
/// and that is the trade.
const FOLK_H: f32 = 1.08;

/// Where a hanging arm sits in the figure's own frame: across to the
/// figure's own right, and up in fractions of its standing height.
///
/// Named, and not inlined into `person`, because `Kit::hand` places a
/// *working* hand against the same shoulder and the two have to agree.
/// They did not: the recut above moved the arm out from 0.160 to 0.205
/// and down from 0.56 to 0.545, the working positions were still
/// written against the old pair, and every villager holding anything
/// had the tool growing out of the middle of their chest. Every
/// position in `Kit::hand` and `Site::tool` is now a reach from here.
const ARM_OUT: f32 = 0.205;
const ARM_UP: f32 = 0.545;

/// Ground covered by one whole gait cycle, in tiles, for a figure of
/// this standing height.
///
/// One cycle is two paces, and a pace is a little over half the leg
/// that takes it. Scaled by height so a tall person covers the same
/// street in fewer steps.
///
/// One function because there are two things walking: villagers round
/// their own cell, and the watch along a wall-walk. Both drive the
/// stride off distance covered rather than off a clock, which is the
/// only way the legs cannot skate, and both used to carry their own
/// number for how much distance a cycle is worth. Two numbers for one
/// quantity is two gaits, and they disagreed by a tenth and only one
/// of them scaled with the figure.
fn stride_of(tall: f32) -> f32 {
    0.46 * tall
}

/// One person, at one instant: where they are standing relative to the
/// cell they belong to, which way they are looking, and how they are
/// coloured.
struct Folk {
    /// Offset from the middle of the cell, in tiles. Always inside the
    /// cell: see `folk_at`.
    off: (f32, f32),
    /// Unit vector the figure faces.
    face: (f32, f32),
    /// Where in the stride, in radians. One whole turn is a left pace
    /// and a right pace, so the legs cross twice in it.
    step: f32,
    /// How much of a stride to take: 0 standing still, 1 walking.
    gait: f32,
    /// Standing height in tiles, hair and hat not counted.
    tall: f32,
    /// Width multiplier. Applied across and along but never up, so a
    /// broad person and a slight one are the same height.
    ///
    /// Height was carrying the whole job of telling two people apart
    /// and it is the worst axis for it: a figure's height is read
    /// against the ground it happens to be standing on, and the ground
    /// in a village is never level.
    build: f32,
    tunic: [f32; 3],
    trouser: [f32; 3],
    skin: [f32; 3],
    hair: [f32; 3],
    /// Which cut: 0 bald, 1 crop, 2 mop, 3 long, 4 tied back. See
    /// `person` for what each one builds.
    cut: u8,
    /// 0 clean shaven, 1 chin, 2 full.
    beard: u8,
    hat: Option<[f32; 3]>,
    /// Pack body and the bedroll strapped across the top of it, or
    /// nothing. Two colours because one solid lump on someone's back
    /// is a hump: the join between the two is what says luggage.
    pack: Option<([f32; 3], [f32; 3])>,
    /// What they have in their hands, and therefore what they are
    /// doing. `Kit::None` is everyone who is only walking about.
    kit: Kit,
    /// Phase of the work itself, in radians, and nothing to do with
    /// the stride: a smith hammers at his own rate whether or not he
    /// is moving, and a sentry's spear does not swing with his legs.
    work: f32,
}

/// What a person is holding.
///
/// A village of people strolling with their arms swinging is a village
/// where nothing is being done, and the fix is not more animation: it
/// is a tool. At four rendered pixels across, a figure's pose carries
/// almost nothing, but a straight shaft held against the sky carries a
/// great deal, because it is the one part of a person that can be
/// longer than the person.
///
/// Every member here is floored at one rendered pixel by `Site::limb`,
/// which is the whole reason that primitive exists.
#[derive(Clone, Copy, PartialEq)]
enum Kit {
    None,
    /// A sentry's spear: butt on the walk, shaft past the head. Half as
    /// tall again as the man holding it, which is what makes a row of
    /// them read as a watch from across the village.
    Spear,
    /// A crossbow held level across the body. Honestly marginal at this
    /// size: the stock and the lath are a pixel each and together they
    /// read as "carrying something" rather than as a crossbow. It is
    /// here so the watch is not twenty copies of one man.
    Crossbow,
    /// A smith's hammer, rising and falling on the anvil.
    Hammer,
    /// A broom, head on the ground, raking back and forth.
    Broom,
    /// A rod out over the water.
    Rod,
    /// A crate carried at the chest. The one kit whose owner is still
    /// walking: hauling is the work, so standing still doing it would
    /// be the opposite of the point.
    Load,
    /// Goods held out over a counter. A monger serves from *behind*
    /// the stall, so this one is always paired with the stall's own
    /// facing: see `stall_facing`.
    Wares,
    /// A ladle over a pot, or a knife over a bench: a short tool
    /// working close in front of the body.
    Ladle,
}

impl Kit {
    /// Does holding this stop you wandering? Everything but a load is
    /// work done at one place, and the place is the fitting.
    fn still(self) -> bool {
        !matches!(self, Kit::None | Kit::Load)
    }

    /// Where the working hand is, in the figure's own frame: across to
    /// its right, up in fractions of its height, and ahead of it.
    /// `None` leaves both arms swinging with the stride.
    ///
    /// The hand goes where the tool is rather than the other way
    /// about. An arm is one rendered pixel wide and it is not going to
    /// read as an arm at any angle, but an arm that has *left the
    /// stride* reads as a person doing something with it, and that is
    /// the only part of the pose that survives.
    ///
    /// Across and up are written as a reach from `ARM_OUT`/`ARM_UP`
    /// rather than as plain numbers, because they are the same shoulder
    /// a hanging arm uses and a recut of the figure moves both. The
    /// third is left absolute: nothing about how far forward a hand
    /// reaches depends on where the shoulder is.
    fn hand(self, work: f32) -> Option<(f32, f32, f32)> {
        let (a, u, d) = match self {
            Kit::None => return None,
            Kit::Spear => (0.040, 0.020, 0.06),
            Kit::Crossbow => (-0.020, 0.020, 0.14),
            // Rides the swing, which is what makes the shoulder read
            // as driving the hammer rather than hanging off it.
            Kit::Hammer => {
                let u = (0.5 - 0.5 * work.cos()).powf(2.2);
                (0.010, -0.040 + 0.14 * u, 0.12 + 0.06 * u)
            }
            Kit::Broom => (-0.020, 0.060, 0.16),
            Kit::Rod => (0.000, -0.020, 0.12),
            // Both arms are under the crate, so this one is the near
            // arm and the far one is left to the stride: a load that
            // locked both arms made a walking figure's whole top half
            // rigid, and the crate was already saying that.
            Kit::Load => (-0.020, 0.000, 0.18),
            // Reaching over the counter and back, which is the one
            // motion a figure this size can make that is unmistakably
            // a transaction.
            Kit::Wares => (-0.060, -0.020 + 0.05 * work.sin(), 0.22 + 0.10 * work.sin()),
            Kit::Ladle => (-0.020, 0.020, 0.14),
        };
        Some((ARM_OUT + a, ARM_UP + u, d))
    }
}

/// A job somebody is standing at, and the thing they are standing at to
/// do it.
#[derive(Clone, Copy)]
struct Job {
    kit: Kit,
    /// The way the work is: the forge, the counter, the water. A worker
    /// faces their work and stays on it, which is the whole difference
    /// between somebody working and somebody walking past.
    face: (f32, f32),
}

/// The sixteen glyph colours as diorama albedo.
///
/// Not the terminal's colours. A terminal red is full saturation and
/// everything in this renderer is lit, so a pure red villager comes out
/// as a glowing cherry in a street of muted browns. These are the same
/// hues taken down to the value range the rest of the palette lives in,
/// which keeps the one thing the colour is actually for - telling two
/// people apart at a glance - and loses the fairground.
fn folk_rgb(c: ratatui::style::Color) -> [f32; 3] {
    use ratatui::style::Color as C;
    match c {
        C::Red => [0.62, 0.22, 0.20],
        C::LightRed => [0.78, 0.33, 0.28],
        C::Green => [0.28, 0.48, 0.26],
        C::LightGreen => [0.44, 0.66, 0.36],
        C::Yellow => [0.72, 0.60, 0.24],
        C::LightYellow => [0.86, 0.76, 0.42],
        C::Blue => [0.24, 0.32, 0.58],
        C::LightBlue => [0.40, 0.54, 0.76],
        C::Magenta => [0.52, 0.26, 0.50],
        C::LightMagenta => [0.72, 0.44, 0.68],
        C::Cyan => [0.24, 0.52, 0.54],
        C::LightCyan => [0.44, 0.72, 0.74],
        C::Gray => [0.52, 0.50, 0.48],
        C::DarkGray => [0.34, 0.33, 0.33],
        C::Rgb(r, g, b) => [r as f32 / 300.0, g as f32 / 300.0, b as f32 / 300.0],
        _ => [0.68, 0.66, 0.62],
    }
}

/// How the person on a cell is standing at this instant.
///
/// Pure in `(wx, wy, wave)` and nothing else, which is not a style
/// preference: the frame is only rebuilt when a fingerprint of the
/// scene changes, so anything that reads a clock the fingerprint does
/// not know about, or a global generator whose state depends on how
/// many other people were drawn first, makes the whole view shimmer.
/// Everything below is a hash of the cell or a function of `wave`.
///
/// Motion stays inside the cell on purpose. The glyph view, collision,
/// and every `f` and `x` the player presses all agree that the person
/// is *on* this tile, and a renderer that walks them two tiles down the
/// street would be the only thing in the game that disagreed.
///
/// `job` is what the cell they are standing on has them doing, and it
/// overrides the wandering: somebody at work is somebody who stays at
/// the fitting, facing it. See `chore_at`.
fn folk_at(wx: i32, wy: i32, wave: f32, tint: [f32; 3], job: Option<Job>) -> Folk {
    let k = |s: u32| r01(wx, wy, s);
    // Half the village has somewhere to be and half is minding a stall.
    // The merchants are the ones the player walks up to, so the ones
    // who stand still have to be a real share of them or the street
    // reads as a crowd milling with nobody serving.
    //
    // Work wins over both: a smith wanders off his anvil for nobody.
    let fixed = job.map(|j| j.kit.still()).unwrap_or(false);
    let roams = !fixed && k(0x9001) > 0.45;
    // One slow closed loop, so they potter about and come back. A
    // figure-of-eight rather than a circle: a circle at this size is a
    // wobble, and the eight has two reversals in it, which is what
    // makes the walk read as a walk and not as a drift.
    // 0.8 rather than the 0.55 it was. The loop was traversed slowly
    // enough that, now the legs are paced off ground covered, a
    // villager took one pace every second and a half: honest, and it
    // looked like wading. At 0.8 the cadence is a little under two
    // paces a second, which is a stroll, and the loop still takes six
    // seconds so nobody is sprinting round their own tile.
    let t = wave * 0.8 + k(0x9002) * TAU;
    let (ax, az) = (0.26 * (0.6 + 0.4 * k(0x9003)), 0.22 * (0.6 + 0.4 * k(0x9004)));
    let ph = k(0x9005) * TAU;
    let (off, vel) = if roams {
        (
            (ax * t.sin(), az * (2.0 * t + ph).sin()),
            (ax * t.cos(), 2.0 * az * (2.0 * t + ph).cos()),
        )
    } else {
        // Standing: a slow weight shift, and no stride at all.
        let sway = (wave * 0.8 + ph).sin();
        (
            ((k(0x9006) - 0.5) * 0.30 + sway * 0.015, (k(0x9007) - 0.5) * 0.30),
            (0.0, 0.0),
        )
    };
    // A worker stands a little off the middle of their own cell,
    // towards the thing they are working at. Half a pace: the fitting
    // is on the next cell and a smith on the far side of his own
    // square is a smith standing in the street.
    // 0x9017 and up: everything below 0x9017 is spoken for by the
    // appearance block at the bottom of this function, and sharing a
    // seed does not just correlate two numbers, it makes them equal.
    let off = match job {
        Some(j) if j.kit.still() => (
            j.face.0 * 0.22 + (k(0x9017) - 0.5) * 0.10,
            j.face.1 * 0.22 + (k(0x9018) - 0.5) * 0.10,
        ),
        _ => off,
    };
    // Speed along the path, used both for which way they are looking
    // and for whether the legs move at all.
    let sp = (vel.0 * vel.0 + vel.1 * vel.1).sqrt();
    let face = if let Some(j) = job.filter(|j| j.kit.still()) {
        j.face
    } else if sp > 1e-3 {
        (vel.0 / sp, vel.1 / sp)
    } else {
        // Idlers face a fixed way, picked per cell, but spend most of
        // their time facing south: that is where the camera is, and a
        // row of merchants all showing the player their backs is the
        // one arrangement that looks wrong from every angle.
        let a = (k(0x9008) - 0.5) * 1.9;
        (a.sin(), a.cos())
    };
    // The stride comes off ground covered, not off the clock.
    //
    // `step: t * 6.0` turned the legs over at a fixed rate, so a
    // figure rounding the end of the eight, where it has nearly
    // stopped, paced out exactly as fast as one crossing the middle at
    // full tilt. That is a moonwalk, and at this size it is the
    // loudest single tell that these are boxes being animated rather
    // than people walking.
    //
    // So integrate the path and let distance drive the phase. The
    // path is periodic in `t` with period TAU, so the circuit is
    // measured once and the whole-circuit count multiplied by it, and
    // only the part of the current circuit already walked has to be
    // integrated. Both come out of the one pass below, which is what
    // makes them agree exactly at the seam: get that wrong and the
    // legs jerk once every time round.
    let speed_at = |u: f32| {
        let a = ax * u.cos();
        let b = 2.0 * az * (2.0 * u + ph).cos();
        (a * a + b * b).sqrt()
    };
    // Simpson, on a grid fixed to the loop rather than to the
    // interval being measured.
    //
    // This is the part that had to be got right twice. A rule whose
    // panel width grows with the interval has an error that grows
    // with it too, and what lands in the phase is the *derivative* of
    // that error. Where the figure is crawling round a reversal the
    // derivative of the error and the speed itself are the same size,
    // so the legs ticked over at whatever the quadrature felt like,
    // which is the moonwalk again wearing a hat. On a fixed grid the
    // error per panel is a constant and cancels out of the
    // derivative; only the one part-panel at the near end varies, and
    // it is a ninety-sixth of a circuit wide.
    //
    // One pass returns both the length of the whole circuit, which
    // the loop count is multiplied by, and how far round it the
    // figure has walked.
    let walked = |to: f32| -> (f32, f32) {
        const N: usize = 48;
        let h = TAU / (2.0 * N as f32);
        let (mut total, mut part) = (0.0f32, 0.0f32);
        let mut u = 0.0f32;
        for _ in 0..N {
            let panel =
                (speed_at(u) + 4.0 * speed_at(u + h) + speed_at(u + 2.0 * h)) * (h * (1.0 / 3.0));
            if to >= u + 2.0 * h {
                part += panel;
            } else if to > u {
                let r = to - u;
                part += (speed_at(u) + 4.0 * speed_at(u + r * 0.5) + speed_at(to)) * (r / 6.0);
            }
            total += panel;
            u += 2.0 * h;
        }
        (total, part)
    };
    let tall = FOLK_H * (0.93 + 0.10 * k(0x9009));
    let stride = stride_of(tall);
    let step = if roams {
        let loops = (t / TAU).floor();
        let (circuit, part) = walked(t - loops * TAU);
        // The whole-circuit part is reduced modulo the stride in f64.
        // The game clock runs for hours, `t` reaches five figures,
        // and an f32 phase that large has lost the fraction of a
        // radian the sine actually needs.
        let whole = (loops as f64 * circuit as f64) % stride as f64;
        (whole as f32 + part) / stride * TAU
    } else {
        0.0
    };
    // `gait` is only the swing's amplitude now, and it saturates well
    // below the path's usual speed: the phase already slows at the
    // turns, and damping the amplitude there as well left the legs
    // locked together through every reversal.
    let gait = (sp / 0.08).min(1.0);
    Folk {
        off,
        face,
        step,
        gait,
        tall,
        build: 0.88 + 0.26 * k(0x9010),
        tunic: tint,
        // Legs are nobody's accent colour. Kept dark and close to
        // neutral so the tunic is the thing that identifies a person.
        trouser: [
            0.20 + 0.10 * k(0x900A),
            0.18 + 0.09 * k(0x900B),
            0.17 + 0.11 * k(0x900C),
        ],
        // Taken down about a tenth from what they were. The head
        // used to be one eighth of the figure and is now a third, so
        // the same albedo is three times the area of near-white and a
        // street of them reads as a crowd of lightbulbs.
        skin: match (k(0x900D) * 4.0) as u32 {
            0 => [0.78, 0.64, 0.50],
            1 => [0.66, 0.50, 0.36],
            2 => [0.50, 0.36, 0.25],
            _ => [0.71, 0.57, 0.43],
        },
        // Hair is the strongest mark a person has at this size, and
        // it is strong precisely because the head is now a third of
        // the figure: a dark cap over a pale face is two pixels of
        // hard contrast in the place the eye already looks.
        hair: match (k(0x9011) * 6.0) as u32 {
            0 => [0.08, 0.06, 0.05],
            1 => [0.19, 0.13, 0.09],
            2 => [0.34, 0.22, 0.13],
            3 => [0.46, 0.24, 0.11],
            4 => [0.63, 0.50, 0.26],
            _ => [0.58, 0.57, 0.54],
        },
        // Weighted, not uniform. A fifth of the street in a ponytail
        // reads as a costume department; a bald head is rare enough to
        // be worth noticing when it turns up.
        cut: match k(0x9012) {
            v if v < 0.08 => 0,
            v if v < 0.42 => 1,
            v if v < 0.74 => 2,
            v if v < 0.91 => 3,
            _ => 4,
        },
        beard: match k(0x9013) {
            v if v < 0.62 => 0,
            v if v < 0.82 => 1,
            _ => 2,
        },
        // A good third of a market carries something. The pack is
        // the only part that changes the silhouette from behind,
        // which is the half of the time the camera gets.
        pack: (k(0x9014) > 0.62).then(|| {
            (
                match (k(0x9015) * 3.0) as u32 {
                    0 => [0.34, 0.26, 0.17],
                    1 => [0.46, 0.40, 0.28],
                    _ => [0.27, 0.24, 0.21],
                },
                match (k(0x9016) * 3.0) as u32 {
                    0 => [0.58, 0.50, 0.37],
                    1 => [0.47, 0.35, 0.30],
                    _ => [0.37, 0.42, 0.39],
                },
            )
        }),
        // Down from better than half the village to about a third.
        // A hat is now a brim five pixels across sitting on a head
        // four across, which is a much louder mark than it was when
        // it was a slab on a two-pixel skull, and at the old rate the
        // market read as a hat shop.
        hat: (k(0x900E) > 0.66).then(|| {
            if k(0x900F) > 0.5 {
                // Straw, and duller than real straw. Lit, the honest
                // colour came out a pixel off white and was the
                // brightest thing in a village of browns.
                [0.60, 0.52, 0.30]
            } else {
                [tint[0] * 0.55, tint[1] * 0.55, tint[2] * 0.58]
            }
        }),
        kit: job.map(|j| j.kit).unwrap_or(Kit::None),
        // Each trade at its own rate, and offset per cell so a row of
        // them is not one machine. A hammer is the fast one because a
        // hammer is the only tool here that strikes.
        work: wave
            * match job.map(|j| j.kit) {
                Some(Kit::Hammer) => 4.2,
                Some(Kit::Broom) => 2.1,
                Some(Kit::Ladle) => 1.6,
                Some(Kit::Wares) => 1.1,
                _ => 1.0,
            }
            + k(0x9012) * TAU,
    }
}

/// A townsperson with no name, or `None` for a cell nobody is crossing.
///
/// The roster in `assets/npcs.json` is hand written: the home village
/// has forty people in it and every procedural settlement in the world
/// has exactly three, a smith, a monger and a digger, because those
/// three are templates the generator stamps. A town of twenty houses
/// with three people in it reads as abandoned, and the one thing the
/// renderer was asked for was the people.
///
/// So the paving gets walkers. They are scenery: no name, no dialogue,
/// and the player walks through them. That is a real cost and it is
/// the reason this is one function and one call - deleting it puts the
/// towns back to three. The alternative was to invent NPCs in
/// `world.rs`, which is tile data the whole game reads, for the sake
/// of a picture.
///
/// Surface only. The labyrinth dims spell their corridors with the
/// same tile, and nobody lives in a pyramid.
/// `quay` is a deck cell with open water beside it, which is the only
/// part of a jetty anyone would be standing on with a rod.
fn stroller_at(t: Tile, quay: bool, wx: i32, wy: i32, dim: Dimension) -> Option<[f32; 3]> {
    if !matches!(dim, Dimension::Surface) {
        return None;
    }
    if t != Tile::Path && !(t == Tile::Dock && quay) {
        return None;
    }
    let h = h2(wx, wy, 0x9A11);
    // Twice as many people on the market square as on an ordinary
    // street. One in fifteen paving cells is about right for a lane and
    // reads as empty across a square thirty cells wide: the thing that
    // makes a market lively is the count, not the stalls.
    //
    // The jetty's edge is thinner again. Every cell of it is quayside
    // and a rod is a long thing: at the street's density the pier came
    // out as a picket fence of anglers.
    let step = if t == Tile::Dock {
        13
    } else if crate::world::in_market_square(wx, wy) {
        7
    } else {
        15
    };
    if h % step != 0 {
        return None;
    }
    // Workaday colours, and deliberately duller than the roster's.
    // The named NPCs wear the glyph view's bright livery, and that is
    // what should catch the eye in a crowd: the person worth walking
    // over to is the one in red, not the one in fustian.
    Some(match (h >> 9) % 6 {
        0 => [0.44, 0.36, 0.26],
        1 => [0.33, 0.38, 0.30],
        2 => [0.30, 0.34, 0.44],
        3 => [0.48, 0.44, 0.38],
        4 => [0.40, 0.30, 0.28],
        _ => [0.36, 0.40, 0.42],
    })
}

/// What the person on this cell is doing, read off what is standing
/// next to them.
///
/// The village's people used to all be doing the same thing, which was
/// strolling, and a street of strollers reads as a screensaver. The
/// fix is not a longer list of animations: it is that the work is
/// *tied to the fitting*. A hammer only means anything swung at a
/// forge, and a figure stirring in the middle of an empty square is
/// worse than a figure standing still.
///
/// So this asks the four neighbouring cells what is there and hands
/// back the matching trade, facing it. Nothing here invents a worker
/// where there is nothing to work at: the last two arms are the only
/// unanchored ones, and they are both rate-limited, because a street
/// where everybody is sweeping is as wrong as one where nobody is.
///
/// Four tile reads and two hashes, on the people the pass has already
/// decided to draw. It is not a search.
fn chore_at<A: Fn(i32, i32) -> usize>(
    wx: i32,
    wy: i32,
    dx: i32,
    dy: i32,
    tiles: &[Tile],
    at: &A,
    dim: Dimension,
) -> Option<Job> {
    if !matches!(dim, Dimension::Surface) {
        return None;
    }
    const SIDES: [(i32, i32); 4] = [(0, -1), (1, 0), (0, 1), (-1, 0)];
    let mut built = None;
    let mut water = None;
    for (ax, ay) in SIDES {
        let n = tiles[at(dx + ax, dy + ay)];
        let face = (ax as f32, ay as f32);
        match n {
            // The smithy. Both stations count: the smith stands
            // between his smelter and his forge and works at whichever
            // he is turned to.
            Tile::Forge | Tile::Smelter => {
                return Some(Job {
                    kit: Kit::Hammer,
                    face,
                })
            }
            Tile::CookingPot | Tile::BaitBench => {
                return Some(Job {
                    kit: Kit::Ladle,
                    face,
                })
            }
            // A stall is served from behind it. In front of one you
            // are a customer, and a customer is somebody standing
            // about, which the square already has plenty of.
            Tile::Stall => {
                let (sfx, sfy) = crate::world::stall_facing(wx + ax, wy + ay);
                if (sfx, sfy) == (ax, ay) {
                    return Some(Job {
                        kit: Kit::Wares,
                        face,
                    });
                }
            }
            Tile::Water | Tile::DeepWater | Tile::MineralWater => water = Some(face),
            Tile::Wall | Tile::Roof | Tile::DoorHouse | Tile::DoorRod | Tile::DoorSchool => {
                built = Some((ax, ay))
            }
            _ => {}
        }
    }
    // Off the end of the pier. The rod is the longest thing anybody in
    // the village carries, so this is the one trade that reads from
    // right across the bay.
    if let Some(face) = water {
        if tiles[at(dx, dy)] == Tile::Dock {
            return Some(Job {
                kit: Kit::Rod,
                face,
            });
        }
    }
    // Sweeping the step. Faced away from the wall, because a street is
    // swept outward, and one in three so a terrace is not a chorus.
    if let Some((ax, ay)) = built.filter(|_| h2(wx, wy, 0x9B01) % 3 == 0) {
        return Some(Job {
            kit: Kit::Broom,
            face: (-ax as f32, -ay as f32),
        });
    }
    // Carrying something somewhere, which is the one job that is not
    // tied to a place: it is tied to the street. The face is ignored,
    // since a hauler is still walking and faces the way they are
    // going.
    (h2(wx, wy, 0x9B02) % 5 == 0).then_some(Job {
        kit: Kit::Load,
        face: (0.0, 1.0),
    })
}

/// One guard on a wall-walk at one instant.
struct Guard {
    /// Position along the run, in world cells. The cell that draws him
    /// is its floor: see `watch_on`.
    u: f32,
    folk: Folk,
}

/// How far a guard covers per unit of `wave`.
///
/// `wave` runs at 1.2 a second, so this is about two fifths of a cell
/// a second: an unhurried walk. A patrol that marched read as somebody
/// late for something, and one slower than this never visibly got
/// anywhere between two glances at the same wall.
const PACE: f32 = 0.33;


/// Cells of wall-walk per guard, give or take: a beat of eleven is one
/// man, and a long curtain run gets one for each further eleven. The
/// home rampart's turrets are about eleven apart, so each of its beats
/// carries exactly one; a procedural town's runs are unbroken for
/// thirty or sixty cells and would otherwise read as abandoned.
const BEAT_PER_GUARD: i32 = 11;

/// Most men one beat will carry. A cap rather than no cap because
/// this is per cell of walk in the window: see `watch_on`.
const BEAT_GUARDS_MAX: u32 = 5;

/// The guards standing over this cell of wall-walk, at this instant.
///
/// A beat is the clear stretch between the two things a guard turns at
/// (`world::wall_beat_at`), and a guard is a cosine along it: out to
/// one end, slowing into the turn, back. The cosine rather than a
/// triangle because a triangle reverses at full speed, and a figure
/// that changes direction without decelerating reads as a bounced
/// ball.
///
/// Deterministic in the beat and in `wave`, and in nothing else. That
/// is what lets the cell he is over be the one that draws him: every
/// cell of the beat works out the same positions and at most one of
/// them agrees that the guard is its business.
fn watch_on(
    rc: &crate::world::WallCell,
    wave: f32,
    seed: u32,
    wx: i32,
    wy: i32,
) -> impl Iterator<Item = Guard> {
    let beat = crate::world::wall_beat_at(wx, wy, seed);
    let along = rc.along;
    let along_x = rc.along_x;
    (0..BEAT_GUARDS_MAX).filter_map(move |k| {
        let beat = beat?;
        let n = (beat.len() / BEAT_PER_GUARD).clamp(1, BEAT_GUARDS_MAX as i32) as u32;
        if k >= n {
            return None;
        }
        // The guard walks between the middles of the two end cells, so
        // his floor runs over exactly the cells of the beat and never
        // one past either end.
        let span = (beat.len() - 1).max(0) as f32;
        // Keyed on the beat's own ends, which is a name the whole
        // stretch agrees on and no single cell owns.
        let key = (beat.lo * 31 + along_x as i32, beat.hi * 17 + k as i32);
        let kk = |s: u32| r01(key.0, key.1, s);
        let cycle = (2.0 * span / PACE).max(1.0);
        // Two guards on one beat are put half a circuit apart rather
        // than at a random offset, so they pass each other instead of
        // walking in step.
        let phi = (wave / cycle + k as f32 / n as f32 + kk(0x9C01)).rem_euclid(1.0);
        let (sn, cs) = (TAU * phi).sin_cos();
        let frac = 0.5 - 0.5 * cs;
        let u = beat.lo as f32 + 0.5 + span * frac;
        if u.floor() as i32 != along {
            return None;
        }
        // Distance covered since the start of the circuit: out and
        // back, so it keeps climbing through the turn.
        let walked = if phi < 0.5 {
            span * frac
        } else {
            span * (2.0 - frac)
        };
        let dir = if sn >= 0.0 { 1.0 } else { -1.0 };
        let face = if along_x { (dir, 0.0) } else { (0.0, dir) };
        // A spear in two hands out of three. The crossbow is here so
        // the watch is not twenty copies of one man; see `Kit`.
        let kit = if kk(0x9C02) > 0.66 {
            Kit::Crossbow
        } else {
            Kit::Spear
        };
        // Livery, and deliberately not the street's browns and
        // greens. A town pays its watch to be recognisable.
        let tunic = [
            0.26 + 0.10 * kk(0x9C03),
            0.27 + 0.07 * kk(0x9C04),
            0.33 + 0.12 * kk(0x9C05),
        ];
        let tall = FOLK_H * (0.94 + 0.12 * kk(0x9C06));
        Some(Guard {
            u,
            folk: Folk {
                off: (0.0, 0.0),
                face,
                // The same gait the street walks: distance covered
                // over `stride_of`, so a tall guard paces the walk in
                // fewer steps exactly as a tall villager does.
                step: walked / stride_of(tall) * TAU,
                // Dies away into the turn with the speed, so he stops
                // marching on the spot at the turret.
                gait: (sn.abs() * 1.4).min(1.0),
                tall,
                build: 0.92 + 0.18 * kk(0x9C08),
                tunic,
                trouser: [0.20, 0.19, 0.21],
                // The same four the street uses, and for the same
                // reason: the head is a third of the figure now, so a
                // pale face is a large patch of near-white and the
                // brighter set read as lamps on a parapet.
                skin: match (kk(0x9C07) * 4.0) as u32 {
                    0 => [0.78, 0.64, 0.50],
                    1 => [0.66, 0.50, 0.36],
                    2 => [0.50, 0.36, 0.25],
                    _ => [0.71, 0.57, 0.43],
                },
                hair: match (kk(0x9C09) * 4.0) as u32 {
                    0 => [0.08, 0.06, 0.05],
                    1 => [0.19, 0.13, 0.09],
                    2 => [0.34, 0.22, 0.13],
                    _ => [0.46, 0.24, 0.11],
                },
                // Cropped or shaven, never a mop or a tail. The cap
                // goes over it, so a long cut would be two pixels of
                // hair escaping from under a helmet, and a watch is
                // the one body of men in the village who would have
                // been told to cut it.
                cut: if kk(0x9C0A) < 0.18 { 0 } else { 1 },
                beard: match kk(0x9C0B) {
                    v if v < 0.55 => 0,
                    v if v < 0.85 => 1,
                    _ => 2,
                },
                // Nothing on the back. A guard on a four-foot walk is
                // seen against the sky from below, and a pack on that
                // silhouette reads as a hunchback rather than as kit.
                pack: None,
                // A steel cap on all of them, which is the cheapest
                // pixel that separates the watch from the crowd.
                hat: Some([0.44, 0.45, 0.48]),
                kit,
                work: 0.0,
            },
        })
    })
}

/// What kind of surface a tile presents, which decides how its top and
/// sides are broken up.
#[derive(Clone, Copy, PartialEq)]
enum Surf {
    Grass,
    Sand,
    Cobble,
    Plank,
    Brick,
    Shingle,
    Stone,
    Water,
    Snow,
    Plain,
}

// ---- dimension entrances ----------------------------------------------
//
// Where a dimension begins used to be a tile the renderer had never
// heard of. `DimPortal`, `PortalFrame`, `MineEntrance`, `MineFrame` and
// `MountainEntrance` all fell through `tile_look`'s default arm and drew
// as ordinary grass, so the one landmark worth walking across a
// continent for was invisible: you found a mineshaft by standing on it.
//
// They are built here as *places* rather than as glowing rectangles - a
// timber adit with a minecart on rails, a stepped pyramid, a voussoir
// archway, a steaming pool - because a structure you walk into tells you
// what is on the other side from its silhouette, before any glyph or
// tooltip gets a chance to.
//
// Everything keys off the **anchor** cell, the one the game actually
// teleports from, and nothing off the frame tiles. The generator writes
// `PortalFrame` and `MineFrame` as a top-down drawing of a 5x4 or 3x2
// box - the same sort of plan `house_plan` has to undo - and those cells
// exist to stop the player walking round the back, not to say where
// stone goes. Read literally they would give five separate pillars
// again. So the anchor raises one model over the whole reserved
// footprint and the frame cells draw nothing at all.
//
// Three things the models have to respect, in order of how badly they
// break the game if ignored:
//
//  1. The anchor stays walkable and stays *pickable*. `pick` inverts the
//     projection against the tile height field, not against this
//     geometry, and these tiles keep their default ground height in
//     `tile_look`, so a three-tile arch cannot swallow its own doorway.
//     Every model also leaves the anchor column itself clear, so the
//     player walks into a mouth instead of into a wall.
//  2. Nothing is built south of the anchor. `dim_portal_for` validates
//     the approach lane at `(x, y + 1)` and nothing else, so that lane
//     is the one direction a structure may not grow into. Rings are
//     centred a tile north and left open on the south side.
//  3. Shape comes from `r01`/`h2` on the anchor's own world coordinates,
//     never from a counter or a thread-local, so a gateway keeps its
//     stones between frames and between runs.

use crate::world::Dimension;

/// Unit vector along the camera's right in world space, for the yaw at
/// the top of the file. Billboarded puffs are built on it, so a wisp of
/// steam faces the viewer instead of turning edge-on and vanishing.
const WRIGHT: V3 = V3 {
    x: 0.70710677,
    y: 0.0,
    z: -0.70710677,
};

/// Which entrance model a cell is asking for.
///
/// Three of the four come from a tile that only ever means one thing;
/// the arched portals all share `DimPortal` and are told apart by where
/// they lead, which the generator can recompute from the cell alone.
#[derive(Clone, Copy, PartialEq)]
enum Gate {
    /// Timber-framed adit into the Mines.
    Adit,
    /// Flooded A-frame shaft into the Lakebed.
    Shaft,
    /// Cave mouth in the flank of a river-source mountain.
    Grotto,
    /// Arched portal, modelled on its destination.
    Dim(Dimension),
    /// One cell of a pyramid's body, at this offset from its anchor.
    Pyr(i32, i32),
}

/// The gate a tile hosts, or `None` for everything else.
///
/// `dim_portal_for` is the same call the interact handler uses to decide
/// where stepping on the tile sends you, so the model and the
/// destination cannot drift apart: there is one answer and both read it.
fn gate_at(t: Tile, wx: i32, wy: i32, seed: u32) -> Option<Gate> {
    match t {
        Tile::MineEntrance => Some(if crate::world::is_lakebed_entrance_anchor(wx, wy, seed) {
            Gate::Shaft
        } else {
            Gate::Adit
        }),
        Tile::MountainEntrance => Some(Gate::Grotto),
        Tile::DimPortal => crate::world::dim_portal_for(wx, wy, seed).map(Gate::Dim),
        Tile::PortalFrame => match crate::world::portal_frame_at(wx, wy, seed) {
            Some((Dimension::Pyramid, dx, dy)) => Some(Gate::Pyr(dx, dy)),
            _ => None,
        },
        _ => None,
    }
}

/// Everything a gate builder needs about where it is standing.
///
/// Generic over the two closures rather than boxing them: the object
/// pass owns the sun and the live height field as closures over half the
/// frame's state, and a builder that can sample them directly is a
/// builder that can sit a column on a slope.
struct Site<'a, SH, G> {
    cam: &'a Cam,
    shade: &'a SH,
    /// Live ground height at a *local* point, the same one shadows land
    /// on. Model space is offset from it, see `Site::g`.
    ground: &'a G,
    /// Middle of the anchor tile, in the object pass's local coordinates.
    cx: f32,
    cz: f32,
    /// Ground under that middle. Model y is measured from here.
    gy: f32,
    /// World coordinates of the anchor, which is the only seed any of
    /// this is allowed to use.
    wx: i32,
    wy: i32,
    occ: f32,
    /// Animation phase, in the units the chimney smoke uses.
    wave: f32,
    /// Always true now that props are drawn at full detail at every
    /// distance. Kept as a field rather than threaded out of every
    /// trimming, so the distinction is still expressible if the cost
    /// ever argues for it again.
    detail: bool,
    throw: Throw,
    shadow: f32,
    /// Which way the model's own +z points, as a unit vector in world
    /// plan. `(0, 1)` is south, which is where the camera is and the way
    /// every model here was drawn before anything asked to be turned.
    ///
    /// A market stall is the reason this exists: the stalls on the
    /// square all faced the sea, because south is the direction a model
    /// gets when nobody decides. See `Site::rz`.
    turn: (f32, f32),
}

// Copy by hand rather than derived: a derive would demand `SH: Copy`
// and `G: Copy` of the closures, which are held by reference here
// precisely so they need not be either.
impl<SH, G> Clone for Site<'_, SH, G> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<SH, G> Copy for Site<'_, SH, G> {}

impl<SH, G> Site<'_, SH, G>
where
    SH: Fn(V3, [f32; 3], f32) -> [f32; 3],
    G: Fn(f32, f32) -> f32,
{
    /// Model plan coordinates to world plan coordinates, which is where
    /// `turn` is applied.
    ///
    /// One choke point on purpose. Every model here is drawn in its own
    /// frame and reaches the world through `v`, `g` and the two shadow
    /// helpers, so turning the frame here turns the awning, the
    /// trestles, the goods under them and the shadow as one object. A
    /// builder that rotated its own posts would have to remember to
    /// rotate everything else too, and a market stall is twenty-odd
    /// pieces.
    fn rz(&self, x: f32, z: f32) -> (f32, f32) {
        let (fx, fz) = self.turn;
        (x * fz + z * fx, z * fz - x * fx)
    }

    /// The same rotation for a direction: a face normal is in the
    /// model's frame, and shading it unturned lights a turned wall as
    /// though it still faced the old way.
    fn rn(&self, n: V3) -> V3 {
        let (ax, az) = self.rz(n.x, n.z);
        V3::new(ax, n.y, az)
    }

    /// Which of each opposed pair of a block's sides is the near one,
    /// as a sign per model axis. With no turn both are +1, which is the
    /// pair every model built on `bx` was drawn against.
    fn near(&self) -> (f32, f32) {
        let s = |n: V3| {
            if self.rn(n).dot(TOCAM) >= 0.0 {
                1.0
            } else {
                -1.0
            }
        };
        (s(V3::new(1.0, 0.0, 0.0)), s(V3::new(0.0, 0.0, 1.0)))
    }

    /// Model space to a world point. The origin is the middle of the
    /// anchor cell at ground level, +x is east, +z is south - which is
    /// the way the player comes in - and -z is into the structure.
    fn v(&self, x: f32, y: f32, z: f32) -> V3 {
        let (ax, az) = self.rz(x, z);
        V3::new(self.cx + ax, self.gy + y, self.cz + az)
    }

    fn p(&self, x: f32, y: f32, z: f32) -> (f32, f32, f32) {
        self.cam.project(self.v(x, y, z))
    }

    /// Ground at a model-space point, as a model-space height. What
    /// anything standing off the anchor's own centre has to sit on: the
    /// ground these gates are built on is not flat, and a ring of
    /// boulders laid at a single height sinks into the uphill side.
    fn g(&self, x: f32, z: f32) -> f32 {
        let (ax, az) = self.rz(x, z);
        (self.ground)(self.cx + ax, self.cz + az) - self.gy
    }

    /// Per-instance roll, hashed off the anchor and a salt.
    fn r(&self, k: u32) -> f32 {
        r01(self.wx, self.wy, 0x4A00 ^ k)
    }

    /// One flat-shaded quad in model space. `cull` drops faces pointing
    /// away from the camera, which is most of the faces of a box.
    fn face(&self, t: &mut Mesh, q: [[f32; 3]; 4], n: V3, col: [f32; 3], cull: bool) {
        let n = self.rn(n);
        if cull && n.dot(TOCAM) <= 0.0 {
            return;
        }
        t.quad(
            q.map(|a| self.p(a[0], a[1], a[2])),
            (self.shade)(n, col, self.occ),
        );
    }

    /// Axis-aligned block, camera-facing faces only. Masonry, timber and
    /// ice are all cut from this one shape; the three faces a 45-degree
    /// camera can see are the only ones built, which is what keeps a
    /// stepped pyramid down to fifteen quads.
    fn bx(&self, t: &mut Mesh, a: [f32; 3], b: [f32; 3], col: [f32; 3]) {
        let (x0, x1) = (a[0].min(b[0]), a[0].max(b[0]));
        let (y0, y1) = (a[1].min(b[1]), a[1].max(b[1]));
        let (z0, z1) = (a[2].min(b[2]), a[2].max(b[2]));
        // Near side per axis rather than always x1 and z1. On an
        // unturned site those are the same two faces, but a turned one
        // swings a face away from the camera, and building the far one
        // leaves a hole where the near one should have been.
        let (sx, sz) = self.near();
        let (fx, fz) = (
            if sx > 0.0 { x1 } else { x0 },
            if sz > 0.0 { z1 } else { z0 },
        );
        self.face(
            t,
            [
                [x0, y1, z0],
                [x1, y1, z0],
                [x1, y1, z1],
                [x0, y1, z1],
            ],
            V3::new(0.0, 1.0, 0.0),
            [col[0] * 1.08, col[1] * 1.07, col[2] * 1.05],
            false,
        );
        self.face(
            t,
            [
                [fx, y1, z0],
                [fx, y1, z1],
                [fx, y0, z1],
                [fx, y0, z0],
            ],
            V3::new(sx, 0.0, 0.0),
            col,
            false,
        );
        self.face(
            t,
            [
                [x0, y1, fz],
                [x1, y1, fz],
                [x1, y0, fz],
                [x0, y0, fz],
            ],
            V3::new(0.0, 0.0, sz),
            [col[0] * 0.93, col[1] * 0.95, col[2] * 0.98],
            false,
        );
    }

    /// The same block with a doorway-sized gap bitten out of its south
    /// face, so a mouth built behind it is actually visible.
    ///
    /// Drawing the wall whole and the dark opening on top of it is the
    /// obvious shortcut and it is exactly what makes a structure read as
    /// a block with a rectangle painted on the front. The gap costs one
    /// extra quad and buys the only thing that says "you can go in".
    fn bx_door(&self, t: &mut Mesh, a: [f32; 3], b: [f32; 3], dw: f32, col: [f32; 3]) {
        let (x0, x1) = (a[0].min(b[0]), a[0].max(b[0]));
        let (y0, y1) = (a[1].min(b[1]), a[1].max(b[1]));
        let (z0, z1) = (a[2].min(b[2]), a[2].max(b[2]));
        self.face(
            t,
            [
                [x0, y1, z0],
                [x1, y1, z0],
                [x1, y1, z1],
                [x0, y1, z1],
            ],
            V3::new(0.0, 1.0, 0.0),
            [col[0] * 1.08, col[1] * 1.07, col[2] * 1.05],
            false,
        );
        self.face(
            t,
            [
                [x1, y1, z0],
                [x1, y1, z1],
                [x1, y0, z1],
                [x1, y0, z0],
            ],
            V3::new(1.0, 0.0, 0.0),
            col,
            false,
        );
        let front = [col[0] * 0.93, col[1] * 0.95, col[2] * 0.98];
        for (a0, a1) in [(x0, -dw), (dw, x1)] {
            if a1 - a0 < 0.01 {
                continue;
            }
            self.face(
                t,
                [
                    [a0, y1, z1],
                    [a1, y1, z1],
                    [a1, y0, z1],
                    [a0, y0, z1],
                ],
                V3::new(0.0, 0.0, 1.0),
                front,
                false,
            );
        }
    }

    /// The hole itself: a recess running north from `z`, drawn as the
    /// back wall, the one inner side the camera can see past the jamb,
    /// and a floor. Nearly black, because a mouth has to read as depth
    /// and not as a dark patch of the same stone.
    fn mouth(&self, t: &mut Mesh, hw: f32, y0: f32, y1: f32, z: f32, depth: f32, tint: [f32; 3]) {
        let back = [tint[0] * 0.20, tint[1] * 0.20, tint[2] * 0.24];
        let zb = z - depth;
        self.face(
            t,
            [
                [-hw, y1, zb],
                [hw, y1, zb],
                [hw, y0, zb],
                [-hw, y0, zb],
            ],
            V3::new(0.0, 0.0, 1.0),
            back,
            false,
        );
        // Only the west inner wall faces the camera; the other three
        // inner surfaces point away and would be fill for nothing.
        self.face(
            t,
            [
                [-hw, y1, zb],
                [-hw, y1, z],
                [-hw, y0, z],
                [-hw, y0, zb],
            ],
            V3::new(1.0, 0.0, 0.0),
            [back[0] * 0.62, back[1] * 0.62, back[2] * 0.72],
            false,
        );
        self.face(
            t,
            [
                [-hw, y0, zb],
                [hw, y0, zb],
                [hw, y0, z],
                [-hw, y0, z],
            ],
            V3::new(0.0, 1.0, 0.0),
            [back[0] * 1.3, back[1] * 1.3, back[2] * 1.4],
            false,
        );
    }

    /// Voussoir arch standing across the doorway, facing south.
    ///
    /// Joints that radiate are the whole difference between an arch and a
    /// doorframe with rounded corners, and they cost nothing here: the
    /// wedges are a loop over one angle. `pointed` at zero is a Roman
    /// semicircle; at a half it is a lancet, two arcs struck from centres
    /// either side of the axis meeting at a point, which is what makes
    /// the bog cathedral read as a church and the colosseum as a stadium
    /// from the same twenty lines.
    #[allow(clippy::too_many_arguments)]
    fn arch(
        &self,
        t: &mut Mesh,
        span: f32,
        spring: f32,
        thick: f32,
        depth: f32,
        pointed: f32,
        col: [f32; 3],
        salt: u32,
    ) {
        let c = pointed * span;
        let rr = span + c;
        let fmax = (c / rr).acos();
        const N: usize = 7;
        let zf = depth * 0.5;
        let zb = -depth * 0.5;
        for (si, side) in [1.0f32, -1.0].into_iter().enumerate() {
            for k in 0..N {
                let f0 = fmax * k as f32 / N as f32;
                let f1 = fmax * (k + 1) as f32 / N as f32;
                let q = |f: f32, r: f32| -> (f32, f32) {
                    (side * (r * f.cos() - c), spring + r * f.sin())
                };
                let (ox0, oy0) = q(f0, rr);
                let (ox1, oy1) = q(f1, rr);
                let (ix0, iy0) = q(f0, rr - thick);
                let (ix1, iy1) = q(f1, rr - thick);
                let tint = jit(
                    col,
                    self.wx * 5 + k as i32,
                    self.wy * 5 + si as i32,
                    salt,
                    0.10,
                );
                self.face(
                    t,
                    [
                        [ox0, oy0, zf],
                        [ox1, oy1, zf],
                        [ix1, iy1, zf],
                        [ix0, iy0, zf],
                    ],
                    V3::new(0.0, 0.0, 1.0),
                    tint,
                    false,
                );
                // Extrados: the outer curve swept back, which is what
                // gives the arch a thickness you can see over the top.
                let mid = ((ox0 + ox1) * 0.5 + side * c, (oy0 + oy1) * 0.5 - spring);
                let n = V3::new(mid.0, mid.1, 0.0).norm();
                self.face(
                    t,
                    [
                        [ox0, oy0, zf],
                        [ox0, oy0, zb],
                        [ox1, oy1, zb],
                        [ox1, oy1, zf],
                    ],
                    n,
                    [tint[0] * 1.04, tint[1] * 1.03, tint[2] * 1.02],
                    true,
                );
            }
        }
    }

    /// Flat horizontal disc: a pool, a pot of lava, a mirror, an apron of
    /// wet sand. Blended under an alpha of one so what is beneath still
    /// shows through, opaque at one.
    #[allow(clippy::too_many_arguments)]
    fn disc(
        &self,
        t: &mut Mesh,
        x: f32,
        y: f32,
        z: f32,
        rad: f32,
        sides: usize,
        col: [f32; 3],
        alpha: f32,
    ) {
        let n = sides.clamp(5, 12);
        let ctr = self.p(x, y, z);
        for k in 0..n {
            let a0 = TAU * k as f32 / n as f32;
            let a1 = TAU * (k + 1) as f32 / n as f32;
            let pa = self.p(x + a0.cos() * rad, y, z + a0.sin() * rad);
            let pb = self.p(x + a1.cos() * rad, y, z + a1.sin() * rad);
            if alpha >= 1.0 {
                t.tri(ctr, pa, pb, (self.shade)(V3::new(0.0, 1.0, 0.0), col, self.occ));
            } else {
                t.tri_blend(ctr, pa, pb, col, alpha, k % 2 == 1);
            }
        }
    }

    /// Billboarded blended puffs climbing off a point: steam, smoke,
    /// bubbles. Phase is hashed per gate so two pools next to each other
    /// do not breathe in time.
    #[allow(clippy::too_many_arguments)]
    fn plume(
        &self,
        t: &mut Mesh,
        x: f32,
        y: f32,
        z: f32,
        n: u32,
        rise: f32,
        col: [f32; 3],
        a0: f32,
        salt: u32,
    ) {
        for k in 0..n {
            let ph = (self.wave * 0.20 + k as f32 / n as f32 + self.r(salt)) % 1.0;
            let up = ph * rise;
            let rad = 0.06 + ph * 0.24;
            let fade = (1.0 - ph) * a0 * (1.0 - self.occ * 0.35);
            if fade < 0.02 {
                continue;
            }
            let px = x + (ph * 7.0 + k as f32).sin() * 0.09;
            let py = y + up;
            t.quad_blend(
                [
                    self.p(px - WRIGHT.x * rad, py + rad, z - WRIGHT.z * rad),
                    self.p(px + WRIGHT.x * rad, py + rad, z + WRIGHT.z * rad),
                    self.p(px + WRIGHT.x * rad, py - rad, z + WRIGHT.z * rad),
                    self.p(px - WRIGHT.x * rad, py - rad, z - WRIGHT.z * rad),
                ],
                col,
                fade,
            );
        }
    }

    /// A stone, sitting on the real ground rather than on the anchor's
    /// height. Rims, talus and ejecta are all this.
    #[allow(clippy::too_many_arguments)]
    fn stone(
        &self,
        t: &mut Mesh,
        x: f32,
        z: f32,
        rad: f32,
        tall: f32,
        sharp: f32,
        col: [f32; 3],
        salt: u32,
    ) {
        boulder(
            t,
            self.cam,
            self.v(x, self.g(x, z), z),
            rad,
            tall,
            sharp,
            if self.detail { 6 } else { 4 },
            h2(self.wx, self.wy, salt),
            col,
            self.occ,
            self.shade,
        );
    }

    /// A round pole: timber, a root, a trident shaft, a rail.
    #[allow(clippy::too_many_arguments)]
    fn pole(
        &self,
        t: &mut Mesh,
        a: [f32; 3],
        b: [f32; 3],
        ra: f32,
        rb: f32,
        col: [f32; 3],
    ) {
        limb(
            t,
            self.cam,
            self.v(a[0], a[1], a[2]),
            self.v(b[0], b[1], b[2]),
            ra,
            rb,
            if self.detail { 5 } else { 3 },
            col,
            self.occ,
            self.shade,
        );
    }

    /// Lozenge shadow for a lumpy mass.
    #[allow(clippy::too_many_arguments)]
    fn lozenge(&self, sh: &mut Mesh, x: f32, z: f32, fr: f32, ty: f32, tr: f32, s: f32) {
        let (ax, az) = self.rz(x, z);
        footprint(
            sh,
            self.cam,
            self.ground,
            self.throw,
            (self.cx + ax, self.cz + az),
            fr,
            ty,
            tr,
            self.shadow * s,
        );
    }

    /// Box shadow for masonry, which wants a straight edge and a square
    /// corner the way a wall does.
    fn slab_shadow(&self, sh: &mut Mesh, x0: f32, z0: f32, x1: f32, z1: f32, top: f32) {
        // `footprint_box` wants an axis-aligned box, so the turned
        // corners are re-bounded rather than passed through. Exact for
        // the quarter turns anything here actually takes, and a stall
        // shadow that stayed put while the stall turned would be the
        // one piece that gave the trick away.
        let (ax, az) = self.rz(x0, z0);
        let (bx, bz) = self.rz(x1, z1);
        footprint_box(
            sh,
            self.cam,
            self.ground,
            self.throw,
            (
                self.cx + ax.min(bx),
                self.cz + az.min(bz),
                self.cx + ax.max(bx),
                self.cz + az.max(bz),
            ),
            top,
            self.shadow,
        );
    }

    // ---- the models --------------------------------------------------
    //
    // One rule runs through all of them and is worth stating once: a
    // hole cannot be dug. The terrain mesh is laid down before the
    // object pass and the depth test is honest, so anything built below
    // the ground under it is simply not drawn. Every shaft, crevasse,
    // fissure and pool here is therefore made by *raising* a lip and
    // putting the dark at ground level inside it, which is also how a
    // real adit or a real crater actually looks from outside.

    /// Mines: a timber-framed adit driven into a bank.
    ///
    /// The generator already lays a halo of `Rock` round the anchor, but
    /// scattered boulders are not a hillside: without a mass behind it
    /// the drift is a doorframe standing in a field with daylight on
    /// both sides. So the model raises its own bank over the back of the
    /// opening, then cuts the opening into it: two squared uprights, a
    /// lintel, a headboard, and a cart standing on rails at the mouth
    /// with the track running out across the approach. The cart is the
    /// piece that makes it a working mine rather than a hole - it is the
    /// one part of the model that implies somebody comes out of here.
    fn adit(&self, t: &mut Mesh, sh: &mut Mesh) {
        let timber = [0.38, 0.26, 0.16];
        let spoil = [0.33, 0.31, 0.30];
        // The bank. Three overlapping masses behind and above the mouth,
        // tall enough to shut off the view down the drift from a camera
        // that is looking at the ground from thirty-four degrees up.
        for (k, (x, z, r, h)) in [
            (0usize, (0.0f32, -1.45f32, 1.15f32, 1.65f32)),
            (1, (-1.05, -0.85, 0.80, 1.35)),
            (2, (1.05, -0.85, 0.80, 1.35)),
        ] {
            self.stone(
                t,
                x,
                z,
                r * (0.9 + 0.2 * self.r(0x10 ^ k as u32)),
                h * (0.9 + 0.25 * self.r(0x11 ^ k as u32)),
                0.45,
                jit(spoil, self.wx + k as i32, self.wy, 0xD301, 0.10),
                0x5301 ^ k as u32,
            );
        }
        self.lozenge(sh, 0.0, -1.2, 1.5, 1.5, 1.0, 0.9);
        self.mouth(t, 0.42, -0.05, 1.28, 0.10, 1.05, [0.30, 0.26, 0.22]);
        // Set and lintel at the mouth, standing proud of the bank.
        for sx in [-1.0f32, 1.0] {
            let lean = (self.r(0x12) - 0.5) * 0.07;
            self.bx(
                t,
                [sx * 0.36, 0.0, -0.04],
                [sx * 0.58 + lean, 1.32, 0.30],
                timber,
            );
        }
        self.bx(t, [-0.70, 1.32, -0.08], [0.70, 1.58, 0.32], timber);
        // Headboard: short planks stacked over the lintel, holding back
        // the spoil above the opening.
        for k in 0..3 {
            let y = 1.58 + 0.12 * k as f32;
            let w = 0.64 - 0.11 * k as f32;
            let c = jit(timber, self.wx + k, self.wy, 0xD302, 0.16);
            self.bx(t, [-w, y, 0.02], [w, y + 0.11, 0.24], c);
        }
        self.slab_shadow(sh, -0.70, -0.1, 0.70, 0.32, 1.9);
        // Track: sleepers and two rails, running from inside the drift
        // out across the approach so the mine reads as connected to
        // somewhere.
        let iron = [0.36, 0.33, 0.32];
        for k in 0..7 {
            let z = -0.7 + 0.42 * k as f32;
            let gy = self.g(0.0, z);
            self.bx(
                t,
                [-0.32, gy, z - 0.06],
                [0.32, gy + 0.07, z + 0.06],
                jit([0.30, 0.22, 0.15], self.wx + k, self.wy, 0xD303, 0.14),
            );
        }
        for sx in [-1.0f32, 1.0] {
            for k in 0..6 {
                let z0 = -0.8 + 0.46 * k as f32;
                let z1 = z0 + 0.46;
                let y = self.g(sx * 0.18, (z0 + z1) * 0.5) + 0.07;
                self.bx(t, [sx * 0.13, y, z0], [sx * 0.23, y + 0.07, z1], iron);
            }
        }
        // The cart, half out of the mouth. Kept inside the arch and
        // nudged off the centre line, because the anchor is the one tile
        // the player has to be able to stand on and it should never look
        // plugged.
        let cx = (self.r(0x13) - 0.5) * 0.12;
        let cz = 0.40;
        let cy = self.g(cx, cz) + 0.14;
        // Bright for its material, because the cart stands against the
        // bank and the bank is grey stone in shade: an honest rusted
        // brown put it a few percent off the rock behind it and the one
        // piece of the model that says "worked mine" disappeared.
        let rust = [0.58, 0.31, 0.17];
        self.bx(
            t,
            [cx - 0.30, cy, cz - 0.32],
            [cx + 0.30, cy + 0.44, cz + 0.32],
            rust,
        );
        // Ore heaped over the lip, in the stone of the vein rather than
        // in cart-brown, so you can see it is carrying something.
        self.disc(t, cx, cy + 0.46, cz, 0.25, 6, [0.46, 0.46, 0.50], 1.0);
        for sx in [-1.0f32, 1.0] {
            for sz in [-1.0f32, 1.0] {
                self.pole(
                    t,
                    [cx + sx * 0.24, cy - 0.02, cz + sz * 0.22],
                    [cx + sx * 0.34, cy - 0.02, cz + sz * 0.22],
                    0.090,
                    0.090,
                    iron,
                );
            }
        }
        self.lozenge(sh, cx, cz, 0.32, 0.46, 0.30, 0.9);
        // Spoil tipped to one side of the mouth.
        if self.detail {
            for k in 0..3 {
                let sx = 0.95 + 0.25 * self.r(0x14 ^ k);
                let z = 0.45 - 0.45 * k as f32;
                self.stone(t, sx, z, 0.20, 0.17, 0.7, spoil, 0x5311 ^ k);
            }
        }
    }

    /// Lakebed: a headframe over a flooded shaft on a lake island.
    ///
    /// Same tile as the adit, different world: the generator only places
    /// these where the cave below is drowned, so the model is the dry
    /// timber over water standing in the hole. The collar is raised a
    /// fifth of a tile for the reason at the top of this block - at
    /// ground level the water would be behind the terrain and the gate
    /// would be four sticks in a field.
    fn shaft(&self, t: &mut Mesh, sh: &mut Mesh) {
        let timber = [0.46, 0.35, 0.22];
        let collar = 0.24;
        for (a, b) in [
            ([-0.60f32, -0.60f32], [0.60f32, -0.36f32]),
            ([-0.60, 0.36], [0.60, 0.60]),
            ([-0.60, -0.36], [-0.36, 0.36]),
            ([0.36, -0.36], [0.60, 0.36]),
        ] {
            let c = jit(timber, a[0] as i32 * 7 + self.wx, self.wy, 0xD401, 0.12);
            self.bx(t, [a[0], 0.0, a[1]], [b[0], collar, b[1]], c);
        }
        // Water standing in the collar, and the dark under it.
        self.disc(t, 0.0, collar - 0.07, 0.0, 0.36, 8, [0.02, 0.05, 0.08], 1.0);
        self.disc(t, 0.0, collar - 0.05, 0.0, 0.34, 8, [0.14, 0.34, 0.44], 0.70);
        // Headframe: two pairs of crossed legs with a ridge between
        // them, which is the silhouette the old 'V' glyph was gesturing
        // at. Heavy members, because a thin one is a single pixel here.
        let apex = 1.75 + 0.18 * self.r(0x21);
        for sz in [-1.0f32, 1.0] {
            for sx in [-1.0f32, 1.0] {
                self.pole(
                    t,
                    [sx * 0.72, self.g(sx * 0.72, sz * 0.58), sz * 0.58],
                    [-sx * 0.12, apex, sz * 0.18],
                    0.090,
                    0.060,
                    timber,
                );
            }
        }
        self.pole(
            t,
            [0.0, apex, -0.20],
            [0.0, apex, 0.20],
            0.075,
            0.075,
            timber,
        );
        // Windlass across the legs, and the rope off it hanging into the
        // water. The wet end is what says the shaft is flooded rather
        // than merely dark.
        self.pole(
            t,
            [-0.5, apex * 0.52, 0.0],
            [0.5, apex * 0.52, 0.0],
            0.10,
            0.10,
            [timber[0] * 0.85, timber[1] * 0.85, timber[2] * 0.88],
        );
        self.pole(
            t,
            [0.10, apex - 0.05, 0.0],
            [0.10, collar - 0.04, 0.0],
            0.022,
            0.022,
            [0.62, 0.56, 0.40],
        );
        self.slab_shadow(sh, -0.6, -0.6, 0.6, 0.6, 0.26);
        self.lozenge(sh, 0.0, 0.0, 0.62, apex * 0.8, 0.18, 0.85);
    }

    /// MountainCave: a cave mouth notched into the mountain's flank.
    ///
    /// The terrain field already drops from a 2.7-tall mountain to this
    /// one cell at ground height, so the hole is dug for us; what it
    /// needed was an edge. A heavy lintel, two jamb stones, a rime of
    /// snow over the top and meltwater running out south.
    ///
    /// Be warned that the generator currently rings this cell with
    /// mountain on all four sides - see `mountain_at`, which writes the
    /// entrance at `dy == 1` while `dy == 0` is still inside the
    /// footprint - so in the world as it stands the model is down a
    /// well. That is a world bug, not a renderer one, and it is left
    /// alone here.
    fn grotto(&self, t: &mut Mesh, sh: &mut Mesh) {
        let rock = [0.34, 0.33, 0.36];
        let snow = [0.78, 0.81, 0.87];
        self.mouth(t, 0.52, -0.08, 1.30, 0.34, 1.20, [0.24, 0.24, 0.28]);
        for sx in [-1.0f32, 1.0] {
            self.stone(t, sx * 0.76, 0.22, 0.32, 1.25, 0.85, rock, 0x5401);
        }
        // Lintel with a snow course on it: at this altitude the white
        // band over the opening is most of what picks the mouth out
        // against the grey behind it.
        self.bx(t, [-0.84, 1.26, 0.10], [0.84, 1.56, 0.50], rock);
        self.bx(t, [-0.78, 1.56, 0.12], [0.78, 1.66, 0.48], snow);
        if self.detail {
            for k in 0..5 {
                let x = -0.58 + 0.29 * k as f32;
                let d = 0.12 + 0.18 * self.r(0x31 ^ k);
                self.pole(
                    t,
                    [x, 1.26, 0.44],
                    [x, 1.26 - d, 0.44],
                    0.034,
                    0.005,
                    [0.80, 0.88, 0.94],
                );
            }
        }
        self.disc(t, 0.0, 0.03, 0.66, 0.28, 7, [0.28, 0.44, 0.52], 0.62);
        self.disc(t, -0.05, 0.03, 1.06, 0.19, 6, [0.28, 0.44, 0.52], 0.45);
        self.slab_shadow(sh, -0.84, 0.0, 0.84, 0.50, 1.6);
    }

    /// The stepped courses of a pyramid: (half-width, bottom, top), over
    /// a square `2*PYR_HW+1` cells across centred `PYR_DEPTH/2` cells
    /// north of the anchor. The base course is tall for the doorway and
    /// the last three taper to a point, because a capstone as wide as a
    /// course reads as a flat top.
    fn pyramid_courses() -> Vec<(f32, f32, f32)> {
        let base = crate::world::PYR_HW as f32 + 0.5;
        let mut v = Vec::new();
        let sill = 1.7;
        const N: usize = 13;
        let step = (base - 1.2) / N as f32;
        v.push((base, 0.0, sill));
        for k in 1..N {
            let y0 = sill + 0.5 * (k - 1) as f32;
            v.push((base - step * k as f32, y0, y0 + 0.5));
        }
        let top = sill + 0.5 * (N - 1) as f32;
        for (i, hw) in [0.55f32, 0.34, 0.16].into_iter().enumerate() {
            v.push((hw, top + 0.3 * i as f32, top + 0.3 * (i + 1) as f32));
        }
        v
    }

    /// One cell of the pyramid body: every course's slice of this cell.
    /// A cell builds only itself, so the monument is still there when
    /// its anchor, 20 cells south of the apex, is off the screen.
    fn pyramid_cell(&self, t: &mut Mesh, sh: &mut Mesh, dx: i32, dy: i32) {
        let sand = [0.68, 0.58, 0.37];
        let cz = -(crate::world::PYR_DEPTH as f32) * 0.5;
        let (cx0, cx1) = (dx as f32 - 0.5, dx as f32 + 0.5);
        let (cz0, cz1) = (dy as f32 - 0.5, dy as f32 + 0.5);
        let courses = Self::pyramid_courses();
        let inside = |hw: f32, x0: f32, z0: f32, x1: f32, z1: f32| {
            x0 >= -hw - 1e-3 && x1 <= hw + 1e-3 && z0 >= cz - hw - 1e-3 && z1 <= cz + hw + 1e-3
        };
        let mut top = 0.0f32;
        for (k, &(hw, y0, y1)) in courses.iter().enumerate() {
            let (x0, x1) = (cx0.max(-hw), cx1.min(hw));
            let (z0, z1) = (cz0.max(cz - hw), cz1.min(cz + hw));
            if x1 - x0 < 1e-3 || z1 - z0 < 1e-3 {
                continue;
            }
            // Wholly under the next course: nothing of it shows.
            if let Some(&(nhw, ..)) = courses.get(k + 1) {
                if inside(nhw, x0, z0, x1, z1) {
                    continue;
                }
            }
            top = top.max(y1);
            // Anchor-relative to this cell's own origin.
            let (ex, ez) = (dx as f32, dy as f32);
            let (hx1, hz1) = (x1, z1);
            let (x0, x1, z0, z1) = (x0 - ex, x1 - ex, z0 - ez, z1 - ez);
            // One colour per course, not per cell: a jitter keyed on the
            // cell made a checkerboard of separate blocks.
            let c = jit(sand, 0, k as i32, 0xD502, 0.04);
            let c = if k >= courses.len() - 3 { [0.80, 0.72, 0.48] } else { c };
            if k == 0 && dx == 0 && dy == 0 {
                self.bx_door(t, [x0, y0, z0], [x1, y1, z1], 0.46, c);
                continue;
            }
            // Only the faces that are really the course's edge: where
            // the slice is clipped by the cell, the neighbour carries on.
            let edge_x = (hx1 - hw).abs() < 1e-3;
            let edge_z = (hz1 - (cz + hw)).abs() < 1e-3;
            self.face(
                t,
                [[x0, y1, z0], [x1, y1, z0], [x1, y1, z1], [x0, y1, z1]],
                V3::new(0.0, 1.0, 0.0),
                [c[0] * 1.08, c[1] * 1.07, c[2] * 1.05],
                false,
            );
            if edge_x {
                self.face(
                    t,
                    [[x1, y1, z0], [x1, y1, z1], [x1, y0, z1], [x1, y0, z0]],
                    V3::new(1.0, 0.0, 0.0),
                    c,
                    false,
                );
            }
            if edge_z {
                self.face(
                    t,
                    [[x0, y1, z1], [x1, y1, z1], [x1, y0, z1], [x0, y0, z1]],
                    V3::new(0.0, 0.0, 1.0),
                    [c[0] * 0.93, c[1] * 0.95, c[2] * 0.98],
                    false,
                );
            }
            // Shadow from the outer edge of the base course only, so
            // there are no seams across the body.
            if k == 0 && (edge_x || edge_z || x0 + ex <= -hw + 1e-3 || z0 + ez <= cz - hw + 1e-3) {
                self.slab_shadow(sh, x0, z0, x1, z1, y1);
            }
        }
        if (dx, dy) == (0, 0) {
            // The doorway: a recess behind the gap, a portico of darker
            // stone round it, and two worn markers either side.
            self.mouth(t, 0.44, -0.04, 1.55, 0.5, 2.4, [0.34, 0.28, 0.20]);
            let trim = [0.50, 0.40, 0.26];
            for sx in [-1.0f32, 1.0] {
                self.bx(t, [sx * 0.46, 0.0, 0.46], [sx * 0.66, 1.62, 0.74], trim);
            }
            self.bx(t, [-0.74, 1.62, 0.44], [0.74, 1.90, 0.76], trim);
            if self.detail {
                for sx in [-1.0f32, 1.0] {
                    self.stone(t, sx * 1.7, 1.05, 0.24, 0.34, 0.9, [0.60, 0.52, 0.35], 0x5501);
                }
            }
        }
    }

    /// The anchor cell of a pyramid: its slice, with the doorway.
    fn pyramid(&self, t: &mut Mesh, sh: &mut Mesh) {
        self.pyramid_cell(t, sh, 0, 0);
    }

    /// Colosseum: one bay of a stadium.
    ///
    /// A Roman arch between two piers, standing proud of them so the
    /// voussoirs catch an edge of their own, with an attic storey and a
    /// jutting cornice over the top. The cornice is doing the
    /// identifying: a square mass with a line of shadow under its lip is
    /// a silhouette nothing else in the world has.
    fn colosseum(&self, t: &mut Mesh, sh: &mut Mesh) {
        let trav = [0.76, 0.72, 0.62];
        let spring = 1.55;
        let span = 0.66;
        self.mouth(t, 0.52, -0.05, 2.00, 0.38, 1.9, [0.42, 0.40, 0.34]);
        for sx in [-1.0f32, 1.0] {
            self.bx(
                t,
                [sx * span, -0.08, -0.46],
                [sx * 1.34, spring, 0.42],
                jit(trav, self.wx + sx as i32, self.wy, 0xD601, 0.06),
            );
            // Engaged half-column, standing clear of the pier face. The
            // fluted order is beyond this pixel budget; a round shaft
            // against a flat wall is not.
            self.pole(
                t,
                [sx * 1.10, 0.02, 0.52],
                [sx * 1.10, spring - 0.10, 0.52],
                0.19,
                0.16,
                [trav[0] * 1.07, trav[1] * 1.06, trav[2] * 1.03],
            );
            self.bx(
                t,
                [sx * 1.26, spring - 0.12, 0.40],
                [sx * 0.94, spring + 0.06, 0.62],
                [trav[0] * 1.1, trav[1] * 1.09, trav[2] * 1.05],
            );
        }
        // Proud of the pier face by a tenth of a tile, which is the whole
        // difference between an arch and a rounded hole.
        self.arch(t, span, spring, 0.32, 1.06, 0.0, trav, 0xD602);
        let apex = spring + span;
        // String course, attic, cornice.
        self.bx(
            t,
            [-1.42, apex + 0.24, -0.50],
            [1.42, apex + 0.40, 0.50],
            [trav[0] * 1.05, trav[1] * 1.04, trav[2] * 1.02],
        );
        self.bx(t, [-1.34, apex + 0.40, -0.46], [1.34, apex + 1.08, 0.44], trav);
        self.bx(
            t,
            [-1.54, apex + 1.08, -0.58],
            [1.54, apex + 1.28, 0.58],
            [trav[0] * 1.08, trav[1] * 1.06, trav[2] * 1.02],
        );
        // Two blind windows in the attic, dark, so the upper storey is
        // not a blank slab.
        for sx in [-1.0f32, 1.0] {
            self.face(
                t,
                [
                    [sx * 0.32, apex + 0.96, 0.45],
                    [sx * 0.80, apex + 0.96, 0.45],
                    [sx * 0.80, apex + 0.58, 0.45],
                    [sx * 0.32, apex + 0.58, 0.45],
                ],
                V3::new(0.0, 0.0, 1.0),
                [0.14, 0.13, 0.12],
                false,
            );
        }
        self.slab_shadow(sh, -1.54, -0.58, 1.54, 0.58, apex + 1.3);
    }

    /// BogCathedral: a lancet arch sunk into the mire.
    ///
    /// Everything about this one is leaning or drowned: the piers start
    /// below the mud line so they read as settled rather than placed, a
    /// column lies where it fell, and standing water puddles round the
    /// foot. The pointed arch and the broken gable over it are the
    /// giveaway - a church, half gone.
    fn bog_cathedral(&self, t: &mut Mesh, sh: &mut Mesh) {
        let stone = [0.42, 0.46, 0.40];
        let spring = 1.62;
        let span = 0.60;
        self.mouth(t, 0.48, -0.05, 2.10, 0.36, 1.8, [0.26, 0.30, 0.26]);
        for sx in [-1.0f32, 1.0] {
            self.bx(
                t,
                [sx * span, -0.26, -0.40],
                [sx * 1.14, spring, 0.40],
                jit(stone, self.wx + sx as i32, self.wy, 0xD701, 0.07),
            );
            // Buttress stage, offset back, so the pier has a profile.
            self.bx(
                t,
                [sx * 0.90, spring, -0.34],
                [sx * 1.22, spring + 0.80, 0.34],
                [stone[0] * 0.95, stone[1] * 0.98, stone[2] * 0.93],
            );
            self.pole(
                t,
                [sx * 1.06, spring + 0.80, 0.0],
                [sx * 1.06, spring + 1.12, 0.0],
                0.17,
                0.03,
                [stone[0] * 1.06, stone[1] * 1.07, stone[2] * 1.02],
            );
        }
        self.arch(t, span, spring, 0.28, 0.80, 0.52, stone, 0xD702);
        let apex = spring + ((span + 0.52 * span).powi(2) - (0.52 * span).powi(2)).sqrt();
        // Broken gable: two courses, the upper one short on one side, so
        // the ruin reads as having lost its top rather than as having
        // been built flat.
        self.bx(
            t,
            [-0.96, apex + 0.20, -0.30],
            [0.96, apex + 0.62, 0.30],
            stone,
        );
        let bite = 0.45 + 0.55 * self.r(0x41);
        self.bx(
            t,
            [-0.66, apex + 0.62, -0.26],
            [0.66 - bite, apex + 1.26, 0.26],
            [stone[0] * 1.04, stone[1] * 1.05, stone[2] * 1.0],
        );
        self.slab_shadow(sh, -1.22, -0.4, 1.22, 0.4, apex + 1.3);
        // Fallen column, and the water it is lying in.
        let fa = TAU * self.r(0x42);
        let (fx, fz) = (1.75 + 0.2 * self.r(0x43), -0.3 + 0.9 * self.r(0x44));
        for k in 0..3 {
            let d = -0.38 + 0.38 * k as f32;
            let y = self.g(fx, fz) + 0.19;
            self.pole(
                t,
                [fx + fa.cos() * d, y, fz + fa.sin() * d],
                [fx + fa.cos() * (d + 0.34), y, fz + fa.sin() * (d + 0.34)],
                0.19,
                0.19,
                jit(stone, self.wx + k, self.wy, 0xD703, 0.09),
            );
        }
        self.lozenge(sh, fx, fz, 0.48, 0.3, 0.3, 0.8);
        for k in 0..3 {
            let a = TAU * (self.r(0x45) + k as f32 / 3.0);
            let (x, z) = (a.cos() * 1.5, -0.8 + a.sin() * 1.0);
            self.disc(
                t,
                x,
                self.g(x, z) + 0.02,
                z,
                0.34 + 0.2 * self.r(0x46 ^ k),
                7,
                [0.10, 0.15, 0.13],
                0.76,
            );
        }
    }

    /// Iceshelf: a crevasse between two masses of shelf ice.
    ///
    /// Built up rather than cut down, for the reason at the top of this
    /// block. Two walls of pale ice stand either side of a gap a tile
    /// wide with nothing but black between them, a snow bridge crosses
    /// the far end, and two seracs lean in over it. The lit inner wall
    /// against the black of the slot is what gives it depth; at this
    /// size there is no point drawing a bottom nobody can see.
    ///
    /// The two walls do not start at the same place, and that is the
    /// whole trick. Built symmetrically the east wall stands exactly
    /// between the camera and the slot - the view is from the
    /// south-east - and a trench that is only visible end-on reads as a
    /// seam in a snowdrift. Holding the east wall two thirds of a tile
    /// further north opens the near corner and lets the eye all the way
    /// down the inside.
    fn crevasse(&self, t: &mut Mesh, sh: &mut Mesh) {
        let ice = [0.66, 0.78, 0.86];
        let hw = 0.56;
        let zn = 0.55;
        let zf = -2.30;
        // The dark in the gap, laid on the ground between the two walls.
        self.face(
            t,
            [
                [-hw, 0.015, zf],
                [hw, 0.015, zf],
                [hw, 0.015, zn],
                [-hw, 0.015, zn],
            ],
            V3::new(0.0, 1.0, 0.0),
            [0.02, 0.03, 0.05],
            false,
        );
        for sx in [-1.0f32, 1.0] {
            let start = if sx > 0.0 { zn - 0.95 } else { zn };
            for k in 0..5 {
                let z1 = start - 0.54 * k as f32;
                let z0 = z1 - 0.54;
                let w = 0.70 + 0.36 * self.r(0x51 ^ k);
                let gy = self.g(sx * (hw + w * 0.5), (z0 + z1) * 0.5);
                let h = 0.80 + 0.66 * self.r(0x52 ^ k);
                self.bx(
                    t,
                    [sx * hw, gy - 0.25, z0],
                    [sx * (hw + w), gy + h, z1],
                    jit(ice, self.wx + k as i32, self.wy + sx as i32, 0xD801, 0.06),
                );
            }
            self.lozenge(sh, sx * 1.1, -0.9, 0.75, 1.2, 0.75, 0.85);
        }
        // Shadowed lower courses on the inside of the west wall, which is
        // the face the open corner looks along: ice loses its light fast
        // once it is below the lip, and a wall of one tone reads as a
        // painted flat.
        for k in 0..4 {
            let z1 = zn - 0.6 * k as f32;
            self.face(
                t,
                [
                    [-hw + 0.01, 0.42, z1 - 0.6],
                    [-hw + 0.01, 0.42, z1],
                    [-hw + 0.01, 0.015, z1],
                    [-hw + 0.01, 0.015, z1 - 0.6],
                ],
                V3::new(1.0, 0.0, 0.0),
                [0.22, 0.38, 0.52],
                false,
            );
        }
        // Snow bridge over the far end, which closes the slot off and
        // stops it reading as a trench with an exit.
        self.bx(
            t,
            [-hw - 0.3, 0.55, zf],
            [hw + 0.3, 1.05, zf + 0.75],
            [0.84, 0.88, 0.93],
        );
        // Seracs, leaning in: the two pale wedges over a black line are
        // the silhouette this gate is recognised by.
        for sx in [-1.0f32, 1.0] {
            self.stone(
                t,
                sx * (0.95 + 0.2 * self.r(0x53)),
                -1.6,
                0.40,
                1.70 + 0.5 * self.r(0x54),
                1.0,
                [ice[0] * 0.96, ice[1] * 1.0, ice[2] * 1.02],
                0x5801,
            );
            self.lozenge(sh, sx * 1.0, -1.6, 0.40, 1.6, 0.25, 0.85);
        }
        if self.detail {
            for k in 0..4 {
                let a = TAU * (self.r(0x55) + k as f32 / 4.0);
                let (x, z) = (a.cos() * 1.9, -0.7 + a.sin() * 1.3);
                self.stone(
                    t,
                    x,
                    z,
                    0.18 + 0.12 * self.r(0x56 ^ k),
                    0.26,
                    1.0,
                    ice,
                    0x5802 ^ k,
                );
            }
        }
    }

    /// Crater: a blasted rim with the stone still in it.
    ///
    /// Read from above this is a ring - a raised lip of scorched ejecta,
    /// a collared hole in the middle of it and splash slabs thrown clear.
    /// The meteor sits off centre and lights the bowl faintly, which is
    /// the only colour in an otherwise burnt palette.
    fn crater(&self, t: &mut Mesh, sh: &mut Mesh) {
        let burnt = [0.19, 0.17, 0.18];
        let cz = -0.95;
        // Scorch, widest and faintest first.
        self.disc(t, 0.0, 0.02, cz, 1.85, 10, [0.14, 0.12, 0.13], 0.80);
        self.disc(t, 0.0, 0.03, cz, 1.20, 9, [0.09, 0.08, 0.09], 0.85);
        // The way down: a collar of upturned slabs with black inside it,
        // standing proud of the ground rather than sunk into it.
        for k in 0..8 {
            let a = TAU * k as f32 / 8.0 + self.r(0x60);
            let (x, z) = (a.cos() * 0.52, cz + a.sin() * 0.42);
            self.bx(
                t,
                [x - 0.17, self.g(x, z) - 0.1, z - 0.15],
                [x + 0.17, self.g(x, z) + 0.16 + 0.12 * self.r(0x61 ^ k), z + 0.15],
                jit(burnt, self.wx + k as i32, self.wy, 0xD902, 0.16),
            );
        }
        self.disc(t, 0.0, 0.05, cz, 0.44, 8, [0.01, 0.01, 0.02], 1.0);
        // Rim. Open on the south, which is the approach lane and the one
        // arc nothing may be built on. Ash-pale rather than burnt: a
        // ring of dark stones on dark scorch is one shape, and the lip
        // has to be legible against the bowl for the crater to read as a
        // crater and not as a mud patch.
        let ash = [0.50, 0.46, 0.46];
        for k in 0..9 {
            let a = 0.42 * TAU + TAU * 0.78 * k as f32 / 8.0;
            let d = 1.45 + 0.24 * self.r(0x62 ^ k);
            let (x, z) = (a.cos() * d, cz + a.sin() * d * 0.78);
            self.stone(
                t,
                x,
                z,
                0.30 + 0.18 * self.r(0x63 ^ k),
                0.60 + 0.58 * self.r(0x64 ^ k),
                0.95,
                jit(ash, self.wx + k as i32, self.wy, 0xD901, 0.16),
                0x5901 ^ k,
            );
        }
        self.lozenge(sh, 0.0, cz, 1.6, 0.6, 1.6, 0.75);
        // The stone that made the hole, cracked and faintly lit. One
        // violet note, matched to the colour this portal has always had
        // in the flat view.
        let mx = 0.75 + 0.3 * self.r(0x65);
        let mz = cz - 0.75 - 0.3 * self.r(0x66);
        self.stone(t, mx, mz, 0.46, 0.95, 0.95, [0.26, 0.22, 0.32], 0x5902);
        self.lozenge(sh, mx, mz, 0.46, 0.9, 0.3, 0.9);
        self.disc(
            t,
            mx,
            self.g(mx, mz) + 0.05,
            mz,
            0.62,
            8,
            [0.44, 0.27, 0.64],
            0.34,
        );
        if self.detail {
            self.plume(t, mx, 0.8, mz, 3, 1.0, [0.46, 0.31, 0.60], 0.26, 0x67);
        }
    }

    /// HotSpring: a steaming rock pool.
    ///
    /// Sinter terraces stacked into a low mound, water too pale and too
    /// still to be a lake, and steam. The steam is what identifies it: a
    /// pool ringed with stone could be anything, a pool with a column of
    /// vapour over it is hot.
    fn hot_pool(&self, t: &mut Mesh, sh: &mut Mesh) {
        let rock = [0.46, 0.40, 0.37];
        let pale = [0.74, 0.68, 0.61];
        let cz = -1.0;
        // Terraces, each a shelf of sinter standing on the one below, so
        // the pool is held above the ground and its water is visible.
        for (k, (r, y)) in [(0usize, (1.85f32, 0.14f32)), (1, (1.45, 0.30)), (2, (1.12, 0.42))]
        {
            let c = jit(pale, self.wx, self.wy + k as i32, 0xDA02, 0.05);
            for j in 0..10 {
                let a0 = TAU * j as f32 / 10.0;
                let a1 = TAU * (j + 1) as f32 / 10.0;
                let o = |a: f32, yy: f32| [a.cos() * r, yy, cz + a.sin() * r * 0.86];
                self.face(
                    t,
                    [o(a0, y), o(a1, y), o(a1, y - 0.22), o(a0, y - 0.22)],
                    V3::new((a0 + a1).cos() * 0.5, 0.35, (a0 + a1).sin() * 0.5).norm(),
                    [c[0] * 0.90, c[1] * 0.90, c[2] * 0.92],
                    true,
                );
            }
            self.disc(t, 0.0, y, cz, r, 10, c, 1.0);
        }
        self.disc(t, 0.0, 0.44, cz, 0.95, 9, [0.50, 0.74, 0.78], 0.82);
        self.disc(t, 0.0, 0.45, cz, 0.40, 8, [0.05, 0.16, 0.22], 0.92);
        // Rim stones, open on the south so you can wade in.
        for k in 0..8 {
            let a = 0.44 * TAU + TAU * 0.74 * k as f32 / 7.0;
            let d = 1.70 + 0.22 * self.r(0x71 ^ k);
            let (x, z) = (a.cos() * d, cz + a.sin() * d * 0.84);
            self.stone(
                t,
                x,
                z,
                0.30 + 0.14 * self.r(0x72 ^ k),
                0.45 + 0.42 * self.r(0x73 ^ k),
                0.5,
                jit(rock, self.wx + k as i32, self.wy, 0xDA01, 0.12),
                0x5A01 ^ k,
            );
        }
        self.lozenge(sh, 0.0, cz, 1.7, 0.7, 1.7, 0.7);
        for k in 0..3 {
            let a = TAU * (self.r(0x74) + k as f32 / 3.0);
            self.plume(
                t,
                a.cos() * 0.45,
                0.5,
                cz + a.sin() * 0.36,
                5,
                1.9,
                [0.88, 0.90, 0.92],
                0.42,
                0x75 ^ k,
            );
        }
    }

    /// MirrorLake: a moon gate over still water.
    ///
    /// A full ring standing on a rimmed basin, and water flat enough to
    /// be a mirror. Still water is the hard thing to say in a renderer
    /// whose sea is always moving, so it is said with geometry: a circle
    /// of pale ashlar holding a disc that does not ripple.
    fn moon_gate(&self, t: &mut Mesh, sh: &mut Mesh) {
        let pale = [0.74, 0.76, 0.80];
        let cz = -0.85;
        // Kerb: spaced blocks, not a continuous wall. Butted together
        // they merged into one white lump and the water inside them went
        // with it.
        for k in 0..8 {
            let a = 0.46 * TAU + TAU * 0.72 * k as f32 / 7.0;
            let d = 1.26;
            let (x, z) = (a.cos() * d, cz + a.sin() * d * 0.8);
            self.bx(
                t,
                [x - 0.19, self.g(x, z) - 0.12, z - 0.16],
                [x + 0.19, self.g(x, z) + 0.22, z + 0.16],
                jit(pale, self.wx + k as i32, self.wy, 0xDB01, 0.06),
            );
        }
        self.disc(t, 0.0, 0.14, cz, 1.10, 10, [0.62, 0.72, 0.84], 0.90);
        // The ring: fourteen segments of a vertical torus, front face and
        // outer sweep, with its foot buried in the kerb so you walk
        // through it rather than over it.
        let rad = 1.20;
        let thick = 0.20;
        const N: usize = 14;
        for k in 0..N {
            let a0 = TAU * k as f32 / N as f32;
            let a1 = TAU * (k + 1) as f32 / N as f32;
            let y = 1.20;
            let o = |a: f32, r: f32| [a.cos() * r, y + a.sin() * r, cz + 0.55];
            let tint = jit(pale, self.wx * 3 + k as i32, self.wy * 3, 0xDB02, 0.08);
            self.face(
                t,
                [o(a0, rad), o(a1, rad), o(a1, rad - thick), o(a0, rad - thick)],
                V3::new(0.0, 0.0, 1.0),
                tint,
                false,
            );
            let mid = (a0 + a1) * 0.5;
            let mut b0 = o(a0, rad);
            let mut b1 = o(a1, rad);
            b0[2] -= 0.34;
            b1[2] -= 0.34;
            self.face(
                t,
                [o(a0, rad), b0, b1, o(a1, rad)],
                V3::new(mid.cos(), mid.sin(), 0.0),
                [tint[0] * 1.05, tint[1] * 1.04, tint[2] * 1.02],
                true,
            );
        }
        self.slab_shadow(sh, -1.4, cz - 1.0, 1.4, cz + 1.0, 0.3);
        self.lozenge(sh, 0.0, cz + 0.55, 1.2, 2.3, 1.2, 0.55);
    }

    /// SwampCave: a hole under a root mass.
    ///
    /// No masonry at all, which is the point: in the swamp the thing you
    /// go down is a gap under the buttress roots of something enormous,
    /// with the mud still wet round the lip and vines hanging in the
    /// way.
    ///
    /// Four roots, not seven. The first pass used more and thinner ones
    /// and they crossed into a brown scribble: at this pixel size an arc
    /// has to be thick enough to hold its own shading, and two clean
    /// arcs a side beat a thicket.
    fn root_arch(&self, t: &mut Mesh, sh: &mut Mesh) {
        let bark = [0.40, 0.31, 0.20];
        let moss = [0.26, 0.35, 0.21];
        // The peat bank the roots grip, dark enough that the pale timber
        // over it has something to be seen against.
        for (k, (x, z, r, h)) in [
            (0usize, (0.0f32, -1.45f32, 1.15f32, 1.45f32)),
            (1, (-1.25, -0.60, 0.82, 1.05)),
            (2, (1.25, -0.60, 0.82, 1.05)),
        ] {
            self.stone(
                t,
                x,
                z,
                r,
                h * (0.9 + 0.25 * self.r(0x80 ^ k as u32)),
                0.2,
                jit([0.20, 0.23, 0.14], self.wx + k as i32, self.wy, 0xDC02, 0.10),
                0x5C21 ^ k as u32,
            );
        }
        self.lozenge(sh, 0.0, -1.1, 1.5, 1.4, 1.1, 0.85);
        self.mouth(t, 0.52, -0.06, 1.30, 0.34, 1.0, [0.20, 0.22, 0.17]);
        // Two roots a side, arching over the opening and meeting high and
        // off centre, so the arch is grown and not built.
        for k in 0..4 {
            let sx = if k % 2 == 0 { -1.0f32 } else { 1.0 };
            let f = (k / 2) as f32;
            let x = sx * (0.80 + 0.46 * f);
            let z = 0.46 - 0.80 * f;
            let top = 1.50 + 0.34 * self.r(0x81 ^ k);
            let tilt = (self.r(0x82 ^ k) - 0.5) * 0.4;
            self.pole(
                t,
                [x, self.g(x, z) - 0.12, z],
                [-sx * 0.16 + tilt, top, z - 0.62],
                0.26,
                0.095,
                jit(bark, self.wx + k as i32, self.wy, 0xDC01, 0.10),
            );
            self.lozenge(sh, x, z, 0.28, top * 0.7, 0.22, 0.7);
        }
        // Mud skirt and standing water, so the ground round the hole is
        // visibly sodden rather than merely green.
        self.disc(t, 0.0, 0.03, 0.46, 1.35, 9, [0.24, 0.21, 0.14], 0.78);
        self.disc(t, 0.40, 0.04, 0.84, 0.46, 7, [0.10, 0.15, 0.11], 0.75);
        if self.detail {
            for k in 0..5 {
                let x = -0.50 + 0.25 * k as f32 + (self.r(0x84 ^ k) - 0.5) * 0.1;
                let d = 0.34 + 0.46 * self.r(0x85 ^ k);
                self.pole(
                    t,
                    [x, 1.34, 0.30],
                    [x + (self.r(0x86 ^ k) - 0.5) * 0.1, 1.34 - d, 0.34],
                    0.034,
                    0.012,
                    moss,
                );
            }
        }
    }

    /// Sewer: a brick culvert with its grate pushed aside.
    ///
    /// This is the one gate with no reserved footprint: it is a fixed
    /// coordinate on the home village's waterfront, so there are no
    /// frame cells round it and its own geography decides the model.
    /// Two tiles south of it stand two courses of 1.55-high village sea
    /// wall, directly between the cell and a camera that comes in at
    /// thirty-four degrees, so a headwall built on the anchor is behind
    /// the rampart whatever height it is given short of blocking the
    /// square. The head is therefore set back a tile north, onto the
    /// grass the player actually approaches across, with the channel
    /// running south over the anchor and out through the wall. A
    /// headwall, an arch, an iron grate leaning where somebody left it,
    /// and a trickle.
    fn culvert(&self, t: &mut Mesh, sh: &mut Mesh) {
        let brick = [0.46, 0.31, 0.25];
        let iron = [0.24, 0.25, 0.24];
        let zc = -0.70;
        self.mouth(t, 0.34, -0.10, 0.74, zc - 0.18, 0.7, [0.18, 0.22, 0.18]);
        self.bx_door(
            t,
            [-0.92, -0.08, zc - 0.58],
            [0.92, 0.96, zc - 0.18],
            0.37,
            brick,
        );
        // Coping over the headwall, which is the course that actually
        // clears the rampart behind it.
        self.bx(
            t,
            [-1.00, 0.96, zc - 0.62],
            [1.00, 1.12, zc - 0.14],
            [brick[0] * 1.14, brick[1] * 1.1, brick[2] * 1.06],
        );
        // Kerbs channelling the outflow south over the anchor, and the
        // water in them.
        for sx in [-1.0f32, 1.0] {
            self.bx(
                t,
                [sx * 0.34, -0.06, zc - 0.12],
                [sx * 0.48, 0.16, 0.95],
                [brick[0] * 0.9, brick[1] * 0.92, brick[2] * 0.95],
            );
        }
        self.disc(t, 0.0, 0.03, zc + 0.3, 0.30, 7, [0.14, 0.20, 0.16], 0.82);
        self.disc(t, 0.0, 0.03, 0.30, 0.30, 7, [0.14, 0.20, 0.16], 0.74);
        self.disc(t, 0.0, 0.03, 0.80, 0.27, 7, [0.14, 0.20, 0.16], 0.64);
        // The grate, lifted out and propped against the headwall.
        // Leaving it over the hole would be prettier and would say the
        // opposite of what this tile does.
        let tilt = 0.16 + 0.1 * self.r(0x91);
        for k in 0..5 {
            let f = k as f32 / 4.0;
            self.pole(
                t,
                [0.58 + f * 0.32, 0.0, zc + 0.34],
                [0.58 + f * 0.32 + tilt, 0.70, zc - 0.10],
                0.028,
                0.028,
                iron,
            );
        }
        for k in 0..2 {
            let y = 0.18 + 0.32 * k as f32;
            self.pole(
                t,
                [0.58 + tilt * y * 1.7, y, zc + 0.34 - y * 0.62],
                [0.90 + tilt * y * 1.7, y, zc + 0.34 - y * 0.62],
                0.026,
                0.026,
                iron,
            );
        }
        self.slab_shadow(sh, -1.00, zc - 0.62, 1.00, zc - 0.14, 1.18);
    }

    /// Wreckage: a hull aground, half gone.
    ///
    /// This portal sits in open ocean at a fixed coordinate, so the model
    /// supplies its own ground: an apron of wet shingle over the cell,
    /// then the ribcage. Ribs are what make a wreck legible - planking
    /// rots off, frames do not - so the model is a keel, seven frames
    /// arcing off it with the near strakes still attached, and a snapped
    /// mast.
    fn hull(&self, t: &mut Mesh, sh: &mut Mesh) {
        let oak = [0.28, 0.21, 0.15];
        self.disc(t, 0.0, 0.0, -0.2, 1.4, 10, [0.42, 0.38, 0.30], 1.0);
        self.disc(t, 0.0, 0.01, 0.1, 1.0, 9, [0.48, 0.44, 0.34], 1.0);
        // Keel rising to a stem at the north end: a wreck leans, and the
        // prow out of the water is the half you read it by.
        let lean = (self.r(0xA1) - 0.5) * 0.3;
        self.pole(t, [lean, 0.08, 1.05], [lean * 0.4, 1.25, -1.55], 0.16, 0.11, oak);
        self.pole(
            t,
            [lean * 0.4, 1.25, -1.55],
            [lean * 0.3, 1.85, -1.15],
            0.11,
            0.06,
            oak,
        );
        for k in 0..7 {
            let f = k as f32 / 6.0;
            let z = 0.95 - 2.1 * f;
            let rise = 0.42 + 1.15 * f;
            let out = 0.60 * (1.0 - 0.52 * f);
            let keel = 0.08 + 1.15 * f;
            for sx in [-1.0f32, 1.0] {
                // Snapped at different heights, so the ribcage has a
                // broken top line rather than a sheer one.
                let cut = 0.55 + 0.45 * self.r(0xA2 ^ k);
                self.pole(
                    t,
                    [lean + sx * 0.1, keel, z],
                    [lean + sx * out, keel + rise * cut, z - 0.1],
                    0.080,
                    0.045,
                    jit(oak, self.wx + k as i32, self.wy + sx as i32, 0xDE01, 0.14),
                );
            }
        }
        // Strakes still on the near side, as three bands of planking.
        for k in 0..3 {
            let y = 0.24 + 0.34 * k as f32;
            let w = 0.56 - 0.09 * k as f32;
            self.face(
                t,
                [
                    [lean + w, y + 0.26, 0.7],
                    [lean + w * 0.62, y + 0.70, -1.0],
                    [lean + w * 0.62, y + 0.50, -1.0],
                    [lean + w, y, 0.7],
                ],
                V3::new(0.84, 0.3, 0.44),
                jit(oak, self.wx, self.wy + k, 0xDE02, 0.12),
                false,
            );
        }
        // Mast, snapped off short and leaning the way the hull does.
        self.pole(
            t,
            [lean - 0.14, 0.32, -0.1],
            [lean - 0.58, 2.05, 0.30],
            0.10,
            0.06,
            oak,
        );
        self.lozenge(sh, lean, -0.2, 0.7, 1.8, 0.35, 0.9);
    }

    /// Atlantis: a bubble with the sea inside it, and a trident.
    ///
    /// The gate to a plane you breathe underwater is a membrane, so this
    /// is built as one: a blended dome with water standing in the bottom
    /// of it, brightening toward the top where the film is seen
    /// edge-on, and bubbles coming off the surface. The trident planted
    /// beside the doorway is the only hard edge in the model and the
    /// only gold in the world.
    ///
    /// Nothing in the generator currently makes an Atlantis portal - the
    /// plane is entered by talking to the Sailor - so this one is built
    /// and unplaced. It is here because the dispatch has to be total and
    /// because a destination that acquires an anchor later should not
    /// then be invisible.
    fn bubble(&self, t: &mut Mesh, sh: &mut Mesh) {
        let cz = -0.95;
        let rad = 1.30;
        for k in 0..8 {
            let a = 0.44 * TAU + TAU * 0.74 * k as f32 / 7.0;
            let (x, z) = (a.cos() * (rad + 0.16), cz + a.sin() * (rad + 0.16) * 0.8);
            self.stone(t, x, z, 0.26, 0.38, 0.4, [0.30, 0.44, 0.44], 0x5B01 ^ k);
        }
        // Water inside, filling the lower half.
        self.disc(t, 0.0, 0.62, cz, rad * 0.86, 10, [0.10, 0.34, 0.52], 1.0);
        for k in 0..8 {
            let a0 = TAU * k as f32 / 8.0;
            let a1 = TAU * (k + 1) as f32 / 8.0;
            let o = |a: f32, r: f32, y: f32| [a.cos() * r, y, cz + a.sin() * r];
            self.face(
                t,
                [
                    o(a0, rad * 0.86, 0.62),
                    o(a1, rad * 0.86, 0.62),
                    o(a1, rad * 0.5, 0.04),
                    o(a0, rad * 0.5, 0.04),
                ],
                V3::new((a0 + a1).cos() * 0.5, 0.5, (a0 + a1).sin() * 0.5).norm(),
                [0.08, 0.26, 0.42],
                true,
            );
        }
        // The membrane: three latitude bands of blended film.
        for band in 0..3 {
            let f0 = band as f32 / 3.0;
            let f1 = (band + 1) as f32 / 3.0;
            let (y0, r0) = (0.1 + 1.55 * f0, rad * (1.0 - f0 * f0 * 0.55));
            let (y1, r1) = (0.1 + 1.55 * f1, rad * (1.0 - f1 * f1 * 0.55));
            for k in 0..9 {
                let a0 = TAU * k as f32 / 9.0;
                let a1 = TAU * (k + 1) as f32 / 9.0;
                t.quad_blend(
                    [
                        self.p(a0.cos() * r0, y0, cz + a0.sin() * r0),
                        self.p(a1.cos() * r0, y0, cz + a1.sin() * r0),
                        self.p(a1.cos() * r1, y1, cz + a1.sin() * r1),
                        self.p(a0.cos() * r1, y1, cz + a0.sin() * r1),
                    ],
                    [0.66, 0.86, 0.94],
                    0.14 + 0.10 * band as f32,
                );
            }
        }
        if self.detail {
            self.plume(t, 0.2, 0.7, cz, 4, 1.1, [0.80, 0.92, 0.96], 0.26, 0xB1);
        }
        // Trident, planted at the right-hand jamb of the way in.
        let gold = [0.84, 0.68, 0.25];
        let tx = 0.92;
        let tz = 0.32;
        let gy = self.g(tx, tz);
        self.pole(t, [tx, gy, tz], [tx + 0.05, gy + 1.70, tz], 0.055, 0.046, gold);
        self.pole(
            t,
            [tx - 0.20, gy + 1.70, tz],
            [tx + 0.30, gy + 1.70, tz],
            0.038,
            0.038,
            gold,
        );
        for sx in [-1.0f32, 0.0, 1.0] {
            self.pole(
                t,
                [tx + 0.05 + sx * 0.19, gy + 1.68, tz],
                [tx + 0.05 + sx * 0.24, gy + 2.28, tz],
                0.038,
                0.008,
                gold,
            );
        }
        self.lozenge(sh, tx, tz, 0.12, 2.2, 0.12, 0.8);
        self.lozenge(sh, 0.0, cz, rad, 1.0, rad * 0.6, 0.45);
    }

    /// Inferno: a fissure with the fire still in it.
    ///
    /// A crack, not a door. The slot runs north in four jogged segments
    /// so the line is broken rather than ruled, the glow along the
    /// bottom is laid at ground level between raised lips of basalt, and
    /// that one surface is written at full brightness and never handed
    /// to `shade`: everything else in the frame takes its colour from the
    /// sun, and this has to look like it is making its own.
    fn fissure(&self, t: &mut Mesh, sh: &mut Mesh) {
        let basalt = [0.11, 0.10, 0.10];
        self.disc(t, 0.0, 0.02, -0.7, 1.7, 10, [0.14, 0.10, 0.09], 0.84);
        for k in 0..4 {
            let z1 = 0.35 - 0.55 * k as f32;
            let z0 = z1 - 0.55;
            let off = (self.r(0xC1 ^ k) - 0.5) * 0.34;
            let hw = 0.20 + 0.12 * self.r(0xC2 ^ k);
            // Lips either side of the crack, which is what gives the
            // glow between them somewhere to come from.
            for sx in [-1.0f32, 1.0] {
                let w = 0.44 + 0.22 * self.r(0xC3 ^ k);
                let gy = self.g(off + sx * (hw + w * 0.5), (z0 + z1) * 0.5);
                self.bx(
                    t,
                    [off + sx * hw, gy - 0.2, z0],
                    [
                        off + sx * (hw + w),
                        gy + 0.26 + 0.26 * self.r(0xC4 ^ k),
                        z1,
                    ],
                    jit(basalt, self.wx + k as i32, self.wy, 0xDF01, 0.25),
                );
            }
            let glow = 0.62 + 0.38 * ((self.wave * 1.7 + k as f32).sin() * 0.5 + 0.5);
            t.quad(
                [
                    self.p(off - hw, 0.02, z0),
                    self.p(off + hw, 0.02, z0),
                    self.p(off + hw, 0.02, z1),
                    self.p(off - hw, 0.02, z1),
                ],
                [1.0, 0.40 * glow, 0.08],
            );
        }
        // Shards of basalt levered up along the crack, leaning away from
        // it, which is what a fissure does to the rock it opens in.
        for k in 0..6 {
            let sx = if k % 2 == 0 { -1.0f32 } else { 1.0 };
            let x = sx * (0.90 + 0.34 * self.r(0xC5 ^ k));
            let z = 0.35 - 0.45 * k as f32;
            self.stone(
                t,
                x,
                z,
                0.26 + 0.12 * self.r(0xC6 ^ k),
                0.85 + 0.7 * self.r(0xC7 ^ k),
                1.0,
                jit(basalt, self.wx + k as i32, self.wy, 0xDF02, 0.22),
                0x5C01 ^ k,
            );
            self.lozenge(sh, x, z, 0.26, 0.9, 0.16, 0.8);
        }
        self.plume(t, 0.0, 0.3, -0.5, 5, 2.0, [0.26, 0.15, 0.13], 0.42, 0xC8);
    }

    /// AllBlue: monoliths round a hanging crystal.
    ///
    /// The last dim in the game gets the most abstract gate: five dark
    /// blue standing stones with nothing built between them and a
    /// faceted light held above the middle of the circle. It is the only
    /// entrance in the world that is not a hole in something.
    ///
    /// Unplaced, for the same reason as the Atlantis bubble: the
    /// generator has no AllBlue anchor yet.
    fn monoliths(&self, t: &mut Mesh, sh: &mut Mesh) {
        let blue = [0.17, 0.23, 0.35];
        let cz = -1.0;
        for k in 0..5 {
            let a = 0.46 * TAU + TAU * 0.72 * k as f32 / 4.0;
            let d = 1.45;
            let (x, z) = (a.cos() * d, cz + a.sin() * d * 0.8);
            let tall = 2.0 + 0.7 * self.r(0xE1 ^ k);
            self.bx(
                t,
                [x - 0.24, self.g(x, z) - 0.1, z - 0.19],
                [x + 0.24, self.g(x, z) + tall, z + 0.19],
                jit(blue, self.wx + k as i32, self.wy, 0xE001, 0.12),
            );
            self.lozenge(sh, x, z, 0.26, tall, 0.22, 0.85);
        }
        let hover = 1.45 + 0.14 * (self.wave * 0.9).sin();
        blob(
            t,
            self.cam,
            self.v(0.0, hover, cz),
            0.40,
            0.52,
            6,
            h2(self.wx, self.wy, 0x5D01),
            [0.44, 0.76, 0.94],
            self.occ * 0.3,
            self.shade,
        );
        self.disc(t, 0.0, 0.04, cz, 1.05, 9, [0.24, 0.56, 0.78], 0.32);
    }

    /// Everything else: a dressed ashlar gateway.
    ///
    /// The fallback is still a *building*, because a portal the
    /// generator grows a 5x4 stone frame around and the renderer then
    /// draws as grass is the bug this whole section exists to fix. Two
    /// piers, a Roman arch, a keystone and a cornice.
    fn gateway(&self, t: &mut Mesh, sh: &mut Mesh, col: [f32; 3]) {
        let spring = 1.40;
        let span = 0.64;
        self.mouth(t, 0.50, -0.05, 1.85, 0.34, 1.6, col);
        for sx in [-1.0f32, 1.0] {
            self.bx(
                t,
                [sx * span, -0.1, -0.36],
                [sx * 1.26, spring, 0.36],
                jit(col, self.wx + sx as i32, self.wy, 0xE101, 0.07),
            );
        }
        self.arch(t, span, spring, 0.30, 0.86, 0.0, col, 0xE102);
        let apex = spring + span;
        self.bx(
            t,
            [-0.18, apex + 0.10, -0.22],
            [0.18, apex + 0.38, 0.26],
            [col[0] * 1.1, col[1] * 1.09, col[2] * 1.06],
        );
        self.bx(t, [-1.36, apex + 0.30, -0.44], [1.36, apex + 0.54, 0.46], col);
        self.slab_shadow(sh, -1.36, -0.44, 1.36, 0.46, apex + 0.55);
    }

    /// Raise whichever structure this gate asks for.
    fn build(&self, t: &mut Mesh, sh: &mut Mesh, g: Gate) {
        match g {
            Gate::Adit => self.adit(t, sh),
            Gate::Shaft => self.shaft(t, sh),
            Gate::Grotto => self.grotto(t, sh),
            Gate::Pyr(dx, dy) => self.pyramid_cell(t, sh, dx, dy),
            Gate::Dim(d) => match d {
                Dimension::Pyramid => self.pyramid(t, sh),
                Dimension::Colosseum => self.colosseum(t, sh),
                Dimension::BogCathedral => self.bog_cathedral(t, sh),
                Dimension::Iceshelf => self.crevasse(t, sh),
                Dimension::Crater => self.crater(t, sh),
                Dimension::HotSpring => self.hot_pool(t, sh),
                Dimension::MirrorLake => self.moon_gate(t, sh),
                Dimension::SwampCave => self.root_arch(t, sh),
                Dimension::Sewer => self.culvert(t, sh),
                Dimension::Wreckage => self.hull(t, sh),
                Dimension::Atlantis => self.bubble(t, sh),
                Dimension::Inferno => self.fissure(t, sh),
                Dimension::AllBlue => self.monoliths(t, sh),
                // Mines, Lakebed and MountainCave have entrance tiles of
                // their own and never reach here; Surface is not a
                // destination. The arch is the right answer for any dim
                // added later that has not been given a model yet.
                _ => self.gateway(t, sh, [0.52, 0.50, 0.48]),
            },
        }
    }

    // ---- village fittings --------------------------------------------
    //
    // The things a settlement is made of that are not houses: the well
    // in the square, the smith's smelter and forge, the chef's pot, the
    // angler's bench, a lamp, a seat, a grave, a chest. Every one of
    // them was a tile the renderer had never heard of, so a village was
    // a ring of roofs around an empty yard.
    //
    // They share the gate builders' frame deliberately. A fitting has
    // the same problem a gateway has - stand a model on a tile, light
    // it, and throw its shadow - and `Site` already solves it, so there
    // is one set of primitives and one convention about which way is
    // front rather than two.
    //
    // Scale: a tile is one unit, and a person is about 1.1 of them
    // tall, so a well's ring is about a third of a tile across and
    // everything here is small. At three screen pixels to the tenth of
    // a unit the budget for detail is real but short, which is why
    // these are built from a handful of chunky masses and not from
    // staves and nails: see `PX`.

    /// Minimum radius for anything round and thin.
    ///
    /// `PX` is half a rendered pixel across at this projection: one
    /// world unit along x or z is 7.33 rendered pixels, so a pixel is
    /// 0.136 of a unit and half of that is `PX`. A radius of `PX` is
    /// therefore a limb exactly one pixel wide, which is the floor. A
    /// rope or a hammer haft at its true thickness is a quarter of a
    /// pixel, and a quarter-pixel feature covers a pixel centre only
    /// for some camera positions, so it flickers in and out as the
    /// camera slides. That is the artefact this renderer has been
    /// bitten by most often.
    const THIN: f32 = PX;

    /// Half-extents that come out one rendered pixel. `WIDE` across,
    /// `HIGH` up: height is foreshortened less than the ground plane
    /// at this pitch, so a slab needs less of it to survive.
    const WIDE: f32 = PX;
    const HIGH: f32 = PX * 0.86;

    /// The same site with most of the shade taken off it.
    ///
    /// For the three fittings that contain a fire. A forge stands in a
    /// yard beside the smithy and is in the smithy's shadow for most
    /// of the day, so lit at the ambient of that shadow it collapses
    /// into one dark smudge with an orange pixel in the middle: the
    /// anvil, the hammer and the barrel are all there and all the same
    /// colour as each other. A thing with a fire in it is not lit by
    /// the sun, so it should never have been asked to be.
    fn firelit(&self) -> Self {
        Site {
            occ: self.occ * 0.30,
            ..*self
        }
    }

    /// The same site turned to face `(fx, fz)`, which must be a unit
    /// vector in world plan. See `Site::turn`.
    fn facing(&self, fx: f32, fz: f32) -> Self {
        Site {
            turn: (fx, fz),
            ..*self
        }
    }

    /// An oriented block: `bx`, turned to face a direction.
    ///
    /// A person faces the way they are walking, so none of their parts
    /// are axis aligned. Only the three faces a 45-degree camera can
    /// see are built, picked per axis from the sign of the rotated
    /// normal, so a turned box still costs three quads and not six.
    fn blk(&self, t: &mut Mesh, c: [f32; 3], h: [f32; 3], fw: (f32, f32), col: [f32; 3]) {
        let (fx, fz) = fw;
        let (rx, rz) = (-fz, fx);
        // (across, up, along) in the figure's own frame, to model space.
        let v = |a: f32, b: f32, d: f32| {
            [c[0] + rx * a + fx * d, c[1] + b, c[2] + rz * a + fz * d]
        };
        self.face(
            t,
            [
                v(-h[0], h[1], -h[2]),
                v(h[0], h[1], -h[2]),
                v(h[0], h[1], h[2]),
                v(-h[0], h[1], h[2]),
            ],
            V3::new(0.0, 1.0, 0.0),
            [col[0] * 1.10, col[1] * 1.09, col[2] * 1.07],
            false,
        );
        // The near one of each opposed pair of sides.
        // Side normals are tilted up towards the sky rather than left
        // flat. A figure is four pixels wide, so a true side normal
        // puts two bright pixels next to two near-black ones and the
        // eye reads two objects instead of one person. The old player
        // box did the same thing for the same reason.
        let sa = if rx * TOCAM.x + rz * TOCAM.z >= 0.0 { 1.0 } else { -1.0 };
        let n = V3::new(rx * sa, 0.30, rz * sa).norm();
        self.face(
            t,
            [
                v(sa * h[0], h[1], -h[2]),
                v(sa * h[0], h[1], h[2]),
                v(sa * h[0], -h[1], h[2]),
                v(sa * h[0], -h[1], -h[2]),
            ],
            n,
            col,
            false,
        );
        let sd = if fx * TOCAM.x + fz * TOCAM.z >= 0.0 { 1.0 } else { -1.0 };
        let n = V3::new(fx * sd, 0.30, fz * sd).norm();
        self.face(
            t,
            [
                v(-h[0], h[1], sd * h[2]),
                v(h[0], h[1], sd * h[2]),
                v(h[0], -h[1], sd * h[2]),
                v(-h[0], -h[1], sd * h[2]),
            ],
            n,
            [col[0] * 0.93, col[1] * 0.95, col[2] * 0.97],
            false,
        );
    }

    /// A person, standing on this cell.
    ///
    /// The proportions below are not a human's and are not meant to
    /// be. Ten rendered pixels of height split the way a body really
    /// splits leaves a head of one and a third pixels, and a head of
    /// one and a third pixels can hold a skin tone and nothing else:
    /// no hair, no beard, no face, no difference between the baker and
    /// the smith. So the figure is cut the way a sprite artist cuts
    /// one at this size, with the head taking a third of the whole,
    /// which is the proportion a Pokemon or a Stardew villager uses
    /// and for exactly this reason. Everything that identifies a
    /// person lives above the shoulders, so that is where the pixels
    /// go.
    ///
    /// The budget, in units of the figure's own height, with the
    /// rendered pixels each band buys at the usual size beside it. One
    /// world unit is 7.33 rendered pixels across and 8.60 up, and a
    /// box's screen width is `(across + along) * 2 * 7.33`: across
    /// alone is half of what a part costs, which is the sum that put
    /// the head at five pixels wide on the first pass and made every
    /// villager a mushroom.
    ///
    /// ```text
    ///   0.82 .. 1.00   hair (1.7 px), hat brim and crown over it
    ///   0.64 .. 0.94   head (2.9 px), beard hung on its front
    ///   0.47 .. 0.64   chest (1.6 px), arms out either side,
    ///                  pack behind, 1.2 px proud of the back
    ///   0.32 .. 0.47   waist (1.4 px)
    ///   0.16 .. 0.32   thigh (1.5 px)
    ///   0.00 .. 0.16   shin (1.5 px), darker, so it reads as a boot
    /// ```
    ///
    /// which comes to about ten pixels tall and five across, plus the
    /// two the top face of the hat or the hair adds to the silhouette.
    ///
    /// The leg is two blocks rather than one because `blk` only yaws:
    /// it cannot tilt, so a one-piece leg can only slide back and
    /// forth, which is a shuffle and not a stride. Offsetting the shin
    /// further than the thigh fakes the bend at the knee, and the bend
    /// is the whole reason a walk reads as a walk.
    fn person(&self, t: &mut Mesh, sh: &mut Mesh, f: &Folk) {
        let (ox, oz) = f.off;
        // Feet on the ground they are actually standing on, not on the
        // middle of the cell: a villager on a sloping street would
        // otherwise be ankle deep in it on the uphill side.
        let base = self.g(ox, oz);
        let s = f.tall;
        // Across and along scale with build, up never does.
        let w = s * f.build;
        // Half-extents, floored at the rendered pixel. Across and
        // along take `WIDE`, up takes `HIGH`: the ground plane is
        // foreshortened at this pitch and the vertical is not, so the
        // two floors are different numbers and guessing one from the
        // other is how arms came out at half a pixel last time.
        let ax = |v: f32| (v * w).max(Self::WIDE);
        let up = |v: f32| (v * s).max(Self::HIGH);

        let (fx, fz) = f.face;
        let (rx, rz) = (-fz, fx);
        let sn = f.step.sin();
        // Bob, at twice the step rate: a walker rises on each leg, so
        // two rises to the cycle. Sized at about one rendered pixel
        // of travel, because anything under that is quantised away by
        // the upscale and anything over it is a hop.
        let bob = f.gait * 0.045 * s * (1.0 - (f.step * 2.0).cos());
        // Weight shifts onto the stance leg once per pace, so this one
        // is at the step rate. Half a pixel, which is as much as a
        // four-pixel torso can take before it reads as a stagger.
        let sway = f.gait * 0.055 * sn;
        // Lean into the walk, proportional to height up the figure.
        let lean = f.gait * 0.05;
        // Place a part in the figure's own frame: `a` across, `u` up,
        // `d` fore, all three as fractions of the standing height, and
        // the two horizontals then taken through `build`.
        let at = |a: f32, u: f32, d: f32| {
            let a = (a + if u > 0.3 { sway } else { 0.0 }) * w;
            let d = (d + lean * u) * w;
            [
                ox + rx * a + fx * d,
                base + bob + u * s,
                oz + rz * a + fz * d,
            ]
        };
        // How far a foot travels fore and aft. A leg is 0.32 of the
        // figure, so this is a swing of about twenty degrees each way,
        // and at this size it comes out as a pixel and a half of
        // separation between the feet, which is all there is room for.
        let swing = f.gait * 0.105;

        // Legs. Thigh and shin are offset by different amounts of the
        // same swing, which is the knee.
        for (i, sg) in [(0usize, -1.0f32), (1, 1.0)] {
            let sw = (f.step + i as f32 * std::f32::consts::PI).sin() * swing;
            // The trailing leg is the one in shadow behind the other,
            // so it is darkened a touch. At four pixels across that is
            // the only thing separating two legs of the same colour.
            let sh_mul = if sw * sg < 0.0 { 0.90 } else { 1.0 };
            let col = [
                f.trouser[0] * sh_mul,
                f.trouser[1] * sh_mul,
                f.trouser[2] * sh_mul,
            ];
            self.blk(
                t,
                at(sg * 0.075, 0.240, sw * 0.40),
                [ax(0.062), up(0.080), ax(0.062)],
                f.face,
                col,
            );
            self.blk(
                t,
                at(sg * 0.075, 0.080, sw),
                [ax(0.062), up(0.080), ax(0.066)],
                f.face,
                [col[0] * 0.74, col[1] * 0.74, col[2] * 0.80],
            );
        }
        // Waist, then chest. Two blocks, because one block the full
        // height of a torso reads as a crate, and because the waist
        // being narrower than the chest is the only taper there is
        // room for.
        self.blk(
            t,
            at(0.0, 0.395, 0.0),
            [ax(0.126), up(0.075), ax(0.090)],
            f.face,
            [f.tunic[0] * 0.92, f.tunic[1] * 0.92, f.tunic[2] * 0.94],
        );
        self.blk(
            t,
            at(0.0, 0.555, 0.0),
            [ax(0.145), up(0.082), ax(0.098)],
            f.face,
            [f.tunic[0] * 1.06, f.tunic[1] * 1.05, f.tunic[2] * 1.04],
        );
        // Arms, swinging against the legs, and set far enough out that
        // they clear the chest by a whole pixel each side. An arm that
        // only reaches the edge of the torso is not an arm, it is a
        // darker stripe down the side of one.
        //
        // The working hand leaves the stride and goes where the tool
        // is; the other arm carries on swinging, which is what keeps a
        // working figure from reading as a frozen one. `Kit::hand`
        // answers in the same figure frame `at` takes, so an arm and
        // the thing it is holding come off one set of numbers instead
        // of two that have to be kept in step by hand.
        let hand = f.kit.hand(f.work);
        for (i, sg) in [(0usize, -1.0f32), (1, 1.0)] {
            let sw = (f.step + (1 - i) as f32 * std::f32::consts::PI).sin() * swing * 0.75;
            // `sg > 0.0` is the figure's own right, and every tool is
            // held in that hand. `rise` rather than `up` because `up`
            // is the half-extent closure and shadowing it here is how
            // an arm ends up a pixel tall.
            let (across, rise, ahead) = match hand.filter(|_| sg > 0.0) {
                Some(h) => h,
                None => (ARM_OUT, ARM_UP, sw),
            };
            self.blk(
                t,
                at(sg * across, rise, ahead),
                [ax(0.052), up(0.092), ax(0.054)],
                f.face,
                [f.tunic[0] * 0.72, f.tunic[1] * 0.72, f.tunic[2] * 0.80],
            );
        }
        // Pack, on the back and a little below the shoulder. It is
        // built after the arms and before the head so it loses the
        // depth test to neither, and it bounces against the body
        // rather than with it: a load that rises exactly as fast as
        // the person carrying it is painted on, and the lag is a
        // quarter of the bob, which is the most a ten-pixel figure
        // can show without the pack appearing to come loose.
        if let Some((canvas, roll)) = f.pack {
            let d = (0.070 * w).max(Self::WIDE);
            let fore = -0.098 - d / w;
            for (u, hy, hw, col) in [
                (0.515, 0.088, 0.120, canvas),
                (0.632, 0.030, 0.128, roll),
            ] {
                let mut c = at(0.0, u, fore);
                c[1] -= bob * 0.25;
                self.blk(t, c, [ax(hw), up(hy), d], f.face, col);
            }
        }
        // Head. A third of the figure, and the head counter-bobs: it
        // keeps a little of its own level while the body rises under
        // it, which is what a real head does and what stops the whole
        // figure looking like it is on a spring.
        let nod = f.gait * 0.010 * (1.0 - (f.step * 2.0).cos());
        let hy = 0.780 - nod;
        self.blk(
            t,
            at(0.0, hy, 0.0),
            [ax(0.118), up(0.150), ax(0.108)],
            f.face,
            f.skin,
        );
        // A horizontal band of the head, floored at a rendered pixel.
        // Everything above the shoulders is built as bands rather than
        // as boxes, because the head is three pixels tall and a band
        // is the only unit of detail that fits in it.
        let band = |lo: f32, hi: f32| ((lo + hi) * 0.5 - nod, up((hi - lo) * 0.5));
        // Hair. The cap stops under the brim when there is a hat over
        // it, so a hatted villager still shows hair at the sides
        // instead of the hat eating the only mark they have.
        let top = if f.hat.is_some() { 0.945 } else { 0.995 };
        let dark = [f.hair[0] * 0.80, f.hair[1] * 0.80, f.hair[2] * 0.84];
        if f.cut != 0 {
            // The mop comes further down the skull than the crop, so
            // it covers the brow and the crop does not. One number,
            // and it is the whole difference between the two reads.
            // Neither may come below 0.79: under the hair and above
            // the collar there is a band of face a pixel and a bit
            // tall, and a cut that eats it leaves a head with nothing
            // in it but hair.
            let lo = if f.cut == 2 { 0.790 } else { 0.825 };
            let (c, h) = band(lo, top);
            self.blk(
                t,
                at(0.0, c, 0.0),
                [ax(0.130), h, ax(0.120)],
                f.face,
                f.hair,
            );
        }
        if f.cut == 2 {
            // A fringe: a pixel of hair hung on the front of the face
            // under the mop. Stood proud by a whole pixel or it loses
            // the depth test against the brow it is drawn on.
            let (c, h) = band(0.768, 0.832);
            self.blk(
                t,
                at(0.0, c, 0.108 + Self::WIDE / w * 0.5),
                [ax(0.112), h, Self::WIDE],
                f.face,
                dark,
            );
        }
        if f.cut == 3 {
            // Long: a fall down the back of the head to the shoulder.
            // Behind the head, so it is pure silhouette from the front
            // and the whole shape from behind.
            let (c, h) = band(0.570, 0.900);
            let d = (0.055 * w).max(Self::WIDE);
            // Trails, and swings a little against the pace. Hair is
            // the one part of a person that is not rigid, so it is
            // the cheapest place to buy some.
            let trail = f.gait * (0.028 + 0.012 * sn);
            self.blk(
                t,
                at(0.0, c, -0.108 - d / w * 0.6 - trail),
                [ax(0.120), h, d],
                f.face,
                dark,
            );
        }
        if f.cut == 4 {
            // Tied back: one small knot behind the crown. The point of
            // it is the notch it puts in the silhouette, so it is set
            // clear of the skull rather than flush with it.
            let (c, h) = band(0.820, 0.952);
            let d = (0.058 * w).max(Self::WIDE);
            self.blk(
                t,
                at(0.0, c, -0.108 - d / w * 0.85),
                [ax(0.060), h, d],
                f.face,
                dark,
            );
        }
        if f.beard != 0 {
            // Hung on the front of the jaw, and lighter than the hair:
            // a beard catches the light from below the brow that the
            // scalp does not, and at three pixels of head the only way
            // to say "this is a different thing" is value.
            let bc = [
                (f.hair[0] * 1.15 + 0.05).min(1.0),
                (f.hair[1] * 1.15 + 0.05).min(1.0),
                (f.hair[2] * 1.12 + 0.05).min(1.0),
            ];
            let (lo, hi, wide) = if f.beard == 2 {
                (0.598, 0.726, 0.130)
            } else {
                (0.632, 0.716, 0.092)
            };
            let (c, h) = band(lo, hi);
            let d = (0.065 * w).max(Self::WIDE);
            self.blk(
                t,
                at(0.0, c, 0.108 + d / w * 0.55),
                [ax(wide), h, d],
                f.face,
                bc,
            );
        }
        if let Some(hc) = f.hat {
            // Brim and crown. The brim is what reads at a distance, so
            // it is the wide one, and the crown is kept under 1.02 of
            // the standing height so a hatted villager still clears a
            // door head: see `FOLK_H`.
            self.blk(
                t,
                at(0.0, 0.952, 0.0),
                [ax(0.150), Self::HIGH, ax(0.142)],
                f.face,
                [hc[0] * 0.94, hc[1] * 0.94, hc[2] * 0.96],
            );
            self.blk(
                t,
                at(0.0, 0.988, 0.0),
                [ax(0.100), up(0.038), ax(0.095)],
                f.face,
                hc,
            );
        }
        self.tool(t, f, &at, s, w);
        self.lozenge(sh, ox, oz, 0.16 * w, 0.95 * s, 0.14 * w, 0.9);
    }

    /// Whatever is in the working hand, drawn in the figure's own
    /// frame.
    ///
    /// Kept out of `person` because it is the one part that is not
    /// anatomy, and because every member of it is a *shaft*: a thing
    /// whose real thickness is a fraction of a pixel and which is only
    /// here at all because `limb` floors it at one. Nothing below is
    /// shaded off a surface normal, for the same reason a fishing line
    /// is not: a one-pixel bar has no side to light.
    /// `at` is `person`'s own figure-frame mapping, so a tool picks up
    /// the bob, the sway and the lean of the body holding it for free,
    /// and `s`/`w` are its height and its across-and-along scale, for
    /// the two members here that are boxes rather than shafts.
    fn tool<F>(&self, t: &mut Mesh, f: &Folk, at: &F, s: f32, w: f32)
    where
        F: Fn(f32, f32, f32) -> [f32; 3],
    {
        // Holding nothing is the one state with no geometry, and it is
        // `hand` that defines it, so the early out is read off `hand`
        // rather than tested separately against `Kit::None`.
        let Some((ha, hu, hd)) = f.kit.hand(f.work) else {
            return;
        };
        // Where the shaft is actually gripped. Read back out of `hand`
        // instead of written again here: these were the same three
        // numbers in two places, and the recut of the figure moved one
        // copy and left the other, which is how a hammer ended up
        // being swung from a point beside the smith.
        let grip = at(ha, hu, hd);
        // Half-extents on the figure's own convention: across and
        // along through `build`, up never. See `person`.
        let ax = |v: f32| (v * w).max(Self::WIDE);
        let up = |v: f32| (v * s).max(Self::HIGH);
        // Lit flat off the sky. A shaft seen end-on at this size is one
        // or two pixels and the eye reads it as a silhouette, so what
        // matters is that it sits in the frame's own light range and
        // not that it has a correct face normal.
        let lit = |c: [f32; 3]| (self.shade)(V3::new(0.0, 1.0, 0.0), c, self.occ);
        // Dark, and darker than real ash. Everything a shaft is seen
        // against here is pale - coping stone, a plastered wall, the
        // sky - so the only value that reads at one pixel wide is one
        // well below all of them. A mid-brown shaft came out the same
        // tone as the walk it was standing on and vanished.
        let ash = lit([0.26, 0.19, 0.11]);
        let iron = lit([0.30, 0.31, 0.35]);
        // One rendered pixel across. `limb` takes a half-width in them,
        // so a half of one is the floor and anything less flickers.
        const W: f32 = 0.55;
        // Across of the working shoulder, which is what every shaft
        // hangs off. Written against `ARM_OUT` so that moving the arm
        // takes the tool with it.
        let out = ARM_OUT;
        match f.kit {
            Kit::None => {}
            Kit::Spear => {
                // Butt on the deck beside the outside foot, shaft past
                // the head. The length is the point: a person is eight
                // rendered pixels tall and the shaft takes that to
                // twelve, which is what survives being seen over a
                // parapet from the far side of a village.
                // Carried a little in front of the body rather than
                // flat against its side. Held at the side the shaft
                // passes behind the torso at half the camera angles
                // and comes out as two short dashes with a gap, which
                // reads as damage rather than as a spear.
                //
                // The two heights are absolute up the figure and not
                // reaches from the shoulder: one end is on the ground
                // and the other has to clear the crown, and a recut of
                // the body between them moves neither.
                let a = at(out + 0.040, -0.02, 0.17);
                let b = at(out + 0.060, 1.52, 0.21);
                self.limb(t, a, b, W, ash);
                // A head, as a second short bar laid over the top of
                // the shaft and a touch wider. A leaf blade would be
                // two pixels of nothing.
                let c = at(out + 0.055, 1.28, 0.198);
                self.limb(t, c, b, W * 1.9, iron);
            }
            Kit::Crossbow => {
                // Stock level across the body, lath square to it. Both
                // are one pixel, so what this actually reads as is a
                // short cross held at chest height.
                let butt = at(out - 0.140, ARM_UP + 0.020, -0.10);
                let nose = at(out + 0.100, ARM_UP + 0.040, 0.34);
                self.limb(t, butt, nose, W * 1.3, ash);
                self.limb(
                    t,
                    at(out - 0.280, ARM_UP + 0.100, 0.44),
                    at(out + 0.440, ARM_UP - 0.020, 0.20),
                    W,
                    iron,
                );
            }
            Kit::Hammer => {
                // Rises over the shoulder and comes down on the anvil.
                // Eased at the top and snapped at the bottom: a hammer
                // that swings as a plain sine spends as long rising as
                // falling, and the blow is the only part of it anyone
                // reads.
                let u = (0.5 - 0.5 * f.work.cos()).powf(2.2);
                // The head pivots about the grip, from just under it to
                // well over the shoulder, so its height is a reach from
                // the same shoulder the grip is: the blow landing a
                // fixed distance below the hand is what makes the swing
                // read, not where it lands up the figure.
                let hy = ARM_UP - 0.100 + 0.62 * u;
                let hd = 0.46 - 0.18 * u;
                let head = at(out + 0.030, hy, hd);
                self.limb(t, grip, head, W, ash);
                self.limb(
                    t,
                    at(out + 0.030, hy + 0.035, hd - 0.05),
                    at(out + 0.030, hy - 0.035, hd + 0.05),
                    W * 2.2,
                    iron,
                );
            }
            Kit::Broom => {
                // Head on the ground and raking across in front, which
                // at this size is the whole animation: the shaft is a
                // line that changes angle once a second.
                let u = f.work.sin();
                let head = at(out - 0.100 + 0.34 * u, 0.01, 0.56);
                self.limb(t, grip, head, W, ash);
                self.limb(
                    t,
                    at(out - 0.200 + 0.34 * u, 0.02, 0.52),
                    at(out + 0.000 + 0.34 * u, 0.02, 0.60),
                    W * 1.8,
                    lit([0.58, 0.48, 0.26]),
                );
            }
            Kit::Rod => {
                // Out over the water and springy with it. No line: a
                // line is a quarter-pixel thing that would be drawn as
                // a whole one, and a whole pixel of monofilament at
                // this range is a wire.
                let u = (f.work * 0.6).sin();
                self.limb(
                    t,
                    grip,
                    at(out + 0.060, 1.02 + 0.06 * u, 1.10),
                    W,
                    ash,
                );
            }
            Kit::Load => {
                // A crate held against the chest, as a block rather
                // than a shaft: this one is big enough to be a box.
                // Centred across, because it is carried in both arms.
                self.blk(
                    t,
                    at(0.0, ARM_UP, 0.26),
                    [ax(0.16), up(0.13), ax(0.11)],
                    f.face,
                    [0.40, 0.30, 0.19],
                );
            }
            Kit::Wares => {
                // A flat parcel over the counter. Short and wide, so
                // it reads as something handed across rather than as
                // a second head. Taken straight off the grip and set a
                // little further out, so the parcel reaches over the
                // counter with the hand instead of on its own timing.
                self.blk(
                    t,
                    at(ha, hu, hd + 0.12),
                    [ax(0.13), up(0.05), ax(0.09)],
                    f.face,
                    [0.62, 0.56, 0.40],
                );
            }
            Kit::Ladle => {
                // Short, worked close in front of the body, and
                // circling rather than swinging: stirring and chopping
                // are the same two pixels at this size, so the motion
                // is the only thing telling them apart from a man
                // standing still.
                let (c, sn) = (f.work.cos(), f.work.sin());
                self.limb(
                    t,
                    grip,
                    at(out + 0.020 + 0.10 * c, ARM_UP - 0.260 + 0.07 * sn, 0.44),
                    W,
                    ash,
                );
            }
        }
    }

    /// A thin straight member between two model points, thickened in
    /// *screen* space so it survives at any angle.
    ///
    /// A spear shaft is three centimetres across and a person is four
    /// rendered pixels wide, so at its true thickness the shaft is a
    /// quarter of a pixel: it covers a pixel centre for some camera
    /// positions and not others, and winks on and off as the camera
    /// slides. `w` is a half-width in rendered pixels and a half is
    /// the floor, which is the same rule the fishing line is built to
    /// and the same one the villagers' arms had to be fixed to.
    fn limb(&self, t: &mut Mesh, a: [f32; 3], b: [f32; 3], w: f32, col: [f32; 3]) {
        let (ax, ay, az) = self.p(a[0], a[1], a[2]);
        let (bx, by, bz) = self.p(b[0], b[1], b[2]);
        let (ex, ey) = (bx - ax, by - ay);
        let l = (ex * ex + ey * ey).sqrt().max(1e-4);
        let w = w.max(0.5);
        let (nx, ny) = (-ey / l * w, ex / l * w);
        t.quad(
            [
                (ax + nx, ay + ny, az),
                (bx + nx, by + ny, bz),
                (bx - nx, by - ny, bz),
                (ax - nx, ay - ny, az),
            ],
            col,
        );
    }

    /// A billboarded blob of light: a flame, an ember, a lantern.
    ///
    /// Not a disc. `disc` lies flat, and a flat disc seen at the
    /// camera's pitch keeps barely half its height, so a lantern flame
    /// a pixel across came out at half a pixel and was dropped
    /// entirely: the lamps in the home village lit nothing at dusk and
    /// read as fence posts. Billboarded, and floored at a whole pixel,
    /// it is always at least one lit pixel however small the source.
    #[allow(clippy::too_many_arguments)]
    fn glow(&self, t: &mut Mesh, x: f32, y: f32, z: f32, rad: f32, col: [f32; 3], alpha: f32) {
        let r = rad.max(PX);
        // `WRIGHT` is the camera's right in *world* plan and `p` turns
        // whatever it is handed, so the billboard axis is turned back
        // first. Without this a glow on a turned site is a quad lying
        // at some angle to the screen rather than flat against it.
        let (fx, fz) = self.turn;
        let (bx, bz) = (
            WRIGHT.x * fz - WRIGHT.z * fx,
            WRIGHT.x * fx + WRIGHT.z * fz,
        );
        t.quad_blend(
            [
                self.p(x - bx * r, y + r, z - bz * r),
                self.p(x + bx * r, y + r, z + bz * r),
                self.p(x + bx * r, y - r, z + bz * r),
                self.p(x - bx * r, y - r, z - bz * r),
            ],
            col,
            alpha,
        );
    }

    /// Dispatch to the model a fitting tile asks for.
    fn fit(&self, t: &mut Mesh, sh: &mut Mesh, f: Fitting) {
        match f {
            Fitting::Well => self.well(t, sh),
            Fitting::Forge => self.firelit().forge(t, sh),
            Fitting::Smelter => self.firelit().smelter(t, sh),
            Fitting::Pot => self.firelit().cook_pot(t, sh),
            Fitting::Bait => self.bait_bench(t, sh),
            Fitting::Lamp => self.lamp(t, sh),
            Fitting::Seat => self.seat(t, sh),
            // The one fitting that has a front. Which way the square
            // is comes from `world`, because the stalls' rows are
            // written there and the renderer has no business guessing
            // at them: see `stall_facing`.
            Fitting::Stall => {
                let (fx, fz) = crate::world::stall_facing(self.wx, self.wy);
                self.facing(fx as f32, fz as f32).stall(t, sh)
            }
            Fitting::Grave => self.grave(t, sh),
            Fitting::Chest => self.chest(t, sh),
            Fitting::Curio => self.curio(t, sh),
        }
    }

    /// The village well: a stone ring, a frame over it, a bucket on a
    /// rope.
    ///
    /// The ring is a drum of ten faces rather than a box, because the
    /// well is the one fitting that stands in the middle of a square
    /// with nothing to line up against, and a square one reads as a
    /// crate from every angle the camera can take.
    fn well(&self, t: &mut Mesh, sh: &mut Mesh) {
        // Cool grey, and darker than it looks right in isolation. A
        // well stands in the middle of a paved square, the paving is
        // pale warm stone, and a ring the colour of real masonry
        // disappeared into it at midday: the contrast has to come from
        // hue as well as value or the whole thing is a smudge.
        let stone = jit([0.40, 0.40, 0.43], self.wx, self.wy, 0xF101, 0.07);
        let rim = 0.38;
        let top = 0.44 + 0.06 * self.r(0x01);
        // Ring wall. Two courses, each its own shade, so the masonry
        // reads as courses and not as a painted cylinder.
        for c in 0..2 {
            let y0 = top * c as f32 * 0.5;
            let y1 = top * (c as f32 + 1.0) * 0.5;
            for k in 0..10 {
                let a0 = TAU * k as f32 / 10.0;
                let a1 = TAU * (k + 1) as f32 / 10.0;
                let col = jit(stone, self.wx * 7 + k, self.wy * 7 + c, 0xF102, 0.13);
                self.face(
                    t,
                    [
                        [a0.cos() * rim, y1, a0.sin() * rim],
                        [a1.cos() * rim, y1, a1.sin() * rim],
                        [a1.cos() * rim, y0, a1.sin() * rim],
                        [a0.cos() * rim, y0, a0.sin() * rim],
                    ],
                    V3::new((a0 + a1).cos() * 0.5, 0.2, (a0 + a1).sin() * 0.5).norm(),
                    col,
                    true,
                );
            }
        }
        // Coping, then the shaft: a dark disc inset inside it, with a
        // glint of water at the bottom. The inset is what tells the eye
        // the ring is hollow.
        self.disc(t, 0.0, top, 0.0, rim, 10, [stone[0] * 1.12, stone[1] * 1.1, stone[2] * 1.08], 1.0);
        self.disc(t, 0.0, top - 0.02, 0.0, rim * 0.72, 9, [0.05, 0.05, 0.06], 1.0);
        self.disc(t, 0.0, top - 0.10, 0.0, rim * 0.52, 8, [0.12, 0.20, 0.24], 0.85);
        // Frame: two posts and a ridge, with a windlass slung under it.
        let post = 0.075;
        let head = top + 0.62;
        let timber = [0.34, 0.25, 0.17];
        for s in [-1.0f32, 1.0] {
            self.bx(
                t,
                [s * rim - post, 0.0, -post],
                [s * rim + post, head, post],
                [timber[0] * (1.0 + s * 0.06), timber[1], timber[2]],
            );
        }
        self.pole(
            t,
            [-rim - post, head, 0.0],
            [rim + post, head, 0.0],
            0.070,
            0.070,
            [timber[0] * 1.15, timber[1] * 1.1, timber[2] * 1.05],
        );
        // A little pitched roof over the lot, in the village's own roof
        // colour. This is the shape that actually says "well" from
        // across a square: the ring is ten pixels across and reads as a
        // kerb, while a gable on posts reads at any distance and ties
        // the fitting to the houses around it.
        let shingle = jit([0.44, 0.24, 0.19], self.wx, self.wy, 0xF103, 0.07);
        let (ridge, eave) = (head + 0.30, head + 0.04);
        let (rx, rz) = (rim + 0.20, rim + 0.08);
        for s in [-1.0f32, 1.0] {
            self.face(
                t,
                [
                    [-rx, ridge, 0.0],
                    [rx, ridge, 0.0],
                    [rx, eave, s * rz],
                    [-rx, eave, s * rz],
                ],
                V3::new(0.0, 0.72, s * 0.70).norm(),
                if s > 0.0 { shingle } else { [shingle[0] * 0.82, shingle[1] * 0.80, shingle[2] * 0.82] },
                false,
            );
        }
        // Gable ends, or the roof is a pair of flaps with daylight
        // between them from the one angle the camera looks along.
        for s in [-1.0f32, 1.0] {
            self.face(
                t,
                [
                    [s * rx, ridge, 0.0],
                    [s * rx, eave, -rz],
                    [s * rx, eave, rz],
                    [s * rx, ridge, 0.0],
                ],
                V3::new(s, 0.0, 0.0),
                [shingle[0] * 0.70, shingle[1] * 0.66, shingle[2] * 0.68],
                true,
            );
        }
        // Windlass drum and its crank handle, offset east so the handle
        // is not hidden behind the post it turns in.
        self.pole(t, [-rim, head - 0.14, 0.0], [rim, head - 0.14, 0.0], 0.065, 0.065, timber);
        self.pole(
            t,
            [rim + 0.02, head - 0.14, 0.0],
            [rim + 0.13, head - 0.14, 0.08],
            Self::THIN,
            Self::THIN,
            [0.30, 0.29, 0.30],
        );
        // Bucket on its rope, hanging a little differently per well so
        // a town's two wells are not one model stamped twice.
        let drop = 0.18 + 0.12 * self.r(0x02);
        let by = head - 0.14 - drop;
        self.pole(
            t,
            [0.0, head - 0.16, 0.0],
            [0.0, by, 0.0],
            Self::THIN,
            Self::THIN,
            [0.42, 0.37, 0.28],
        );
        for k in 0..8 {
            let a0 = TAU * k as f32 / 8.0;
            let a1 = TAU * (k + 1) as f32 / 8.0;
            let br = 0.105;
            self.face(
                t,
                [
                    [a0.cos() * br, by, a0.sin() * br],
                    [a1.cos() * br, by, a1.sin() * br],
                    [a1.cos() * br * 0.82, by - 0.16, a1.sin() * br * 0.82],
                    [a0.cos() * br * 0.82, by - 0.16, a0.sin() * br * 0.82],
                ],
                V3::new((a0 + a1).cos() * 0.5, 0.1, (a0 + a1).sin() * 0.5).norm(),
                if k % 2 == 0 { [0.36, 0.27, 0.19] } else { [0.31, 0.23, 0.16] },
                true,
            );
        }
        self.slab_shadow(sh, -rim, -rim, rim, rim, top);
    }

    /// The blacksmith's forge: hearth, chimney, anvil, hammer, quench
    /// barrel.
    ///
    /// Laid out facing south, which is the way the player comes in,
    /// with the heavy masonry at the back and the working floor in
    /// front of it. The generator puts the smelter north of the smith
    /// and the forge south, so the two of them read as one yard with
    /// the man in the middle of it; this one is the near half and gets
    /// the small, legible tools.
    fn forge(&self, t: &mut Mesh, sh: &mut Mesh) {
        // Fired brick, warm. Value alone cannot carry this model: the
        // forge stands on pale paving in a yard that is in the
        // smithy's shadow for most of the day, so grey masonry
        // vanishes into the paving at noon and into the shadow in the
        // morning. Hue is the only channel left, and a hearth that has
        // been hot for years is a defensible place to spend it.
        let brick = jit([0.50, 0.36, 0.26], self.wx, self.wy, 0xF201, 0.07);
        // Soot, for the hood and the ironwork: the dark against the
        // brick is what makes the shape legible rather than a lump.
        let soot = [0.22, 0.19, 0.18];
        let iron = [0.26, 0.26, 0.30];
        // Firelight on the ground. A forge is a light source and the
        // yard it stands in is often in the shade of the smithy, so
        // without this the whole model sits in a grey patch with one
        // orange pixel in the middle of it. Blended, so it survives
        // both the shade and the night.
        let beat = 0.78 + 0.22 * (self.wave * 1.6 + self.r(0x10) * TAU).sin();
        self.disc(t, 0.0, 0.012, 0.06, 0.78, 10, [1.0, 0.52, 0.16], 0.16 * beat);
        self.disc(t, 0.0, 0.016, 0.0, 0.42, 9, [1.0, 0.62, 0.22], 0.20 * beat);
        // Hearth: a block across the back of the plot with a fire box
        // open to the south, which is the way the player comes in.
        let hy = 0.50;
        self.bx(t, [-0.44, 0.0, -0.46], [0.44, hy, -0.02], brick);
        // A dark course where the fire box is, and a pale coping over
        // the top of it. Three values stacked in eight pixels is what
        // tells the eye this is masonry with a fire in it.
        self.bx(
            t,
            [-0.30, hy * 0.42, 0.0],
            [0.30, hy * 0.86, -0.04],
            [soot[0] * 1.2, soot[1] * 1.1, soot[2] * 1.05],
        );
        self.bx(
            t,
            [-0.46, hy, -0.48],
            [0.46, hy + 0.12, 0.0],
            [brick[0] * 1.30, brick[1] * 1.34, brick[2] * 1.40],
        );
        // The coal bed. Three discs: a dull outer bed, a bright core,
        // and a few embers that breathe out of step with each other so
        // the fire is alive without anything actually moving.
        self.disc(t, 0.0, hy + 0.07, -0.24, 0.30, 9, [0.92, 0.30, 0.07], 0.95);
        self.disc(t, 0.0, hy + 0.08, -0.24, 0.19, 8, [1.0, 0.74, 0.28], 0.60 + 0.35 * beat);
        for k in 0..4 {
            let a = TAU * (self.r(0x12 ^ k) + k as f32 * 0.25);
            self.glow(
                t,
                a.cos() * 0.17,
                hy + 0.11,
                -0.24 + a.sin() * 0.12,
                0.05,
                [1.0, 0.93, 0.66],
                0.45 + 0.45 * ((self.wave * 1.7 + k as f32 * 2.1).sin() * 0.5 + 0.5),
            );
        }
        // Standing flame over the bed, which is what carries the forge
        // after dark: the bed itself lies flat and all but disappears
        // at this pitch once the sun is off it.
        self.glow(t, 0.0, hy + 0.16, -0.24, 0.17, [1.0, 0.63, 0.20], 0.55 * beat);
        // Hood and chimney. Tall and narrow: this is the part that has
        // to be legible from the far side of the square, where the
        // whole forge is a dozen pixels and only the silhouette reads.
        self.bx(t, [-0.30, hy + 0.30, -0.46], [0.30, hy + 0.50, -0.16], soot);
        for s in [-1.0f32, 1.0] {
            self.bx(
                t,
                [s * 0.26 - 0.05, hy + 0.06, -0.44],
                [s * 0.26 + 0.05, hy + 0.32, -0.34],
                iron,
            );
        }
        self.bx(
            t,
            [-0.17, hy + 0.48, -0.42],
            [0.17, hy + 1.08, -0.18],
            [brick[0] * 0.78, brick[1] * 0.72, brick[2] * 0.70],
        );
        self.bx(
            t,
            [-0.21, hy + 1.08, -0.45],
            [0.21, hy + 1.20, -0.15],
            [brick[0] * 1.25, brick[1] * 1.28, brick[2] * 1.32],
        );
        self.plume(t, 0.0, hy + 1.20, -0.30, 5, 1.2, [0.40, 0.38, 0.38], 0.38, 0x13);
        // Anvil on its stump, south-east, out in the open where the
        // light falls on it and clear of the hearth's mass.
        let (ax, az) = (0.30, 0.30);
        self.bx(
            t,
            [ax - 0.14, 0.0, az - 0.14],
            [ax + 0.14, 0.22, az + 0.14],
            [0.33, 0.24, 0.16],
        );
        self.bx(t, [ax - 0.16, 0.22, az - 0.10], [ax + 0.13, 0.29, az + 0.10], iron);
        self.bx(t, [ax - 0.08, 0.29, az - 0.055], [ax + 0.06, 0.35, az + 0.055], iron);
        self.bx(
            t,
            [ax - 0.19, 0.35, az - 0.11],
            [ax + 0.17, 0.42, az + 0.11],
            [iron[0] * 1.9, iron[1] * 1.9, iron[2] * 1.9],
        );
        // The horn, tapering west off the face. A real one is a cone;
        // at this size it is two pixels, so it is a stub that keeps the
        // silhouette asymmetric, which is the part the eye reads.
        self.pole(
            t,
            [ax - 0.19, 0.385, az],
            [ax - 0.34, 0.385, az],
            0.05,
            Self::THIN,
            [iron[0] * 1.7, iron[1] * 1.7, iron[2] * 1.7],
        );
        // Hammer, left lying across the anvil face, head hanging over
        // the near edge so it is not lost against the iron under it.
        self.pole(
            t,
            [ax - 0.08, 0.44, az - 0.02],
            [ax + 0.20, 0.46, az + 0.14],
            Self::THIN,
            Self::THIN,
            [0.52, 0.37, 0.22],
        );
        self.bx(
            t,
            [ax - 0.19, 0.42, az - 0.09],
            [ax - 0.07, 0.50, az + 0.01],
            [0.42, 0.42, 0.47],
        );
        // Quench barrel, south-west, with water standing in it.
        let (bx0, bz0) = (-0.33, 0.30);
        for k in 0..8 {
            let a0 = TAU * k as f32 / 8.0;
            let a1 = TAU * (k + 1) as f32 / 8.0;
            // Staves bulge at the waist, which is the whole reason a
            // barrel is not a drum.
            let w = |y: f32| 0.16 * (1.0 + 0.16 * (y * 10.0).sin());
            let q = |a: f32, y: f32| [bx0 + a.cos() * w(y), y, bz0 + a.sin() * w(y)];
            self.face(
                t,
                [q(a0, 0.34), q(a1, 0.34), q(a1, 0.0), q(a0, 0.0)],
                V3::new((a0 + a1).cos() * 0.5, 0.12, (a0 + a1).sin() * 0.5).norm(),
                if k % 2 == 0 { [0.40, 0.28, 0.17] } else { [0.33, 0.23, 0.14] },
                true,
            );
        }
        self.disc(t, bx0, 0.35, bz0, 0.16, 8, [0.09, 0.14, 0.18], 1.0);
        self.disc(t, bx0, 0.355, bz0, 0.11, 7, [0.30, 0.46, 0.52], 0.6);
        // Shadows, one per mass. Throwing the chimney's full height
        // over the hearth's whole plan is what put a tile-wide black
        // slab on the street beside it.
        self.slab_shadow(sh, -0.44, -0.46, 0.44, -0.02, hy + 0.06);
        self.slab_shadow(sh, -0.21, -0.45, 0.21, -0.15, hy + 1.16);
        self.lozenge(sh, ax, az, 0.22, 0.42, 0.20, 0.8);
        self.lozenge(sh, bx0, bz0, 0.19, 0.34, 0.17, 0.8);
    }

    /// The blacksmith's smelter: a stone shaft furnace with a tapping
    /// arch, a slag heap and a charcoal pile.
    ///
    /// Taller and blinder than the forge, and that is the point: these
    /// two stand three cells apart on the same street and have to be
    /// told apart at a glance. A smelter is a chimney you feed; a forge
    /// is a bench you work at.
    fn smelter(&self, t: &mut Mesh, sh: &mut Mesh) {
        let stone = jit([0.46, 0.42, 0.38], self.wx, self.wy, 0xF301, 0.06);
        let h = 1.05 + 0.15 * self.r(0x21);
        // Tapered shaft, built as four courses that step inward, so the
        // thing has a batter instead of being a post.
        const NC: usize = 4;
        for k in 0..NC {
            let f0 = k as f32 / NC as f32;
            let f1 = (k + 1) as f32 / NC as f32;
            let r0 = 0.34 - 0.10 * f0;
            let r1 = 0.34 - 0.10 * f1;
            let c = jit(stone, self.wx + k as i32, self.wy, 0xF302, 0.10);
            for j in 0..8 {
                let a0 = TAU * j as f32 / 8.0;
                let a1 = TAU * (j + 1) as f32 / 8.0;
                self.face(
                    t,
                    [
                        [a0.cos() * r1, h * f1, a0.sin() * r1],
                        [a1.cos() * r1, h * f1, a1.sin() * r1],
                        [a1.cos() * r0, h * f0, a1.sin() * r0],
                        [a0.cos() * r0, h * f0, a0.sin() * r0],
                    ],
                    V3::new((a0 + a1).cos() * 0.5, 0.25, (a0 + a1).sin() * 0.5).norm(),
                    c,
                    true,
                );
            }
        }
        self.disc(t, 0.0, h, 0.0, 0.24, 8, [stone[0] * 0.9, stone[1] * 0.88, stone[2] * 0.86], 1.0);
        self.disc(t, 0.0, h + 0.005, 0.0, 0.15, 7, [0.06, 0.05, 0.05], 1.0);
        // Tap arch on the south face, with the melt showing through it.
        self.bx(t, [-0.14, 0.0, 0.22], [0.14, 0.26, 0.36], [0.07, 0.06, 0.06]);
        let beat = 0.5 + 0.5 * (self.wave * 0.7 + self.r(0x22) * TAU).sin();
        self.glow(t, 0.0, 0.10, 0.35, 0.13, [0.95, 0.35, 0.09], 0.60 + 0.35 * beat);
        self.plume(t, 0.0, h + 0.08, 0.0, 5, 1.4, [0.50, 0.47, 0.46], 0.42, 0x23);
        // Charcoal heaped against the east side and a slag run west, so
        // the furnace looks worked rather than placed.
        for k in 0..3 {
            let a = 0.35 + 0.55 * k as f32;
            self.stone(
                t,
                0.40 + 0.10 * self.r(0x24 ^ k),
                -0.30 + a * 0.30,
                0.11 + 0.05 * self.r(0x25 ^ k),
                0.55,
                0.8,
                [0.13, 0.12, 0.12],
                0x5C01 ^ k,
            );
        }
        self.disc(t, -0.36, 0.012, 0.20, 0.17, 7, [0.22, 0.17, 0.15], 1.0);
        self.slab_shadow(sh, -0.30, -0.30, 0.30, 0.30, h);
    }

    /// The chef's pot: a cauldron on a tripod over a fire.
    fn cook_pot(&self, t: &mut Mesh, sh: &mut Mesh) {
        let iron = [0.17, 0.16, 0.17];
        let y = 0.34;
        // Fire first, so the legs stand in front of it.
        for k in 0..5 {
            let a = TAU * k as f32 / 5.0 + self.r(0x31) * TAU;
            self.pole(
                t,
                [a.cos() * 0.20, 0.0, a.sin() * 0.20],
                [-a.cos() * 0.16, 0.05, -a.sin() * 0.16],
                0.048,
                Self::THIN,
                [0.26, 0.19, 0.13],
            );
        }
        let lick = 0.5 + 0.5 * (self.wave * 1.3 + self.r(0x32) * TAU).sin();
        self.disc(t, 0.0, 0.07, 0.0, 0.17, 8, [0.95, 0.40, 0.10], 0.85);
        self.glow(t, 0.0, 0.12, 0.0, 0.14, [1.0, 0.60, 0.18], 0.55 + 0.3 * lick);
        self.glow(t, 0.0, 0.10, 0.0, 0.07, [1.0, 0.86, 0.40], 0.6 + 0.35 * lick);
        // Tripod, splayed so it brackets the pot rather than vanishing
        // behind it.
        for k in 0..3 {
            let a = TAU * k as f32 / 3.0 + 0.5;
            self.pole(
                t,
                [a.cos() * 0.30, 0.0, a.sin() * 0.30],
                [0.0, y + 0.30, 0.0],
                0.048,
                Self::THIN,
                [0.28, 0.27, 0.29],
            );
        }
        // Cauldron: a belly of eight faces, wider at the waist.
        for k in 0..8 {
            let a0 = TAU * k as f32 / 8.0;
            let a1 = TAU * (k + 1) as f32 / 8.0;
            let w = |f: f32| 0.14 + 0.09 * (f * std::f32::consts::PI).sin();
            for s in 0..3 {
                let (f0, f1) = (s as f32 / 3.0, (s + 1) as f32 / 3.0);
                self.face(
                    t,
                    [
                        [a0.cos() * w(f1), y - 0.20 + 0.26 * f1, a0.sin() * w(f1)],
                        [a1.cos() * w(f1), y - 0.20 + 0.26 * f1, a1.sin() * w(f1)],
                        [a1.cos() * w(f0), y - 0.20 + 0.26 * f0, a1.sin() * w(f0)],
                        [a0.cos() * w(f0), y - 0.20 + 0.26 * f0, a0.sin() * w(f0)],
                    ],
                    V3::new((a0 + a1).cos() * 0.5, 0.2, (a0 + a1).sin() * 0.5).norm(),
                    if k % 2 == 0 { iron } else { [iron[0] * 1.2, iron[1] * 1.2, iron[2] * 1.2] },
                    true,
                );
            }
        }
        self.disc(t, 0.0, y + 0.06, 0.0, 0.215, 8, [0.24, 0.23, 0.24], 1.0);
        self.disc(t, 0.0, y + 0.07, 0.0, 0.17, 8, [0.42, 0.33, 0.18], 1.0);
        self.plume(t, 0.0, y + 0.12, 0.0, 4, 0.9, [0.80, 0.78, 0.74], 0.34, 0x33);
        self.lozenge(sh, 0.0, 0.0, 0.26, 0.5, 0.22, 0.8);
    }

    /// The old angler's bait bench: a plank table with the makings of a
    /// lure laid out on it.
    fn bait_bench(&self, t: &mut Mesh, sh: &mut Mesh) {
        let wood = jit([0.44, 0.33, 0.21], self.wx, self.wy, 0xF401, 0.08);
        let y = 0.34;
        for (lx, lz) in [(-0.30, -0.16), (0.30, -0.16), (-0.30, 0.16), (0.30, 0.16)] {
            self.bx(t, [lx - 0.045, 0.0, lz - 0.045], [lx + 0.045, y, lz + 0.045], [wood[0] * 0.8, wood[1] * 0.8, wood[2] * 0.8]);
        }
        // Top, built as four boards so the grain runs and the table is
        // not one flat lid.
        for k in 0..4 {
            let z0 = -0.24 + 0.12 * k as f32;
            self.bx(
                t,
                [-0.38, y, z0],
                [0.38, y + 0.12, z0 + 0.105],
                jit(wood, self.wx * 5 + k, self.wy, 0xF402, 0.12),
            );
        }
        // What is on it: a tub of worms, a bowl, and a couple of rods
        // stood against the end. Small and dark, but they are the
        // difference between a bench and a crate.
        self.bx(t, [-0.26, y + 0.055, -0.14], [-0.10, y + 0.17, 0.02], [0.30, 0.25, 0.17]);
        self.disc(t, -0.18, y + 0.175, -0.06, 0.07, 7, [0.33, 0.23, 0.14], 1.0);
        self.disc(t, 0.12, y + 0.06, 0.02, 0.10, 8, [0.52, 0.50, 0.46], 1.0);
        self.disc(t, 0.12, y + 0.07, 0.02, 0.07, 7, [0.36, 0.42, 0.30], 1.0);
        for k in 0..2 {
            let x = 0.28 + 0.07 * k as f32;
            self.pole(
                t,
                [x, 0.0, 0.22],
                [x - 0.08, y + 0.55, -0.02],
                Self::THIN,
                Self::THIN,
                [0.40, 0.29, 0.18],
            );
        }
        self.slab_shadow(sh, -0.38, -0.24, 0.38, 0.24, y + 0.06);
    }

    /// A street lamp: post, bracket, lantern. The one fitting whose
    /// whole job is to be seen after dark, so the flame is blended and
    /// keeps its brightness when the sun has gone.
    fn lamp(&self, t: &mut Mesh, sh: &mut Mesh) {
        let iron = [0.19, 0.19, 0.21];
        let h = 1.35;
        self.disc(t, 0.0, 0.03, 0.0, 0.14, 8, [0.33, 0.32, 0.31], 1.0);
        self.pole(t, [0.0, 0.0, 0.0], [0.0, h, 0.0], 0.055, 0.040, iron);
        // Lantern, hung on the south side where the camera sees it.
        let (lz, ly) = (0.10, h - 0.10);
        self.pole(t, [0.0, h - 0.02, 0.0], [0.0, h - 0.02, lz], Self::THIN, Self::THIN, iron);
        self.bx(t, [-0.085, ly - 0.17, lz - 0.085], [0.085, ly, lz + 0.085], iron);
        // The light itself. Two blended discs, the inner one pulsing a
        // little: a flame that holds perfectly still reads as a decal.
        let flick = 0.82 + 0.18 * (self.wave * 1.1 + self.r(0x41) * TAU).sin();
        // Hung just proud of the lantern's south face, not inside it:
        // a flame modelled at the middle of the box is behind the
        // box's own front panel and the depth test throws it away.
        let gz = lz + 0.10;
        self.glow(t, 0.0, ly - 0.085, gz, 0.085, [1.0, 0.88, 0.56], 1.0);
        self.glow(t, 0.0, ly - 0.085, gz, 0.19, [1.0, 0.74, 0.32], 0.30 * flick);
        self.glow(t, 0.0, ly - 0.085, gz, 0.38, [1.0, 0.66, 0.26], 0.11 * flick);
        self.bx(
            t,
            [-0.10, ly, lz - 0.10],
            [0.10, ly + 0.12, lz + 0.10],
            [iron[0] * 1.4, iron[1] * 1.4, iron[2] * 1.4],
        );
        self.lozenge(sh, 0.0, 0.0, 0.10, h, 0.08, 0.7);
    }

    /// A bench in the square.
    ///
    /// It used to be drawn as a piece of jetty, because the generator
    /// spells a bench with the same deck logic a pier uses and the
    /// renderer took it literally: four benches sat in the middle of
    /// the home village as sunken plank platforms on pilings, standing
    /// in no water at all.
    fn seat(&self, t: &mut Mesh, sh: &mut Mesh) {
        let wood = jit([0.42, 0.31, 0.20], self.wx, self.wy, 0xF501, 0.09);
        let y = 0.26;
        for s in [-1.0f32, 1.0] {
            self.bx(
                t,
                [s * 0.30 - 0.05, 0.0, -0.14],
                [s * 0.30 + 0.05, y, 0.14],
                [wood[0] * 0.78, wood[1] * 0.78, wood[2] * 0.80],
            );
        }
        for k in 0..2 {
            let z0 = -0.15 + 0.16 * k as f32;
            self.bx(
                t,
                [-0.42, y, z0],
                [0.42, y + 0.12, z0 + 0.14],
                jit(wood, self.wx * 3 + k, self.wy, 0xF502, 0.10),
            );
        }
        // Backrest, raked back a little. Flat upright boards read as a
        // wall at this size; the rake is what says "seat".
        self.bx(
            t,
            [-0.42, y + 0.12, -0.19],
            [0.42, y + 0.34, -0.07],
            [wood[0] * 0.9, wood[1] * 0.88, wood[2] * 0.88],
        );
        self.slab_shadow(sh, -0.42, -0.18, 0.42, 0.16, y + 0.05);
    }

    /// A market stall: four posts, a striped awning over them, a
    /// trestle counter under it with goods on it and crates stacked at
    /// one end.
    ///
    /// The awning is the whole model. A trestle on its own is a bench
    /// with crates next to it, and at one cell across that reads as
    /// clutter; the sheet of colour standing a world unit and a half up
    /// is what makes a row of these say market from the far side of the
    /// square. The stripe colour is rolled per cell, because a row of
    /// identical awnings reads as one long tent.
    fn stall(&self, t: &mut Mesh, sh: &mut Mesh) {
        let wood = jit([0.42, 0.30, 0.19], self.wx, self.wy, 0xF701, 0.08);
        let post = [wood[0] * 0.74, wood[1] * 0.72, wood[2] * 0.72];
        // Awning eave height. Tall enough that the cloth clears a
        // person's head, low enough that the roof of the hall behind it
        // is not blocked out.
        let eave = 1.02;
        let ridge = eave + 0.26;
        // Square timber, as boxes rather than round limbs: a market
        // post is sawn, and three quads apiece instead of ten matters
        // when twenty-eight of these stand in one frame.
        for (lx, lz) in [(-0.40, -0.26), (0.40, -0.26), (-0.40, 0.26), (0.40, 0.26)] {
            let r = Self::WIDE * 1.2;
            self.bx(t, [lx - r, 0.0, lz - r], [lx + r, eave, lz + r], post);
        }
        // The cloth. Two slopes off a ridge running east-west, drawn as
        // alternating bands so it is striped rather than plain, with
        // every band at least a pixel across on the sloping face.
        let stripe = match (h2(self.wx, self.wy, 0x57A1) >> 7) % 4 {
            0 => [0.62, 0.22, 0.20],
            1 => [0.24, 0.36, 0.52],
            2 => [0.58, 0.46, 0.18],
            _ => [0.26, 0.44, 0.34],
        };
        let pale = [0.80, 0.76, 0.68];
        // Six bands over 0.96 of a unit: 0.16 each, which is a pixel and
        // a sixth across. Fewer, wider bands rather than the dozen a
        // real awning has, for exactly that reason.
        const NB: usize = 6;
        for k in 0..NB {
            let x0 = -0.48 + 0.96 * k as f32 / NB as f32;
            let x1 = -0.48 + 0.96 * (k + 1) as f32 / NB as f32;
            let c = if k % 2 == 0 { stripe } else { pale };
            for s in [-1.0f32, 1.0] {
                // The south slope faces the camera and the north one
                // backs the ridge, so both are drawn: the north one is
                // what stops the ridge opening onto the sky.
                let zo = 0.34 * s;
                t.quad(
                    [
                        self.p(x0, ridge, 0.0),
                        self.p(x1, ridge, 0.0),
                        self.p(x1, eave - 0.06, zo),
                        self.p(x0, eave - 0.06, zo),
                    ],
                    (self.shade)(V3::new(0.0, 0.62, 0.78 * s), c, self.occ),
                );
            }
        }
        // Counter: two boards on trestles, its top low enough to read
        // as a table under the cloth rather than as a second roof.
        let ct = 0.40;
        for k in 0..2 {
            let z0 = -0.18 + 0.18 * k as f32;
            self.bx(
                t,
                [-0.42, ct, z0],
                [0.42, ct + 0.10, z0 + 0.16],
                jit(wood, self.wx * 7 + k, self.wy, 0xF702, 0.11),
            );
        }
        // What is on it, and what is under it. Small, dark and varied:
        // the difference between a counter and a plank.
        self.bx(t, [-0.34, ct + 0.05, -0.14], [-0.14, ct + 0.22, 0.06], [0.33, 0.27, 0.18]);
        self.disc(t, 0.04, ct + 0.11, -0.04, 0.11, 8, [0.50, 0.47, 0.42], 1.0);
        self.disc(t, 0.04, ct + 0.13, -0.04, 0.08, 7, [0.54, 0.36, 0.26], 1.0);
        self.bx(t, [0.18, ct + 0.05, -0.12], [0.36, ct + 0.19, 0.08], [0.46, 0.38, 0.22]);
        // Crates and a barrel at the shaded end, under the counter.
        self.bx(t, [-0.40, 0.0, 0.06], [-0.18, 0.21, 0.26], [0.38, 0.28, 0.17]);
        self.bx(t, [-0.36, 0.21, 0.09], [-0.20, 0.37, 0.24], [0.42, 0.31, 0.19]);
        // A barrel on its side, as three staved bands. Boxes again, for
        // the same reason the posts are.
        for k in 0..3 {
            let yy = 0.04 + 0.11 * k as f32;
            let c = if k == 1 { [0.30, 0.28, 0.26] } else { [0.36, 0.26, 0.17] };
            let r = Self::WIDE * (if k == 1 { 1.1 } else { 1.0 });
            self.bx(t, [0.12, yy - r, 0.14 - r], [0.40, yy + r, 0.14 + r], c);
        }
        self.slab_shadow(sh, -0.48, -0.34, 0.48, 0.34, ridge);
    }

    /// A kerb down one or both edges of a street.
    ///
    /// The one piece of road that is geometry rather than paint. The
    /// paving already differed from the grass in colour and the
    /// complaint was still that none of it read as a road, which is
    /// fair: at this scale a change of colour is a change of ground,
    /// and what says *made road* is an edge with a height to it. A
    /// kerb is also the only part of a street that catches the sun on
    /// one face and shades the other, so it draws a line the eye can
    /// follow for the whole length of a lane.
    ///
    /// Each member spans a little past its own cell at both ends and
    /// butts into its neighbour's, the same trick the wall-walk uses:
    /// a kerb that restarted at every tile boundary would be a dotted
    /// line, which is the artefact this renderer keeps being bitten
    /// by.
    fn kerb(&self, t: &mut Mesh, along_x: bool, lo: bool, hi: bool) {
        // Dressed stone, paler and a touch cooler than the cobble it
        // edges: a kerb is cut and laid, the road surface is not.
        let stone = jit([0.54, 0.52, 0.49], self.wx, self.wy, 0xF901, 0.06);
        // Both floored at a rendered pixel. A world unit is about 7.33
        // of them across the ground plane and 8.6 up, so these come
        // out at about 1.6 across and 1.2 high: any less and the kerb
        // is a scatter of dots along the verge.
        let wide = (0.22f32).max(PX * 2.0);
        let high = (0.14f32).max(PX_WALL);
        for (side, on) in [(-1.0f32, lo), (1.0, hi)] {
            if !on {
                continue;
            }
            let (a, b) = (side * 0.5, side * (0.5 - wide));
            let (x0, z0, x1, z1) = if along_x {
                (-0.52, a.min(b), 0.52, a.max(b))
            } else {
                (a.min(b), -0.52, a.max(b), 0.52)
            };
            // Bedded below the paving rather than stood on it, so a
            // kerb on a street with any fall in it does not end up
            // standing on one leg at the downhill end.
            self.bx(t, [x0, -0.12, z0], [x1, high, z1], stone);
        }
    }

    /// A tombstone in the crypt: a leaning slab over a low mound.
    fn grave(&self, t: &mut Mesh, sh: &mut Mesh) {
        let stone = jit([0.44, 0.44, 0.46], self.wx, self.wy, 0xF601, 0.08);
        let lean = (self.r(0x51) - 0.5) * 0.10;
        let h = 0.42 + 0.18 * self.r(0x52);
        self.bx(
            t,
            [-0.20, 0.0, -0.10],
            [0.20, 0.12, 0.12],
            [stone[0] * 0.8, stone[1] * 0.8, stone[2] * 0.82],
        );
        self.bx(t, [-0.15 + lean, 0.10, -0.07], [0.15 + lean, h, 0.05], stone);
        // Rounded head, as three narrowing courses. A semicircle costs
        // more geometry than the two pixels it would occupy are worth.
        self.bx(t, [-0.12 + lean, h, -0.06], [0.12 + lean, h + 0.12, 0.04], stone);
        self.bx(t, [-0.07 + lean, h + 0.12, -0.05], [0.07 + lean, h + 0.24, 0.03], stone);
        self.slab_shadow(sh, -0.20, -0.10, 0.20, 0.12, h);
    }

    /// A treasure chest on its island: banded box, domed lid, a lock.
    fn chest(&self, t: &mut Mesh, sh: &mut Mesh) {
        let wood = [0.36, 0.24, 0.14];
        let brass = [0.72, 0.56, 0.22];
        self.bx(t, [-0.26, 0.0, -0.17], [0.26, 0.24, 0.17], wood);
        // Lid, two steps of it, which at this size is a dome.
        self.bx(
            t,
            [-0.27, 0.24, -0.18],
            [0.27, 0.36, 0.18],
            [wood[0] * 1.15, wood[1] * 1.12, wood[2] * 1.1],
        );
        self.bx(
            t,
            [-0.21, 0.36, -0.13],
            [0.21, 0.46, 0.13],
            [wood[0] * 1.25, wood[1] * 1.2, wood[2] * 1.15],
        );
        // Bands and lock. Proud of the box by a pixel so they are not
        // z-fighting with the face they are strapped to.
        for s in [-1.0f32, 1.0] {
            self.bx(t, [s * 0.17 - 0.07, 0.0, -0.185], [s * 0.17 + 0.07, 0.40, 0.185], brass);
        }
        self.bx(
            t,
            [-0.07, 0.14, 0.17],
            [0.07, 0.28, 0.21],
            [brass[0] * 1.2, brass[1] * 1.1, brass[2] * 0.9],
        );
        self.slab_shadow(sh, -0.27, -0.18, 0.27, 0.18, 0.35);
    }

    /// An inspectable curio: a thing left in the landscape, on a plinth
    /// of its own stones so it does not read as litter.
    ///
    /// One shape for all of them. What the curio actually *is* lives in
    /// `curio_at` and is told in text when the player looks at it; the
    /// renderer's job is only to make the cell worth walking to.
    fn curio(&self, t: &mut Mesh, sh: &mut Mesh) {
        let stone = jit([0.47, 0.45, 0.42], self.wx, self.wy, 0xF701, 0.10);
        for k in 0..4 {
            let a = TAU * k as f32 / 4.0 + self.r(0x61);
            self.stone(
                t,
                a.cos() * 0.22,
                a.sin() * 0.18,
                0.10 + 0.04 * self.r(0x62 ^ k),
                0.40,
                0.6,
                stone,
                0x5D01 ^ k,
            );
        }
        // The curio itself: a dark upright with a pale cap, turned off
        // the axes by a per-cell angle so a line of them is not a row
        // of identical posts.
        let a = self.r(0x63) * TAU;
        let h = 0.34 + 0.22 * self.r(0x64);
        self.pole(
            t,
            [0.0, 0.10, 0.0],
            [a.cos() * 0.06, h, a.sin() * 0.06],
            0.075,
            Self::THIN,
            [0.28, 0.26, 0.28],
        );
        self.disc(t, a.cos() * 0.06, h + 0.01, a.sin() * 0.06, 0.09, 7, [0.70, 0.68, 0.58], 1.0);
        self.lozenge(sh, 0.0, 0.0, 0.26, 0.3, 0.22, 0.7);
    }

    // ---- discoveries -------------------------------------------------
    //
    // Small things lying on open ground: see `crate::discoveries`. A
    // dozen and a half shapes carry thousands of texts, so each has to
    // say what kind of thing it is at a glance and nothing more. They
    // are a little larger than life, like everything else here, and an
    // untaken one carries a faint glint that twinkles now and then: it
    // should catch the eye of someone looking, not shout at someone
    // who is not.

    /// Dispatch a discovery prop. `spent` ones are drawn without the
    /// glint; the few that are carried off are not drawn at all.
    fn find(&self, t: &mut Mesh, sh: &mut Mesh, prop: crate::discoveries::Prop, spent: bool) {
        use crate::discoveries::Prop as P;
        if spent && !prop.stays() {
            return;
        }
        // A quarter turn per cell so a field of them is not a parade,
        // but never the one that shows the camera a prop's back: the
        // comb, niche or burrow mouth is what says what it is.
        const TURNS: [(f32, f32); 4] = [(0.0, 1.0), (1.0, 0.0), (1.0, 0.0), (-1.0, 0.0)];
        let (fx, fz) = TURNS[(h2(self.wx, self.wy, 0xF1D0) % 4) as usize];
        let s = self.facing(fx, fz);
        let top = match prop {
            P::Log => s.find_log(t, sh),
            P::Cairn => s.find_cairn(t, sh),
            P::Nest => s.find_nest(t, sh),
            P::Bottle => s.find_bottle(t, sh),
            P::Bones => s.find_bones(t, sh),
            P::Crate => s.find_crate(t, sh),
            P::Campfire => s.find_campfire(t, sh, spent),
            P::Mushrooms => s.find_mushrooms(t, sh),
            P::Stone => s.find_stone(t, sh),
            P::Boot => s.find_boot(t, sh),
            P::Sled => s.find_sled(t, sh),
            P::Trap => s.find_trap(t, sh),
            P::Burrow => s.find_burrow(t, sh),
            P::Feather => s.find_feather(t, sh),
            P::Hive => s.find_hive(t, sh, spent),
            P::Wheel => s.find_wheel(t, sh),
            P::Shrine => s.find_shrine(t, sh),
        };
        if !spent {
            let ph = (self.wave * 0.23 + self.r(0xF1D1) * 7.0) % 1.0;
            let spark = if ph < 0.12 { (ph / 0.12 * std::f32::consts::PI).sin() } else { 0.0 };
            let a = (0.16 + 0.62 * spark) * (1.0 - self.occ * 0.3);
            self.glow(t, 0.06, top * FIND_K + 0.12, 0.06, 0.04 + 0.04 * spark, [1.0, 0.95, 0.74], a);
        }
    }

    /// A stone at a height, for anything stacked.
    #[allow(clippy::too_many_arguments)]
    fn stone_at(&self, t: &mut Mesh, x: f32, y: f32, z: f32, rad: f32, tall: f32, sharp: f32, col: [f32; 3], salt: u32) {
        boulder(
            t,
            self.cam,
            self.v(x, y, z),
            rad,
            tall,
            sharp,
            if self.detail { 6 } else { 4 },
            h2(self.wx, self.wy, salt),
            col,
            self.occ,
            self.shade,
        );
    }

    // Model-space helpers at the discoveries' scale. A prop at true size
    // is two pixels across in this projection, so they are all built
    // small and blown up here, in one place.
    fn k_bx(&self, t: &mut Mesh, a: [f32; 3], b: [f32; 3], col: [f32; 3]) {
        self.bx(t, a.map(|v| v * FIND_K), b.map(|v| v * FIND_K), col);
    }

    fn k_pole(&self, t: &mut Mesh, a: [f32; 3], b: [f32; 3], ra: f32, rb: f32, col: [f32; 3]) {
        self.pole(t, a.map(|v| v * FIND_K), b.map(|v| v * FIND_K), ra * FIND_K, rb * FIND_K, col);
    }

    #[allow(clippy::too_many_arguments)]
    fn k_disc(&self, t: &mut Mesh, x: f32, y: f32, z: f32, rad: f32, sides: usize, col: [f32; 3], alpha: f32) {
        let k = FIND_K;
        self.disc(t, x * k, y * k, z * k, rad * k, sides, col, alpha);
    }

    #[allow(clippy::too_many_arguments)]
    fn k_stone_at(&self, t: &mut Mesh, x: f32, y: f32, z: f32, rad: f32, tall: f32, sharp: f32, col: [f32; 3], salt: u32) {
        let k = FIND_K;
        self.stone_at(t, x * k, y * k, z * k, rad * k, tall * k, sharp, col, salt);
    }

    #[allow(clippy::too_many_arguments)]
    fn k_stone(&self, t: &mut Mesh, x: f32, z: f32, rad: f32, tall: f32, sharp: f32, col: [f32; 3], salt: u32) {
        let k = FIND_K;
        self.stone(t, x * k, z * k, rad * k, tall * k, sharp, col, salt);
    }

    #[allow(clippy::too_many_arguments)]
    fn k_lozenge(&self, sh: &mut Mesh, x: f32, z: f32, fr: f32, ty: f32, tr: f32, s: f32) {
        let k = FIND_K;
        self.lozenge(sh, x * k, z * k, fr * k, ty * k, tr * k, s);
    }

    fn k_slab_shadow(&self, sh: &mut Mesh, x0: f32, z0: f32, x1: f32, z1: f32, top: f32) {
        let k = FIND_K;
        self.slab_shadow(sh, x0 * k, z0 * k, x1 * k, z1 * k, top * k);
    }

    #[allow(clippy::too_many_arguments)]
    fn k_glow(&self, t: &mut Mesh, x: f32, y: f32, z: f32, rad: f32, col: [f32; 3], alpha: f32) {
        let k = FIND_K;
        self.glow(t, x * k, y * k, z * k, rad * k, col, alpha);
    }

    fn k_disc_v(&self, t: &mut Mesh, c: [f32; 3], rad: f32, col: [f32; 3]) {
        self.disc_v(t, c.map(|v| v * FIND_K), rad * FIND_K, col);
    }

    #[allow(clippy::too_many_arguments)]
    fn k_plume(&self, t: &mut Mesh, x: f32, y: f32, z: f32, n: u32, rise: f32, col: [f32; 3], a0: f32, salt: u32) {
        let k = FIND_K;
        self.plume(t, x * k, y * k, z * k, n, rise * k, col, a0, salt);
    }

    fn find_log(&self, t: &mut Mesh, sh: &mut Mesh) -> f32 {
        let bark = jit([0.32, 0.24, 0.16], self.wx, self.wy, 0xF101, 0.12);
        let cut = [0.64, 0.52, 0.34];
        let (a, b) = ([-0.36, 0.10, -0.04], [0.34, 0.11, 0.06]);
        self.k_pole(t, a, b, 0.105, 0.095, bark);
        // The cut end and the hollow in it.
        self.k_disc_v(t, [b[0], b[1], b[2] + 0.09], 0.07, cut);
        self.k_disc_v(t, [b[0], b[1], b[2] + 0.095], 0.04, [0.10, 0.08, 0.06]);
        // A stub of branch and a tuft of moss.
        self.k_pole(t, [-0.08, 0.17, 0.0], [-0.02, 0.30, -0.05], 0.03, Self::THIN, bark);
        self.k_disc(t, -0.20, 0.20, 0.01, 0.06, 6, [0.30, 0.42, 0.18], 1.0);
        self.k_lozenge(sh, 0.0, 0.0, 0.34, 0.2, 0.30, 0.6);
        0.22
    }

    fn find_cairn(&self, t: &mut Mesh, sh: &mut Mesh) -> f32 {
        let grey = jit([0.52, 0.51, 0.48], self.wx, self.wy, 0xF102, 0.10);
        let mut y = 0.0;
        let mut rad = 0.17;
        for k in 0..5u32 {
            let tall = rad * 0.95;
            let ox = (self.r(0xF110 + k) - 0.5) * 0.04;
            let oz = (self.r(0xF120 + k) - 0.5) * 0.04;
            let c = jit(grey, self.wx + k as i32, self.wy, 0xF103, 0.12);
            self.k_stone_at(t, ox, y, oz, rad, tall, 0.35, c, 0xF130 + k);
            y += tall * 0.78;
            rad *= 0.76;
        }
        self.k_lozenge(sh, 0.0, 0.0, 0.18, y, 0.06, 0.7);
        y
    }

    fn find_nest(&self, t: &mut Mesh, sh: &mut Mesh) -> f32 {
        // Dark twigs round a darker cup, so the pale eggs are the
        // brightest thing in it: a nest reads by its eggs.
        let straw = jit([0.36, 0.27, 0.16], self.wx, self.wy, 0xF104, 0.12);
        let h = 0.10;
        self.k_stone_at(t, 0.0, -0.01, 0.0, 0.20, h + 0.01, 0.0, [straw[0] * 0.8, straw[1] * 0.8, straw[2] * 0.8], 0xF143);
        self.k_disc(t, 0.0, h + 0.002, 0.0, 0.14, 8, [0.11, 0.08, 0.05], 1.0);
        for k in 0..10 {
            let a0 = TAU * k as f32 / 10.0 + self.r(0xF140) * 0.6;
            let a1 = a0 + 1.0;
            let c = if k % 3 == 0 { [0.58, 0.48, 0.30] } else { jit(straw, k, self.wy, 0xF141, 0.18) };
            self.k_pole(t, [a0.cos() * 0.18, h * (0.6 + 0.4 * (k % 2) as f32), a0.sin() * 0.18], [a1.cos() * 0.20, h, a1.sin() * 0.20], 0.022, 0.014, c);
        }
        // Twig ends sticking out break the round outline.
        for k in 0..3u32 {
            let a = TAU * (k as f32 + self.r(0xF144 + k)) / 3.0;
            self.k_pole(t, [a.cos() * 0.15, h, a.sin() * 0.15], [a.cos() * 0.28, h + 0.03, a.sin() * 0.28], 0.014, Self::THIN, straw);
        }
        let egg = [0.82, 0.90, 0.92];
        let eggs = 2 + (self.r(0xF142) * 2.0) as usize;
        for (k, (x, z)) in [(-0.045f32, 0.01f32), (0.05, -0.025), (0.01, 0.06)].into_iter().enumerate().take(eggs) {
            self.k_stone_at(t, x, h - 0.025, z, 0.052, 0.075, 0.0, egg, 0xF150 + k as u32);
        }
        self.k_lozenge(sh, 0.0, 0.0, 0.22, h, 0.20, 0.5);
        h + 0.04
    }

    fn find_bottle(&self, t: &mut Mesh, sh: &mut Mesh) -> f32 {
        // Pale sea-glass blue or amber: dark green glass vanished into
        // the grass.
        let glass = if self.r(0xF105) < 0.6 { [0.42, 0.70, 0.74] } else { [0.70, 0.44, 0.16] };
        // Lying on its side with the neck propped on a pebble.
        self.k_pole(t, [-0.17, 0.065, -0.02], [0.07, 0.085, 0.03], 0.068, 0.068, glass);
        self.k_pole(t, [0.07, 0.085, 0.03], [0.17, 0.13, 0.05], 0.036, 0.026, glass);
        self.k_pole(t, [0.17, 0.13, 0.05], [0.205, 0.145, 0.057], 0.03, 0.03, [0.52, 0.36, 0.20]);
        // A highlight along the top, and the scroll inside.
        self.k_pole(t, [-0.13, 0.13, -0.01], [0.04, 0.145, 0.025], 0.016, 0.016, [0.94, 0.97, 0.96]);
        self.k_pole(t, [-0.11, 0.07, 0.025], [0.02, 0.08, 0.05], 0.03, 0.03, [0.90, 0.84, 0.66]);
        self.k_stone(t, 0.11, 0.06, 0.04, 0.05, 0.3, [0.52, 0.50, 0.46], 0xF1F0);
        self.k_lozenge(sh, 0.0, 0.0, 0.18, 0.12, 0.12, 0.45);
        0.15
    }

    fn find_bones(&self, t: &mut Mesh, sh: &mut Mesh) -> f32 {
        let bone = jit([0.86, 0.83, 0.74], self.wx, self.wy, 0xF106, 0.06);
        // A skull: a dome with two dark sockets facing the camera.
        self.k_stone_at(t, 0.05, 0.0, 0.06, 0.10, 0.13, 0.1, bone, 0xF160);
        for s in [-1.0f32, 1.0] {
            self.k_disc_v(t, [0.05 + s * 0.035, 0.07, 0.15], 0.022, [0.12, 0.10, 0.09]);
        }
        // Long bones.
        for k in 0..3u32 {
            let a = self.r(0xF161 + k) * TAU;
            let (cx, cz) = (-0.12 + 0.07 * k as f32, -0.10 + 0.05 * (k % 2) as f32);
            self.k_pole(
                t,
                [cx - a.cos() * 0.13, 0.03, cz - a.sin() * 0.13],
                [cx + a.cos() * 0.13, 0.03, cz + a.sin() * 0.13],
                0.022,
                0.018,
                bone,
            );
        }
        if self.r(0xF164) < 0.5 {
            // Horns.
            for s in [-1.0f32, 1.0] {
                self.k_pole(t, [0.05 + s * 0.06, 0.10, 0.04], [0.05 + s * 0.16, 0.19, 0.0], 0.022, Self::THIN, [0.62, 0.58, 0.50]);
            }
        }
        self.k_lozenge(sh, 0.0, 0.0, 0.20, 0.10, 0.12, 0.5);
        0.14
    }

    fn find_crate(&self, t: &mut Mesh, sh: &mut Mesh) -> f32 {
        let wood = jit([0.44, 0.33, 0.20], self.wx, self.wy, 0xF107, 0.12);
        let dark = [wood[0] * 0.6, wood[1] * 0.6, wood[2] * 0.6];
        self.k_bx(t, [-0.17, 0.0, -0.12], [0.17, 0.20, 0.12], wood);
        // Slats.
        for y in [0.065f32, 0.135] {
            self.k_bx(t, [-0.175, y - 0.008, -0.125], [0.175, y + 0.008, 0.125], dark);
        }
        // Lid knocked askew, and its catch.
        self.k_bx(t, [-0.15, 0.20, -0.10], [0.21, 0.235, 0.13], [wood[0] * 1.12, wood[1] * 1.1, wood[2] * 1.05]);
        self.k_bx(t, [0.04, 0.235, -0.06], [0.09, 0.255, 0.0], [0.62, 0.62, 0.60]);
        self.k_slab_shadow(sh, -0.17, -0.12, 0.21, 0.13, 0.25);
        0.26
    }

    fn find_campfire(&self, t: &mut Mesh, sh: &mut Mesh, spent: bool) -> f32 {
        // Pale stones round grey ash, and a teepee of brown sticks
        // charred only at the top: black sticks on black ash were one
        // dark smudge.
        let stone = jit([0.64, 0.62, 0.58], self.wx, self.wy, 0xF108, 0.10);
        self.k_disc(t, 0.0, 0.015, 0.0, 0.18, 9, [0.30, 0.29, 0.28], 1.0);
        self.k_disc(t, 0.0, 0.02, 0.0, 0.09, 7, [0.10, 0.09, 0.08], 1.0);
        for k in 0..8u32 {
            let a = TAU * k as f32 / 8.0;
            self.k_stone(t, a.cos() * 0.20, a.sin() * 0.20, 0.055, 0.07, 0.4, jit(stone, k as i32, self.wy, 0xF173, 0.08), 0xF170 + k);
        }
        let wood = [0.42, 0.28, 0.16];
        let charred = [0.10, 0.08, 0.07];
        for k in 0..4 {
            let a = TAU * k as f32 / 4.0 + self.r(0xF171);
            let foot = [a.cos() * 0.15, 0.02, a.sin() * 0.15];
            let mid = [a.cos() * 0.06, 0.12, a.sin() * 0.06];
            self.k_pole(t, foot, mid, 0.024, 0.02, wood);
            self.k_pole(t, mid, [0.0, 0.17, 0.0], 0.02, 0.014, charred);
        }
        if !spent {
            // Embers and a lick of flame: the one thing here that may
            // light the dark.
            let fl = 0.85 + 0.15 * (self.wave * 2.3 + self.r(0xF174) * 6.0).sin();
            self.k_glow(t, 0.0, 0.05, 0.0, 0.08, [1.0, 0.40, 0.12], 0.80 * (1.0 - self.occ * 0.3));
            self.k_glow(t, 0.0, 0.10, 0.0, 0.04 * fl, [1.0, 0.78, 0.30], 0.90);
            self.k_plume(t, 0.0, 0.18, 0.0, 3, 0.6, [0.62, 0.62, 0.64], 0.22, 0xF172);
        }
        self.k_lozenge(sh, 0.0, 0.0, 0.23, 0.12, 0.12, 0.4);
        0.18
    }

    fn find_mushrooms(&self, t: &mut Mesh, sh: &mut Mesh) -> f32 {
        let cap = match h2(self.wx, self.wy, 0xF109) % 3 {
            0 => [0.80, 0.16, 0.10],
            1 => [0.66, 0.36, 0.14],
            _ => [0.92, 0.86, 0.70],
        };
        // Seven tiny caps were a few stray pixels: six fat ones on pale
        // stems, one of them big, read as mushrooms.
        let n = 6;
        let mut top = 0.0f32;
        for k in 0..n {
            let a = TAU * k as f32 / n as f32 + self.r(0xF180) * 0.5;
            let rr = 0.20 + 0.04 * (self.r(0xF181 + k) - 0.5);
            let (x, z) = (a.cos() * rr, a.sin() * rr);
            let big = k == 0;
            let h = if big { 0.15 } else { 0.08 + 0.05 * self.r(0xF190 + k) };
            let rad = if big { 0.085 } else { 0.06 };
            let y0 = self.g(x * FIND_K, z * FIND_K) / FIND_K;
            self.k_pole(t, [x, y0, z], [x, y0 + h, z], 0.026, 0.022, [0.90, 0.88, 0.80]);
            self.k_stone_at(t, x, y0 + h - 0.015, z, rad, rad * 0.75, 0.0, jit(cap, k as i32, self.wy, 0xF182, 0.10), 0xF1A0 + k);
            top = top.max(y0 + h + rad * 0.6);
        }
        self.k_lozenge(sh, 0.0, 0.0, 0.26, 0.10, 0.24, 0.3);
        top
    }

    fn find_stone(&self, t: &mut Mesh, sh: &mut Mesh) -> f32 {
        let grey = jit([0.50, 0.50, 0.47], self.wx, self.wy, 0xF10A, 0.10);
        let h = 0.42 + 0.12 * self.r(0xF1B0);
        self.k_stone_at(t, 0.0, 0.0, 0.0, 0.13, h, 0.55, grey, 0xF1B1);
        // A carved mark and a crust of lichen.
        self.k_bx(t, [-0.035, h * 0.40, 0.10], [0.035, h * 0.62, 0.115], [0.78, 0.76, 0.66]);
        self.k_disc(t, -0.06, h * 0.75, 0.02, 0.045, 6, [0.60, 0.66, 0.28], 1.0);
        self.k_lozenge(sh, 0.0, 0.0, 0.15, h, 0.08, 0.7);
        h
    }

    fn find_boot(&self, t: &mut Mesh, sh: &mut Mesh) -> f32 {
        let leather = jit([0.34, 0.21, 0.12], self.wx, self.wy, 0xF10B, 0.15);
        self.k_bx(t, [-0.06, 0.0, -0.06], [0.06, 0.24, 0.05], leather);
        self.k_bx(t, [-0.065, 0.0, 0.05], [0.065, 0.08, 0.17], leather);
        self.k_bx(t, [-0.07, 0.0, -0.07], [0.07, 0.025, 0.18], [0.12, 0.09, 0.07]);
        self.k_bx(t, [-0.065, 0.20, -0.065], [0.065, 0.24, 0.055], [leather[0] * 1.2, leather[1] * 1.15, leather[2] * 1.1]);
        self.k_slab_shadow(sh, -0.07, -0.07, 0.07, 0.18, 0.24);
        0.25
    }

    fn find_sled(&self, t: &mut Mesh, sh: &mut Mesh) -> f32 {
        // Red-brown slats with gaps, dark runners curling up in front
        // and only a cap of snow: a deck buried in snow read as a slab
        // of white and vanished on the tundra it lives on.
        let wood = jit([0.48, 0.26, 0.16], self.wx, self.wy, 0xF10C, 0.10);
        let iron = [0.18, 0.17, 0.18];
        let rope = [0.70, 0.62, 0.42];
        for s in [-1.0f32, 1.0] {
            let x = s * 0.13;
            self.k_pole(t, [x, 0.02, -0.30], [x, 0.02, 0.18], 0.024, 0.024, iron);
            self.k_pole(t, [x, 0.02, 0.18], [x, 0.10, 0.28], 0.024, 0.022, iron);
            self.k_pole(t, [x, 0.10, 0.28], [x, 0.17, 0.25], 0.022, 0.02, iron);
            for z in [-0.24f32, -0.03, 0.15] {
                self.k_pole(t, [x, 0.02, z], [x, 0.09, z], 0.018, 0.018, wood);
            }
        }
        for k in 0..4 {
            let z = -0.30 + k as f32 * 0.125;
            self.k_bx(t, [-0.17, 0.09, z], [0.17, 0.125, z + 0.095], jit(wood, k, self.wy, 0xF1F1, 0.10));
        }
        // A rope handle, and a cap of snow at the back.
        self.k_pole(t, [-0.13, 0.17, 0.25], [0.0, 0.22, 0.34], 0.012, 0.012, rope);
        self.k_pole(t, [0.0, 0.22, 0.34], [0.13, 0.17, 0.25], 0.012, 0.012, rope);
        self.k_bx(t, [-0.12, 0.125, -0.28], [0.06, 0.15, -0.12], [0.92, 0.94, 0.97]);
        self.k_slab_shadow(sh, -0.17, -0.30, 0.17, 0.30, 0.13);
        0.18
    }

    fn find_trap(&self, t: &mut Mesh, sh: &mut Mesh) -> f32 {
        // Dark iron jaws sprung open, pale worn teeth along them and a
        // pale pan between: thin rust on earth was invisible.
        let iron = jit([0.19, 0.14, 0.11], self.wx, self.wy, 0xF10D, 0.12);
        let worn = [0.70, 0.66, 0.60];
        self.k_bx(t, [-0.22, 0.0, -0.03], [0.22, 0.035, 0.03], iron);
        self.k_disc(t, 0.0, 0.04, 0.0, 0.08, 7, worn, 1.0);
        let n = 6;
        for s in [-1.0f32, 1.0] {
            let p = |a: f32| [a.cos() * 0.20, 0.025 + a.sin() * 0.10, s * (0.035 + a.sin() * 0.10)];
            for k in 0..n {
                let a0 = std::f32::consts::PI * k as f32 / n as f32;
                let a1 = std::f32::consts::PI * (k + 1) as f32 / n as f32;
                self.k_pole(t, p(a0), p(a1), 0.028, 0.028, iron);
                if k > 0 {
                    let q = p(a0);
                    self.k_pole(t, q, [q[0], q[1] + 0.04, q[2] - s * 0.02], 0.014, Self::THIN, worn);
                }
            }
        }
        // Chain to a stake.
        for k in 0..3 {
            let f = k as f32 / 3.0;
            let a = [0.20 + 0.04 * f, 0.02, -0.04 - 0.12 * f];
            self.k_pole(t, a, [a[0] + 0.015, 0.025, a[2] - 0.04], 0.016, 0.016, iron);
        }
        self.k_pole(t, [0.25, 0.0, -0.18], [0.25, 0.16, -0.18], 0.03, 0.024, [0.46, 0.34, 0.22]);
        self.k_lozenge(sh, 0.03, -0.02, 0.24, 0.12, 0.20, 0.4);
        0.16
    }

    fn find_burrow(&self, t: &mut Mesh, sh: &mut Mesh) -> f32 {
        let earth = jit([0.38, 0.28, 0.18], self.wx, self.wy, 0xF10E, 0.10);
        self.k_stone_at(t, 0.0, -0.02, -0.04, 0.24, 0.16, 0.0, earth, 0xF1C0);
        // The mouth, dark, on the near side.
        self.k_disc_v(t, [0.0, 0.07, 0.17], 0.075, [0.06, 0.05, 0.04]);
        for k in 0..3u32 {
            let a = 0.6 + k as f32 * 0.9;
            self.k_stone(t, a.cos() * 0.26, 0.10 + a.sin() * 0.12, 0.035, 0.03, 0.2, earth, 0xF1C1 + k);
        }
        self.k_lozenge(sh, 0.0, -0.04, 0.26, 0.14, 0.12, 0.4);
        0.16
    }

    fn find_feather(&self, t: &mut Mesh, sh: &mut Mesh) -> f32 {
        // White barred dark at the tip, or black tipped white: two tones
        // read as a feather where one grey read as a stick.
        let (vane, band) = if self.r(0xF10F) < 0.5 { ([0.92, 0.91, 0.88], [0.22, 0.20, 0.22]) } else { ([0.16, 0.15, 0.18], [0.90, 0.88, 0.84]) };
        // Lying flat in the grass with the tip curled up. Stuck upright
        // it was a one-pixel stroke from above.
        let a = self.r(0xF1D2) * 0.8 - 0.4;
        let (dx, dz) = (a.cos(), a.sin());
        let at = |f: f32| [(f - 0.5) * 0.40 * dx, 0.025 + f * f * 0.07, (f - 0.5) * 0.40 * dz];
        self.k_pole(t, at(-0.12), at(1.0), 0.014, Self::THIN, [0.86, 0.84, 0.78]);
        let n = 9;
        for k in 0..n {
            let f = (k as f32 + 0.5) / n as f32;
            let c = at(f * 0.95);
            let w = 0.075 * (1.0 - (f - 0.45).abs() * 1.4).max(0.3);
            let col = if k >= n - 3 { band } else { vane };
            // Barbs sweep back from the quill.
            let (bx, bz) = (-dz * w - dx * 0.025, dx * w - dz * 0.025);
            self.k_pole(t, [c[0] - bx, c[1], c[2] - bz], [c[0], c[1] + 0.005, c[2]], 0.02, 0.02, col);
            self.k_pole(t, [c[0], c[1] + 0.005, c[2]], [c[0] + bx - 2.0 * dx * 0.025, c[1], c[2] + bz - 2.0 * dz * 0.025], 0.02, 0.02, col);
        }
        self.k_lozenge(sh, 0.0, 0.0, 0.18, 0.06, 0.16, 0.3);
        0.10
    }

    fn find_hive(&self, t: &mut Mesh, sh: &mut Mesh, spent: bool) -> f32 {
        let bark = jit([0.30, 0.23, 0.16], self.wx, self.wy, 0xF1E0, 0.10);
        // A split stump with the comb bulging out of it.
        self.k_pole(t, [0.0, 0.0, -0.02], [0.0, 0.36, -0.02], 0.13, 0.11, bark);
        self.k_disc(t, 0.0, 0.365, -0.02, 0.11, 8, [0.58, 0.46, 0.30], 1.0);
        // Golden comb bulging out of the split in two lobes, the dark
        // slot of the split above, and a drip of honey.
        let comb = [0.94, 0.70, 0.18];
        self.k_bx(t, [-0.025, 0.26, 0.08], [0.025, 0.34, 0.11], [0.08, 0.06, 0.04]);
        self.k_stone_at(t, -0.03, 0.08, 0.10, 0.075, 0.12, 0.0, comb, 0xF1E1);
        self.k_stone_at(t, 0.04, 0.12, 0.10, 0.06, 0.10, 0.0, [comb[0] * 0.9, comb[1] * 0.85, comb[2] * 0.8], 0xF1E6);
        self.k_pole(t, [0.06, 0.12, 0.11], [0.06, 0.03, 0.12], 0.016, 0.012, comb);
        if !spent {
            for k in 0..4 {
                let ph = self.wave * 1.7 + k as f32 * 1.6;
                let (x, y, z) = (ph.sin() * 0.20, 0.22 + (ph * 1.3).cos() * 0.08, 0.10 + (ph * 0.7).cos() * 0.10);
                self.k_glow(t, x, y, z, Self::THIN, [0.15, 0.12, 0.05], 0.9);
            }
        }
        self.k_lozenge(sh, 0.0, -0.02, 0.14, 0.36, 0.12, 0.7);
        0.38
    }

    fn find_wheel(&self, t: &mut Mesh, sh: &mut Mesh) -> f32 {
        // A cart wheel lying in the grass, propped on its hub. Upright,
        // the cell's quarter turn showed it edge-on as a stick, and
        // face-on its thin rim was a blur; flat, ring and spokes read the
        // same from every side.
        let wood = jit([0.58, 0.44, 0.28], self.wx, self.wy, 0xF1E2, 0.10);
        let rim = [0.22, 0.16, 0.11];
        let (r, tilt) = (0.22f32, 0.10f32);
        let pt = |a: f32, rr: f32, up: f32| [a.cos() * rr, 0.05 + a.cos() * rr * tilt + up, a.sin() * rr];
        let n = 12;
        for k in 0..n {
            let a0 = TAU * k as f32 / n as f32;
            let a1 = TAU * (k + 1) as f32 / n as f32;
            self.k_pole(t, pt(a0, r, 0.0), pt(a1, r, 0.0), 0.028, 0.028, rim);
        }
        for k in 0..5 {
            let a = TAU * k as f32 / 5.0 + 0.25;
            self.k_pole(t, pt(a, 0.03, 0.02), pt(a, r, 0.0), 0.014, 0.014, wood);
        }
        let c = pt(0.0, 0.0, 0.0);
        self.k_pole(t, [c[0], c[1] - 0.03, c[2]], [c[0], c[1] + 0.05, c[2]], 0.035, 0.03, rim);
        self.k_disc(t, c[0], c[1] + 0.052, c[2], 0.02, 6, [0.12, 0.11, 0.12], 1.0);
        self.k_lozenge(sh, 0.0, 0.0, 0.24, 0.14, 0.22, 0.5);
        0.18
    }

    fn find_shrine(&self, t: &mut Mesh, sh: &mut Mesh) -> f32 {
        let wood = jit([0.38, 0.28, 0.18], self.wx, self.wy, 0xF1E3, 0.10);
        let rag = match h2(self.wx, self.wy, 0xF1E4) % 3 {
            0 => [0.70, 0.20, 0.16],
            1 => [0.24, 0.40, 0.62],
            _ => [0.82, 0.70, 0.30],
        };
        // A wayside shrine: a post carrying a little house with a dark
        // niche and a candle stub, a stepped roof, a bright rag tied
        // below and offerings at the foot. A post with a crossbar read
        // as a signpost.
        let roof = [wood[0] * 0.62, wood[1] * 0.55, wood[2] * 0.5];
        self.k_pole(t, [0.0, 0.0, 0.0], [0.0, 0.30, 0.0], 0.04, 0.035, wood);
        self.k_bx(t, [-0.09, 0.30, -0.07], [0.09, 0.44, 0.07], wood);
        self.k_bx(t, [-0.06, 0.32, 0.065], [0.06, 0.42, 0.075], [0.07, 0.05, 0.04]);
        self.k_bx(t, [-0.012, 0.32, 0.055], [0.012, 0.36, 0.08], [0.92, 0.88, 0.74]);
        self.k_bx(t, [-0.12, 0.44, -0.10], [0.12, 0.47, 0.10], roof);
        self.k_bx(t, [-0.08, 0.47, -0.10], [0.08, 0.50, 0.10], roof);
        self.k_bx(t, [-0.035, 0.50, -0.10], [0.035, 0.525, 0.10], roof);
        self.k_bx(t, [0.035, 0.17, 0.035], [0.075, 0.29, 0.045], rag);
        self.k_bx(t, [-0.045, 0.26, 0.035], [0.075, 0.29, 0.046], rag);
        self.k_stone(t, 0.10, 0.08, 0.05, 0.05, 0.3, [0.62, 0.60, 0.56], 0xF1E5);
        self.k_stone(t, -0.09, 0.10, 0.04, 0.04, 0.3, [0.58, 0.56, 0.52], 0xF1E7);
        self.k_lozenge(sh, 0.0, 0.0, 0.12, 0.50, 0.10, 0.6);
        0.53
    }

    /// A flat disc standing upright facing the model's +z: an eye
    /// socket, a burrow's mouth, a log's cut end.
    fn disc_v(&self, t: &mut Mesh, c: [f32; 3], rad: f32, col: [f32; 3]) {
        let n = 8;
        let ctr = self.p(c[0], c[1], c[2] + 0.002);
        let lit = (self.shade)(self.rn(V3::new(0.0, 0.0, 1.0)), col, self.occ);
        for k in 0..n {
            let a0 = TAU * k as f32 / n as f32;
            let a1 = TAU * (k + 1) as f32 / n as f32;
            let pa = self.p(c[0] + a0.cos() * rad, c[1] + a0.sin() * rad, c[2] + 0.002);
            let pb = self.p(c[0] + a1.cos() * rad, c[1] + a1.sin() * rad, c[2] + 0.002);
            t.tri(ctr, pa, pb, lit);
        }
    }
}

/// Scale of the discovery props over their true size: see `Site::k_bx`.
const FIND_K: f32 = 1.8;

/// Which fitting a tile hosts, or `None` for everything else.
///
/// The same shape as `gate_at`, and for the same reason: the object
/// pass has to answer "is there anything on this cell" before it culls,
/// or the cell falls through to bare ground. That fallthrough is the
/// bug this whole section exists to close.
#[derive(Clone, Copy, PartialEq)]
enum Fitting {
    Well,
    Forge,
    Smelter,
    Pot,
    Bait,
    Lamp,
    Seat,
    Stall,
    Grave,
    Chest,
    Curio,
}

fn fitting_at(t: Tile) -> Option<Fitting> {
    match t {
        Tile::Well => Some(Fitting::Well),
        Tile::Forge => Some(Fitting::Forge),
        Tile::Smelter => Some(Fitting::Smelter),
        Tile::CookingPot => Some(Fitting::Pot),
        Tile::BaitBench => Some(Fitting::Bait),
        Tile::Lamppost => Some(Fitting::Lamp),
        Tile::Bench => Some(Fitting::Seat),
        Tile::Stall => Some(Fitting::Stall),
        Tile::Tombstone => Some(Fitting::Grave),
        Tile::Chest => Some(Fitting::Chest),
        Tile::Curio => Some(Fitting::Curio),
        _ => None,
    }
}

// ---- world sampling ---------------------------------------------------

/// Height in world units, base colour and surface kind for a tile.
///
/// Deliberately exhaustive, with no `_` arm. It used to have one, and
/// every tile the renderer had not been told about fell through it and
/// came out as open ground: a mineshaft, a dimension gateway, a cactus,
/// the village well and the blacksmith's forge were each reported as
/// "invisible" in turn, and each was the same bug found again. A new
/// `Tile` variant now stops the build instead, and whoever adds it has
/// to say what it looks like. Open ground is still the right answer for
/// a lot of them - it is what a prop stands on - but it has to be said
/// out loud.
fn tile_look(t: Tile) -> (f32, [f32; 3], Surf) {
    use Tile::*;
    // The ground a prop stands on, for the tiles whose visible shape is
    // built by the object pass rather than by the terrain.
    const PLOT: (f32, [f32; 3], Surf) = (0.58, [0.26, 0.31, 0.22], Surf::Grass);
    // Paving. Every fitting the generator places - well, lamp, bench,
    // forge - goes in a square or a yard it has already paved, so the
    // tile under one is the paving and not the sward.
    const PAVED: (f32, [f32; 3], Surf) = (0.56, [0.40, 0.37, 0.32], Surf::Cobble);
    match t {
        Water | DeepWater => (0.08, [0.13, 0.23, 0.38], Surf::Water),
        MineralWater => (0.08, [0.15, 0.31, 0.38], Surf::Water),
        // A bath is sunk into its courtyard floor, so it sits a little
        // below the paving round it rather than at sea level.
        BathWater => (0.48, [0.20, 0.42, 0.48], Surf::Water),
        Lava => (0.10, [0.55, 0.18, 0.08], Surf::Water),
        Sand | Seabed => (0.52, [0.60, 0.52, 0.35], Surf::Sand),
        // Decks are objects on the water, not ground: giving them a
        // terrain height turned a pier into a heap of brown gravel.
        Dock => (0.08, [0.13, 0.23, 0.38], Surf::Water),
        Path => (0.56, [0.40, 0.37, 0.32], Surf::Cobble),
        Pebble => (0.56, [0.42, 0.40, 0.36], Surf::Cobble),
        Grass | Flower => (0.60, [0.23, 0.34, 0.17], Surf::Grass),
        TreeTrunk | TreeCanopy => (0.60, [0.21, 0.31, 0.16], Surf::Grass),
        Rock | MediumRock => (1.05, [0.36, 0.35, 0.37], Surf::Stone),
        BigRock | CaveWall | Stalagmite => (1.65, [0.33, 0.32, 0.35], Surf::Stone),
        Mountain => (2.70, [0.34, 0.32, 0.36], Surf::Stone),
        MountainSnow => (3.00, [0.74, 0.77, 0.82], Surf::Snow),
        Wall | LandmarkWall => (1.55, [0.54, 0.48, 0.40], Surf::Brick),
        Roof => (2.10, [0.46, 0.25, 0.20], Surf::Shingle),
        DoorHouse | DoorRod | DoorSchool | LandmarkDoor => (1.40, [0.30, 0.20, 0.13], Surf::Plank),
        // Ground, not plant. The cactus itself is built by the object
        // pass, so what this colour has to be is the desert floor it
        // stands on - which is why it is the open-ground fallback and
        // takes the biome recolour like any other patch of ground.
        Cactus => (1.15, [0.26, 0.31, 0.22], Surf::Grass),
        Kelp | CoralTrunk | CoralCanopy | Anemone => (0.28, [0.20, 0.31, 0.31], Surf::Water),

        // --- village fittings. The ring, the hearth and the frame are
        // all built by the fittings pass; what the tile owes is the
        // paving they are set into.
        Well | Lamppost | Bench | Stall | Smelter | Forge | CookingPot | BaitBench => PAVED,

        // --- props on open country. These take the biome, because a
        // curio in a desert stands in sand and one in a wood stands on
        // leaf mould, and a chest is only ever on a sand island.
        Curio => PLOT,
        Chest => (0.52, [0.60, 0.52, 0.35], Surf::Sand),

        // --- dimension entrances. The gateway, adit or cave mouth is a
        // model built over the whole reserved footprint, so every cell
        // of one is the ground it is cut into.
        DimPortal | PortalFrame | MineEntrance | MineFrame | MountainEntrance => PLOT,

        // --- the mines. Dry rock, and emphatically not the meadow green
        // the fallback arm used to hand them: underground there are no
        // biomes, so whatever this says is the floor of the whole dim.
        // Keyed off `ground_base(Mines, _)` in hue so the two views
        // describe the same cavern.
        CaveFloor | MineExit => (0.52, [0.30, 0.26, 0.22], Surf::Stone),
        // A tombstone stands on the crypt's floor, which is cave floor.
        Tombstone => (0.52, [0.30, 0.26, 0.22], Surf::Stone),
        // Ore and dripstone are not things standing on a cave floor:
        // the generator cuts both out of the *wall* mass, replacing a
        // CaveWall cell. Given a floor's height they punched
        // man-shaped holes through the rock face. Ore keeps a cooler,
        // harder grey so a seam is visible in the wall it is in.
        OreRock => (1.65, [0.35, 0.36, 0.40], Surf::Stone),
        Stalactite => (1.65, [0.31, 0.30, 0.32], Surf::Stone),

        // --- the inferno. Charred basalt and cracked hot floor.
        InfernoWall => (1.65, [0.22, 0.12, 0.10], Surf::Stone),
        InfernoFloor => (0.55, [0.30, 0.17, 0.13], Surf::Stone),
    }
}

// ---- biome ------------------------------------------------------------
//
// `tile_look` answers "what is this tile", which is not enough to colour
// ground: a grass tile in a desert is sand. The 2D view has always known
// this and the renderer did not, so every biome came out the green of a
// meadow.
//
// The palette is not restated here. `world` already keys two tables on
// biome - `ground_base`, the soil, and `biome_cover`, what grows on it -
// and the two views have to agree, so this reads those. Retuning either
// table therefore moves both views, and there is no second palette to
// drift.

/// Relative luminance, the Rec.709 weights. Only used to compare two
/// colours' brightness, so the exact weights matter less than using one
/// set of them consistently.
#[inline]
fn luma(c: [f32; 3]) -> f32 {
    c[0] * 0.2126 + c[1] * 0.7152 + c[2] * 0.0722
}

/// Albedo of open ground in a biome.
///
/// Soil and cover in equal part: open ground is neither bare earth nor
/// pure sward, and half of each lands within a few percent of the grass
/// the renderer already had, which is the check that the two views were
/// describing the same thing all along.
///
/// Then one scalar over all seven, set so a meadow comes out at exactly
/// the brightness the renderer's hand-tuned grass had. The 2D tables are
/// written for a terminal that applies no light of its own, so their
/// absolute level means nothing here, but the *differences* between them
/// are the whole point and a per-biome correction would erase them.
///
/// The alternative was to take each biome as a ratio against meadow and
/// multiply the renderer's green by it, which keeps a meadow pixel-exact
/// and was tried first. It is wrong: multiplying by a green skews every
/// biome toward green, and a tundra came out warm beige instead of cold
/// pale. Absolute colour costs a slight desaturation of the meadow and
/// gets the other six right, which is the better trade.
fn biome_ground(b: Biome) -> [f32; 3] {
    let mix = |b: Biome| {
        let s = crate::world::ground_base(crate::world::Dimension::Surface, b);
        let c = crate::world::biome_cover(b);
        [
            (s.0 as f32 + c.0 as f32) / 510.0,
            (s.1 as f32 + c.1 as f32) / 510.0,
            (s.2 as f32 + c.2 as f32) / 510.0,
        ]
    };
    let cal = luma(tile_look(Tile::Grass).1) / luma(mix(Biome::Meadow));
    let t = mix(b);
    [t[0] * cal, t[1] * cal, t[2] * cal]
}

/// What a biome does to the renderer beyond colour.
///
/// `veg` scales the ground clutter, so a desert is not stippled with the
/// same density of grass tufts as a water meadow. `arid` is what lets
/// the desert prop set in, and it is a weight rather than a flag so
/// cacti and dead wood thin out across the edge of a desert instead of
/// stopping dead on the boundary.
#[derive(Clone, Copy)]
struct BiomeFx {
    /// Albedo of open ground here, already blended across boundaries.
    ground: [f32; 3],
    veg: f32,
    arid: f32,
}

fn biome_fx(b: Biome) -> BiomeFx {
    let (veg, arid) = match b {
        Biome::Meadow => (1.00, 0.00),
        Biome::Forest => (0.92, 0.00),
        Biome::Rocky => (0.50, 0.08),
        // Scrubland is the desert's margin, so it gets a little of the
        // dry prop set and none of the cacti. That is what stops a
        // desert ending on a line in the middle of open ground.
        Biome::Scrub => (0.46, 0.42),
        Biome::Desert => (0.10, 1.00),
        Biome::Tundra => (0.34, 0.00),
        Biome::Swamp => (1.00, 0.00),
    };
    BiomeFx {
        ground: biome_ground(b),
        veg,
        arid,
    }
}

impl BiomeFx {
    /// Weighted sum, used to interpolate the lattice below.
    fn mix(self, o: BiomeFx, t: f32) -> BiomeFx {
        let l = |a: f32, b: f32| a + (b - a) * t;
        BiomeFx {
            ground: [
                l(self.ground[0], o.ground[0]),
                l(self.ground[1], o.ground[1]),
                l(self.ground[2], o.ground[2]),
            ],
            veg: l(self.veg, o.veg),
            arid: l(self.arid, o.arid),
        }
    }
}

/// One `biome_fx` every `BIOME_CELL` tiles over a window, read back
/// bilinearly, plus a ring of slack so the read never runs off the end.
///
/// Only the surface has biomes. Underground the whole dimension is one
/// palette and `ground_base` already carries it, so the lattice
/// collapses to a meadow - a tint of exactly one - and the recolour
/// becomes a no-op rather than a special case.
struct BiomeLattice {
    /// Where the lattice's own origin sits in the world. Snapped to a
    /// multiple of `BIOME_CELL`, never hung off the player.
    ///
    /// Hung off the player it slid a tile with every step while the
    /// biomes it samples stayed where they were, so the two palettes
    /// either side of a border were mixed in different proportions
    /// each frame: the ground changed colour under the player's feet
    /// and the line between the two crawled along with them. Snapped
    /// to the world, `at` is a function of world position alone and a
    /// step moves the window across the lattice without disturbing it.
    anchor: (i32, i32),
    res: i32,
    span: usize,
    g: Vec<BiomeFx>,
}

impl BiomeLattice {
    fn new(player: (i32, i32), radius: i32, seed: u32, surface: bool) -> Self {
        let anchor = (
            player.0.div_euclid(BIOME_CELL) * BIOME_CELL,
            player.1.div_euclid(BIOME_CELL) * BIOME_CELL,
        );
        let res = radius / BIOME_CELL + 3;
        let span = (res * 2 + 1) as usize;
        let g = (0..span * span)
            .map(|k| {
                if !surface {
                    return biome_fx(Biome::Meadow);
                }
                let ci = (k % span) as i32 - res;
                let cj = (k / span) as i32 - res;
                biome_fx(crate::world::cached_biome_at(
                    anchor.0 + ci * BIOME_CELL,
                    anchor.1 + cj * BIOME_CELL,
                    seed,
                ))
            })
            .collect();
        Self {
            anchor,
            res,
            span,
            g,
        }
    }

    /// Bilinear read at an arbitrary world point, smoothstepped on both
    /// axes so the lattice does not show up as diamonds the way a raw
    /// bilinear over a coarse grid does.
    fn at(&self, wxf: f32, wzf: f32) -> BiomeFx {
        let gx = (wxf - self.anchor.0 as f32) / BIOME_CELL as f32;
        let gz = (wzf - self.anchor.1 as f32) / BIOME_CELL as f32;
        let (i0, j0) = (gx.floor() as i32, gz.floor() as i32);
        let ss = |x: f32| x * x * (3.0 - 2.0 * x);
        let u = ss(gx - i0 as f32);
        let v = ss(gz - j0 as f32);
        let g = |di: i32, dj: i32| {
            let (ci, cj) = ((i0 + di).clamp(-self.res, self.res), (j0 + dj).clamp(-self.res, self.res));
            self.g[(cj + self.res) as usize * self.span + (ci + self.res) as usize]
        };
        g(0, 0).mix(g(1, 0), u).mix(g(0, 1).mix(g(1, 1), u), v)
    }
}

/// Tiles whose top is open ground and should therefore be recoloured by
/// the biome. Masonry, stone, water, snow and beach sand are what they
/// are wherever they stand: a brick is not sandier for being in a desert,
/// and tinting a lake green in a swamp would stain the water.
#[inline]
fn takes_biome(sf: Surf) -> bool {
    matches!(sf, Surf::Grass | Surf::Plain)
}

/// Spacing of the biome lattice, in tiles.
///
/// Sampling `biome_at` per tile would be the obvious thing and is wrong
/// twice over. It is a sin-heavy lookup behind a direct-mapped cache
/// that a ten-thousand-tile window would thrash, and its answer is a
/// step function, so a desert meeting a meadow would land as a hard line
/// drawn across open ground. One sample every few tiles, read back
/// bilinearly, costs a hundredth of the lookups and arrives already
/// smeared over the width of a cell - which is what the edge of a desert
/// looks like from the ground, and the same trick the terrain already
/// uses for its other fields.
const BIOME_CELL: i32 = 3;

/// True if the tile should be drawn as a prop standing on the ground
/// rather than as a solid column of terrain.
/// Whether a tile carries a model of its own (a tree, a rock, a building,
/// a fitting, a person) rather than being ground: what the cursor
/// outlines instead of ringing.
pub fn has_model(world: &World, x: i32, y: i32) -> bool {
    let t = world.get_cached(x, y);
    is_tree(t)
        || is_boulder(t)
        || is_building(t)
        || fitting_at(t).is_some()
        || crate::npc::npc_at_dim(x, y, world.dim, world.seed).is_some()
}

fn is_tree(t: Tile) -> bool {
    matches!(t, Tile::TreeTrunk | Tile::TreeCanopy)
}

/// Loose stone: drawn as a boulder sitting on the ground, not as a block
/// of coursed masonry. Mountains and cave walls stay with the wall
/// builder because they tile into continuous cliffs and need to meet
/// their neighbours without a seam.
fn is_boulder(t: Tile) -> bool {
    matches!(
        t,
        Tile::Rock | Tile::MediumRock | Tile::BigRock | Tile::Stalagmite
    )
}

/// Tiles the generator uses to spell out a building.
fn is_building(t: Tile) -> bool {
    matches!(
        t,
        Tile::Wall | Tile::Roof | Tile::DoorHouse | Tile::DoorRod | Tile::DoorSchool
    )
}

/// Footprint of the house a building tile belongs to, inclusive, or
/// `None` when the tile is not part of one.
///
/// The generator writes a house in the convention the 2D view, the
/// collision map and the door logic all need: one row of `Roof` along
/// the back of the plan, `Wall` over the rest of it, and a door in the
/// front row. That is a top-down drawing, not a model. Read literally by
/// a renderer that has a third axis it becomes a two-deep block of
/// full-height masonry with a stripe of tile laid along the far edge,
/// which is exactly what it looked like. So the renderer recovers the
/// footprint instead and builds one house over the whole of it, the same
/// way it already treats a jetty as timber on posts rather than as a
/// kind of ground.
///
/// The generator guarantees the shape: a solid rectangle, at most 8x5,
/// roof row on the -z edge. Those bounds are what keeps this cheap
/// enough to run per tile per frame. They also stop the scan running
/// away down a village rampart, because the walk along the plan follows
/// the roof course, and a rampart has no roof.
fn house_plan<P, R>(part: P, roof: R, dx: i32, dz: i32) -> Option<(i32, i32, i32, i32)>
where
    P: Fn(i32, i32) -> bool,
    R: Fn(i32, i32) -> bool,
{
    const MAX_W: i32 = 8;
    const MAX_D: i32 = 5;
    let mut z0 = dz;
    while part(dx, z0 - 1) {
        z0 -= 1;
        if dz - z0 >= MAX_D {
            return None;
        }
    }
    if !roof(dx, z0) {
        return None;
    }
    let mut z1 = dz;
    while part(dx, z1 + 1) {
        z1 += 1;
        if z1 - z0 >= MAX_D {
            return None;
        }
    }
    let mut x0 = dx;
    while roof(x0 - 1, z0) {
        x0 -= 1;
        if dx - x0 >= MAX_W {
            return None;
        }
    }
    let mut x1 = dx;
    while roof(x1 + 1, z0) {
        x1 += 1;
        if x1 - x0 >= MAX_W {
            return None;
        }
    }
    Some((x0, z0, x1, z1))
}

// ---- what a building is made of ---------------------------------------
//
// Sixteen kinds, and almost all of them are the same few parts put
// together differently: a rectangle of coursed wall with a roof on it,
// a round shaft, a cone, a post, a run of merlons. Writing each kind as
// a bespoke pile of quads would have been sixteen chances to get the
// masonry, the openings and the eaves subtly different from each other,
// and a town is read as a group - a church only looks tall because the
// cottage beside it is built to the same rules.
//
// So the common part is one builder and the kinds are a list of what to
// feed it. What a kind adds on top - a spire, four sails, a slipway -
// is the part that is genuinely particular to it.

/// How a mass is covered.
#[derive(Clone, Copy, PartialEq)]
enum Roof {
    /// Pitched, with the ridge along the given axis. `slope` is rise
    /// over half-span and `over` is how far the eaves oversail the
    /// wall, which is most of what separates a roof from a lid.
    Pitch { along_x: bool, slope: f32, over: f32 },
    /// Four pitches meeting over a short ridge. Falls out of the same
    /// surface as `Pitch` by measuring the distance in from *all* four
    /// eaves rather than from two.
    Hip { slope: f32, over: f32 },
    /// A rounded cap: the hip's plan with a circular profile, so it
    /// swells from the eave and is level at the crown.
    Dome { over: f32 },
    /// A flat deck behind a parapet standing this far above the eave.
    Flat { parapet: f32 },
    /// Nothing. The kind caps the mass itself, or it is the lower
    /// storey of something taller.
    Bare,
}

impl Roof {
    /// Which way the ridge runs over a mass this wide and this deep,
    /// and how far it stands above the eave.
    ///
    /// For the kinds that stand something on the ridge. They used to
    /// work it out from the same constants they fed the mass, which
    /// was fine while a kind's pitch was a constant: now that it is
    /// rolled per building, a vent sized that way floats over the roof
    /// it is meant to be screwed to.
    fn ridge(self, bw: f32, bd: f32) -> (bool, f32) {
        match self {
            Roof::Pitch {
                along_x,
                slope,
                over,
            } => (along_x, ((if along_x { bd } else { bw }) * 0.5 + over) * slope),
            Roof::Hip { slope, over } => (bw >= bd, (bw.min(bd) * 0.5 + over) * slope),
            Roof::Dome { over } => (bw >= bd, (bw.min(bd) * 0.5 + over) * 0.9),
            // Whatever stands on a flat roof stands on the deck, which
            // is the eave: the parapet is beside it, not under it.
            Roof::Flat { .. } | Roof::Bare => (bw >= bd, 0.0),
        }
    }
}

/// What a roof is covered in.
///
/// Colour alone will not carry this: at a tile and a half to the inch a
/// grey roof and a brown roof are two roofs of the same building. What
/// tells a fired tile from a sheet of salvaged iron is the direction
/// the roof is lined - courses across the slope against ridges running
/// down it - so the skin picks the grid the surface is cut on as well
/// as the colour laid over it.
#[derive(Clone, Copy, PartialEq)]
enum Skin {
    /// Fired clay, slate, lead, the trade's blue glaze. Laid in
    /// courses, each one lapping the one below with a shadow under its
    /// tail.
    Tile,
    /// Reed, laid thick. No courses at all: combed streaks down the
    /// slope, a deep soft eave and a rolled ridge.
    Thatch,
    /// Corrugated sheet. Ridges down the slope, hard and bright, and
    /// nothing like a course anywhere on it.
    Sheet,
    /// The same sheet after a few winters, where each panel has gone
    /// its own colour and some have gone through.
    Rust,
}

/// What a mass's walls are opened with.
#[derive(Clone, Copy, PartialEq)]
enum Open {
    /// A door where the tile says and windows rolled over the rest.
    Tiles,
    /// A door where the tile says and nothing else.
    Door,
    /// Barred slits, high up and every other bay.
    Slits,
    /// A tall narrow light in every bay, and never a door whatever the
    /// plan's door cell says.
    ///
    /// The rhythm is the point. A house wall is openings at a domestic
    /// proportion scattered over two thirds of its bays; a nave wall is
    /// one lancet per bay, all of them, running most of the wall's
    /// height. That difference is most of what tells a church's flank
    /// from a long cottage's at this size, and it has to be a mode of
    /// its own because the way in is through the porch: left on
    /// `Tiles`, the nave opened a door behind the porch that stood
    /// over it.
    Lancet,
    /// One cart-sized opening on the door's own tile.
    Cart,
    /// Solid wall.
    Blind,
    /// No wall at all: the kind stands piers under the roof itself.
    Arcade,
}

/// A rectangle of building: coursed wall up to an eave, with a roof.
#[derive(Clone, Copy)]
struct Mass {
    /// Outer face of the walls, in the object pass's local coordinates.
    r: (f32, f32, f32, f32),
    /// Which tiles to read the doors off, as local cell coordinates.
    /// Not derived from `r`, because a jettied storey hangs past the
    /// cells it belongs to.
    tr: (i32, i32, i32, i32),
    floor: f32,
    /// Lowest ground any of the walls stands on, so a mass on a slope
    /// is buried rather than floating.
    foot: f32,
    eave: f32,
    roof: Roof,
    open: Open,
    wall: [f32; 3],
    roofc: [f32; 3],
    skin: Skin,
    /// Courses stand on end rather than lying in beds: sawn boards
    /// rather than stone.
    timber: bool,
    /// String course at this height. A tall wall with nothing on it is
    /// a short wall that happens to be tall, and at this size the band
    /// is the whole difference between one storey and two.
    band: Option<f32>,
    /// A chimney on the roof.
    stack: bool,
    /// Keeps two masses of one building from jittering alike.
    salt: i32,
}

/// A church's parts, worked out once.
///
/// Two passes build off these: the mass pass raises the nave, the
/// chancel and the porch, and the detail pass raises the tower and
/// everything standing on it. They each used to work the tower's
/// rectangle out for themselves, and a spire centred on a tower the
/// nave was not cut for is a seam down the middle of the building.
#[derive(Clone, Copy)]
struct ChurchPlan {
    nave: (f32, f32, f32, f32),
    /// Lower and narrower than the nave, at the other end from the
    /// tower, so the plan steps rather than running out as one
    /// rectangle. Dropped on a plot too short to spare the length.
    chancel: Option<(f32, f32, f32, f32)>,
    /// Over the door, projecting off the camera-facing flank into the
    /// strip the nave leaves clear. This is what makes the plan a T.
    porch: Option<(f32, f32, f32, f32)>,
    tower: (f32, f32, f32, f32),
    /// Nave ridge runs along x.
    along: bool,
    /// Side of the tower's plan, which everything standing on it is
    /// measured off.
    ts: f32,
    nave_eave: f32,
    nave_slope: f32,
    nave_over: f32,
    nave_ridge: f32,
    chancel_eave: f32,
    /// Wall head of the tower, which is also the spire's springing and
    /// the level the parapet stands on.
    tower_eave: f32,
    parapet: f32,
    spire: f32,
}

/// Lay a church out inside its plot.
///
/// `door` is the plan's door cell centre, in the same local
/// coordinates as `r`: the porch has to stand over the way in, and the
/// generator always puts that in the middle of the camera-facing row.
fn church_plan(
    r: (f32, f32, f32, f32),
    floor: f32,
    var: u32,
    door: (f32, f32),
) -> ChurchPlan {
    let (ax0, az0, ax1, az1) = r;
    let along = ax1 - ax0 >= az1 - az0;
    // Work in the nave's own frame: u runs down the length of the
    // building, v across it. Everything below is written once and
    // mapped back at the end, because a church laid out twice, once
    // per orientation, is a church whose two orientations drift apart.
    let (u0, u1, v0, v1) = if along {
        (ax0, ax1, az0, az1)
    } else {
        (az0, az1, ax0, ax1)
    };
    let (ld, cd) = (u1 - u0, v1 - v0);
    let vc = (v0 + v1) * 0.5;
    // The nave is narrower than the plot. The strip that leaves on the
    // camera side is where the porch projects and where the buttresses
    // stand: a nave built out to the plot edge has nowhere to put
    // either and can only come out as a box.
    let nd = (cd * 0.68).clamp(1.9, 3.6);
    // Square in plan and set in from the nave's flanks. A tower as
    // deep as the nave is not a tower, it is a thicker piece of nave,
    // and that is exactly what the spire used to stand on.
    let ts = (nd * 0.76).clamp(1.5, 2.45);
    // Only where the nave can spare the length, and short when it can.
    // A chancel sized like a nave gives three masses of one size in a
    // row, which reads as a terrace rather than as one building: the
    // length has to stay with the nave and the other two have to be
    // plainly subordinate to it.
    let cl = if ld - ts >= 3.6 {
        (ld * 0.14).clamp(0.9, 1.25)
    } else {
        0.0
    };
    let nl = ld - ts - cl;
    // Which end the tower stands on is the plan's own variant, so two
    // churches in one town do not face the same way.
    let west = var & 1 == 0;
    let (tu0, nu0, cu0) = if west {
        (u0, u0 + ts, u1 - cl)
    } else {
        (u1 - ts, u0 + cl, u0)
    };
    let cnd = nd * 0.60;
    let rc = |a: f32, b: f32, c: f32, d: f32| {
        if along {
            (a, b, c, d)
        } else {
            (b, a, d, c)
        }
    };
    // Strip left over on the camera-facing flank.
    let strip = (cd - nd) * 0.5;
    let porch = if strip >= 0.38 && nl >= 1.6 {
        let du = if along { door.0 } else { door.1 };
        let pw = (nl * 0.28).clamp(0.95, 1.35);
        let (lo, hi) = (nu0 + pw * 0.5 + 0.12, nu0 + nl - pw * 0.5 - 0.12);
        let du = du.clamp(lo, hi.max(lo));
        // Overlapped into the nave wall by a hair, so the two masses
        // close rather than leaving a slot of daylight between them.
        Some(rc(du - pw * 0.5, vc + nd * 0.5 - 0.06, du + pw * 0.5, v1))
    } else {
        None
    };
    let nave_eave = floor + 1.42 + nd * 0.19;
    let nave_slope = 1.12;
    let nave_over = 0.20;
    let nave_ridge = nave_eave + (nd * 0.5 + nave_over) * nave_slope;
    ChurchPlan {
        nave: rc(nu0, vc - nd * 0.5, nu0 + nl, vc + nd * 0.5),
        chancel: (cl > 0.0).then(|| rc(cu0, vc - cnd * 0.5, cu0 + cl, vc + cnd * 0.5)),
        porch,
        tower: rc(tu0, vc - ts * 0.5, tu0 + ts, vc + ts * 0.5),
        along,
        ts,
        nave_eave,
        nave_slope,
        nave_over,
        nave_ridge,
        chancel_eave: nave_eave - 0.70,
        // Clear of the nave ridge by a whole belfry stage. The old
        // tower cleared it by a third of a tile, which is why the
        // spire read as sitting on the roof rather than on a tower.
        tower_eave: nave_ridge + 1.45,
        parapet: 0.42,
        spire: nave_ridge + 1.45 + ts * 1.42,
    }
}

/// The one cell of a planned building that raises the whole model.
///
/// First occupied cell in row-major order, not the corner of the
/// bounding box. Most buildings fill their box and the two are the same
/// cell, but an L-shaped house has a bite out of a back corner and a
/// Roman house has a courtyard, and a model anchored on open ground is
/// a model that is never built. `build_tile` is the same mask the
/// generator wrote, so the anchor is always a cell the world agrees is
/// part of the building.
fn build_anchor(b: &crate::world::Build) -> (i32, i32) {
    for y in b.y0..=b.y1 {
        for x in b.x0..=b.x1 {
            if crate::world::build_tile(b, x, y).is_some() {
                return (x, y);
            }
        }
    }
    (b.x0, b.y0)
}

/// Masonry, doors and loose stone: everything the object pass builds as
/// a thing *standing on* the ground rather than as a shape the ground
/// itself takes.
///
/// Mountains, cave walls and stalagmites are deliberately not in here.
/// They are landscape: they tile into continuous cliffs and the terrain
/// mesh is what gives them their bulk.
fn stands_on_ground(t: Tile) -> bool {
    matches!(
        t,
        Tile::Wall
            | Tile::LandmarkWall
            | Tile::Roof
            | Tile::DoorHouse
            | Tile::DoorRod
            | Tile::DoorSchool
            | Tile::LandmarkDoor
            | Tile::Rock
            | Tile::MediumRock
            | Tile::BigRock
            // A cactus is a plant standing in sand, not a column of
            // sand. Left in the height field it raised a knee-high
            // mesa under itself and the plant sat on top of the mound.
            | Tile::Cactus
    )
}

/// Height the bare earth takes under anything that merely stands on it.
///
/// Within a few hundredths of grass, path and sand, so swapping a
/// structure's height for this leaves no step for the terrain mesh to
/// ramp across.
const PLOT_H: f32 = 0.58;

/// Which tree model an instance gets.
///
/// Picked from the world hash and from what is around the tile, never
/// from a counter: a tree has to keep its shape between frames and
/// between runs, and palms belong on the beach rather than wherever the
/// iteration order happened to land.
#[derive(Clone, Copy, PartialEq)]
enum Tree {
    Conifer,
    Broadleaf,
    Birch,
    Dead,
    Palm,
    Bush,
}

fn tree_kind(wx: i32, wy: i32, sandy: bool, cold: bool, tundra: bool) -> Tree {
    let roll = h2(wx, wy, 0x6000) % 100;
    // Tundra: mostly bare snags and low scrub, the odd stunted fir.
    if tundra {
        return match roll {
            0..=64 => Tree::Dead,
            65..=89 => Tree::Bush,
            _ => Tree::Conifer,
        };
    }
    if sandy && roll < 62 {
        return Tree::Palm;
    }
    if cold {
        return if roll < 84 { Tree::Conifer } else { Tree::Dead };
    }
    match roll {
        0..=30 => Tree::Conifer,
        31..=58 => Tree::Broadleaf,
        59..=75 => Tree::Birch,
        76..=86 => Tree::Dead,
        87..=93 => Tree::Bush,
        _ => Tree::Broadleaf,
    }
}

/// Tile-scale ground height, the one value the camera, the picker and the
/// height field all have to agree on. The mesh adds fine relief on top of
/// this; nothing that needs to know "where is the ground here" does.
///
/// A wall is 1.55 tall and the grass beside it is 0.60, and the terrain
/// mesh interpolates this field bilinearly: left to itself it ramps the
/// earth up to meet every building and every boulder, so each one sits
/// on its own conical anthill and nothing in the village has a sharp
/// base. Anything the object pass draws standing on the ground is
/// therefore flattened to `PLOT_H` here and gets its height back as
/// geometry instead.
/// World seed the mountain relief is read with; set by `render`/`pick`.
static MOUNTAIN_SEED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

#[inline]
fn tile_h(tl: Tile, wx: i32, wy: i32) -> f32 {
    // A mountain is terrain: the field carries its whole shape.
    if matches!(tl, Tile::Mountain | Tile::MountainSnow) {
        let seed = MOUNTAIN_SEED.load(std::sync::atomic::Ordering::Relaxed);
        return crate::world::mountain_elev(wx, wy, seed).unwrap_or(2.7);
    }
    let (th, _, sf) = tile_look(tl);
    let th = if stands_on_ground(tl) { PLOT_H } else { th };
    if sf == Surf::Water {
        th
    } else {
        // Broad undulation so open ground is never a flat plane.
        th + (r01(wx / 3, wy / 3, 0x51ED) - 0.5) * 0.10
    }
}

/// Top of whatever occupies the tile, ground plus anything standing on
/// it. Only the *objects* march this one: a tree beside a rampart still
/// has to stand in the rampart's shade after `tile_h` stopped calling
/// the rampart terrain. The ground does not march it, because what a
/// rampart throws on the ground is a projected footprint instead, and a
/// tile that gave both would darken the ground beside it twice.
#[inline]
fn solid_h(tl: Tile, wx: i32, wy: i32) -> f32 {
    let (th, _, _) = tile_look(tl);
    tile_h(tl, wx, wy) + if stands_on_ground(tl) { th } else { 0.0 }
}

// ---- what stands on a tile, as the sun sees it ------------------------
//
// There are two ways to shadow something that rises out of the ground,
// and a tile must give exactly one of them.
//
// The march over a height field takes a shape of any size for nothing
// but can only see what the field carries, and the field is
// tile-resolution, so what it throws is soft and quantised. A projected
// footprint is crisp and can be any shape, but it costs fill in
// proportion to the area of the shadow.
//
// So: landforms, which are tens of tiles across and carried by the
// terrain mesh anyway, go in the field. Everything the object pass
// builds as a *thing* - masonry, a boulder, a tree, a jetty, the player
// - is kept out of it and gets a footprint.

/// Height of natural rock the object pass stacks on top of the mound the
/// terrain mesh has already raised under it: cliff, cave wall, mountain,
/// stalagmite.
///
/// `stands_on_ground` tiles are flat plots in the height field, so what
/// they add is theirs alone. Crags are the other case: the field carries
/// their full height and the object pass then raises a mass of about the
/// same height again on top of it, so a mountain's crest stands about
/// twice as high as the field says and a shadow worked out from the
/// field alone came out half as long as the thing that threw it.
fn crag_h(t: Tile) -> f32 {
    use Tile::*;
    match t {
        CaveWall | OreRock | Stalactite | InfernoWall | Stalagmite => {
            tile_look(t).0
        }
        _ => 0.0,
    }
}

/// Height of masonry the object pass stands on the ground: a wall, a
/// door. A tile or two across, straight-edged, and close enough to the
/// eye to want a crisp shadow, so these get a projected footprint.
///
/// Zero for a crag, which the march handles, and zero for a roof,
/// because a roof tile is only ever part of a house plan and a house
/// throws one shadow for the whole of itself.
fn wall_h(t: Tile) -> f32 {
    use Tile::*;
    match t {
        Wall | LandmarkWall | DoorHouse | DoorRod | DoorSchool | LandmarkDoor => tile_look(t).0,
        _ => 0.0,
    }
}

/// Drop a box's shadow on the ground along the sun.
///
/// A wall is a box, not a ball, so `footprint` is the wrong shape for
/// it: a building wants a straight edge and a square corner. The
/// footprint of a box swept along the sun is a hexagon, but it does not
/// have to be *solved* as one. A run of overlapping copies of the box's
/// own plan, laid along the sweep, unions to exactly the same region and
/// costs two triangles a step. Neighbouring tiles of one rampart overlap
/// in the same way, so a run of wall throws one shadow and not one per
/// tile.
///
/// `rect` is the plan as local tile coordinates, `(x0, z0, x1, z1)`, and
/// `top_y` is its height above the ground under its own centre.
///
/// Height comes from the plan's own four corners, carried along the
/// sweep by how the ground under the centre line rises and falls. The
/// obvious alternative, interpolating between the near and the far end,
/// bridges straight over whatever is in between - and the one place a
/// building reliably stands is the lip of a cliff. A quad that spans
/// the drop in one piece hangs out over the beach, loses the depth test
/// in patches, and lands as a scatter of triangles down the rock face.
/// Both reads are clamped for the same reason.
/// Strength of a shadow `t` of the way from its base to its tip. Only a
/// slight fade: the old third off the tip read as a soft smudge where the
/// user wanted a sharp prerendered-looking shadow.
fn shadow_alpha(strength: f32, t: f32) -> f32 {
    strength * (1.0 - 0.10 * t)
}

/// Penumbra in pixels for a box or tent shadow `along` tiles from its
/// caster: the same widening `footprint` gives a prop's, zero by day.
fn box_pen(cam: &Cam, throw: Throw, along: f32) -> f32 {
    let ppt = cam.rx.dot(cam.rx).sqrt();
    (throw.soft * 3.2 * (0.10 + 0.085 * along) * ppt).min(14.0)
}

/// Sweep step for a box shadow. Longer once the edges blur, which hides
/// the stair it leaves, but never past the plan, so copies still overlap.
fn box_stride(throw: Throw, plan: f32) -> f32 {
    (0.68 + 0.3 * throw.soft).min(plan).max(0.68)
}

#[allow(clippy::too_many_arguments)]
fn footprint_box<G: Fn(f32, f32) -> f32>(
    m: &mut Mesh,
    cam: &Cam,
    ground: &G,
    throw: Throw,
    rect: (f32, f32, f32, f32),
    top_y: f32,
    strength: f32,
) {
    if strength < 0.02 || top_y < 0.02 {
        return;
    }
    let len = top_y * throw.reach;
    let (ox, oz) = (throw.dx * len, throw.dz * len);
    // A hair proud of the plan, so two tiles of one wall overlap rather
    // than leaving a lit seam between their shadows.
    const PAD: f32 = 0.07;
    let (x0, z0, x1, z1) = rect;
    let (mx, mz) = ((x0 + x1) * 0.5, (z0 + z1) * 0.5);
    let g0 = ground(mx, mz);
    let mut a = [(0.0f32, 0.0f32, 0.0f32); 4];
    for (k, p) in a.iter_mut().enumerate() {
        let cx = if k == 1 || k == 2 { x1 + PAD } else { x0 - PAD };
        let cz = if k >= 2 { z1 + PAD } else { z0 - PAD };
        let gy = ground(cx, cz).clamp(g0 - 0.45, g0 + 0.45);
        *p = (cx, gy + SHADOW_LIFT, cz);
    }
    // Short enough a step that consecutive copies always overlap. The
    // plan being swept is at least a tile across, so two thirds of a
    // tile is comfortable, and every step past that is the area of the
    // shadow rasterised again for nothing.
    let stride = box_stride(throw, (x1 - x0).min(z1 - z0) + 2.0 * PAD);
    let steps = ((len / stride).ceil() as i32).clamp(1, 6);
    for s in 0..=steps {
        let t = s as f32 / steps as f32;
        let rise = (ground(mx + ox * t, mz + oz * t) - g0).clamp(-1.2, 1.2);
        let q = [0, 1, 2, 3].map(|k| {
            let p = a[k];
            cam.project(V3::new(p.0 + ox * t, p.1 + rise, p.2 + oz * t))
        });
        // Softer toward the tip, because the further the floor is from
        // the thing blocking the light the more of the sky reaches it.
        m.quad_shadow(q, shadow_alpha(strength, t), box_pen(cam, throw, len * t));
    }
}

/// Shadow of a pitched roof: the same sweep as `footprint_box`, with
/// the far edge following the roof's own outline instead of a box's.
///
/// A tent does not throw a box's shadow. Thrown as a stack of boxes -
/// one at the eave, one half way, one at the ridge - the outline comes
/// out as three steps across the pitch, and at a low sun that stair is
/// the most visible edge in the frame. It is not aliasing and no
/// amount of edge coverage in the mask can soften it: the caster is
/// the wrong shape.
///
/// So each slice across the pitch is thrown by its own height, and the
/// two ends of a slice therefore travel different distances: the edge
/// between them is the slope. A pitch bends once, at the ridge, so two
/// slices carry the whole outline exactly and the cost is the same
/// three sweeps as before.
#[allow(clippy::too_many_arguments)]
fn footprint_tent<G: Fn(f32, f32) -> f32>(
    m: &mut Mesh,
    cam: &Cam,
    ground: &G,
    throw: Throw,
    rect: (f32, f32, f32, f32),
    // True when the ridge runs along x, so the pitch is sliced in z.
    along_x: bool,
    eave: f32,
    ridge: f32,
    strength: f32,
) {
    if strength < 0.02 || ridge < 0.02 {
        return;
    }
    // A hair proud of the plan, so two tiles of one wall overlap rather
    // than leaving a lit seam between their shadows.
    const PAD: f32 = 0.07;
    let (x0, z0, x1, z1) = (rect.0 - PAD, rect.1 - PAD, rect.2 + PAD, rect.3 + PAD);
    let (mx, mz) = ((x0 + x1) * 0.5, (z0 + z1) * 0.5);
    let g0 = ground(mx, mz);
    let cross = if along_x { [z0, mz, z1] } else { [x0, mx, x1] };
    let hs = [eave, ridge, eave];
    let stride = box_stride(throw, (x1 - x0).min(z1 - z0) * 0.5);
    let steps = ((ridge * throw.reach / stride).ceil() as i32).clamp(1, 6);
    for s in 0..2 {
        let (ca, cb) = (cross[s], cross[s + 1]);
        let (ha, hb) = (hs[s], hs[s + 1]);
        // Wound low to high on both axes, the way `footprint_box` winds
        // its own: the rasteriser takes the sign of the area.
        let c: [(f32, f32, f32); 4] = if along_x {
            [(x0, ca, ha), (x1, ca, ha), (x1, cb, hb), (x0, cb, hb)]
        } else {
            [(ca, z0, ha), (cb, z0, hb), (cb, z1, hb), (ca, z1, ha)]
        };
        let base = c.map(|(cx, cz, h)| {
            let gy = ground(cx, cz).clamp(g0 - 0.45, g0 + 0.45);
            (cx, gy + SHADOW_LIFT, cz, h * throw.reach)
        });
        let mid = (base.iter().map(|b| b.3).sum::<f32>()) * 0.25;
        for st in 0..=steps {
            let t = st as f32 / steps as f32;
            let rise = (ground(mx + throw.dx * mid * t, mz + throw.dz * mid * t) - g0)
                .clamp(-1.2, 1.2);
            let q = base.map(|(px, py, pz, len)| {
                cam.project(V3::new(
                    px + throw.dx * len * t,
                    py + rise,
                    pz + throw.dz * len * t,
                ))
            });
            // Softer toward the tip, because the further the floor is
            // from the thing blocking the light the more of the sky
            // reaches it.
            m.quad_shadow(q, shadow_alpha(strength, t), box_pen(cam, throw, mid * t));
        }
    }
}

/// A cast in progress, as the renderer needs to see it. The game owns the
/// fishing rules; this is only what the tackle looks like.
#[derive(Clone, Copy)]
pub struct CastView {
    /// Tile the bobber sits on once the line is out.
    pub bobber: (i32, i32),
    /// Which way the player is facing, which is where the rod points.
    pub facing: (i32, i32),
    /// Power meter 0..1 while winding up; `None` once the line is in the
    /// water.
    pub charge: Option<f32>,
    /// True while a fish is worrying the bait.
    pub biting: bool,
    /// Animation tick the line was released on, and the one the fish
    /// took the bait on, on the same continuous clock `render` is handed
    /// as `phase`. Subtracting gives the age of the throw and of the
    /// bite in ticks, fraction included, so neither animation needs a
    /// clock of its own and neither can drift out of step with the game.
    pub flew_at: f64,
    pub bit_at: f64,
}

/// Ticks the bobber spends in the air. A fifth of a second: long enough
/// to read as a throw, short enough that the player is not waiting for
/// the renderer before the line is fishing.
const FLIGHT: f64 = 5.0;
/// Ticks the splash and its crown last after the bobber lands.
const SPLASH: f64 = 9.0;

/// Things the game wants drawn over the world. Pure UI: the renderer
/// draws them, it never decides them.
#[derive(Default, Clone, Copy)]
pub struct Marks {
    /// Tile under the mouse cursor.
    pub hover: Option<(i32, i32)>,
    /// Tile the player has clicked and is walking toward.
    pub target: Option<(i32, i32)>,
    /// Something the player can use: under the cursor, or clicked and
    /// being walked to. Outlined in the target's yellow and drawn over
    /// whatever stands on the tile, so a stall or a person reads as
    /// picked rather than hiding the ring under itself.
    pub focus: Option<(i32, i32)>,
    /// Any object under the cursor, outlined in grey. `focus` wins when
    /// both are the same thing.
    pub hover_obj: Option<(i32, i32)>,
    pub cast: Option<CastView>,
    /// Where the player visually is, relative to the tile they logically
    /// occupy, in tiles. Movement is tile-based, but snapping the camera
    /// a whole tile at a time reads as a stutter, so the game hands over
    /// a fraction and the camera and the character both ride it.
    /// `(0.0, 0.0)` is standing still on the tile.
    pub slide: (f32, f32),
}

/// Screen pixel inside the world canvas to the world tile under it.
///
/// The projection is affine, so it inverts in closed form once a height is
/// assumed. Height is the only thing that makes it ambiguous: a point on
/// top of a cliff lands on the same pixel as a point further back at sea
/// level. Three passes of "solve, read the height there, solve again"
/// settle it, which converges immediately on flat ground and within a tile
/// on everything else.
pub fn pick(
    world: &World,
    player: (i32, i32),
    w: i32,
    h: i32,
    slide: (f32, f32),
    px: f32,
    py: f32,
) -> (i32, i32) {
    // The very camera the frame was drawn with: walk slide, eye height,
    // pixel snap and glide included. Rebuilt from scratch here, it
    // ignored the slide (up to a tile while walking) and took the eye
    // height off the deck where the renderer takes it off the water, and
    // clicks landed a tile or two from the cursor.
    let view = View::new(world, player, w, h, slide);
    let cam = view.cam;
    let surf_h = |x: i32, y: i32| walk_h(world, x, y);
    let (sx, sy) = view.to_low(px, py);
    let (a, b, c, d) = (cam.rx.x, cam.rx.z, cam.ry.x, cam.ry.z);
    let det = a * d - b * c;
    let mut y = cam.origin.y;
    let mut out = player;
    // Solve for the ground point at height `y`, read the height there,
    // solve again: settles in a pass on flat ground and in a few on a
    // slope.
    for _ in 0..4 {
        let u = sx - cam.cx;
        let v = cam.cy - sy - cam.ry.y * (y - cam.origin.y);
        let dx = (u * d - b * v) / det;
        let dz = (a * v - u * c) / det;
        let (fx, fz) = (cam.origin.x + dx, cam.origin.z + dz);
        out = (player.0 + fx.floor() as i32, player.1 + fz.floor() as i32);
        y = surf_h(out.0, out.1);
    }
    out
}

/// The hover ring as its own small RGBA sprite, in output pixels, with
/// its top-left corner in the world canvas.
///
/// Drawn into the frame, the ring moved only when the whole world was
/// rendered again, a few tens of milliseconds a time, so the cursor lagged
/// a fast mouse. As a sprite the terminal can move it on every mouse
/// event while the world redraws at its own pace. Same look as the old
/// in-frame ring: a dark diamond outline on the tile, in the frame's
/// chunky pixels, through the frame's camera.
pub struct Sprite {
    pub px: Vec<u8>,
    pub w: i32,
    pub h: i32,
    pub x: i32,
    pub y: i32,
}

pub fn hover_sprite(
    world: &World,
    player: (i32, i32),
    w: i32,
    h: i32,
    slide: (f32, f32),
    tile: (i32, i32),
) -> Option<Sprite> {
    let view = View::new(world, player, w, h, slide);
    let cam = view.cam;
    // Rendered pixels whose output block lands inside the canvas.
    let (lo_x, lo_y) = view.to_low(0.0, 0.0);
    let (hi_x, hi_y) = view.to_low(w as f32, h as f32);
    let y = walk_h(world, tile.0, tile.1) + 0.035;
    let (dx, dz) = ((tile.0 - player.0) as f32, (tile.1 - player.1) as f32);
    const THICK: f32 = 0.105;
    let quad = |i: f32| {
        [(i, i), (1.0 - i, i), (1.0 - i, 1.0 - i), (i, 1.0 - i)].map(|(u, v)| {
            let p = cam.project(V3::new(dx + u, y, dz + v));
            (p.0, p.1)
        })
    };
    let (outer, inner) = (quad(0.0), quad(THICK));
    let x0 = outer.iter().map(|p| p.0).fold(f32::MAX, f32::min).floor() as i32 - 1;
    let x1 = outer.iter().map(|p| p.0).fold(f32::MIN, f32::max).ceil() as i32 + 1;
    let y0 = outer.iter().map(|p| p.1).fold(f32::MAX, f32::min).floor() as i32 - 1;
    let y1 = outer.iter().map(|p| p.1).fold(f32::MIN, f32::max).ceil() as i32 + 1;
    let (x0, y0) = (x0.max(lo_x.ceil() as i32), y0.max(lo_y.ceil() as i32));
    let (x1, y1) = (x1.min(hi_x.floor() as i32), y1.min(hi_y.floor() as i32));
    if x0 >= x1 || y0 >= y1 {
        return None;
    }
    // Inside a convex quad: on the same side of all four edges.
    let inside = |q: &[(f32, f32); 4], px: f32, py: f32| {
        let mut sign = 0.0f32;
        for k in 0..4 {
            let (a, b) = (q[k], q[(k + 1) % 4]);
            let c = (b.0 - a.0) * (py - a.1) - (b.1 - a.1) * (px - a.0);
            if c != 0.0 {
                if sign != 0.0 && c.signum() != sign {
                    return false;
                }
                sign = c.signum();
            }
        }
        true
    };
    let (sw, sh) = ((x1 - x0) * RES_DIV, (y1 - y0) * RES_DIV);
    let mut px = vec![0u8; (sw * sh * 4) as usize];
    for ly in y0..y1 {
        for lx in x0..x1 {
            let (cx, cy) = (lx as f32 + 0.5, ly as f32 + 0.5);
            if !inside(&outer, cx, cy) || inside(&inner, cx, cy) {
                continue;
            }
            for oy in 0..RES_DIV {
                for ox in 0..RES_DIV {
                    let (sx, sy) = ((lx - x0) * RES_DIV + ox, (ly - y0) * RES_DIV + oy);
                    let i = ((sy * sw + sx) * 4) as usize;
                    px[i..i + 4].copy_from_slice(&[5, 8, 13, 150]);
                }
            }
        }
    }
    let (ox, oy) = view.to_out(x0 as f32, y0 as f32);
    Some(Sprite { px, w: sw, h: sh, x: ox as i32, y: oy as i32 })
}

/// The frame's camera: centred on the player's tile plus the walk
/// slide, at an eye height eased between the tile being left and the
/// one being entered, snapped to the world pixel grid. Shared by
/// `render` and `pick` so a click resolves through exactly the
/// projection that drew the pixel under it. Returns the snap offset and
/// the fraction of a rendered pixel the snap took off, too.
fn view_cam(
    world: &World,
    player: (i32, i32),
    lw: f32,
    lh: f32,
    slide: (f32, f32),
) -> (Cam, (i64, i64), (f32, f32)) {
    MOUNTAIN_SEED.store(world.seed, std::sync::atomic::Ordering::Relaxed);
    let scale = TILE_PX / RES_DIV as f32 / std::f32::consts::SQRT_2;
    let ground = |dx: i32, dz: i32| {
        let (x, z) = (player.0 + dx, player.1 + dz);
        tile_h(world.get_cached(x, z), x, z)
    };
    // Its height is interpolated between the tile being left and the
    // one being entered: snapping to the destination's height the
    // instant the logical tile changes would make the view jolt
    // vertically, which is the exact stutter the slide exists to remove.
    let (slx, slz) = slide;
    let srcf = slx.abs().max(slz.abs()).min(1.0);
    // The tile being left lies the slide's way, however far through
    // the step: rounding the slide pointed back at the current tile for
    // the second half of it, and the eye jumped by half the height step.
    let dir = |s: f32| if s.abs() < 1e-6 { 0 } else { s.signum() as i32 };
    let src = (dir(slx), dir(slz));
    let eye_y = ground(0, 0) * (1.0 - srcf) + ground(src.0, src.1) * srcf;
    let mut cam = Cam::new(lw, lh, scale, V3::new(0.5 + slx, eye_y, 0.5 + slz));
    let (snap, frac) = cam.snap(player);
    (cam, snap, frac)
}

/// Rendered pixels of border round the frame, so the glide never pulls
/// an edge into view.
const MARGIN: i32 = 1;

/// How one frame maps onto the output: its camera, the size of the
/// rendered buffer, and the glide.
///
/// The camera is snapped to the rendered pixel grid so edges do not
/// shimmer, which on its own moves the picture in steps of `RES_DIV`
/// output pixels: coarse enough to read as judder while walking. The
/// snap is a pure translation, so the part it removed is put back at
/// the upscale instead, in whole output pixels. The rendered image is
/// identical between snaps and the whole grid slides over the screen
/// one monitor pixel at a time.
#[derive(Clone, Copy)]
struct View {
    cam: Cam,
    lw: i32,
    lh: i32,
    snap: (i64, i64),
    /// Output pixels the upscale samples ahead by, in x and y.
    glide: (i32, i32),
}

impl View {
    fn new(world: &World, player: (i32, i32), w: i32, h: i32, slide: (f32, f32)) -> Self {
        let r = RES_DIV as f32;
        let m = MARGIN as f32;
        // The centre stays the output's centre; the buffer is the
        // output plus the margin, and one more pixel for the rounding.
        let (fw, fh) = (w.max(1) as f32 / r + 2.0 * m, h.max(1) as f32 / r + 2.0 * m);
        let lw = (w.max(1) + RES_DIV - 1) / RES_DIV + 2 * MARGIN + 1;
        let lh = (h.max(1) + RES_DIV - 1) / RES_DIV + 2 * MARGIN + 1;
        let (cam, snap, (fx, fy)) = view_cam(world, player, fw, fh, slide);
        // The snapped frame is the true one moved by (fx, -fy) rendered
        // pixels, so sampling that far ahead puts it back.
        let glide = ((fx * r).round() as i32, (-fy * r).round() as i32);
        Self { cam, lw, lh, snap, glide }
    }

    /// Output pixel coordinate to rendered pixel coordinate.
    fn to_low(&self, x: f32, y: f32) -> (f32, f32) {
        let r = RES_DIV as f32;
        (
            (x + self.glide.0 as f32) / r + MARGIN as f32,
            (y + self.glide.1 as f32) / r + MARGIN as f32,
        )
    }

    /// Rendered pixel coordinate to output pixel coordinate.
    fn to_out(&self, lx: f32, ly: f32) -> (f32, f32) {
        let r = RES_DIV as f32;
        (
            (lx - MARGIN as f32) * r - self.glide.0 as f32,
            (ly - MARGIN as f32) * r - self.glide.1 as f32,
        )
    }
}

// ---- the frame --------------------------------------------------------

/// How many final pixels one rendered pixel becomes. The scene is
/// rasterised small and point-upscaled; that is what makes the pixels
/// chunky and readable rather than merely small, and it buys back the
/// fill cost of all the detail geometry.
const RES_DIV: i32 = 3;

/// How far a jetty's planks stand above the water they are driven into.
///
/// Shared by the model, by the height the player is drawn standing at,
/// and by the picker. They disagreed once: the picker resolved a click
/// against `tile_h`, which for a Dock is the *water* underneath at
/// 0.08, while the deck is drawn as an object 0.62 higher. Clicking a
/// plank therefore selected whichever water tile happened to lie under
/// the cursor at sea level.
pub const DECK_RISE: f32 = 0.62;

/// Height of what a character stands on at the middle of a tile: the
/// planks on a jetty, the arched deck of a bridge, the ground elsewhere.
fn walk_h(world: &World, x: i32, y: i32) -> f32 {
    let t = world.get_cached(x, y);
    if !matches!(t, Tile::Dock) {
        return tile_h(t, x, y);
    }
    let h = if world.dim == Dimension::Surface {
        crate::world::hydro_at(x, y, world.seed)
    } else {
        crate::hydro::HTile::default()
    };
    if h.deck() {
        bridge::WATER + bridge::deck_rise(&h, 0.5, 0.5)
    } else {
        tile_h(t, x, y) + DECK_RISE
    }
}

/// One rendered pixel, measured in tiles.
///
/// The smallest thing the rasteriser can represent. A feature thinner
/// than this is not a thin feature, it is noise: whether any given pixel
/// centre lands inside it depends on where the camera happens to be
/// between two samples, and the camera slides continuously, so the
/// answer flips every frame and the detail crawls. Mortar joints at a
/// fifth of a pixel and grass blades at two thirds of one were the worst
/// of it. Anything the eye is meant to read as a line is widened to at
/// least this and its contrast dropped to suit, which trades a crisp
/// line nobody can see for a soft one that holds still.
const PX: f32 = RES_DIV as f32 / TILE_PX;

/// One rendered pixel across a member lying on a wall face, in world
/// units.
///
/// `PX` is not that, and the difference is a factor of two. `TILE_PX` is
/// the width of a tile *diamond*, and a diamond is that wide because its
/// two sides are a step in x and a step in z; one world unit of travel
/// along a single axis is only half of it. The same falls out for the
/// vertical, by a different route: a world unit of height is shorter on
/// screen than a world unit on the ground, but a horizontal member on a
/// wall is measured across its slope rather than straight down, and the
/// two corrections very nearly cancel.
///
/// So a feature on a wall needs about twice `PX` whichever way it runs.
/// The window frames asked for `PX` and came out at half a pixel: what
/// reached the screen was a broken bracket and a scatter of loose dots,
/// which is exactly the sub-pixel crawl `PX` exists to prevent.
const PX_WALL: f32 = 2.0 * PX;

/// The depth axis's own component along a horizontal world axis.
///
/// Useful because it converts the other way round from how it looks. Two
/// parallel wall planes a distance `d` apart are `d / RAY_H` apart *in
/// depth*, not `d * RAY_H`: a view ray crosses them obliquely, so
/// sinking something into a wall costs almost twice as much depth as the
/// recess is thick. Reading that backwards is how the window panes came
/// to be three times over the budget below.
const RAY_H: f32 = 0.586;

/// How far an opening may sink into a wall and still be seen.
///
/// The courses leave a hole for a window, but the solid backing behind
/// them runs straight across, so a recessed pane is drawn against that
/// backing and has to win the depth test with it. `quad_behind` pushes
/// the backing away by `BACKING_BIAS`, and that push is the whole budget
/// a recess has to spend. Every window in the game was sunk about three
/// times past it and simply was not drawn, which is why a facade read as
/// unbroken masonry with a few stray frame pixels on it. Half the budget
/// is taken here, so the margin survives whatever the backing does next.
///
/// Spending less costs the look nothing, because the recess is not a
/// visible cue in the first place: a centimetre of depth is a fortieth
/// of a pixel of parallax at this camera. What says "set into the wall"
/// is the frame standing proud of the courses and the shadow painted
/// across the head of the opening, both of which are below.
const RECESS: f32 = BACKING_BIAS * RAY_H * 0.5;

// ---- the sun ----------------------------------------------------------
//
// One sun vector drives the whole frame: the diffuse term, the height
// field's own shadow march, and the footprint every prop throws on the
// ground. They cannot be allowed to disagree, which is why the sun is
// solved once here from the clock and then only ever read.

/// The colour a flat surface takes from the sky once it is wet enough
/// to return it.
///
/// Shared by the rim of light along a swell crest and by a puddle on
/// land, because they are the same thing: a sheet of water handing back
/// the sky instead of the ground under it. One constant, so a puddle at
/// the lake's edge and the lake itself are never reflecting two
/// different skies.
const SKY_RIM: [f32; 3] = [0.46, 0.62, 0.74];

/// Game hours the sun is above the horizon.
const SUN_RISE: f32 = 5.5;
const SUN_SET: f32 = 18.5;
/// Azimuth at sunrise and at sunset, in radians from world east toward
/// world south.
///
/// Not the full half circle, and not centred on it either, because the
/// camera does not turn. A sun at 45 degrees sits over the viewer's
/// shoulder: the scene is flatly front lit and every shadow in it runs
/// straight up the screen, hidden behind the thing that threw it. The
/// swept range puts the sun across the view instead, so a shadow always
/// runs somewhere the camera can see it: up and to the right first
/// thing, square across the picture at midday, and down toward the
/// camera as the light goes.
const SUN_AZ_RISE: f32 = 0.96;
const SUN_AZ_SET: f32 = 3.40;
/// Elevation at the ends of the day and at noon, in radians. The low end
/// is where the old fixed sun sat, so first and last light are lit
/// exactly as the whole day used to be and only the middle of the day
/// gains a higher sun with shorter shadows.
const SUN_EL_LOW: f32 = 0.345;
const SUN_EL_HIGH: f32 = 0.70;

/// Direction *toward* the sun at this hour, and how far it is above the
/// horizon as a 0..1 fade.
///
/// Azimuth sweeps east to west across the daylight hours and carries on
/// round through the night, so it is continuous at both ends of the day
/// and at midnight; elevation arcs with it, lowest at the ends and
/// highest at noon. Between them that is the whole day cycle: shadows
/// swing round from pointing up-left at breakfast to down-right at
/// supper, and stretch out as the sun drops.
///
/// The second return is the only thing standing between this and a
/// midnight full of shadows cast by a sun that is not there. It is zero
/// at night, and everything that depends on the sun *having* a
/// direction is scaled by it, so the shadows thin out over the hour
/// around dusk rather than snapping off or swinging through their own
/// casters as the sun crosses the horizon.
fn sun_arc(hour: f32) -> (V3, f32) {
    use std::f32::consts::PI;
    let h = hour.rem_euclid(24.0);
    let day = SUN_SET - SUN_RISE;
    let (az, el) = if (SUN_RISE..=SUN_SET).contains(&h) {
        let t = (h - SUN_RISE) / day;
        (
            SUN_AZ_RISE + (SUN_AZ_SET - SUN_AZ_RISE) * t,
            SUN_EL_LOW + (SUN_EL_HIGH - SUN_EL_LOW) * (PI * t).sin(),
        )
    } else {
        // Below the horizon the elevation is held at the low end rather
        // than allowed to go negative. A negative elevation would invert
        // every shadow in the frame - each one swinging through its own
        // caster to the lit side - over the minutes either side of
        // sunset, which is far worse than no shadow at all.
        let n = if h > SUN_SET {
            h - SUN_SET
        } else {
            h + 24.0 - SUN_SET
        };
        let t = n / (24.0 - day);
        (
            SUN_AZ_SET + (SUN_AZ_RISE + 2.0 * PI - SUN_AZ_SET) * t,
            SUN_EL_LOW,
        )
    };
    // The evening keeps its shadows well past sunset and loses them
    // slowly. Fading them out over the last hour of daylight left a long
    // dusk that was lit like noon with nothing casting, which reads as
    // flat rather than as late. They go soft as they go: see `Throw`.
    let up =
        smoothab(SUN_RISE - 0.3, SUN_RISE + 1.3, h).min(smoothab(SUN_SET + 2.4, SUN_SET + 0.5, h));
    let (se, ce) = el.sin_cos();
    (V3::new(az.cos() * ce, se, az.sin() * ce), up)
}

/// How the sun turns a point in the air into a patch of shade on the
/// floor. Solved once a frame, because every prop in the view needs it
/// and it depends on nothing but the sun.
#[derive(Clone, Copy)]
struct Throw {
    /// Unit horizontal direction a shadow runs, i.e. away from the sun.
    dx: f32,
    dz: f32,
    /// Tiles of shadow per unit of height, `1/tan(elevation)`.
    reach: f32,
    /// How much longer than it is wide the shadow of a sphere comes out,
    /// `1/sin(elevation)`.
    stretch: f32,
    /// How blurred the edge of a shadow is, 0 in full day to 1 at the end
    /// of dusk. A low sun through a lot of air is a wide, weak source.
    soft: f32,
}

impl Throw {
    fn new(sun_dir: V3) -> Self {
        Self::at(sun_dir, 12.0)
    }

    fn at(sun_dir: V3, hour: f32) -> Self {
        let h = hour.rem_euclid(24.0);
        let soft = smoothab(SUN_SET - 2.2, SUN_SET + 1.4, h).max(smoothab(SUN_RISE + 1.6, SUN_RISE - 0.2, h) * 0.6);
        let horiz = (sun_dir.x * sun_dir.x + sun_dir.z * sun_dir.z)
            .sqrt()
            .max(1e-3);
        // Capped. The exact answer at a sun on the horizon is a shadow
        // several screens long, which costs real fill and reads as a
        // smear rather than as a shadow.
        const MAX_REACH: f32 = 3.4;
        let reach = (horiz / sun_dir.y.max(1e-3)).min(MAX_REACH);
        Self {
            dx: -sun_dir.x / horiz,
            dz: -sun_dir.z / horiz,
            reach,
            stretch: (1.0 + reach * reach).sqrt(),
            soft,
        }
    }
}

/// How far past the terminator the diffuse term is carried.
///
/// Plain `max(0, n.l)` says a surface one degree past square to the sun
/// receives nothing at all, which is only true of a point light in a
/// vacuum. The sun has a disc, the air in front of a face scatters into
/// it, and at this facet size one quad stands in for a whole wall. The
/// visible consequence of pretending otherwise was that every face the
/// sun missed dropped to bare ambient in one step.
const WRAP: f32 = 0.30;

/// Wrapped lambert. Still zero on the far side, so a dark face is still
/// a dark face; what it is not is a cliff edge at exactly square-on.
fn wrapped(ndl: f32) -> f32 {
    ((ndl + WRAP) * (1.0 / (1.0 + WRAP))).max(0.0)
}

/// Shadow test: march the tile height field toward the sun and ask
/// whether anything rises above the ray. Exact for a height field, and a
/// fraction of the cost of a shadow map at this scale. The ray climbs by
/// the sun's real slope, so a wall's shadow is as long as the sun is low
/// - which is where almost all of the relief in the picture comes from.
///
/// The march runs *up* the sun vector, not down it. It used to run down
/// it, which put every bank's and every wall's shadow on the lit side of
/// the thing casting it; at the fixed sun the renderer used to have that
/// was merely odd, but with a sun that moves it would read as the
/// shadows sliding the wrong way round over the day.
///
/// `soft` is `Throw::soft`: toward dusk an edge ramps in over more of
/// the ray's height, so a march shadow blurs with the footprints.
#[allow(clippy::too_many_arguments)]
fn shadowed<F: Fn(i32, i32) -> usize>(
    hgt: &[f32],
    at: &F,
    radius: i32,
    dx0: i32,
    dy0: i32,
    top: f32,
    sun_dir: V3,
    soft: f32,
) -> f32 {
    let gain = 3.0 / (1.0 + 2.0 * soft);
    let horiz = (sun_dir.x * sun_dir.x + sun_dir.z * sun_dir.z)
        .sqrt()
        .max(1e-3);
    let slope = sun_dir.y / horiz;
    let sx_step = sun_dir.x / horiz;
    let sz_step = sun_dir.z / horiz;
    let mut occ = 0.0f32;
    for s in 1..=16 {
        let d = s as f32 * 0.8;
        let sx = (dx0 as f32 + sx_step * d).round() as i32;
        let sz = (dy0 as f32 + sz_step * d).round() as i32;
        if sx < -radius || sx > radius || sz < -radius || sz > radius {
            break;
        }
        // Never let a column shadow itself. The field carries the top of
        // whatever stands on a tile, and the first couple of steps still
        // round back onto the tile the ray left, which put every rampart
        // and every crag inside its own shadow.
        if sx == dx0 && sz == dy0 {
            continue;
        }
        let ray = top + slope * d;
        let blocker = hgt[at(sx, sz)];
        if blocker > ray {
            // Softer with distance: a far blocker gives a diffuse
            // penumbra, a near one a hard edge.
            let hardness = 1.0 - (d / 14.0).min(0.75);
            occ = occ.max(hardness * ((blocker - ray) * gain).min(1.0));
        }
    }
    occ
}

// ---- the sea's direction ---------------------------------------------
//
// The swell has one direction for the whole world, because a swell is
// made by one weather system a long way off. Everything else about the
// sea is a local modulation of that one train: depth changes its height
// and steepness, headlands shelter it, whirlpools bend it. Nothing local
// is allowed to decide which way it runs, which is exactly the rule the
// old distance-to-shore model broke.

/// Unit vector the swell travels along.
const SWELL_DIR: (f32, f32) = (-0.3420, -0.9397);
/// The crest line, at right angles to it.
const CREST_DIR: (f32, f32) = (-0.9397, 0.3420);
/// The swell's spectrum: one row per train, as (angle off `SWELL_DIR` in
/// radians, wavenumber relative to the main train, amplitude).
///
/// Five of them, because the number of components is the whole difference
/// between a sea and a plot of a sine. One sine is a metronome; two still
/// beat with an audible period, which is what the model used to be and
/// what read as "clear sine waves". Five with incommensurate wavenumbers
/// never come back into step.
///
/// What the five are *for* is the part that was wrong before. Put a
/// quarter of the energy out at up to forty-nine degrees off the run and
/// the sum is a saturated wind sea: steep, short-crested, every crest
/// broken within a couple of tiles of where it started. Open ocean is
/// not that. It is groundswell, made by a storm a long way off, and what
/// survives the trip is long, low and very nearly unidirectional.
///
/// So the table is read as two parts. The first three rows are the swell
/// proper: all but a fortieth of the energy, none of it more than ten
/// degrees off the run, and the first two beat against each other over
/// about seventeen tiles, which is what makes the sea arrive in sets
/// instead of as one endless corrugation. The last two are chop, fanned
/// wide on purpose and held to an eighth of the amplitude and less: they
/// ride on the swell as texture and are never the thing the eye follows.
///
/// The ratios are deliberately not harmonic: harmonics phase-lock into
/// one repeating steep shape instead of wandering.
///
/// Nothing shorter than this belongs in the table. The terrain lattice is
/// half a tile, so a train with a wavelength under about one and a third
/// tiles cannot be carried by the mesh, and painting it into the colour
/// alone would put foam where there is no crest. Against `SWELL_K` below
/// the five come out at 7.3, 5.1, 3.2, 2.1 and 1.4 tiles.
const SWELL_SPEC: [(f32, f32, f32); 5] = [
    (0.000, 1.00, 1.00),
    (0.105, 1.42, 0.44),
    (-0.165, 2.27, 0.26),
    (0.620, 3.46, 0.150),
    (-0.980, 5.21, 0.095),
];

/// Wavenumber and angular frequency of the main train. Everything in
/// `SWELL_SPEC` is relative to these.
///
/// A wavelength of seven and a third tiles, against five and a half
/// before. Crest spacing is most of what separates a swell from chop,
/// and at the old figure the dominant train was itself short enough to
/// read as wind sea however the rest of the table was weighted.
///
/// The frequency falls with it rather than staying put. In deep water
/// omega goes as the square root of the wavenumber, so a longer wave is a
/// longer *period* as well: holding omega while the wave grew would have
/// given a long swell running at the speed of chop, which is the one
/// thing that would have given the retune away in motion.
const SWELL_K: f32 = 0.86;
const SWELL_W: f32 = 1.34;

/// Scale from the raw spectrum sum to the -1..1 the crest profile wants,
/// and the mean of that profile at each end of its range.
///
/// The scale is *not* one over the sum of the amplitudes. That is the
/// theoretical maximum of the sum and it is almost never reached: five
/// trains with independent phases add up to something very nearly
/// Gaussian, which is what the elevation of a real sea is, so normalising
/// by the maximum leaves the whole surface hovering around mid height
/// with no crests in it at all. It is normalised by the standard
/// deviation instead, at a width that puts a few percent of the surface
/// against the rails - and against the top rail is exactly where a crest
/// is.
///
/// The two means are what `relief` subtracts to stop mean sea level from
/// climbing as the swell grows. They are measured rather than derived
/// because of that clipping, which has no closed form; measured once,
/// over a fixed sweep of hashed phases, so the answer is one number that
/// is the same in every frame and every run and that follows the table
/// above if the table is ever retuned.
fn crest_norm() -> (f32, f32, f32) {
    static M: std::sync::OnceLock<(f32, f32, f32)> = std::sync::OnceLock::new();
    *M.get_or_init(|| {
        let a2: f32 = SWELL_SPEC.iter().map(|t| t.2 * t.2).sum();
        let norm = 1.0 / (1.70 * (a2 * 0.5).sqrt());
        const N: i32 = 4096;
        let (mut s1, mut s4) = (0.0f64, 0.0f64);
        for i in 0..N {
            let mut e = 0.0f32;
            for (n, t) in SWELL_SPEC.iter().enumerate() {
                e += t.2 * (hf(i, n as i32, 0x5EED) * std::f32::consts::TAU).sin();
            }
            let u = (0.5 + 0.5 * e * norm).clamp(0.0, 1.0);
            s1 += u as f64;
            s4 += (u * u * u * u) as f64;
        }
        (norm, (s1 / N as f64) as f32, (s4 / N as f64) as f32)
    })
}

/// Is the tile at the centre of a coarse fetch cell water? Remembered
/// across frames.
///
/// The fetch field has to see a long way outside the view, and a tile
/// lookup out there is a cold one: the world's own tile cache gets filled
/// with what is on screen, these points are not, and so they re-ran the
/// generator every single frame. Measured, that one line cost more than
/// everything else in the field put together and about as much as the
/// whole ground mesh.
///
/// A direct-mapped table of packed (tag, answer), read and written with
/// relaxed atomics and no lock, because a collision only costs one
/// recomputation of a value that cannot differ. Keyed on the dimension as
/// well as the cell, because the dimensions are different maps.
///
/// Never invalidated. The only tile changes the game makes are a chest
/// becoming sand and a chopped tree becoming whatever was under it, and
/// the second of those can uncover water at a lake's very edge: so the
/// answer for one cell in a few thousand can go stale, and all that does
/// is leave the fetch at that cell four tiles out of date on a quantity
/// that is a soft switch between a pond and an ocean.
fn cell_is_wet(world: &World, wx: i32, wz: i32) -> bool {
    use std::sync::atomic::{AtomicU64, Ordering};
    const BITS: usize = 15;
    static CELLS: std::sync::OnceLock<Vec<AtomicU64>> = std::sync::OnceLock::new();
    let t = CELLS.get_or_init(|| (0..1usize << BITS).map(|_| AtomicU64::new(0)).collect());
    let key = ((wx as u32 as u64) | ((wz as u32 as u64) << 32)) ^ ((world.dim as u64) << 60);
    let mut h = key;
    h ^= h >> 33;
    h = h.wrapping_mul(0xff51_afd7_ed55_8ccd);
    h ^= h >> 33;
    let idx = (h as usize) & ((1usize << BITS) - 1);
    // Tag above, a valid bit and the answer in the bottom two.
    let tag = (h >> 16) << 2;
    let slot = t[idx].load(Ordering::Relaxed);
    if slot & !3 == tag && slot & 2 != 0 {
        return slot & 1 != 0;
    }
    let wet = tile_h(world.get_cached(wx, wz), wx, wz) < 0.2;
    t[idx].store(tag | 2 | wet as u64, Ordering::Relaxed);
    wet
}

/// What the sea is doing at one point. One struct because the mesh, the
/// foam and the breakers all have to be reading the same answer.
#[derive(Clone, Copy)]
struct Sea {
    /// Surface height 0..1, crest at 1.
    h: f32,
    /// How far the wave has shoaled: 0 in deep water, 1 at the break.
    shoal: f32,
    /// Mean of `h` over a whole wave here, which is what the height field
    /// subtracts to keep mean sea level from climbing as the swell grows.
    /// It lives in the struct because it depends on the crest shape, and
    /// the crest shape varies from place to place.
    mid: f32,
    /// How much swell reaches here at all: exposure times the set.
    strength: f32,
    /// How deep inside a whirlpool, 0..1. Drives the eye's depression and
    /// the foam that spirals into it.
    swirl: f32,
}

/// A whirlpool: where its eye is, how wide, and which way it turns.
#[derive(Clone, Copy)]
struct Vortex {
    x: f32,
    z: f32,
    r: f32,
    spin: f32,
}

/// Spacing of the lattice whirlpools are drawn on, in tiles.
const VCELL: i32 = 38;
/// Largest eye radius a cell can roll.
const VR_MAX: f32 = 9.5;

/// Whirlpools in and around the view.
///
/// Placement hashes the lattice cell, so a vortex belongs to the world
/// rather than to the frame: walk away and back and it is in the same
/// place, the same size, turning the same way. Collected once per frame
/// and handed to the wave model as a short list, because the sea is
/// sampled tens of thousands of times a frame and a per-sample search
/// over candidate cells would cost more than the rest of the model put
/// together. The list is almost always empty.
fn vortices(world: &World, player: (i32, i32), reach: i32) -> Vec<Vortex> {
    let mut out: Vec<Vortex> = Vec::new();
    let cx0 = (player.0 - reach).div_euclid(VCELL);
    let cx1 = (player.0 + reach).div_euclid(VCELL);
    let cz0 = (player.1 - reach).div_euclid(VCELL);
    let cz1 = (player.1 + reach).div_euclid(VCELL);
    for cz in cz0..=cz1 {
        for cx in cx0..=cx1 {
            // Sparse: most of the sea is just sea.
            if r01(cx, cz, 0x7071) > 0.34 {
                continue;
            }
            let r = 5.0 + (VR_MAX - 5.0) * r01(cx, cz, 0x7072);
            let jx = 0.18 + 0.64 * r01(cx, cz, 0x7073);
            let jz = 0.18 + 0.64 * r01(cx, cz, 0x7074);
            let x = (cx * VCELL) as f32 + VCELL as f32 * jx;
            let z = (cz * VCELL) as f32 + VCELL as f32 * jz;
            // It needs sea room. A vortex half on a beach reads as a hole
            // dug in the sand, so probe the rim as well as the eye and
            // drop the whole thing if any of it is aground. Eight probes
            // of a cached tile lookup, a handful of times a frame.
            let wet = |dx: f32, dz: f32| {
                let (tx, tz) = ((x + dx).round() as i32, (z + dz).round() as i32);
                tile_h(world.get_cached(tx, tz), tx, tz) < 0.2
            };
            let e = r * 1.2;
            let d = e * 0.707;
            if !(wet(0.0, 0.0)
                && wet(e, 0.0)
                && wet(-e, 0.0)
                && wet(0.0, e)
                && wet(0.0, -e)
                && wet(d, d)
                && wet(d, -d)
                && wet(-d, d)
                && wet(-d, -d))
            {
                continue;
            }
            let spin = if r01(cx, cz, 0x7075) < 0.5 { -1.0 } else { 1.0 };
            out.push(Vortex { x, z, r, spin });
        }
    }
    out
}

/// What the weather is doing, as the renderer needs it.
///
/// Plain numbers, never the `Weather` enum. A biome's chance of sleet is
/// not a rendering concern, and a renderer that matched on the enum
/// would have to be edited every time the gameplay table gained a
/// state; weather.rs answers these four questions instead and main.rs
/// carries the answers across. `wind` set that pattern when the mill
/// sails needed it and the rest followed it in.
///
/// All four are 0 for "none of this" and 1 for the worst a day can
/// throw, so a storm is the same 1 to everything that reads one.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Air {
    /// How hard the air is moving. Turns the mill sails, and leans the
    /// rain.
    pub wind: f32,
    /// How hard liquid water is falling. Drives the streaks and the
    /// rings where it lands. Below zero is "stopped a moment ago": see
    /// `rain_trend`.
    pub rain: f32,
    /// How hard snow is falling. Shares the streak pass with rain and
    /// none of its numbers: see `Weather::snow`.
    pub snow: f32,
    /// How murky the air is. Mixes the frame toward one pale colour by
    /// depth, so what is far off goes first: fog, and the whiteout half
    /// of a blizzard.
    pub haze: f32,
    /// How soaked the ground is. Its own figure, not `rain`: ground
    /// takes a while to wet through and longer to dry, so puddles come
    /// up over a shower and linger after it instead of flashing on and
    /// off with the weather. See `App::step_air`.
    pub wet: f32,
    /// How fast `rain` and `snow` are changing, per tick. A drop is
    /// drawn only if it would have been falling at the amount there was
    /// when it set off, so a shower that is easing off stops starting
    /// new drops and lets the ones in the air land, rather than
    /// deleting them mid-fall.
    pub rain_trend: f32,
    pub snow_trend: f32,
}

impl Air {
    /// Weather that is doing nothing but blowing. The still-life case,
    /// and what every dump that is not about the weather asks for.
    pub const fn wind(wind: f32) -> Self {
        Self {
            wind,
            rain: 0.0,
            snow: 0.0,
            haze: 0.0,
            wet: 0.0,
            rain_trend: 0.0,
            snow_trend: 0.0,
        }
    }
}

/// Render the overworld into an RGBA canvas, centred on the player.
///
/// `sun` is the world light as a plain multiplier, so the existing day
/// cycle drives the diorama's lighting without a second source of truth.
///
/// `hour` is the hour of day, 0..24 and fractional. The colour of the
/// light already comes from `sun`, but the *direction* cannot be recovered
/// from a colour (dawn and dusk are nearly the same tint, and weather dims
/// it), so the clock is handed over separately and `sun_arc` turns it into
/// a position in the sky. That is what makes a shadow swing round and
/// stretch out over the day instead of being painted on at a fixed angle.
///
/// `phase` is animation time, measured in simulation ticks but
/// *continuous*: the integer part is the tick and the fraction is how far
/// through it this frame falls. Everything that moves was written against
/// the tick, so the unit is unchanged and so is the speed of the motion;
/// what changes is that the swell can now be drawn at any instant between
/// two ticks instead of only on them. It is f64 because a long session
/// accumulates a lot of ticks and an f32 would quietly stop resolving the
/// fraction after a few hours.
///
/// `air` is the day's weather, reduced to the handful of numbers that
/// change the picture: see `Air`. It sits after `phase` on purpose,
/// where the lone `wind` it grew out of sat: `hour` is the other float
/// of the three and two adjacent ones are two that can be handed over
/// the wrong way round and still compile.
#[allow(clippy::too_many_arguments)]
#[allow(clippy::too_many_arguments)]
pub fn render(
    world: &World,
    player: (i32, i32),
    w: i32,
    h: i32,
    sun: (f32, f32, f32),
    hour: f32,
    phase: f64,
    air: Air,
    marks: Marks,
) -> Canvas {
    let mut px = vec![0u8; (w.max(0) * h.max(0) * 4) as usize];
    render_into(&mut px, world, player, w, h, sun, hour, phase, air, marks);
    Canvas { w, h, px }
}

/// `render`, into a caller's RGBA buffer of `w * h * 4` bytes: the frame
/// the terminal reads, so the finished picture is written exactly once.
#[allow(clippy::too_many_arguments)]
pub fn render_into(
    out: &mut [u8],
    world: &World,
    player: (i32, i32),
    w: i32,
    h: i32,
    sun: (f32, f32, f32),
    hour: f32,
    phase: f64,
    air: Air,
    marks: Marks,
) {
    assert_eq!(out.len(), (w.max(0) * h.max(0) * 4) as usize);
    let wind = air.wind;
    let prof = std::env::var_os("FISHCLI_ISO_PROF").is_some();
    let mut t0 = std::time::Instant::now();
    let spiking = crate::spike::on();
    let mut lap = |name: &'static str| {
        if prof || spiking {
            let ms = t0.elapsed().as_secs_f64() * 1000.0;
            if prof {
                eprintln!("  {name}: {ms:.2} ms");
            }
            if spiking {
                crate::spike::lap(name, ms as f32);
            }
            t0 = std::time::Instant::now();
        }
    };
    let view = View::new(world, player, w, h, marks.slide);
    let (lw, lh) = (view.lw, view.lh);

    let sky = [0.035, 0.042, 0.068];
    let mut t = Target::new(lw, lh, sky);
    // The builders seal their meshes for these, so binning is free.
    let (fill_bands, shadow_bands) = (t.bands(FILL_PW), t.bands(SHADOW_PW));

    // Pixels across one tile diamond, in low-res pixels.
    let tile_px = TILE_PX / RES_DIV as f32;
    let scale = tile_px / std::f32::consts::SQRT_2;

    // Tile window that can touch the view. Derived from the projection
    // rather than guessed: a step in x or z moves the screen by
    // cos45*scale horizontally and cos45*sin(pitch)*scale vertically.
    let sp = PITCH.sin();
    let hx = (lw as f32 / (2.0 * 0.7071 * scale)) as i32 + 3;
    let hy = (lh as f32 / (2.0 * 0.7071 * sp * scale)) as i32 + 7;
    // The screen corners are the farthest any tile on screen gets: a
    // corner sits hx/2 + hy/2 tiles out along one ground axis. Two more
    // for the walk, which slides the eye up to a tile off the player's
    // own. It used to be max(hx, hy) capped at 50, and the cap is what
    // left the corners of a large window empty.
    let radius = (hx + hy + 1) / 2 + 2;

    let span = (radius * 2 + 1) as usize;
    let at = |dx: i32, dy: i32| -> usize {
        ((dy.clamp(-radius, radius) + radius) as usize) * span
            + (dx.clamp(-radius, radius) + radius) as usize
    };
    // ---- biome lattice ------------------------------------------------
    //
    // Built before the tile pass because every worker reads it, and
    // serially because it is a few hundred samples against ten thousand
    // tiles.
    let blat = BiomeLattice::new(
        player,
        radius,
        world.seed,
        world.dim == crate::world::Dimension::Surface,
    );
    let bfx = |wxf: f32, wzf: f32| -> BiomeFx { blat.at(wxf, wzf) };

    // The tile window depends on nothing but the player's tile, the
    // view radius and the world, so between steps it is the same window
    // frame after frame. Kept from the last frame and rebuilt only when
    // one of those moves; the world's cache generation covers a chopped
    // tree or an opened chest.
    let win_key = (player, radius, world.seed, world.dim, crate::world::world_get_gen());
    let mut win = TILE_WIN.with(|c| c.take()).unwrap_or_default();
    let fresh = win.key != Some(win_key);
    let n = span * span;
    if fresh {
        win.key = Some(win_key);
        win.hgt.resize(n, 0.0);
        win.occh.resize(n, 0.0);
        win.cragh.resize(n, 0.0);
        win.col.resize(n, [0.0; 3]);
        win.surf.resize(n, Surf::Plain);
        win.tiles.resize(n, Tile::Grass);
        win.road.resize(n, None);
        win.folk.resize(n, None);
        win.flow.resize(n, crate::hydro::HTile::default());
    }
    let TileWin {
        hgt: ref mut hgt,
        occh: ref mut occh,
        cragh: ref mut cragh,
        col: ref mut col,
        surf: ref mut surf,
        tiles: ref mut tiles,
        road: ref mut road,
        folk: ref mut folk,
        flow: ref mut flow,
        dist: ref mut wdist,
        expo: ref mut wexpo,
        fet: ref mut wfet,
        vbase: ref mut wvbase,
        sbase: ref mut wsbase,
        ..
    } = win;
    if fresh {
        (
            hgt.par_chunks_mut(span),
            occh.par_chunks_mut(span),
            cragh.par_chunks_mut(span),
            col.par_chunks_mut(span),
            surf.par_chunks_mut(span),
            tiles.par_chunks_mut(span),
            road.par_chunks_mut(span),
            folk.par_chunks_mut(span),
            flow.par_chunks_mut(span),
        )
            .into_par_iter()
            .enumerate()
            .for_each(|(j, (hgt, occh, cragh, col, surf, tiles, road, folk, flow))| {
                let wy = player.1 - radius + j as i32;
                for dx in 0..span {
                    let wx = player.0 - radius + dx as i32;
                    let tl = world.get_cached(wx, wy);
                    folk[dx] = crate::npc::npc_at_dim(wx, wy, world.dim, world.seed);
                    let (_, c, sf) = tile_look(tl);
                    // Ground takes its palette from the biome, read at the
                    // tile centre. The tile keeps its own brightness
                    // relative to open grass, which is how the floor of a
                    // wood stays a shade darker than the field beside it
                    // once both have been recoloured.
                    let c = if takes_biome(sf) {
                        let g = bfx(wx as f32 + 0.5, wy as f32 + 0.5).ground;
                        let k = luma(c) / luma(tile_look(Tile::Grass).1);
                        [g[0] * k, g[1] * k, g[2] * k]
                    } else {
                        c
                    };
                    hgt[dx] = tile_h(tl, wx, wy);
                    occh[dx] = solid_h(tl, wx, wy);
                    cragh[dx] = hgt[dx] + crag_h(tl);
                    // Rock takes its colour from height: dark scree at the
                    // foot, banded strata above it, pale at the crest.
                    let c = if matches!(tl, Tile::Mountain | Tile::MountainSnow) {
                        let e = hgt[dx];
                        let k = (e / crate::world::MOUNTAIN_PEAK).clamp(0.0, 1.0);
                        let band = 0.5 + 0.5 * (e * 3.1 + r01(wx / 4, wy / 4, 0x5712) * 2.0).sin();
                        let rock = [
                            0.22 + 0.17 * k + 0.06 * band,
                            0.23 + 0.17 * k + 0.05 * band,
                            0.27 + 0.17 * k + 0.05 * band,
                        ];
                        if tl == Tile::MountainSnow {
                            let m = ((e - 7.4) / 2.6).clamp(0.0, 1.0);
                            [
                                rock[0] + (0.80 - rock[0]) * (0.55 + 0.45 * m),
                                rock[1] + (0.83 - rock[1]) * (0.55 + 0.45 * m),
                                rock[2] + (0.88 - rock[2]) * (0.55 + 0.45 * m),
                            ]
                        } else {
                            rock
                        }
                    } else {
                        c
                    };
                    col[dx] = jit(c, wx, wy, 0xA11C, 0.09);
                    surf[dx] = sf;
                    flow[dx] = if sf == Surf::Water && world.dim == Dimension::Surface {
                        crate::world::hydro_at(wx, wy, world.seed)
                    } else {
                        crate::hydro::HTile::default()
                    };
                    tiles[dx] = tl;
                    road[dx] = (tl == Tile::Path && world.dim == Dimension::Surface)
                        .then(|| crate::world::road_at(wx, wy))
                        .flatten();
                }
            });
    }
    let (hgt, occh, cragh, col, surf, tiles, road, folk, flow) =
        (&*hgt, &*occh, &*cragh, &*col, &*surf, &*tiles, &*road, &*folk, &*flow);

    lap("tiles");
    // Whirlpools that can reach the view. `VR_MAX` of slack so one whose
    // eye is just off the window still swirls the water that is on it.
    let vort = vortices(world, player, radius + VR_MAX as i32 + 2);

    // Distance from every tile to the nearest dry land, in tiles, by a
    // two-pass chamfer over the sampled window.
    //
    // The surf needs to know how far offshore it is and the wetness blend
    // cannot tell it: at a cliffed coast the land-to-sea transition
    // happens inside a single tile, so every bit of water, right up to
    // the rock, reads as "fully sea". Gating foam on wetness alone put it
    // on the cliff faces instead of on the water.
    const DMAX: f32 = 9.0;
    if fresh {
        let mut dist = vec![0.0f32; span * span];
        for (k, d) in dist.iter_mut().enumerate() {
            *d = if hgt[k] < 0.2 { DMAX } else { 0.0 };
        }
        for j in 0..span {
            for i in 0..span {
                let k = j * span + i;
                if dist[k] == 0.0 {
                    continue;
                }
                let mut d = dist[k];
                if i > 0 {
                    d = d.min(dist[k - 1] + 1.0);
                }
                if j > 0 {
                    d = d.min(dist[k - span] + 1.0);
                    if i > 0 {
                        d = d.min(dist[k - span - 1] + 1.41);
                    }
                    if i + 1 < span {
                        d = d.min(dist[k - span + 1] + 1.41);
                    }
                }
                dist[k] = d;
            }
        }
        for j in (0..span).rev() {
            for i in (0..span).rev() {
                let k = j * span + i;
                if dist[k] == 0.0 {
                    continue;
                }
                let mut d = dist[k];
                if i + 1 < span {
                    d = d.min(dist[k + 1] + 1.0);
                }
                if j + 1 < span {
                    d = d.min(dist[k + span] + 1.0);
                    if i + 1 < span {
                        d = d.min(dist[k + span + 1] + 1.41);
                    }
                    if i > 0 {
                        d = d.min(dist[k + span - 1] + 1.41);
                    }
                }
                dist[k] = d.min(DMAX);
            }
        }
        // Bilinear read of that field at an arbitrary local point.
        *wdist = dist;
    }
    let dist: &[f32] = wdist;
    let shore = |fx: f32, fz: f32| -> f32 {
        let gx = fx - 0.5;
        let gz = fz - 0.5;
        let i0 = gx.floor() as i32;
        let j0 = gz.floor() as i32;
        let u = gx - i0 as f32;
        let v = gz - j0 as f32;
        let g = |di: i32, dj: i32| dist[at(i0 + di, j0 + dj)];
        let l = |a: f32, b: f32, t: f32| a + (b - a) * t;
        l(l(g(0, 0), g(1, 0), u), l(g(0, 1), g(1, 1), u), v)
    };

    // How exposed each tile is to the swell, from the gradient of the
    // distance field: it points away from land, so dotting it with the
    // swell direction says whether this stretch of coast faces the
    // weather or hides behind it. Precomputed per tile because the four
    // extra `shore` reads it needed were among the most-called things in
    // the frame, and because exposure varies on the scale of a coastline,
    // not of a vertex.
    if fresh {
        *wexpo = {
            let mut v = vec![1.0f32; span * span];
            for dy in -radius..=radius {
                for dx in -radius..=radius {
                    let gx = dist[at(dx + 1, dy)] - dist[at(dx - 1, dy)];
                    let gz = dist[at(dx, dy + 1)] - dist[at(dx, dy - 1)];
                    let gl = (gx * gx + gz * gz).sqrt().max(1e-4);
                    // Negative dot means the outward direction opposes the
                    // swell, i.e. the swell runs into this piece of coast.
                    let facing = (gx * SWELL_DIR.0 + gz * SWELL_DIR.1) / gl;
                    // Hard contrast on purpose. With one swell direction the
                    // only thing left that can still ring an isolated rock
                    // is the foam, which is gated on distance to shore and
                    // so is radial; starving the lee is what stops the back
                    // of the rock getting the same white collar as the face.
                    // Floored above zero all the same: a lee shore is
                    // sheltered, not dead, and a coast with no white water
                    // at all looks wrong.
                    v[at(dx, dy)] = 0.24 + 0.94 * smoothab(0.70, -0.55, facing);
                }
            }
            v
        };
    }
    let expo: &[f32] = wexpo;
    let expo_at = |fx: f32, fz: f32| -> f32 {
        let (gx, gz) = (fx - 0.5, fz - 0.5);
        let (i0, j0) = (gx.floor() as i32, gz.floor() as i32);
        let (u, v) = (gx - i0 as f32, gz - j0 as f32);
        let g = |di: i32, dj: i32| expo[at(i0 + di, j0 + dj)];
        let l = |a: f32, b: f32, t: f32| a + (b - a) * t;
        l(l(g(0, 0), g(1, 0), u), l(g(0, 1), g(1, 1), u), v)
    };

    // ---- fetch: how much open water feeds a point --------------------
    //
    // A pond is not a sea, and nothing a single tile knows can tell them
    // apart. A point ten tiles off a beach and a point in the middle of a
    // twenty-tile lake both read "water, ten tiles from the nearest dry
    // land", so both used to get the same ocean swell and every puddle in
    // the world was as rough as the coast.
    //
    // What separates them is fetch: the run of open water the weather has
    // had to work on, which is the quantity that decides how big a wave
    // can be in the first place. Measured here as the widest land-free
    // stretch anywhere near the point - a distance transform to dry land,
    // then a max filter over it - looked for a little to windward.
    //
    // The max filter is the part that matters. Without it the measure
    // would be distance to land, which falls to nothing at the beach, and
    // the surf zone is the last place the swell should die. With it a lake
    // reads one low value over the whole of itself including its middle,
    // and the sea reads one high value over the whole of itself including
    // right up against the sand.
    //
    // Deliberately *not* a connected component: a lagoon joined to the sea
    // by a channel stays calm, because a swell cannot get through a
    // channel either.
    //
    // On a coarse lattice anchored to the world, for two reasons. Fetch
    // varies on the scale of a coastline rather than of a vertex, and it
    // has to see much further than the view does: measured over only what
    // is on screen, walking toward a lake would make it grow waves.
    /// Tiles per coarse fetch cell. Coarse on purpose: the field only has
    /// to tell a pond from a bay from an ocean, and every cell outside the
    /// tile window costs a world lookup, which is the single most
    /// expensive thing here.
    const FSTEP: i32 = 4;
    /// Open water past this is just "the sea"; no point measuring further.
    const FCAP: f32 = 30.0;
    /// Radius of the max filter, in coarse cells.
    const FBLUR: i32 = 4;
    let fr = radius / FSTEP + FBLUR + (FCAP as i32) / FSTEP + 2;
    let fspan = (fr * 2 + 1) as usize;
    let fat = |ci: i32, cj: i32| -> usize {
        ((cj.clamp(-fr, fr) + fr) as usize) * fspan + (ci.clamp(-fr, fr) + fr) as usize
    };
    // A cell is a fixed block of the world, not an offset from the player,
    // so the field does not slide half a cell under the camera as the
    // player walks and the sea does not change its mind about how rough it
    // is while you watch.
    let (fc0, fc1) = (player.0.div_euclid(FSTEP), player.1.div_euclid(FSTEP));
    // Nothing wet in the window means nothing will ever read this, and
    // most frames inland are exactly that. The field is the only stage
    // that reaches outside the tile window, so skipping it is the
    // difference between a dry frame paying for the sea and not.
    if fresh {
        let any_water = hgt.iter().any(|&h| h < 0.2);
        let mut fet = vec![0.0f32; fspan * fspan];
        // Serial: the grid is a few hundred cells and handing it to the pool
        // cost more in wake-up latency than the work itself.
        if any_water {
            for (jj, row) in fet.chunks_mut(fspan).enumerate() {
                let cj = jj as i32 - fr;
                let wz = (fc1 + cj) * FSTEP + FSTEP / 2;
                for (ii, d) in row.iter_mut().enumerate() {
                    let ci = ii as i32 - fr;
                    let wx = (fc0 + ci) * FSTEP + FSTEP / 2;
                    let (dx, dz) = (wx - player.0, wz - player.1);
                    // The tile window is already in memory for the middle of
                    // the field; only the skirt beyond it asks the world.
                    let wet = if dx.abs() <= radius && dz.abs() <= radius {
                        hgt[at(dx, dz)] < 0.2
                    } else {
                        cell_is_wet(world, wx, wz)
                    };
                    *d = if wet { FCAP } else { 0.0 };
                }
            }
        }
        // Two-pass chamfer, in tiles, same shape as the shore distance above.
        let (fo, fd) = (FSTEP as f32, FSTEP as f32 * 1.41);
        for j in 0..fspan {
            for i in 0..fspan {
                let k = j * fspan + i;
                if fet[k] == 0.0 {
                    continue;
                }
                let mut d = fet[k];
                if i > 0 {
                    d = d.min(fet[k - 1] + fo);
                }
                if j > 0 {
                    d = d.min(fet[k - fspan] + fo);
                    if i > 0 {
                        d = d.min(fet[k - fspan - 1] + fd);
                    }
                    if i + 1 < fspan {
                        d = d.min(fet[k - fspan + 1] + fd);
                    }
                }
                fet[k] = d;
            }
        }
        for j in (0..fspan).rev() {
            for i in (0..fspan).rev() {
                let k = j * fspan + i;
                if fet[k] == 0.0 {
                    continue;
                }
                let mut d = fet[k];
                if i + 1 < fspan {
                    d = d.min(fet[k + 1] + fo);
                }
                if j + 1 < fspan {
                    d = d.min(fet[k + fspan] + fo);
                    if i + 1 < fspan {
                        d = d.min(fet[k + fspan + 1] + fd);
                    }
                    if i > 0 {
                        d = d.min(fet[k + fspan - 1] + fd);
                    }
                }
                fet[k] = d.min(FCAP);
            }
        }
        // Max filter, separable, so it costs two sweeps rather than a disc.
        // Written as whole-row passes over slices rather than as a gather
        // through the clamping index helper: the helper is fine where it is
        // called a few times per sample and ruinous in a loop that runs the
        // radius of the filter times over every cell of the field.
        {
            let b = FBLUR as usize;
            let mut tmp = vec![0.0f32; fspan * fspan];
            for j in 0..fspan {
                let src = &fet[j * fspan..(j + 1) * fspan];
                let out = &mut tmp[j * fspan..(j + 1) * fspan];
                out.copy_from_slice(src);
                for k in 1..=b {
                    for i in 0..fspan {
                        out[i] = out[i].max(src[i.saturating_sub(k)]);
                        out[i] = out[i].max(src[(i + k).min(fspan - 1)]);
                    }
                }
            }
            for j in 0..fspan {
                let out = &mut fet[j * fspan..(j + 1) * fspan];
                out.fill(0.0);
                for k in 0..=2 * b {
                    let jj = (j + k).saturating_sub(b).min(fspan - 1);
                    let src = &tmp[jj * fspan..(jj + 1) * fspan];
                    for i in 0..fspan {
                        out[i] = out[i].max(src[i]);
                    }
                }
            }
        }
        // How much open water a point has: 0 on a pond or in a river, 1 on
        // the open sea. `up` looks that many tiles to windward, which is the
        // water the swell actually crossed on its way in; it is also what
        // quietens the back of a bay without any extra machinery.
        //
        // The band is wide on purpose. A village pond and a river are flat
        // calm, a tarn ruffles, and only a body with real sea room ahead of
        // it gets the whole swell.
        *wfet = fet;
    }
    let fet: &[f32] = wfet;
    let fetch = |lx: f32, lz: f32, up: f32| -> f32 {
        let wx = player.0 as f32 + lx - SWELL_DIR.0 * up;
        let wz = player.1 as f32 + lz - SWELL_DIR.1 * up;
        let cx = (wx - (FSTEP / 2) as f32) / FSTEP as f32 - fc0 as f32;
        let cz = (wz - (FSTEP / 2) as f32) / FSTEP as f32 - fc1 as f32;
        let (i0, j0) = (cx.floor() as i32, cz.floor() as i32);
        let (u, v) = (cx - i0 as f32, cz - j0 as f32);
        let g = |di: i32, dj: i32| fet[fat(i0 + di, j0 + dj)];
        let l = |a: f32, b: f32, t: f32| a + (b - a) * t;
        let open = l(l(g(0, 0), g(1, 0), u), l(g(0, 1), g(1, 1), u), v);
        smoothab(10.0, 26.0, open)
    };

    lap("dist+expo+fetch");
    // Sun. Low in the sky, which is what makes the relief read, and in a
    // different place every hour: see `sun_arc`.
    let (sun_dir, sun_up) = sun_arc(hour);
    let throw = Throw::at(sun_dir, hour);
    let sun_col = [sun.0 * 1.70, sun.1 * 1.42, sun.2 * 1.00];
    let amb = [
        0.09 * sun.0 + 0.05,
        0.12 * sun.1 + 0.07,
        0.23 * sun.2 + 0.14,
    ];
    // The other half of the ambient: light bounced back up off the
    // ground rather than down out of the sky.
    //
    // `amb` is the sky, and the sky is strongly blue by construction.
    // Lit only by that, a face the sun never reaches kept almost none of
    // its own colour: the +x walls, the gable ends and the shaded side
    // of every rock read as navy holes instead of as shaded stone. In
    // the world they are not lit by the sky alone. Roughly half of what
    // reaches a vertical face is bounce off the ground in front of it,
    // and that is warm and washed out, not blue.
    //
    // Held at the sky term's own mean, so this moves the hue of the
    // ambient without changing how much of it there is. Exposure still
    // comes from the sun.
    let amb_dn = {
        let m = (amb[0] + amb[1] + amb[2]) * (1.0 / 3.0);
        [m * 1.20, m * 1.00, m * 0.76]
    };
    // How hard a shadow bites. Shadows belong to the sun, so they go
    // when it does: after dark the light is a dim blue wash off the
    // whole sky and nothing in it can cast. A small floor is kept
    // because what is left at that point is contact occlusion - the dark
    // under an eave, in the lee of a boulder - which is there at night
    // too, and without it the world after dark is a flat cutout.
    let occ_k = 0.95 * (0.18 + 0.82 * sun_up);
    // What a cast shadow does to a lit patch of ground, as a plain
    // per-channel multiplier.
    //
    // Derived from `shade` rather than picked, so a shadow thrown by a
    // tree and a shadow thrown by the height field are the same depth of
    // shadow. It comes out strongly blue because the only light left in
    // one is the sky ambient, which is exactly where a real shadow gets
    // its colour.
    //
    // Measured against the *same* wrapped lambert `shade` uses, or the
    // two disagree about how much direct light a flat patch of ground
    // was getting in the first place and a shadow comes out shallower
    // than the geometry says it should be.
    let shadow_mul = {
        let flat = wrapped(sun_dir.y);
        let mut m = [1.0f32; 3];
        for k in 0..3 {
            let lit = amb[k] + sun_col[k] * flat;
            let dark = amb[k] + sun_col[k] * flat * (1.0 - occ_k);
            m[k] = if lit > 1e-5 { dark / lit } else { 1.0 };
        }
        m
    };

    // Camera, offset by the walk animation. Its height is interpolated
    // between the tile being left and the one being entered: snapping to
    // the destination's height the instant the logical tile changes
    // would make the view jolt vertically, which is the exact stutter
    // the slide exists to remove.
    let (slx, slz) = marks.slide;
    let (cam, (snap_x, snap_y)) = (view.cam, view.snap);
    // Screen position of a lattice point, ignoring its height. Height
    // only shifts a point upward, so one generous margin covers it.
    let flat_screen = |fx: f32, fz: f32| -> (f32, f32) {
        let (dx, dz) = (fx - cam.origin.x, fz - cam.origin.z);
        (
            cam.cx + dx * cam.rx.x + dz * cam.rx.z,
            cam.cy - (dx * cam.ry.x + dz * cam.ry.z),
        )
    };
    // Margins for that estimate. Height only ever moves a point *up* the
    // screen, and the tallest terrain is a snowcap about three world
    // units above the camera's own ground, so a point that will end up
    // on screen can start at most a little above the top edge and about
    // three tiles below the bottom one. The sides are unaffected by
    // height and need only enough to keep a straddling facet's corners.
    let (mtop, mbot, mside) = (tile_px * 0.8, tile_px * 3.0, tile_px * 1.0);
    // Camera right in world space, for billboarded blades.
    let wr = V3::new(YAW.cos(), 0.0, -YAW.sin());
    // Phase of everything that moves: the swell, the surf and the smoke.
    let wave = (phase * 0.06) as f32;
    // How lit a torch looks: from the last of the daylight to the first.
    let lamp = {
        let h = hour.rem_euclid(24.0);
        1.0 - smoothab(SUN_RISE - 0.5, SUN_RISE + 1.0, h).min(smoothab(SUN_SET + 1.0, SUN_SET - 0.5, h))
    };

    // Shadow, solved once per tile and then sampled.
    //
    // The ray march is cheap per call but the ground is tens of thousands
    // of facets, and marching from every one of them was the single
    // biggest cost in the frame. Tiles are the resolution the height
    // field actually has, so solving there loses nothing, and bilinear
    // sampling between them gives a softer gradient than the per-facet
    // version did.
    let occ_tile: Vec<f32> = {
        let mut v = vec![0.0f32; span * span];
        v.par_chunks_mut(span).enumerate().for_each(|(j, row)| {
            let dy = j as i32 - radius;
            for (i, o) in row.iter_mut().enumerate() {
                let dx = i as i32 - radius;
                // Only tiles that can appear. The march itself reads
                // neighbours out of `hgt`, which is filled everywhere, so
                // culling here costs nothing in correctness.
                let (sx, sy) = flat_screen(dx as f32 + 0.5, dy as f32 + 0.5);
                if sx < -mside * 2.0
                    || sx > lw as f32 + mside * 2.0
                    || sy < -mtop
                    || sy > lh as f32 + mbot
                {
                    continue;
                }
                // Marched over `cragh`, not `occh`: a cliff is the one
                // caster the ground gets from the march, because it is
                // the one too big to project. Everything the object
                // pass builds lays a footprint instead, and marching a
                // field that carried those as well would darken the
                // ground beside every wall twice over.
                *o = shadowed(&cragh, &at, radius, dx, dy, hgt[at(dx, dy)], sun_dir, throw.soft);
            }
        });
        v
    };
    let occ_at = |fx: f32, fz: f32| -> f32 {
        let (gx, gz) = (fx - 0.5, fz - 0.5);
        let (i0, j0) = (gx.floor() as i32, gz.floor() as i32);
        let (u, v) = (gx - i0 as f32, gz - j0 as f32);
        let g = |di: i32, dj: i32| occ_tile[at(i0 + di, j0 + dj)];
        let l = |a: f32, b: f32, t: f32| a + (b - a) * t;
        l(l(g(0, 0), g(1, 0), u), l(g(0, 1), g(1, 1), u), v)
    };

    lap("shadow");
    // The one lighting path in the renderer. Rocks, cliffs, trunks,
    // walls, roofs and props all come through here, which is the only
    // way they stay consistent with each other.
    //
    // Two departures from plain lambert, and both exist to stop an
    // unlit face from collapsing to a hole:
    //
    //   * the diffuse term is wrapped past the terminator (`wrapped`),
    //     so a face turning away from the sun loses the light over a
    //     few degrees of arc rather than at a knife edge, and keeps a
    //     trace of the sun's own colour while it does;
    //   * the ambient is a hemisphere, not a constant. A face pointing
    //     up sees the sky, a face pointing down sees the ground bounce,
    //     and a wall sees half of each.
    //
    // Contrast is deliberately not given away: a back face still ends
    // up around a fifth of the brightness of a lit one. What it no
    // longer does is lose its hue on the way there.
    let shade = move |n: V3, base: [f32; 3], occ: f32| -> [f32; 3] {
        let lit = wrapped(n.dot(sun_dir)) * (1.0 - occ * occ_k);
        let sky = 0.5 + 0.5 * n.y;
        [
            base[0] * (amb_dn[0] + (amb[0] - amb_dn[0]) * sky + sun_col[0] * lit),
            base[1] * (amb_dn[1] + (amb[1] - amb_dn[1]) * sky + sun_col[1] * lit),
            base[2] * (amb_dn[2] + (amb[2] - amb_dn[2]) * sky + sun_col[2] * lit),
        ]
    };

    // ---- continuous ground -------------------------------------------
    //
    // The ground is NOT a grid of per-tile boxes. Tiles only seed a
    // field; the surface is a single mesh sampled from it, so height and
    // material vary smoothly and a gravel path spills past the tile that
    // nominally owns it instead of stopping dead on a diamond border.
    //
    // Structures (walls, roofs, rock) are deliberately excluded from the
    // ground height and placed on top as objects, which is what keeps
    // them crisp while the terrain stays soft.
    let smooth = |x: f32| x * x * (3.0 - 2.0 * x);

    // How much of a point is water, from the four tile corners around it.
    // The same blend `sample` does inline, split out so the mesh snap can
    // ask where the shore is without paying for a whole field sample.
    let wetmix = |fx: f32, fz: f32| -> f32 {
        let (gx, gz) = (fx - 0.5, fz - 0.5);
        let (i0, j0) = (gx.floor() as i32, gz.floor() as i32);
        let (u, v) = (smooth(gx - i0 as f32), smooth(gz - j0 as f32));
        let g = |di: i32, dj: i32| {
            if hgt[at(i0 + di, j0 + dj)] < 0.2 {
                1.0
            } else {
                0.0
            }
        };
        let l = |a: f32, b: f32, t: f32| a + (b - a) * t;
        l(l(g(0, 0), g(1, 0), u), l(g(0, 1), g(1, 1), u), v)
    };

    /// Value of the shoreline field at the waterline itself.
    const WLINE: f32 = 0.48;

    // Where the waterline is, as a field: the tile-blended wetness
    // perturbed by noise so the coast is ragged rather than a diamond
    // border. Water above `WLINE`, land below it.
    //
    // Split out of `sample` because the height field and the lattice snap
    // in the mesh have to read the *same* line to the last digit. Snap the
    // lattice onto one waterline and cut the bank at another and the bank
    // comes out doubled: a step at the lattice and a second one half a
    // tile away.
    //
    // World coordinates, not local ones. `fx`/`fz` are measured from the
    // player's own tile, so seeding the coastline noise with them anchored
    // the whole ragged cliff edge to the camera: walk south and the
    // waterline walked south with you. Anything that decides what the
    // world *is* has to be keyed on where it is in the world.
    let edge_at = |fx: f32, fz: f32, wet: f32| -> f32 {
        let wxf = player.0 as f32 + fx;
        let wzf = player.1 as f32 + fz;
        wet + (fbm(wxf * 0.85, wzf * 0.85, 0x9A1, 3) - 0.5) * 0.70
            + (fbm(wxf * 2.7, wzf * 2.7, 0x9A2, 2) - 0.5) * 0.26
    };

    // Bilinear sample of the tile field at an arbitrary world point.
    // Tile (i,j) is centred at (i+0.5, j+0.5).
    // Returns height, colour, grassiness, stoniness and wetness. Wetness
    // is the blended "how much of this point is sea" fraction: 1 offshore,
    // 0 inland, and the band in between is exactly the surf zone, which is
    // what the foam rides on.
    let sample = |fx: f32, fz: f32| -> (f32, [f32; 3], f32, f32, f32) {
        let gx = fx - 0.5;
        let gz = fz - 0.5;
        let i0 = gx.floor() as i32;
        let j0 = gz.floor() as i32;
        let u = smooth(gx - i0 as f32);
        let v = smooth(gz - j0 as f32);
        let g = |di: i32, dj: i32| -> (f32, [f32; 3], f32, f32) {
            let k = at(i0 + di, j0 + dj);
            let sf = surf[k];
            (
                hgt[k],
                col[k],
                // grassiness, stoniness: used to drive scatter density
                if matches!(sf, Surf::Grass) { 1.0 } else { 0.0 },
                if matches!(sf, Surf::Cobble | Surf::Stone) {
                    1.0
                } else {
                    0.0
                },
            )
        };
        let (h00, c00, a00, s00) = g(0, 0);
        let (h10, c10, a10, s10) = g(1, 0);
        let (h01, c01, a01, s01) = g(0, 1);
        let (h11, c11, a11, s11) = g(1, 1);
        let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
        let bl = |a: f32, b: f32, c: f32, d: f32| lerp(lerp(a, b, u), lerp(c, d, u), v);
        // Colour blends only among corners on the same side of the
        // waterline. Averaging across it washed blue up the bank and
        // sand out into the sea; the shore has to be a hard edge.
        let w00 = (1.0 - u) * (1.0 - v);
        let w10 = u * (1.0 - v);
        let w01 = (1.0 - u) * v;
        let w11 = u * v;
        let wetf = |h: f32| if h < 0.2 { 1.0f32 } else { 0.0 };
        let dom = if wetf(h00) * w00 + wetf(h10) * w10 + wetf(h01) * w01 + wetf(h11) * w11 > 0.5 {
            1.0
        } else {
            0.0
        };
        let mut c = [0.0f32; 3];
        let mut tot = 0.0f32;
        for (cc2, ww, hh2) in [
            (c00, w00, h00),
            (c10, w10, h10),
            (c01, w01, h01),
            (c11, w11, h11),
        ] {
            if wetf(hh2) != dom {
                continue;
            }
            tot += ww;
            for k in 0..3 {
                c[k] += cc2[k] * ww;
            }
        }
        if tot > 1e-4 {
            for k in 0..3 {
                c[k] /= tot;
            }
        } else {
            for k in 0..3 {
                c[k] = bl(c00[k], c10[k], c01[k], c11[k]);
            }
        }
        // Shoreline. Bilinear blending land into water gives a smooth
        // beach ramp everywhere; the coast should be rock. The land
        // fraction is perturbed by noise so the boundary is ragged, then
        // pushed through a hard step so the drop happens over a fraction
        // of a tile - a cliff with a lip rather than a gradient.
        let wet00 = if h00 < 0.2 { 1.0 } else { 0.0 };
        let wet10 = if h10 < 0.2 { 1.0 } else { 0.0 };
        let wet01 = if h01 < 0.2 { 1.0 } else { 0.0 };
        let wet11 = if h11 < 0.2 { 1.0 } else { 0.0 };
        let wet = bl(wet00, wet10, wet01, wet11);
        let hh = bl(h00, h10, h01, h11);
        let hh = if wet > 0.001 && wet < 0.999 {
            let wxf = player.0 as f32 + fx;
            let wzf = player.1 as f32 + fz;
            let edge = edge_at(fx, fz, wet);
            // What shape the bank takes depends on whether anything ever
            // breaks on it.
            //
            // Surf grades a shore: it works material up and down the slope
            // until the coast is a ramp of sand or a stepped shelf of
            // rock, and that profile is what the exposed coast gets.
            // Sheltered water has no surf to do any of it, so its bank is
            // still whatever the ground was when the water filled it -
            // full height right up to the lip, then a clean drop to the
            // surface. That squared-off basin is what a lake actually
            // reads as, and the lattice snap in the mesh below is what
            // lets the mesh draw it instead of a ramp.
            let open = fetch(fx, fz, 0.0);
            // Half-width of the drop, in units of `edge`. The field's
            // gradient runs around two per tile, so the sheltered figure
            // is a couple of hundredths of a tile across: a wall.
            let half = 0.025 + 0.115 * open;
            let k = smoothab(WLINE + half, WLINE - half, edge);
            let land_h = h00.max(h10).max(h01).max(h11);
            let sea_h = h00.min(h10).min(h01).min(h11);
            // Bank height wanders along an exposed shore, so the coast is
            // not a uniform wall: some stretches are low shelves, others
            // cliff. A still bank has no such profile, because nothing
            // cut it down: it is the ground, at its own height, with the
            // water standing against it. Terracing goes the same way, for
            // the same reason.
            let bank = 1.0 - open * (0.45 - 0.75 * fbm(wxf * 0.17, wzf * 0.17, 0x9A3, 2));
            sea_h + terrace((land_h - sea_h) * k * bank, 0.22 * open)
        } else {
            hh
        };
        (hh, c, bl(a00, a10, a01, a11), bl(s00, s10, s01, s11), wet)
    };

    // ---- the wave ------------------------------------------------------
    //
    // One wave model, read by everything that has to agree about where a
    // wave *is*: the mesh that carries its shape, the foam painted on its
    // crest, and the breakers standing on it. Driving those from three
    // separate expressions is how you get foam that glows in the troughs.
    //
    // Phase is the world position projected onto `SWELL_DIR`, so the
    // whole sea is one travelling wave train with one direction, the way
    // a real swell generated by one weather system is. The model used to
    // run phase on distance-to-shore instead, which sounds clever (crests
    // parallel to any coast, for free) and is wrong in the one case that
    // gives it away: around an isolated rock the distance field is radial,
    // so the rock sat in a bullseye of expanding rings like a dropped
    // stone. Depth now only shapes the wave, never times it.

    // `SWELL_SPEC` resolved against that direction, once per frame: each
    // train's direction premultiplied by its wavenumber, so the inner loop
    // is a dot product and a sine, and its angular frequency from the
    // deep-water relation - omega goes as the square root of the
    // wavenumber, so a short wave is a *slow* wave. That is the detail
    // that keeps the trains drifting out of step with each other forever
    // instead of settling into one repeating profile.
    let spec: [(f32, f32, f32, f32); SWELL_SPEC.len()] = std::array::from_fn(|n| {
        let (ang, km, am) = SWELL_SPEC[n];
        let (sa, ca) = ang.sin_cos();
        (
            (SWELL_DIR.0 * ca - SWELL_DIR.1 * sa) * km * SWELL_K,
            (SWELL_DIR.0 * sa + SWELL_DIR.1 * ca) * km * SWELL_K,
            SWELL_W * km.sqrt(),
            am,
        )
    });
    let (spec_norm, u1_mean, u4_mean) = crest_norm();

    /// Everything the sea does at one point.
    ///
    /// Five ideas, and all five are load-bearing:
    ///
    /// **Direction.** Phase runs on `dot(world_pos, SWELL_DIR)` minus
    /// time, so every crest in the world is a line at right angles to the
    /// swell, marching the same way. Nothing local can turn a crest
    /// around.
    ///
    /// **Spectrum.** Not one sine but `SWELL_SPEC`: five trains fanned
    /// about that direction, each with its own wavelength and its own
    /// speed. The surface is their sum, which is irregular without any
    /// noise in it at all, because that is what makes a sea irregular.
    ///
    /// **Shoaling.** Depth (via distance-to-shore) is an amplitude and
    /// steepness term, not a phase term: in deep water a swell is a low
    /// round hump, and as the bottom rises it stacks up and peaks. The
    /// crest profile sharpens with it, so the sum grows narrow crests and
    /// broad flat troughs. Without that you get a corrugated roof that
    /// happens to be taller.
    ///
    /// **Reach.** Exposure says which way this piece of coast faces;
    /// fetch says whether there is enough open water to windward to have
    /// built a swell in the first place. A pond fails the second however
    /// it faces, which is the whole reason inland water is calm.
    ///
    /// **Sets.** Real swell arrives in groups - a run of big ones, then a
    /// lull - and the period wanders. One slow fbm over time and position
    /// along the crest gives both, and it also wanders the crest shape, so
    /// neighbouring waves are not all the same wave.
    ///
    /// Whirlpools ride on top of all of it: see `vortices`.
    let surf = |lx: f32, lz: f32, sd: f32| -> Sea {
        let wxf = player.0 as f32 + lx;
        let wzf = player.1 as f32 + lz;

        // Exposure is which way the coast faces; fetch is whether there is
        // any sea room to windward. Multiplied, because a swell needs
        // both: the most exposed bank of a farm pond still gets nothing.
        let exposure = expo_at(lx, lz) * fetch(lx, lz, 9.0);

        // Distance along the crest line. Sets and crest wander are keyed
        // on it so they vary *along* a wave rather than across it, which
        // is what keeps one crest one crest from end to end.
        let along = wxf * CREST_DIR.0 + wzf * CREST_DIR.1;
        let sets = (0.55 + 1.00 * fbm(along * 0.075, wave * 0.09, 0x5F07, 3)).clamp(0.0, 1.5);

        // Whirlpools drag the water round with them, so swell crossing
        // one is bent into the spiral instead of marching through it
        // unchanged. Rotating the sample position about the eye is the
        // cheap honest way to say that: the phase is then read at the
        // displaced point and the crests curl in on their own.
        //
        // The twist is constant in time on purpose. An angle that wound
        // on with the clock would coil the swell into an ever tighter
        // spiral and never stop; the visible spinning is the arm term.
        let (mut px, mut pz) = (wxf, wzf);
        let mut swirl = 0.0f32;
        let mut arms = 0.0f32;
        for v in &vort {
            let dx = wxf - v.x;
            let dz = wzf - v.z;
            let r2 = dx * dx + dz * dz;
            if r2 > v.r * v.r {
                continue;
            }
            let r = r2.sqrt();
            // 0 at the rim, 1 at the eye, and flat-bottomed at both
            // ends because smoothstep is: squared it makes a rounded
            // funnel rather than a cone with a spike in it.
            let g = smoothab(v.r, v.r * 0.04, r);
            let th = dz.atan2(dx);
            let a = v.spin * 2.2 * g * g;
            let (s, c) = a.sin_cos();
            px += v.x + (dx * c - dz * s) - wxf;
            pz += v.z + (dx * s + dz * c) - wzf;
            // Two arms, trailing backwards from the eye and turning about
            // once every six seconds. Integer multiple of the angle, so
            // the atan2 branch cut does not show as a seam.
            arms += g * (2.0 * th + v.spin * (r * 2.1 - wave * 1.6)).sin();
            swirl = swirl.max(g);
        }

        let shoal = smoothab(6.5, 0.8, sd);
        let run = px * SWELL_DIR.0 + pz * SWELL_DIR.1;

        // Crests are not drawing-board straight. One slow warp of the
        // sample position bends every train the same way, so a crest bows
        // and frays over its length; warping each train on its own would
        // break the sea into unrelated lumps instead. Keyed mostly on
        // position along the crest and only weakly across it, for the same
        // reason.
        let wob = (fbm(along * 0.055, run * 0.022, 0x5F01, 2) - 0.5) * 1.05;
        let (qx, qz) = (px + SWELL_DIR.0 * wob, pz + SWELL_DIR.1 * wob);
        // And they do not arrive on the beat. Warping the clock rather
        // than the phase keeps the trains consistent with each other while
        // the interval between waves still wanders.
        let tw = wave + (fbm(wave * 0.085, along * 0.05, 0x5F08, 2) - 0.5) * 1.6;

        // The sea itself: the sum of the spectrum, in -1..1.
        let mut e = 0.0f32;
        for &(kx, kz, om, am) in &spec {
            e += am * (om * tw - (qx * kx + qz * kz)).sin();
        }
        let u = (0.5 + 0.5 * e * spec_norm).clamp(0.0, 1.0);

        // Crest profile. A real wave has a narrow crest over a broad flat
        // trough, and the harder it is standing the more so, which is why
        // the term climbs with shoaling and wanders with the set: the
        // waves in one stretch of water are not all the same shape.
        //
        // Done as a blend of two profiles rather than as a power, because
        // the mean of a blend is the blend of the means. That is what lets
        // the height field subtract an exact mean and hold mean sea level
        // at zero whatever shape the wave is in; a power needs a fudge
        // constant that goes stale the moment the shape is retuned.
        let peak = (0.22 + 0.78 * shoal + 0.34 * (sets - 0.75)).clamp(0.0, 1.0);
        let u2 = u * u;
        let k = u * (1.0 - peak) + u2 * u2 * peak;
        let mid = u1_mean * (1.0 - peak) + u4_mean * peak;

        // Inside a whirlpool the ordinary swell is torn up and replaced
        // by the arms, so the eye is not a patch of normal sea with a
        // dent in it. Mean is held near the swell's own so the throat
        // gets its depth from the depression in `relief`, not from here.
        let h = (k * (1.0 - 0.88 * swirl) + 0.40 * swirl + 0.52 * arms).clamp(0.0, 1.0);
        Sea {
            h,
            shoal,
            mid,
            strength: exposure * sets,
            swirl,
        }
    };

    // ---- road wear ----------------------------------------------------
    //
    // What actually makes paving read as a *road* at this scale is not
    // its colour: the cobble was already a different colour from the
    // grass and the complaint was that none of it looked like a street.
    // It is the two ruts running down it. A road the eye can follow is
    // a road with a direction, and a pair of darker lines a cart's axle
    // apart is the cheapest direction there is.
    //
    // Painted into the ground mesh rather than laid over it as
    // geometry. The mesh is already there, it already follows the
    // slope, and a strip of quads floating a hair above it would fight
    // the terrain for depth down the whole length of every street.
    // Facets are half a tile, which is about four rendered pixels, so a
    // rut lands on one or two of them: that is the resolution this can
    // have and it is enough for a line.
    //
    // The ruts wander. Dead straight they read as a painted road
    // marking, which is the one thing they must not; the wander is
    // keyed on world position so a street keeps its own wear.
    //
    // Gauge: two thirds of a cell either side of the crown. A cell is
    // roughly a person, so that is a cart's track.
    const RUT_GAUGE: f32 = 0.66;
    const RUT_HALF: f32 = 0.30;
    let worn = |c: [f32; 3], lx: f32, lz: f32| -> [f32; 3] {
        let k = at(lx.floor() as i32, lz.floor() as i32);
        let Some(r) = road[k] else { return c };
        // Half a cell back, because the two coordinate systems here
        // disagree by exactly that: a point's world coordinate puts
        // cell `n` over `n..n+1`, while the plan's rectangles - and so
        // `RoadCell::mid` - are in cell indices, where `n` *is* the
        // middle of that cell. Left unconverted the crown sits on the
        // kerb of its own road.
        let (wxf, wzf) = (
            player.0 as f32 + lx - 0.5,
            player.1 as f32 + lz - 0.5,
        );
        let (across, along) = if r.along_x { (wzf, wxf) } else { (wxf, wzf) };
        // Crown: the middle of a made road stands a shade paler,
        // because that is the part nothing runs over and nothing
        // stands on. It is also what separates the two ruts into two
        // lines rather than one wide dark band.
        let d = (across - r.mid).abs();
        // Only inside the carriageway. Past the kerb the wear stops
        // dead, which is half of what makes the kerb read as an edge
        // and not as a stone that happens to be lying there.
        if d > r.half {
            return c;
        }
        if r.junction {
            // Scoured flat. A junction with ruts through it has four
            // roads' worth of them crossing, which reads as a mess.
            return [c[0] * 1.03, c[1] * 1.02, c[2] * 1.0];
        }
        let crown = (1.0 - (d / (RUT_GAUGE * 0.55)).min(1.0)).powi(2);
        // The wander costs a noise sample and this runs once per
        // ground facet and once per scatter spot over the whole view,
        // so it is only paid where a rut could actually land. Off the
        // track the answer is the crown and nothing else.
        let rut = if (d - RUT_GAUGE).abs() < RUT_HALF + 0.30 {
            let wob = (fbm(along * 0.23, r.mid * 0.5, 0x4D01, 2) - 0.5) * 0.52;
            (1.0 - ((d - RUT_GAUGE - wob).abs() / RUT_HALF).min(1.0)).powf(0.7)
        } else {
            0.0
        };
        let v = (1.0 - 0.30 * rut) * (1.0 + 0.07 * crown);
        [c[0] * v, c[1] * v, c[2] * v * 1.004]
    };

    // Fine relief on top of the tile field. Everything that sits on the
    // ground goes through this, not just the mesh: a stone seated at the
    // tile height while the surface around it moves by a third of a tile
    // is buried in the dips and stilted on the rises, which is what made
    // scattered gravel read as heaps.
    // The land's part of `relief` is static, so it is split out for the
    // callers that keep it between frames.
    let land_at = |lx: f32, lz: f32| -> f32 {
        let wxf = player.0 as f32 + lx;
        let wzf = player.1 as f32 + lz;
        ((wxf * 0.37).sin() * (wzf * 0.31).cos()) * 0.26
            + ((wxf * 1.10).sin() * (wzf * 0.90).cos()) * 0.075
            + (r01((wxf * 4.0) as i32, (wzf * 4.0) as i32, 0x7731) - 0.5) * 0.05
    };
    let relief_on = |lx: f32, lz: f32, wet: f32, land: f32| -> f32 {
        let wxf = player.0 as f32 + lx;
        let wzf = player.1 as f32 + lz;
        let dryv = 1.0 - wet;
        if wet < 0.001 {
            return land * dryv;
        }
        let sd = shore(lx, lz);
        let s = surf(lx, lz, sd);
        // Centred on zero so the mean sea level does not climb as the
        // waves grow. The wave model reports its own mean because the
        // crest shape varies; subtracting a constant instead would float
        // the whole surface up and down as the shape changed.
        //
        // Over it a cross-chop, so open water is not glassy between
        // swells. It is scaled by the swell's strength, because a stretch
        // of water with no fetch has no chop either: a lake wants to be
        // almost a mirror, and only almost.
        //
        // The deep-water figure is most of what separates a groundswell
        // from a ripple: a long wave at the old amplitude is a very wide
        // very shallow hump and reads as flat water. The shoaling term
        // is cut by as much as the deep one gained, so the total at the
        // break is where it was. That is not tidiness. Foam is gated on
        // the mesh height, to keep it off the cliff behind the water,
        // and a taller nearshore crest pushes itself up through that
        // gate and takes its own foam off with it.
        //
        // The whirlpool term is the one deliberate exception to the
        // centring, and it is a hole rather than a lift: the eye of a
        // vortex is a funnel in the water, so it gets real geometry
        // instead of a painted ring. It is local, so away from a vortex
        // `swirl` is zero and the sea term is exactly as it was.
        let sea = (0.185 + 0.105 * s.shoal) * s.strength * (s.h - s.mid)
            + ((wxf * 0.9 - wzf * 0.7) * 0.85 + wave * 0.62).sin()
                * 0.016
                * (0.30 + 0.70 * s.strength.min(1.0))
            - (0.34 * s.swirl * s.swirl + 1.15 * s.swirl.powi(6));
        land * dryv + sea * wet
    };
    let relief = |lx: f32, lz: f32, wet: f32| -> f32 { relief_on(lx, lz, wet, land_at(lx, lz)) };
    // Ground height at a local point, relief included: the one answer to
    // "where exactly is the surface here".
    let ground = |lx: f32, lz: f32| -> (f32, f32) {
        let (h, _, _, _, wet) = sample(lx, lz);
        (h + relief(lx, lz, wet), wet)
    };

    // The same height with the swell taken out: mean sea level rather
    // than the live surface.
    //
    // Anything driven into the bottom - pilings, and the deck they
    // carry - is anchored to the seabed, not to the water. Reading
    // `ground` for those made the pier inherit the wave and bob along
    // with the sea beside it, which is the one thing a jetty visibly
    // does not do. `wet` is still reported so callers can tell water
    // from land.
    let ground_still = |lx: f32, lz: f32| -> (f32, f32) {
        let (h, _, _, _, wet) = sample(lx, lz);
        (h + relief(lx, lz, 0.0) * (1.0 - wet), wet)
    };

    // Height of the surface a character actually stands on. It differs
    // from the ground only on a jetty, where the walkable surface is an
    // object - the planks - rather than terrain. Without this the player
    // and their rod are drawn at the waterline, underneath the pier they
    // are standing on.
    let stand = |lx: f32, lz: f32, tx: i32, tz: i32| -> f32 {
        let span = &flow[at(tx, tz)];
        if span.deck() && matches!(tiles[at(tx, tz)], Tile::Dock) {
            // A bridge deck is level with no swell and arched along
            // its span, so it is read off the span, not the water.
            bridge::WATER + bridge::deck_rise(span, lx - tx as f32, lz - tz as f32)
        } else if matches!(tiles[at(tx, tz)], Tile::Dock) {
            // Anchored to the deck, so it has to use the deck's own
            // still reference or the player rides a wave the planks
            // under them are not riding.
            ground_still(lx, lz).0 + DECK_RISE
        } else {
            ground(lx, lz).0
        }
    };

    // Terrain mesh. Vertices are shared by construction, so the surface
    // is watertight: no hairline cracks, no black lattice.
    const SUB: i32 = 2;
    let gstep = 1.0 / SUB as f32;
    let gr = radius - 1;
    let vspan = (gr * 2 * SUB + 1) as usize;
    let vidx =
        |i: i32, j: i32| -> usize { ((j + gr * SUB) as usize) * vspan + (i + gr * SUB) as usize };
    // `Vert::ok` records which lattice points were actually evaluated.
    //
    // The lattice has to span the whole view, and the view is a rotated
    // rectangle, so a square grid big enough to reach the screen corners
    // wastes most of itself out beyond the top and bottom tips of the
    // diamond. Sampling the field is the most expensive thing per vertex,
    // so the ones that cannot land on screen are skipped outright rather
    // than computed and then culled a stage later.
    //
    // One rayon task per lattice row. Every input is shared read-only and
    // each task writes only its own row, so this is the cheapest large
    // win in the frame: the field sampling is pure arithmetic over noise.
    let mut vtx: Vec<Vert> = vec![Vert::default(); vspan * vspan];
    if fresh {
        wvbase.clear();
        wvbase.resize(vspan * vspan, VBase::default());
    }
    vtx.par_chunks_mut(vspan)
        .zip(wvbase.par_chunks_mut(vspan))
        .enumerate()
        .for_each(|(jj, (row, brow))| {
            let j = jj as i32 - gr * SUB;
            for (ii, (vert, vb)) in row.iter_mut().zip(brow.iter_mut()).enumerate() {
                let i = ii as i32 - gr * SUB;
                if vb.state == 0 {
                    let (wi, wj) = (player.0 * SUB + i, player.1 * SUB + j);
                    let mut jx = (hf(wi, wj, 0x5E1) - 0.5) * gstep * 0.55;
                    let mut jz = (hf(wi, wj, 0x5E2) - 0.5) * gstep * 0.55;
                    let (bx, bz) = (i as f32 * gstep, j as f32 * gstep);

                    // Snap the lattice onto the waterline.
                    //
                    // The bank the height field describes is a step a few
                    // hundredths of a tile wide and the lattice is half a tile
                    // coarse, so left alone the only thing that can carry that
                    // step is a single facet spanning one vertex on the bank and
                    // one in the water. That comes out as a 45 degree ramp,
                    // whatever the field says, and a 45 degree ramp a tile wide is
                    // exactly the shore "smoothed into the land". The mesh simply
                    // cannot represent a cliff at its own resolution.
                    //
                    // So move the resolution to where the cliff is. Pulling the
                    // two vertices either side of the waterline onto it leaves
                    // them a hair apart in plan with the whole bank height between
                    // them, and the quad they share becomes a vertical ribbon: the
                    // `|_|` the water actually sits in.
                    //
                    // Watertight, because a vertex is shared - moving it moves it
                    // for every facet that uses it, exactly like the jitter above.
                    // Fold-proof for the reason spelled out below: a vertex only
                    // ever walks toward a point that lies on one of its own
                    // lattice edges, so it cannot reach, let alone pass, the
                    // neighbour at the far end of that edge.
                    //
                    // This is a narrow fix for the waterline only. The same
                    // mechanism would sharpen any discontinuity the tile field
                    // has, a wall footing or a boulder as much as a lake bank, but
                    // those are somebody else's tiles.
                    let mut sx = 0.0f32;
                    let mut sz = 0.0f32;
                    // Within reach of a coast? Asked of the tiles rather than of
                    // the blended wetness, because the blend is only fractional
                    // inside the one tile the waterline crosses, and the vertex
                    // that most needs pulling is the one a lattice step *outside*
                    // that tile - it is the far end of the ramp. Gating on the
                    // blend left it where it was and the ramp survived.
                    let near_shore = {
                        let (ci, cj) = ((bx - 0.5).round() as i32, (bz - 0.5).round() as i32);
                        let (mut w, mut d) = (false, false);
                        for dj in -1..=1 {
                            for di in -1..=1 {
                                if hgt[at(ci + di, cj + dj)] < 0.2 {
                                    w = true;
                                } else {
                                    d = true;
                                }
                            }
                        }
                        w && d
                    };
                    if near_shore {
                        // Where does the waterline cross the lattice edges that
                        // leave this vertex?
                        //
                        // Asked in exactly those terms, and not as "which way is
                        // the line and how far", because `edge` is a value field
                        // and not a distance: its slope is whatever the coastline
                        // noise happens to be doing locally, so a gradient read
                        // more than a few hundredths of a tile from the line
                        // points nowhere useful and the distance it implies is
                        // nonsense. The lattice edge is the thing that matters
                        // anyway, because the step is drawn by the facet between
                        // two vertices.
                        //
                        // Both ends of a crossed edge solve the same linear
                        // crossing and both walk to it, so they meet, and the
                        // facet between them collapses into the wall. They also
                        // cannot pass each other doing it, however far they walk,
                        // because the point they are walking to lies between
                        // them: that is what makes this safe to run at full
                        // lattice step where a gradient could not be.
                        let se = edge_at(bx, bz, wetmix(bx, bz)) - WLINE;
                        let mut best = f32::MAX;
                        let mut dir = (0.0f32, 0.0f32);
                        for (ax, az) in [(1.0f32, 0.0f32), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
                            let (nx, nz) = (bx + ax * gstep, bz + az * gstep);
                            let ne = edge_at(nx, nz, wetmix(nx, nz)) - WLINE;
                            if (ne >= 0.0) == (se >= 0.0) {
                                continue;
                            }
                            let t = (se / (se - ne)).clamp(0.0, 1.0) * gstep;
                            if t < best {
                                best = t;
                                dir = (ax, az);
                            }
                        }
                        if best < f32::MAX {
                            // Stop a hair short of the line rather than on it. A
                            // vertex sitting exactly on the waterline has an
                            // ambiguous height, because the field is mid-step
                            // there, and a pair of them would average the bank
                            // away instead of standing it up. Two of these back to
                            // back is the width of the wall.
                            let travel = (best - 0.035).clamp(0.0, gstep * 0.98);
                            sx = dir.0 * travel;
                            sz = dir.1 * travel;
                            // Jitter off entirely on a snapped vertex rather than
                            // scaled down: the no-crossing proof above says
                            // nothing about a random offset on top, and the
                            // waterline is ragged enough without it.
                            jx = 0.0;
                            jz = 0.0;
                        }
                    }
                    vb.fx = bx + jx + sx;
                    vb.fz = bz + jz + sz;
                    vb.state = 1;
                }
                let (fx, fz) = (vb.fx, vb.fz);
                let (sx, sy) = flat_screen(fx, fz);
                if sx < -mside || sx > lw as f32 + mside || sy < -mtop || sy > lh as f32 + mbot {
                    continue;
                }
                if vb.state == 1 {
                    let (h, c, _gra, _st, wet) = sample(fx, fz);
                    (vb.h, vb.col, vb.wet, vb.land) = (h, c, wet, land_at(fx, fz));
                    vb.state = 2;
                }
                let hh = vb.h + relief_on(fx, fz, vb.wet, vb.land);
                *vert = Vert {
                    pos: (fx, hh, fz),
                    col: vb.col,
                    wet: vb.wet,
                    ok: true,
                };
            }
        });

    lap("vertices");
    // Back to front, without sorting anything.
    //
    // Depth order on this grid is just decreasing `i + j`, so walking the
    // anti-diagonals in descending order produces it exactly. Building a
    // forty-thousand-entry vector and sorting it every frame cost more
    // than the early-out it bought, and the z-buffer means the order is
    // a performance question rather than a correctness one anyway.
    let diagonals = |lo: i32, hi: i32| {
        // Yields (i, j) with i, j in [lo, hi), ordered by descending
        // i + j, visiting each cell exactly once.
        (2 * lo..=2 * (hi - 1)).rev().flat_map(move |sum| {
            let i_lo = lo.max(sum - hi + 1);
            let i_hi = (hi - 1).min(sum - lo);
            (i_lo..=i_hi).map(move |i| (i, sum - i))
        })
    };

    let up = V3::new(0.0, 1.0, 0.0);
    // How wet the ground is: see `Air::wet`.
    let wetness = air.wet.clamp(0.0, 1.0);
    // Halfway between the sun and the eye: the normal a mirror would
    // need to put one into the other, which is what a specular term
    // measures a surface against. Solved once, because within a frame
    // neither of them moves.
    let hv = V3::new(
        sun_dir.x - cam.rz.x,
        sun_dir.y - cam.rz.y,
        sun_dir.z - cam.rz.z,
    )
    .norm();

    // Ground mesh, far to near.
    //
    // A facet's colour costs two fbm octaves plus a wave evaluation and
    // never looks at the framebuffer, so the whole mesh is shaded on the
    // worker pool first and filled afterwards in the same far-to-near
    // order. The order is what the comment above is about and it is
    // preserved exactly: `diagonals` is collected, not reordered.
    let gorder = baked(&GROUND_ORDER, gr, || diagonals(-gr * SUB, gr * SUB).collect());
    let facet = |t: &mut Mesh, i: i32, j: i32| {
        // All four corners must have been evaluated; a facet with a
        // skipped corner is off screen by construction.
        if !(vtx[vidx(i, j)].ok
            && vtx[vidx(i + 1, j)].ok
            && vtx[vidx(i + 1, j + 1)].ok
            && vtx[vidx(i, j + 1)].ok)
        {
            return;
        }
        let a = vtx[vidx(i, j)].pos;
        let b = vtx[vidx(i + 1, j)].pos;
        let c = vtx[vidx(i + 1, j + 1)].pos;
        let d = vtx[vidx(i, j + 1)].pos;
        let (sxp, syp, _) = cam.project(V3::new(a.0, a.1, a.2));
        if sxp < -tile_px * 2.0
            || sxp > lw as f32 + tile_px * 2.0
            || syp < -tile_px * 4.0
            || syp > lh as f32 + tile_px * 3.0
        {
            return;
        }
        // Flat shade from the facet's own corners; the mesh is smooth but
        // the shading is faceted, which is the low-poly read.
        let e1 = V3::new(b.0 - a.0, b.1 - a.1, b.2 - a.2);
        let e2 = V3::new(d.0 - a.0, d.1 - a.1, d.2 - a.2);
        let nrm = e2.cross(e1).norm();
        // Flat facets take the mean of their corners. A steep one takes
        // the colour of its top corners instead.
        //
        // That is the bank face, the near-vertical ribbon the waterline
        // snap leaves behind, and it belongs to the land: it is the cut
        // edge of the ground, not a piece of the water. Averaging in the
        // two corners standing in the water put a grey-blue fringe along
        // every lip, which reads as the shore fading into the lake - the
        // exact thing the snap exists to remove. The same applies to a
        // rock face at a cliffed coast, which should be rock.
        let hlo = a.1.min(b.1).min(c.1).min(d.1);
        let hhi = a.1.max(b.1).max(c.1).max(d.1);
        let mut cc = [0.0f32; 3];
        if hhi - hlo > 0.22 {
            let mut tot = 0.0f32;
            for v in [
                vtx[vidx(i, j)],
                vtx[vidx(i + 1, j)],
                vtx[vidx(i + 1, j + 1)],
                vtx[vidx(i, j + 1)],
            ] {
                let t = (v.pos.1 - hlo) / (hhi - hlo);
                let w = 0.02 + t * t;
                tot += w;
                for k in 0..3 {
                    cc[k] += v.col[k] * w;
                }
            }
            for k in 0..3 {
                cc[k] /= tot;
            }
        } else {
            for k in 0..3 {
                cc[k] = (vtx[vidx(i, j)].col[k]
                    + vtx[vidx(i + 1, j)].col[k]
                    + vtx[vidx(i + 1, j + 1)].col[k]
                    + vtx[vidx(i, j + 1)].col[k])
                    * 0.25;
            }
        }
        // Break the blended tile colour with two octaves of noise and a
        // per-facet hash, the way the reference does: one fbm chooses
        // between earth and grass, a hash varies brightness per facet.
        let mx = (a.0 + c.0) * 0.5 + player.0 as f32;
        let mz = (a.2 + c.2) * 0.5 + player.1 as f32;
        let n2 = hf((mx * 2.0) as i32, (mz * 2.0) as i32, 0x34);
        // Only land mixes toward bare earth: letting it touch water
        // turned the sea muddy grey. The whole mix is scaled by dryness,
        // so the sea need not pay for the fbm at all.
        let dry = smoothab(0.18, 0.34, (a.1 + c.1) * 0.5);
        // Hoisted out of the branch below because the wet-ground pass
        // reads it too: see there for why a puddle goes where the bare
        // earth is rather than on a noise field of its own.
        let n1 = if dry > 0.004 {
            fbm(mx * 0.30, mz * 0.30, 0x33, 2)
        } else {
            0.5
        };
        if dry > 0.004 {
            let earthy = smoothab(0.40, 0.62, n1);
            let earth = [0.30, 0.24, 0.16];
            for k in 0..3 {
                let land_c = cc[k] * earthy
                    + earth[k] * (1.0 - earthy) * 0.9
                    + cc[k] * (1.0 - earthy) * 0.45;
                cc[k] += (land_c - cc[k]) * dry;
            }
        }
        for k in 0..3 {
            cc[k] *= 0.88 + 0.24 * n2;
        }
        // ---- surf ----------------------------------------------------
        //
        // Foam rides the wetness field rather than a tile flag, so it
        // follows the ragged shoreline the terracing cut and needs no
        // notion of which tiles are "coast". Where the foam goes *on*
        // that water is the wave model's answer and nothing else's: the
        // white is always on a crest that is really there in the mesh,
        // because both read the same `surf`. One gate on top of it:
        // height keeps foam on the water surface rather than running up
        // the cliff face behind it, and shore distance then decides how
        // much there is.
        let (lmx, lmz) = ((a.0 + c.0) * 0.5, (a.2 + c.2) * 0.5);
        let sd = shore(lmx, lmz);
        let wetgate = smoothab(0.34, 0.16, (a.1 + c.1) * 0.5);
        if wetgate > 0.01 {
            // One `surf` for the tint, the foam and the vortices. It is
            // the most expensive call in this loop, and evaluating it
            // twice for the same point was pure waste.
            let s = surf(lmx, lmz, sd);
            let (w0, shoal, strength) = (s.h, s.shoal, s.strength);
            let w = w0 * strength.min(1.0);

            // Tint by wave height, and put a rim of light along the top
            // of each crest. The swell is only a few centimetres of world
            // height, so flat shading alone barely registers it and the
            // open sea comes out as blue paper. Tinting makes the same
            // geometry legible as crest lines all the way out.
            // Measured against the profile's own mean, not a constant:
            // the crest shape varies, so where "mid height" sits varies
            // with it, and a fixed figure would wash a whole stretch of
            // sea pale or dark as the shape drifted.
            //
            // The gain is up with the swell's wavelength. A long wave
            // changes height slowly from one tile to the next, so the
            // same tint range spread over twice the distance is half the
            // contrast per tile, and the sea goes quiet even though its
            // crest and trough are further apart than before.
            let tone = w - s.mid;
            // Thresholds and gain are the groundswell retune; the sky
            // colour is the shared constant, so a crest rim and a
            // puddle still reflect the same sky.
            let rim = smoothab(0.56, 0.93, w);
            for k in 0..3 {
                cc[k] *= 1.0 + 1.15 * tone * wetgate;
                cc[k] += (SKY_RIM[k] - cc[k]) * rim * wetgate * 0.38;
            }

            // ---- rivers ---------------------------------------------
            //
            // A river is read as moving by what it carries: streaks of
            // light and flecks of foam going the way the water goes.
            // They are drawn in the river's own coordinates, distance
            // down the course and distance off its centreline, so they
            // follow every bend, and sliding the first of those with
            // the clock is the whole animation.
            //
            // The middle runs faster than the edges. Sliding each
            // streamline at its own speed would shear the pattern
            // without limit, so the shear is run for a few seconds,
            // then reset, with two copies half a cycle apart faded
            // across each other to hide the reset.
            let ft = flow[at(lmx.floor() as i32, lmz.floor() as i32)];
            if ft.river() {
                let sp = (ft.vx * ft.vx + ft.vz * ft.vz).sqrt().max(1e-3);
                let (fdx, fdz) = (ft.vx / sp, ft.vz / sp);
                let (ox, oz) = (lmx - (lmx.floor() + 0.5), lmz - (lmz.floor() + 0.5));
                let along = ft.s + ox * fdx + oz * fdz;
                let off = ft.d + (oz * fdx - ox * fdz);
                let across = (off / ft.hw).clamp(-1.0, 1.0);
                // Where the channel opens into a lake or the sea the
                // current is lost in it.
                let run = smoothab(ft.hw + 3.2, ft.hw + 1.4, sd) * wetgate;
                let prof = 1.0 - 0.6 * across * across;
                let mean = along - wave * sp * 0.78;
                let shear = sp * (prof - 0.78);
                const CYCLE: f32 = 5.0;
                let p = (wave / CYCLE).fract();
                let q = (p + 0.5).fract();
                let wb = (2.0 * p - 1.0).abs();
                let na = fbm((mean - shear * CYCLE * p) * 0.42, off * 1.7 + 3.1, 0x51A7, 2);
                let nb = fbm((mean - shear * CYCLE * q) * 0.42 + 19.7, off * 1.7 + 7.9, 0x51A7, 2);
                let n = na * (1.0 - wb) + nb * wb;
                let glint = smoothab(0.60, 0.76, n);
                // Shallow over the bars along each bank.
                let shallow = smoothab(0.55, 1.0, across.abs());
                // Broken water where the channel is narrow and quick.
                let f = fbm(mean * 1.9, off * 3.3, 0x51A8, 2);
                let foam = smoothab(0.66, 0.80, f) * smoothab(0.70, 1.05, sp) * 0.55;
                let tint = [0.10, 0.24, 0.29];
                let bar = [0.25, 0.35, 0.32];
                let fc = [0.80, 0.87, 0.90];
                for k in 0..3 {
                    let mut c = cc[k] + (tint[k] - cc[k]) * 0.42;
                    c += (bar[k] - c) * 0.24 * shallow;
                    c *= 1.0 + (n - 0.5) * 0.60;
                    c += (SKY_RIM[k] - c) * glint * 0.36;
                    c += (fc[k] - c) * foam;
                    cc[k] += (c - cc[k]) * run;
                }
            } else if ft.still() {
                // Standing water: dark, green, and half grown over.
                let weed = smoothab(0.50, 0.64, fbm(mx * 1.4, mz * 1.4, 0x51A9, 2));
                let (tint, mat) = ([0.09, 0.17, 0.13], [0.24, 0.36, 0.15]);
                for k in 0..3 {
                    let mut c = cc[k] + (tint[k] - cc[k]) * 0.62;
                    c += (mat[k] - c) * 0.72 * weed;
                    cc[k] += (c - cc[k]) * wetgate;
                }
            }

            // Whirlpool. The throat is dark because it is a hole with
            // nothing but water above it, and the arms carry streaked
            // foam dragged round by the spin. Both read `s`, so the
            // streaks lie on the raised arms rather than floating over
            // them, and the shading of the funnel is the mesh's own.
            if s.swirl > 0.01 {
                let arm = ((w0 - 0.52) * 2.4).clamp(0.0, 1.0);
                let throat = s.swirl * s.swirl;
                let foam = (wetgate * s.swirl * arm * 0.95).min(0.95);
                let fc = [0.80, 0.86, 0.89];
                for k in 0..3 {
                    cc[k] *= 1.0 - 0.34 * throat * wetgate;
                    cc[k] += (fc[k] - cc[k]) * foam;
                }
            }

            if sd < 7.0 {
                let w = w0;
                // A sheltered shore gets a wet line, not breakers.
                let wetgate = wetgate * strength.min(1.2);
                // Three things make white water, and they peak in different
                // places, which is what gives the shore a front-to-back
                // structure instead of one uniform fringe:
                //   - the crest itself, only once it is steep enough to spill
                //   - the break, a hard burst where the wave trips on the bottom
                //   - the wash, foam left lying inshore of the break, still
                //     sloshing but a quarter-cycle behind the wave that left it
                let spill = w * w * smoothab(0.18, 0.62, shoal);
                let breaking = w * w * w * smoothab(1.0, 0.45, sd).max(0.0);
                // Lags the crest: foam is heaviest in the trough *behind* the
                // wave that just left it there.
                let wash = smoothab(2.4, 0.2, sd) * (0.26 + 0.40 * (1.0 - w));
                // Turned up from where it was for the one-sine model. The
                // bank is a wall now rather than a ramp, so there is no
                // longer a tile of shallow slope for the wash to lie on
                // and be seen; all of it has to fit on the water itself.
                let foam = (wetgate * (spill * 0.95 + breaking * 1.25 + wash * 0.90)).min(1.0);
                let fc = [0.76, 0.84, 0.88];
                for k in 0..3 {
                    cc[k] += (fc[k] - cc[k]) * foam;
                }
            }
        }
        // ---- wet ground ----------------------------------------------
        //
        // Three things happen to ground that rain is falling on, and
        // only the first of them is "it gets darker".
        //
        // A wet surface is darker and more saturated, because the film
        // of water on it traps light that a dry surface would have
        // scattered straight back out: what comes back has been through
        // the material more times, so it is both dimmer and more that
        // material's own colour. That is the base mix.
        //
        // It is also smooth, and a smooth surface answers the sun in a
        // direction rather than in all of them. That is the specular
        // term, and it is deliberately a wide lobe: a tight one on a
        // facetted terrain is a field of winking highlights, because a
        // narrow lobe turns a half-degree of facet normal into the
        // difference between lit and unlit. Wide, it reads as a sheen
        // lying across the ground wherever the sun and the eye happen
        // to be arranged for it, which is what wet ground looks like.
        //
        // And water collects. Puddles ride the same noise that chose
        // where the bare earth is, which costs nothing because that
        // octave has already been paid for above, and is right anyway:
        // standing water is what makes a patch bare in the first place.
        // They take the sea's own crest-rim colour, so a puddle and the
        // lake beside it are reflecting the same sky rather than two
        // different ideas of one.
        // Not proportional to how hard it is coming down. Ground is
        // wet or it is not: ten minutes of drizzle soaks a path as
        // thoroughly as a cloudburst does, and the cloudburst shows
        // itself in the air and in the splashes rather than in a
        // darker path. So any real rain takes the ground all the way.
        let soak = smoothab(0.04, 0.40, wetness) * dry;
        let mut pud = 0.0f32;
        if soak > 0.01 {
            // Flat ground only. Water does not stand on a bank, and a
            // bright pool draped down a cliff face was the first thing
            // this got wrong.
            // Pools, not sheets: only the lowest of the bare patches
            // hold water, and the ground shows through it.
            pud = smoothab(0.40, 0.27, n1) * smoothab(0.86, 0.98, nrm.y);
            let l = luma(cc);
            for k in 0..3 {
                let wet_c = (cc[k] + (cc[k] - l) * 0.55) * 0.62;
                cc[k] += (wet_c - cc[k]) * soak;
                cc[k] += (SKY_RIM[k] * 0.30 - cc[k]) * pud * soak * 0.45;
            }
        }
        let cc = jit(cc, player.0 * SUB + i, player.1 * SUB + j, 0x4411, 0.05);
        let cc = worn(cc, (a.0 + c.0) * 0.5, (a.2 + c.2) * 0.5);
        let occ = occ_at((a.0 + c.0) * 0.5, (a.2 + c.2) * 0.5);
        let mut lit = shade(nrm, cc, occ);
        if soak > 0.01 {
            // Two Blinn lobes, not one, because wet ground answers the
            // sun in two different ways at once. A damp surface is
            // rough and gives a broad sheen that any facet tilted
            // anywhere near the mirror angle picks up; standing water
            // is a mirror and gives a tight glint that only the facets
            // actually at that angle catch. One lobe cannot be both:
            // wide, the glint smears into a general brightening and
            // wet ground comes out *lighter*, which is the opposite of
            // what it is; narrow, the sheen vanishes except on a
            // handful of facets and the rest of the ground reads dry.
            //
            // Both are gone in shadow and gone at night, because they
            // are the sun and neither has one. What a puddle keeps
            // after dark is the sky it returns, which is the mix above
            // and not this.
            let s = nrm.dot(hv).max(0.0);
            let s2 = s * s;
            let s4 = s2 * s2;
            let s16 = s4 * s4 * s4 * s4;
            let open = (1.0 - occ * occ_k) * sun_up * soak;
            let sheen = s4 * open;
            let glint = s16 * open * pud;
            for k in 0..3 {
                lit[k] += sun_col[k] * (sheen * 0.20 + glint * 1.10);
                // The sky the puddle is returning: a rain sky, and a
                // dark one after sunset, never the clear noon blue.
                lit[k] += (SKY_RIM[k] * (0.22 + 0.38 * sun_up) - lit[k]) * pud * soak * 0.22;
            }
        }
        t.quad(
            [
                cam.project(V3::new(a.0, a.1, a.2)),
                cam.project(V3::new(b.0, b.1, b.2)),
                cam.project(V3::new(c.0, c.1, c.2)),
                cam.project(V3::new(d.0, d.1, d.2)),
            ],
            lit,
        );
    };
    let mut pool = MESH_POOL.with(|c| c.take()).unwrap_or_default();
    let mut gmeshes = meshes(std::mem::take(&mut pool.g), gorder.len().div_ceil(BLOCK));
    gmeshes.par_iter_mut().zip(gorder.par_chunks(BLOCK)).for_each(|(m, blk)| {
        m.reset();
        for &(i, j) in blk {
            facet(m, i, j);
        }
        m.seal(fill_bands);
    });
    lap("gbuild");
    // ---- scatter, placed in world space ------------------------------
    //
    // Stones, gravel and tufts sit on a jittered world lattice whose
    // spacing has nothing to do with the tile grid, and their *density*
    // follows the blended material field. That is what makes a path look
    // like scattered stone thinning out into grass rather than a painted
    // diamond.
    const SCAT: i32 = 3; // samples per tile edge
    let sstep = 1.0 / SCAT as f32;
    let wr2 = V3::new(YAW.cos(), 0.0, -YAW.sin());
    // The whole window. It was capped at 13 tiles, which drew a ring of
    // detail round the player in a view whose zoom never changes; what
    // is off screen is rejected per spot below, before it is sampled.
    let srad = gr - 2;
    let spots = baked(&SCATTER_SPOTS, srad, || {
        let mut s: Vec<(i32, i32)> = Vec::new();
        for j in -srad * SCAT..srad * SCAT {
            for i in -srad * SCAT..srad * SCAT {
                s.push((i, j));
            }
        }
        s.sort_by_key(|(i, j)| -(i + j));
        s
    });
    // Same split as the ground: build on the pool, fill in order. Each
    // spot costs a field sample plus, on water, a wave evaluation.
    let spot = |t: &mut Mesh, i: i32, j: i32, sb: &mut SBase| {
        let wxk = player.0 * SCAT + i;
        let wyk = player.1 * SCAT + j;
        if sb.state == 0 {
            let jx = (r01(wxk, wyk, 0x1A1) - 0.5) * sstep * 0.9;
            let jz = (r01(wxk, wyk, 0x1A2) - 0.5) * sstep * 0.9;
            sb.fx = i as f32 * sstep + jx;
            sb.fz = j as f32 * sstep + jz;
            sb.state = 1;
        }
        let (fx, fz) = (sb.fx, sb.fz);
        // Cheap reject first: height only lifts a point up the screen.
        let (fsx, fsy) = flat_screen(fx, fz);
        if fsx < -mside || fsx > lw as f32 + mside || fsy < -mtop || fsy > lh as f32 + mbot {
            return;
        }
        // What this spot grows, decided once per tile window: most
        // spots grow nothing and need neither relief nor occlusion.
        if sb.state == 1 {
            let (h, c, gra, st, wet) = sample(fx, fz);
            let bio = bfx(player.0 as f32 + fx, player.1 as f32 + fz);
            let roll = r01(wxk, wyk, 0x1A3);
            sb.sd = shore(fx, fz);
            sb.stone = st > 0.12 && roll < st * 0.85;
            sb.bush = gra > 0.25 && bio.arid > 0.25 && roll < bio.arid * 0.0048;
            // Grass grows where the ground is drawn as grass. The ground
            // pass turns the turf to bare earth, and in rain to puddles,
            // where this same noise runs low, and a tuft standing on
            // either is a green speck on a brown or grey patch.
            let turf = smoothab(
                0.40,
                0.62,
                fbm((player.0 as f32 + fx) * 0.30, (player.1 as f32 + fz) * 0.30, 0x33, 2),
            );
            sb.tuft = gra > 0.25 && roll < (0.14 + gra * 0.42) * bio.veg * turf * turf;
            (sb.h, sb.wet, sb.arid) = (h, wet, bio.arid);
            if sb.stone || sb.bush || sb.tuft || sb.sd < 5.0 {
                // Scatter takes the road's wear with it, or the gravel in
                // a rut comes out the pale colour of the crown and fills
                // the one part of the street that is meant to be worn
                // smooth.
                sb.col = worn(c, fx, fz);
                sb.land = land_at(fx, fz);
                sb.kept = true;
            }
            sb.state = 2;
        }
        let (h, c, wet, sd) = (sb.h, sb.col, sb.wet, sb.sd);
        let (stone, bush, tuft) = (sb.stone, sb.bush, sb.tuft);
        let in_vortex = || {
            let (wxf, wzf) = (player.0 as f32 + fx, player.1 as f32 + fz);
            vort.iter().any(|v| {
                let (dx, dz) = (wxf - v.x, wzf - v.z);
                dx * dx + dz * dz < v.r * v.r
            })
        };
        let foam = sd < 5.0 || in_vortex();
        if !(stone || bush || tuft || foam) {
            return;
        }
        // Only vortex spray reaches here without a kept relief, and it
        // needs no colour.
        let land = if sb.kept { sb.land } else { land_at(fx, fz) };
        let hh = h + relief_on(fx, fz, wet, land);
        let (sxp, syp, _) = cam.project(V3::new(fx, hh, fz));
        if sxp < -4.0 || sxp > lw as f32 + 4.0 || syp < -12.0 || syp > lh as f32 + 4.0 {
            return;
        }
        let occ = occ_at(fx, fz);

        // Breakers. The colour pass already paints foam on the water; this
        // is the part that makes a wave read as *crashing*, because a
        // crest with real height catches the sun on its seaward face and
        // throws a lip of shade behind it. Same phase as the colour, so
        // the geometry and the foam are the same wave.
        //
        // The shore gate is what keeps `surf` off the thousands of
        // open-water scatter points that could never break, so a
        // whirlpool needs its own way in: a vortex spits spray in deep
        // water, where `sd` is pinned at the maximum. The extra test is
        // a loop over a list that is nearly always empty.
        let surfy = smoothab(0.34, 0.16, hh);
        if surfy > 0.05 && foam {
            let s = surf(fx, fz, sd);
            let (w, shoal, strength) = (s.h, s.shoal, s.strength);
            // Only where the wave is actually breaking. `hh` already
            // carries the swell, so these ride up and down on the real
            // crest rather than floating at mean sea level. A vortex arm
            // is already broken water, so it stands in for the shoaling
            // term rather than adding to it.
            let arm = ((w - 0.52) * 2.4).clamp(0.0, 1.0);
            let amp = (surfy * w * w * smoothab(0.25, 0.75, shoal) * strength.min(1.2))
                .max(surfy * arm * s.swirl * 0.8);
            if amp > 0.26 {
                let rad = sstep * (0.28 + 0.38 * r01(wxk, wyk, 0x1B1));
                let lift = 0.020 + 0.075 * amp;
                // Tinted toward the water rather than pure white: a
                // breaker is aerated sea, and at full white against this
                // palette the crests read as printed marks on the surface.
                let fc = [0.60, 0.70, 0.74];
                for (ax, az, bx, bz, nx, nz) in [
                    (-rad, -rad, rad, -rad, 0.0f32, -1.0f32),
                    (rad, -rad, rad, rad, 1.0, 0.0),
                    (rad, rad, -rad, rad, 0.0, 1.0),
                    (-rad, rad, -rad, -rad, -1.0, 0.0),
                ] {
                    t.tri(
                        cam.project(V3::new(fx + ax, hh, fz + az)),
                        cam.project(V3::new(fx + bx, hh, fz + bz)),
                        cam.project(V3::new(fx, hh + lift, fz)),
                        shade(V3::new(nx, 1.3, nz).norm(), fc, occ * 0.4),
                    );
                }
            }
        }

        // Cobbles and gravel. Density tracks stoniness, so the path
        // frays into the grass at its edges instead of ending on a line.
        if stone {
            let big = r01(wxk, wyk, 0x1A4);
            let rad = sstep * (0.22 + big * 0.32);
            // Narrow tone range. The old one spanned 0.55x to 1.10x of
            // the ground colour, which salted every gravel bed with
            // white specks and read as television static.
            let grey = 0.76 + r01(wxk, wyk, 0x1A5) * 0.38;
            let sc = [c[0] * grey * 1.16, c[1] * grey * 1.14, c[2] * grey * 1.20];
            // One hash, four corner radii and an off-centre apex. A
            // chip of stone is not a cone, and a bed of identical cones
            // is exactly the uniform grid the prop pass is avoiding.
            let hb = h2(wxk, wyk, 0x1A9);
            let bit = |k: u32| ((hb >> (k * 8)) & 0xFF) as f32 / 255.0;
            let cr = |k: u32| rad * (0.52 + 0.80 * bit(k));
            let lift = rad * (0.34 + 0.62 * bit(0));
            let (ox, oz) = ((bit(1) - 0.5) * rad * 0.7, (bit(2) - 0.5) * rad * 0.7);
            let corner = [
                (cr(0), 0.0f32),
                (0.0f32, cr(1)),
                (-cr(2), 0.0f32),
                (0.0f32, -cr(3)),
            ];
            for k in 0..4 {
                let (ax, az) = corner[k];
                let (bx, bz) = corner[(k + 1) % 4];
                // Half a closed cone faces away from the camera, and
                // the near side already covers it. Skipping is free.
                if ax + bx + az + bz <= 0.0 {
                    continue;
                }
                t.tri(
                    cam.project(V3::new(fx + ax, hh, fz + az)),
                    cam.project(V3::new(fx + bx, hh, fz + bz)),
                    cam.project(V3::new(fx + ox, hh + lift, fz + oz)),
                    shade(
                        V3::new(ax + bx, 1.1, az + bz).norm(),
                        jit(sc, k as i32, wxk, 0x1AA, 0.07),
                        occ,
                    ),
                );
            }
        } else if bush {
            // Dead bushes. Rare on purpose: the whole read of a desert
            // is emptiness with something in it, and at the density
            // that looks right for tufts these turn the ground into
            // bracken. They ride the same `arid` weight as everything
            // else dry, so they thin out into the scrub rather than
            // stopping on the biome boundary.
            dead_bush(
                t,
                &cam,
                V3::new(fx, hh, fz),
                0.30 + 0.22 * r01(wxk, wyk, 0x1AB),
                h2(wxk, wyk, 0x1AC),
                occ,
                &shade,
            );
        } else if tuft {
            // Tufts. Billboarded so a blade never vanishes at this
            // resolution, and leaning so a field has a direction.
            //
            // Thinned by the biome as well as by grassiness: a desert
            // floor stippled at a meadow's density read as a lawn that
            // had merely been recoloured, which is what it was.
            let rh = r01(wxk, wyk, 0x1A6);
            let hgt2 = 0.10 + rh * 0.20;
            // A tuft is the ground it grows out of, lifted. Derived
            // rather than stated, so it dries off with the biome
            // instead of staying the one green that gave a sand dune a
            // five o'clock shadow. The multipliers are the ones that
            // reproduce the old constant over a meadow, so nothing
            // green moved.
            let g = jit(
                [c[0] * 1.17, c[1] * 1.21, c[2] * 1.06],
                wxk,
                wyk,
                0x1A7,
                0.26,
            );
            // A blade narrower than a pixel is a dot that winks on and
            // off as the camera slides, so the tuft is widened to read
            // as a tuft instead.
            let hwx = wr2.x * PX;
            let hwz = wr2.z * PX;
            t.tri(
                cam.project(V3::new(fx - hwx, hh, fz - hwz)),
                cam.project(V3::new(fx + hwx, hh, fz + hwz)),
                cam.project(V3::new(fx + 0.04, hh + hgt2, fz + 0.02)),
                shade(up, g, occ),
            );
            // Flowers, but not on dry ground: a wildflower head in the
            // middle of a desert is the single loudest wrong pixel the
            // old renderer put on screen.
            if rh > 0.90 && sb.arid < 0.3 {
                let pal = [
                    [0.90, 0.82, 0.32],
                    [0.82, 0.36, 0.44],
                    [0.72, 0.62, 0.88],
                    [0.94, 0.94, 0.90],
                ];
                let fc = pal[(h2(wxk, wyk, 0x1A8) % 4) as usize];
                t.tri(
                    cam.project(V3::new(fx - PX * 0.8, hh + hgt2, fz - PX * 0.8)),
                    cam.project(V3::new(fx + PX * 0.8, hh + hgt2, fz + PX * 0.8)),
                    cam.project(V3::new(fx, hh + hgt2 + PX * 1.2, fz)),
                    shade(up, fc, occ * 0.5),
                );
            }
        }
    };
    if fresh {
        wsbase.clear();
        wsbase.resize(spots.len(), SBase::default());
    }
    let mut smeshes = meshes(std::mem::take(&mut pool.s), spots.len().div_ceil(BLOCK));
    let build_s = || {
        smeshes
            .par_iter_mut()
            .zip(spots.par_chunks(BLOCK))
            .zip(wsbase.par_chunks_mut(BLOCK))
            .for_each(|((m, blk), sbs)| {
                m.reset();
                for (&(i, j), sb) in blk.iter().zip(sbs.iter_mut()) {
                    spot(m, i, j, sb);
                }
                m.seal(fill_bands);
            });
    };
    // ---- objects on the ground ---------------------------------------
    //
    // Per tile and independent, so the same build-then-fill split
    // applies. Trees and masonry are the heaviest geometry in the frame.
    let oorder = baked(&OBJECT_ORDER, radius, || {
        diagonals(-radius, radius + 1).collect()
    });
    // A brick stack and its smoke, standing on a roof whose height the
    // caller already knows. Shared by the house builder and by the
    // per-tile roof fallback so the two cannot drift apart.
    let chimney = |t: &mut Mesh, cxp: f32, czp: f32, foot: f32, occ: f32, kx: i32, kz: i32| {
        let p = |x: f32, y: f32, z: f32| cam.project(V3::new(x, y, z));
        let stack = foot + 0.46 + 0.30 * r01(kx, kz, 0x7201);
        let cr = 0.10;
        let brick = jit([0.44, 0.33, 0.28], kx, kz, 0x7202, 0.10);
        // Four courses of brick, each its own colour.
        const NC: i32 = 4;
        for k in 0..NC {
            let ya = foot + (stack - foot) * k as f32 / NC as f32;
            let yb = foot + (stack - foot) * (k + 1) as f32 / NC as f32;
            for (ax, az, bx2, bz2, nx, nz) in [
                (-cr, -cr, cr, -cr, 0.0f32, -1.0f32),
                (cr, -cr, cr, cr, 1.0, 0.0),
                (cr, cr, -cr, cr, 0.0, 1.0),
                (-cr, cr, -cr, -cr, -1.0, 0.0),
            ] {
                let c = jit(brick, kx * 11 + k, kz * 11 + nx as i32, 0x7203, 0.16);
                t.quad(
                    [
                        p(cxp + ax, yb, czp + az),
                        p(cxp + bx2, yb, czp + bz2),
                        p(cxp + bx2, ya, czp + bz2),
                        p(cxp + ax, ya, czp + az),
                    ],
                    shade(V3::new(nx, 0.0, nz), c, occ * 0.5),
                );
            }
        }
        // Flared cap with a dark flue down the middle.
        let cap = cr * 1.35;
        t.quad(
            [
                p(cxp - cap, stack, czp - cap),
                p(cxp + cap, stack, czp - cap),
                p(cxp + cap, stack, czp + cap),
                p(cxp - cap, stack, czp + cap),
            ],
            shade(
                up,
                [brick[0] * 1.2, brick[1] * 1.15, brick[2] * 1.1],
                occ * 0.4,
            ),
        );
        t.quad(
            [
                p(cxp - cr * 0.5, stack + 0.006, czp - cr * 0.5),
                p(cxp + cr * 0.5, stack + 0.006, czp - cr * 0.5),
                p(cxp + cr * 0.5, stack + 0.006, czp + cr * 0.5),
                p(cxp - cr * 0.5, stack + 0.006, czp + cr * 0.5),
            ],
            [0.035, 0.030, 0.030],
        );
        // Smoke. Blended rather than opaque, billboarded onto the screen
        // plane, drifting downwind as it rises and widening as it thins.
        for k in 0..5 {
            let ph = (wave * 0.22 + k as f32 * 0.21 + r01(kx, kz, 0x7204)) % 1.0;
            let rise = ph * 1.05;
            let rad = 0.055 + ph * 0.17;
            let fade = (1.0 - ph) * 0.42 * (1.0 - occ * 0.4);
            if fade < 0.02 {
                continue;
            }
            let px2 = cxp + wr.x * rise * 0.30 + (ph * 9.0 + k as f32).sin() * 0.035;
            let pz2 = czp + wr.z * rise * 0.30;
            let py2 = stack + 0.06 + rise;
            t.quad_blend(
                [
                    p(px2 - wr.x * rad, py2 + rad, pz2 - wr.z * rad),
                    p(px2 + wr.x * rad, py2 + rad, pz2 + wr.z * rad),
                    p(px2 + wr.x * rad, py2 - rad, pz2 + wr.z * rad),
                    p(px2 - wr.x * rad, py2 - rad, pz2 - wr.z * rad),
                ],
                [0.70, 0.71, 0.74],
                fade,
            );
        }
    };

    // ---- wildlife ------------------------------------------------------
    //
    // Who is where and who has just been scared off, settled before the
    // props because a tree a flock has left shakes. Drawn after them.
    let fenv = fauna::Env {
        cam: &cam,
        player,
        eye: (0.5 + slx, 0.5 + slz),
        radius,
        seed: world.seed,
        phase,
        hour,
        rain: air.rain.max(0.0),
        tiles,
        flow,
        dist,
        at: &at,
        fresh,
    };
    let surface = world.dim == Dimension::Surface;
    let shakes = if surface { fauna::plan(&fenv) } else { Vec::new() };

    // `mut` because the prop builders are generic over the sink and the
    // call sites pass `&mut t`, which needs a mutable binding to reborrow.
    //
    // `sh` collects the shadows the tile throws, kept apart from the
    // geometry because the two are rasterised differently and in that
    // order: see `Target::shadow`.
    //
    // `gl` takes light that has to be laid over the finished props: a
    // blend writes no depth, so a prop drawn after one and behind it
    // would paint over the glow.
    let object = |mut t: &mut Mesh, sh: &mut Mesh, gl: &mut Mesh, dx: i32, dy: i32| {
        let i = at(dx, dy);
        let wx = player.0 + dx;
        let wy = player.1 + dy;
        let tl = tiles[i];
        let is_deck = matches!(tl, Tile::Dock);
        // A river bridge: a deck tile of one, or open water where a span
        // of one fell in.
        let span = flow[i];
        let is_span = (is_deck && span.deck()) || span.bridge & crate::hydro::BRIDGE_GAP != 0;
        let is_roof = matches!(tl, Tile::Roof);
        let mut is_rock = is_boulder(tl);
        let mut is_struct = matches!(
            tl,
            Tile::Wall
                | Tile::LandmarkWall
                | Tile::Roof
                | Tile::CaveWall
                | Tile::OreRock
                | Tile::Stalactite
                // Basalt is rock like the rest of them. Left out, the
                // inferno's walls were a colour on the floor with no
                // mass: the strata builder is what makes a cave wall a
                // wall rather than a tint.
                | Tile::InfernoWall
                | Tile::DoorHouse
                | Tile::DoorRod
                | Tile::DoorSchool
                | Tile::LandmarkDoor
        );
        let is_cactus = tl == Tile::Cactus;
        // Which dimension entrance this cell hosts, if any. Resolved
        // before the cull because these tiles are in none of the sets
        // above: falling through to ordinary ground is exactly the bug
        // that made every mineshaft and pyramid invisible.
        let gate = gate_at(tl, wx, wy, world.seed);
        // Same story for the village fittings: a well is in none of the
        // sets above either, so without this the cull throws it away
        // before anything has a chance to build it.
        let fitting = fitting_at(tl);
        // A discovery on open ground: see `crate::discoveries`. One hash
        // for the cells without one.
        let find = crate::discoveries::spot_at(world, wx, wy).map(|s| (s.prop, crate::discoveries::shown_spent(wx, wy)));
        // And for the people. A villager stands on a path or on open
        // grass, which are exactly the cells this cull exists to throw
        // away, so without the exemption the whole roster is invisible
        // however carefully it is modelled.
        let who = folk[i];
        // Does this cell of street carry a kerb, and on which side?
        // Resolved before the cull for the same reason a fitting is:
        // paving is exactly what the cull exists to throw away.
        let kerb = road[i]
            .map(|r| (r.along_x, crate::world::road_kerbs(wx, wy, &r)))
            .filter(|(_, (a, b))| *a || *b);
        // The unnamed ones, who are only ever on paving the roster has
        // left empty, or on the lip of the jetty.
        let stroll = if who.is_none() && !(dx == 0 && dy == 0) {
            let quay = tl == Tile::Dock
                && [(0, -1), (1, 0), (0, 1), (-1, 0)]
                    .iter()
                    .any(|(a, b)| {
                        matches!(
                            tiles[at(dx + a, dy + b)],
                            Tile::Water | Tile::DeepWater | Tile::MineralWater
                        )
                    });
            stroller_at(tl, quay, wx, wy, world.dim)
        } else {
            None
        };
        if !is_struct
            && !is_rock
            && !is_deck
            && !is_span
            && !is_tree(tl)
            && !is_cactus
            && gate.is_none()
            && fitting.is_none()
            && find.is_none()
            && who.is_none()
            && stroll.is_none()
            && kerb.is_none()
            && !(dx == 0 && dy == 0)
        {
            return;
        }
        // Which building this tile belongs to, if any. Resolved before
        // the cull because the answer for all but one tile of a
        // building is "nothing to do": one cell raises the whole thing.
        //
        // Asked of the settlement plan rather than recovered from the
        // tiles. The plan is the only place the building's *kind* is
        // written down, and a renderer that cannot tell a church from a
        // cottage has to draw them the same. Recovery could not be
        // taught the kind either, because the tile convention does not
        // encode it, and it could not survive the two plans that are
        // not rectangles: `house_plan` walks a roof course and an
        // L-shaped house has two of them meeting at an elbow.
        //
        // The cost is a lookup, not a plan: `settlement_plan` keeps the
        // last few towns per thread and a tile query is a slot index
        // into one. It is only asked on the tiles a building is spelt
        // out with, which is a small part of the window.
        let bld = if is_building(tl) && world.dim == Dimension::Surface {
            crate::world::build_at(wx, wy, world.seed)
        } else {
            None
        };
        // Landmarks and the underground dimensions write house tiles
        // that no settlement plan covers, so recovery stays as the
        // fallback for them and they keep the generic house.
        let plan = match &bld {
            Some(b) => Some((
                b.x0 - player.0,
                b.y0 - player.1,
                b.x1 - player.0,
                b.y1 - player.1,
            )),
            None if is_building(tl) => house_plan(
                |ax, az| is_building(tiles[at(ax, az)]),
                |ax, az| matches!(tiles[at(ax, az)], Tile::Roof),
                dx,
                dy,
            ),
            None => None,
        };
        if let Some((hx0, hz0, _, _)) = plan {
            // The anchor is the first cell the building's own mask
            // occupies, not the corner of its box. An L-shaped house
            // has a bite out of a back corner and that corner is open
            // ground, so anchoring on the box would leave the house
            // waiting for a cell that is never built.
            let anchor = match &bld {
                Some(b) => {
                    let (ax, az) = build_anchor(b);
                    (ax - player.0, az - player.1)
                }
                None => (hx0, hz0),
            };
            if (dx, dy) != anchor {
                return;
            }
        }
        // A lone wall tile is not a piece of rampart. Built as one it
        // reads as a chunk of village masonry dropped in a field, which
        // is what made the scattered ones look like tombstones; as a
        // boulder it reads as the standing stone it is meant to be.
        if matches!(tl, Tile::Wall | Tile::LandmarkWall)
            && plan.is_none()
            && ![(1i32, 0i32), (-1, 0), (0, 1), (0, -1)]
                .iter()
                .any(|&(ex, ez)| {
                    matches!(
                        tiles[at(dx + ex, dy + ez)],
                        Tile::Wall
                            | Tile::LandmarkWall
                            | Tile::Roof
                            | Tile::DoorHouse
                            | Tile::DoorRod
                            | Tile::DoorSchool
                            | Tile::LandmarkDoor
                    )
                })
        {
            is_struct = false;
            is_rock = true;
        }
        let x0 = dx as f32;
        let z0 = dy as f32;
        // Cull before sampling the ground, not after: `ground` is the
        // expensive call here and most of the window is off screen.
        // A house is culled on the centre of its plan, not on its corner
        // tile, or an eight-wide one vanishes while half of it is still
        // on screen.
        let (ccx, ccz) = match plan {
            Some((a, b, c, d)) => ((a + c + 1) as f32 * 0.5, (b + d + 1) as f32 * 0.5),
            None => (x0 + 0.5, z0 + 0.5),
        };
        let (cxp, cyp) = flat_screen(ccx, ccz);
        // `cyp` is where the tile's *ground* lands, and everything here
        // is drawn standing up from it, so the object occupies screen
        // rows above `cyp` and none below. The margins are therefore
        // lopsided on purpose: a caster whose base has gone off the
        // bottom still has its crown in view and must survive, while
        // one off the top has already left entirely.
        //
        // The bottom margin used to be the smaller of the two, which is
        // backwards, and it only started showing when the trees grew
        // tall enough to reach past it: a conifer based just below the
        // viewport was culled with its top half still on screen.
        //
        // The margin also has to grow with the thing being tested,
        // because the test is on the *centre* of the plan. A nine-wide
        // building covers about nine tiles of picture, so its centre
        // sits four and a half tiles outside the frame while a third of
        // it is still on screen, against a side margin of three. It was
        // culled while visible and popped back in as the camera moved,
        // which is exactly what a house appearing out of empty ground
        // looks like.
        let (hx, hz) = match plan {
            Some((a, b, c, d)) => (
                (c - a + 1) as f32 * 0.5,
                (d - b + 1) as f32 * 0.5,
            ),
            // A stone bridge's approach runs a couple of tiles past it.
            None if is_span => (2.5, 2.5),
            None => (0.5, 0.5),
        };
        // Both ground axes contribute to the screen footprint, so the
        // reach is their sum rather than the larger of the two.
        let reach = (hx + hz) * tile_px;
        if cxp < -tile_px * 3.0 - reach
            || cxp > lw as f32 + tile_px * 3.0 + reach
            || cyp < -tile_px * 4.0 - reach
            || cyp > lh as f32 + tile_px * 14.0 + reach
        {
            return;
        }
        // Decks are built on pilings, so they sit on mean sea level and
        // stay put while the water under them moves.
        let (gy, _) = if is_deck {
            ground_still(x0 + 0.5, z0 + 0.5)
        } else {
            ground(x0 + 0.5, z0 + 0.5)
        };
        let p = |x: f32, y: f32, z: f32| cam.project(V3::new(x, y, z));
        let (th, base, sf) = tile_look(tl);
        // Sampled near the top of the object rather than at its foot.
        // The shadow field carries structures now, so testing at ground
        // level puts every wall in the shade of the wall beside it.
        let occ = shadowed(
            &occh,
            &at,
            radius,
            dx,
            dy,
            gy + if stands_on_ground(tl) { th * 0.8 } else { 0.0 },
            sun_dir,
            throw.soft,
        );
        let base = jit(base, wx, wy, 0xA11C, 0.07);

        // Everything here is built at full detail however far away it
        // is. There used to be a distance switch that dropped bough
        // tiers, prism sides and shadow rings past fifteen tiles, and
        // the view reaches fifty: almost all of the screen was the
        // cheap version, and because the switch was a circle centred on
        // the player it drew a visible ring that walked around with
        // them. Any threshold does that, wherever it is put, so there
        // is no longer one.

        // ---- the shadow this tile throws ----------------------------
        //
        // Only for the things the march cannot see, which since
        // structures came out of the height field is everything the
        // object pass builds: masonry, a boulder, a tree, a jetty. A
        // cliff is the exception and keeps the march, because it is the
        // one caster too big to be worth projecting.
        //
        // `shadow` is already faded for the hour, so at night this is
        // zero and the footprint builders return without building
        // anything at all.
        let shadow = sun_up * 0.95;
        // The live ground, which is what a shadow lands on: over water
        // that is the swell, so a shadow rides it instead of lying flat
        // across it.
        let floor_at = |x: f32, z: f32| ground(x, z).0;
        let cast_lozenge = |sh: &mut Mesh, fx: f32, fz: f32, fr: f32, ty: f32, tr: f32, s: f32| {
            footprint(sh, &cam, &floor_at, throw, (fx, fz), fr, ty, tr, s);
        };

        // ---- the people ---------------------------------------------
        //
        // Drawn before the tile's own geometry and without returning:
        // half the roster stands on the quay, and the quay still has
        // to be built under them.
        //
        // A person is the one thing in the object pass that stands on
        // the *walkable* surface rather than on the terrain, which on
        // a jetty is the planks. That is what `stand` answers, and it
        // is handed to the site as its ground so the figure's feet,
        // the slope it corrects for and the shadow it throws all agree
        // about what it is standing on.
        if let Some(tint) = who.map(|n| folk_rgb(n.render_color())).or(stroll) {
            let walk_at = |x: f32, z: f32| stand(x, z, x.floor() as i32, z.floor() as i32);
            let site = Site {
                cam: &cam,
                shade: &shade,
                ground: &walk_at,
                cx: x0 + 0.5,
                cz: z0 + 0.5,
                gy: walk_at(x0 + 0.5, z0 + 0.5),
                wx,
                wy,
                // Softened the way the player's always was. A person
                // is a few pixels across and standing in full shade
                // turns them into a silhouette with no colour left in
                // it, and the colour is how you tell one from another.
                occ: shadowed(&occh, &at, radius, dx, dy, gy + 0.5, sun_dir, throw.soft) * 0.45,
                wave,
                detail: true,
                throw,
                shadow,
                turn: SOUTH,
            };
            let job = chore_at(wx, wy, dx, dy, &tiles, &at, world.dim);
            site.person(&mut *t, sh, &folk_at(wx, wy, wave, tint, job));
        }

        // ---- a dimension entrance -----------------------------------
        //
        // One model per anchor cell, covering the whole footprint the
        // generator reserved with frame tiles, and nothing drawn for the
        // frame cells themselves. See the entrances section.
        if let Some(g) = gate {
            // Occlusion sampled a metre up rather than at the foot. An
            // arch is three tiles tall and these things are often cut
            // into a bank, so testing at ground level put every gateway
            // in the shade of the slope it is built against.
            let site = Site {
                cam: &cam,
                shade: &shade,
                ground: &floor_at,
                cx: x0 + 0.5,
                cz: z0 + 0.5,
                gy,
                wx,
                wy,
                occ: shadowed(&occh, &at, radius, dx, dy, gy + 1.0, sun_dir, throw.soft),
                wave,
                detail: true,
                throw,
                shadow,
                turn: SOUTH,
            };
            site.build(&mut *t, sh, g);
            return;
        }

        // ---- the kerb -----------------------------------------------
        //
        // Before the fitting and without returning: a lamppost stands
        // on the verge of a street and the street still has an edge
        // where it does.
        if let Some((along_x, (klo, khi))) = kerb {
            let site = Site {
                cam: &cam,
                shade: &shade,
                ground: &floor_at,
                cx: x0 + 0.5,
                cz: z0 + 0.5,
                gy,
                wx,
                wy,
                occ: shadowed(&occh, &at, radius, dx, dy, gy + 0.2, sun_dir, throw.soft),
                wave,
                detail: true,
                throw,
                // No cast shadow. A kerb is two rendered pixels tall
                // and its own shading is the shadow; a projected
                // footprint off every one of them would lay a second
                // dark line down the verge of every street in the
                // village.
                shadow: 0.0,
                turn: SOUTH,
            };
            site.kerb(&mut *t, along_x, klo, khi);
        }

        // ---- a discovery ----------------------------------------------
        //
        // Drawn and then carried on past: the cell is open ground and
        // the player or a passer-by may be standing on it.
        if let Some((prop, spent)) = find {
            let site = Site {
                cam: &cam,
                shade: &shade,
                ground: &floor_at,
                cx: x0 + 0.5,
                cz: z0 + 0.5,
                gy,
                wx,
                wy,
                occ: shadowed(&occh, &at, radius, dx, dy, gy + 0.2, sun_dir, throw.soft),
                wave,
                detail: true,
                throw,
                shadow,
                turn: SOUTH,
            };
            site.find(&mut *t, sh, prop, spent);
        }

        // ---- a village fitting --------------------------------------
        //
        // One model, standing on its own cell, built from the same
        // frame the gateways use. Occlusion is sampled at waist height:
        // these are chest-high things in a street, so the foot of one
        // is in the shade of the house opposite long before the thing
        // itself is.
        if let Some(f) = fitting {
            let site = Site {
                cam: &cam,
                shade: &shade,
                ground: &floor_at,
                cx: x0 + 0.5,
                cz: z0 + 0.5,
                gy,
                wx,
                wy,
                occ: shadowed(&occh, &at, radius, dx, dy, gy + 0.5, sun_dir, throw.soft),
                wave,
                detail: true,
                throw,
                shadow,
                turn: SOUTH,
            };
            site.fit(&mut *t, sh, f);
            return;
        }

        // ---- a building, built from its plan ------------------------
        //
        // One cell of the plan gets here and raises the whole thing.
        // Nothing inside the footprint is drawn, because nothing inside
        // a building is visible from outside it.
        //
        // Every kind is assembled out of `Mass`es - a rectangle of
        // coursed wall with a roof on it - plus whatever is particular
        // to the kind: a spire, a parapet, four sails, a jetty. The L
        // and the Roman range are the two plans that are not one
        // rectangle, and both come out as two or four masses sharing an
        // eave rather than as a special case in the mass builder.
        if let Some((hx0, hz0, hx1, hz1)) = plan {
            let kind = bld.map(|b| b.kind).unwrap_or(BuildKind::Cottage);
            let var = bld.map(|b| b.var).unwrap_or(0);
            let (ax0, az0) = (hx0 as f32, hz0 as f32);
            let (ax1, az1) = ((hx1 + 1) as f32, (hz1 + 1) as f32);
            let (bw, bd) = (ax1 - ax0, az1 - az0);
            // Every roll a building makes is keyed on its own corner in
            // world space, so it keeps its shape as the player walks and
            // across runs of the game.
            let (kx, kz) = (player.0 + hx0, player.1 + hz0);

            // One floor level for the whole plan, read still and at the
            // highest corner. A building does not follow the ground the
            // way terrain does, and a building over water does not ride
            // the swell.
            let (mut floor, mut foot) = (f32::MIN, f32::MAX);
            for (sx, sz) in [
                (ax0 + 0.5, az0 + 0.5),
                (ax1 - 0.5, az0 + 0.5),
                (ax0 + 0.5, az1 - 0.5),
                (ax1 - 0.5, az1 - 0.5),
            ] {
                let g = ground_still(sx, sz).0;
                floor = floor.max(g);
                foot = foot.min(g);
            }
            // Standing in water it is a stilt house: a plank platform
            // on driven posts under a thatched roof. Anchored to mean
            // sea level like the jetty, so it does not bob.
            //
            // The question is asked of what is *around* the plan, not
            // of what is under it: the footprint tiles are the house,
            // so the height field reads them as ground whatever they
            // are standing in.
            let (mut seaward, mut sea) = (0, 0.0f32);
            for (sx, sz) in [
                (hx0 - 1, hz0 - 1),
                (hx1 + 1, hz0 - 1),
                (hx0 - 1, hz1 + 1),
                (hx1 + 1, hz1 + 1),
            ] {
                if matches!(
                    tiles[at(sx, sz)],
                    Tile::Water | Tile::DeepWater | Tile::MineralWater | Tile::Seabed | Tile::Kelp
                ) {
                    seaward += 1;
                    sea = sea.max(ground_still(sx as f32 + 0.5, sz as f32 + 0.5).0);
                }
            }
            // A fisherman's hut is on posts over water by definition,
            // and anything else that finds itself standing in one gets
            // the same treatment rather than a flooded cellar.
            let stilt = seaward >= 2 || kind == BuildKind::FishersHut;
            if stilt && seaward > 0 {
                // Level with the jetty it is tied to, which uses the
                // same offset off the same still reference.
                floor = sea + 0.62;
                foot = floor;
            }
            let occ = shadowed(&occh, &at, radius, dx, dy, floor + 1.1, sun_dir, throw.soft);
            let (mx, mz) = ((ax0 + ax1) * 0.5, (az0 + az1) * 0.5);
            let night = 1.0 - ((sun.0 + sun.1 + sun.2) / 3.0).clamp(0.0, 1.0);
            // The plan's way in, as a point on the local grid. Only a
            // kind that puts something *over* its door needs this; the
            // walls find theirs by reading the tile under each bay.
            let door = bld
                .map(|b| {
                    (
                        (b.door.0 - player.0) as f32 + 0.5,
                        (b.door.1 - player.1) as f32 + 0.5,
                    )
                })
                .unwrap_or((mx, az1 - 0.5));
            // Which cells of the plan a mass stands over, which is how
            // the wall builder counts its bays and finds its door. A
            // mass set in from the plot edge still belongs to the cells
            // it covers, so this is a floor of the rectangle and not a
            // reading of the plan's corners.
            let tr_of = |r: (f32, f32, f32, f32)| -> (i32, i32, i32, i32) {
                let cell = |a: f32, o: f32, lo: i32, hi: i32| {
                    (lo + (a - o).floor() as i32).clamp(lo, hi)
                };
                (
                    cell(r.0 + 0.001, ax0, hx0, hx1),
                    cell(r.1 + 0.001, az0, hz0, hz1),
                    cell(r.2 - 0.001, ax0, hx0, hx1),
                    cell(r.3 - 0.001, az0, hz0, hz1),
                )
            };

            // ---- the palette ----------------------------------------
            let stone = jit([0.60, 0.55, 0.47], kx, kz, 0x9101, 0.07);
            let plank = jit([0.47, 0.33, 0.21], kx, kz, 0x9102, 0.07);
            let daub = jit([0.52, 0.44, 0.33], kx, kz, 0x9109, 0.09);
            let ashlar = jit([0.66, 0.65, 0.61], kx, kz, 0x910A, 0.05);
            let brickc = jit([0.52, 0.31, 0.25], kx, kz, 0x910B, 0.07);
            let thatch = jit([0.58, 0.48, 0.27], kx, kz, 0x9103, 0.06);
            let clay = jit([0.45, 0.23, 0.18], kx, kz, 0x9104, 0.06);
            let slate = jit([0.33, 0.34, 0.38], kx, kz, 0x910C, 0.06);
            let lead = jit([0.40, 0.42, 0.44], kx, kz, 0x910D, 0.05);
            // The fishing trade's roof. Glazed blue tile, and well
            // clear of the grey-blue slate a church gets: the whole
            // point is that the player can tell a rod shop and a
            // school from everything else on the street, so it has to
            // be the most saturated roof in the town.
            let bluetile = jit([0.16, 0.34, 0.62], kx, kz, 0x910F, 0.05);

            // ---- one rectangular mass -------------------------------
            //
            // Walls on the two faces the camera can see, laid out
            // across the whole wall rather than tile by tile (a bond
            // that restarts at every tile boundary leaves a mortar
            // joint running the full height of the wall at each one),
            // then the roof the mass asked for.
            let bmass = |t: &mut Mesh, m: &Mass| {
                let (ax0, az0, ax1, az1) = m.r;
                let (bw, bd) = (ax1 - ax0, az1 - az0);
                let (mx, mz) = ((ax0 + ax1) * 0.5, (az0 + az1) * 0.5);
                let (floor, foot, eave) = (m.floor, m.foot, m.eave);
                let (kx, kz) = (kx + m.salt, kz + m.salt * 7);
                let wallc = m.wall;
                let roofc = m.roofc;
                // Roof geometry, as one surface. Gables, verges,
                // fascia, parapet and the chimney foot all read it, so
                // none of them can disagree with the shingles about
                // where the roof is.
                let (over, hip, along_x, slope) = match m.roof {
                    Roof::Pitch {
                        along_x,
                        slope,
                        over,
                    } => (over, false, along_x, slope),
                    Roof::Hip { slope, over } => (over, true, bw >= bd, slope),
                    Roof::Dome { over } => (over, true, bw >= bd, 0.9),
                    _ => (0.0, false, bw >= bd, 0.0),
                };
                let (rx0, rx1) = (ax0 - over, ax1 + over);
                let (rz0, rz1) = (az0 - over, az1 + over);
                // Never negative. A kind can hand over a mass with no
                // depth at all - a Roman side range on the shallowest
                // plan it is allowed - and a negative half-span would
                // take the roof surface with it.
                let half = (if hip {
                    (rx1 - rx0).min(rz1 - rz0)
                } else if along_x {
                    rz1 - rz0
                } else {
                    rx1 - rx0
                } * 0.5)
                    .max(0.0);
                let rise = half * slope;
                let ridge = eave + rise;
                // Height of the roof surface over a plan point. Written
                // as "how far in from the nearest eave am I", which is
                // a hip with no special cases and a gable by simply not
                // asking about the two ends.
                let roof_y = |x: f32, z: f32| -> f32 {
                    if matches!(m.roof, Roof::Flat { .. } | Roof::Bare) {
                        return eave;
                    }
                    let i = if hip {
                        (x - rx0).min(rx1 - x).min(z - rz0).min(rz1 - z)
                    } else if along_x {
                        (z - rz0).min(rz1 - z)
                    } else {
                        (x - rx0).min(rx1 - x)
                    };
                    if matches!(m.roof, Roof::Dome { .. }) {
                        // Quarter circle: steep at the eave, level at the crown.
                        let u = 1.0 - (i / half.max(1e-3)).clamp(0.0, 1.0);
                        return eave + rise * (1.0 - u * u).max(0.0).sqrt();
                    }
                    eave + slope * i.clamp(0.0, half)
                };
                // Where the masonry stops. A parapet carries on past
                // the eave with nothing behind it.
                let wall_top = |x: f32, z: f32| -> f32 {
                    match m.roof {
                        Roof::Flat { parapet } => eave + parapet,
                        Roof::Bare => eave,
                        _ => roof_y(x, z),
                    }
                };

                // ---- the two facades the camera can see -------------
                //
                // The other two face away and are never built.
                //
                // An arcade has no facade to build: its roof stands on
                // piers the kind puts under it, and running the wall
                // builder with every opening suppressed gave a market
                // hall a solid skirt of masonry where the stalls go.
                for (fe, dim) in [(true, 0.88f32), (false, 0.64f32)] {
                    if m.open == Open::Arcade {
                        break;
                    }
                    let normal = if fe {
                        V3::new(1.0, 0.0, 0.0)
                    } else {
                        V3::new(0.0, 0.0, 1.0)
                    };
                    let len = if fe { bd } else { bw };
                    if len < 0.2 {
                        continue;
                    }
                    // A piece of the face, with its two top corners at
                    // whatever heights are asked for.
                    //
                    // Two, not one, because everything above the eave
                    // is cut by the rake of the roof, and a rake is a
                    // straight slope. Given one height the only way to
                    // follow it is to chop the panel into vertical
                    // slices each capped at its lower end, which is
                    // where the staircase along every gable came from.
                    // Given two, the top edge is the slope itself and
                    // the rasteriser takes it like any other diagonal.
                    let fqr = |a: f32,
                               b: f32,
                               y0: f32,
                               ya: f32,
                               yb: f32,
                               out: f32|
                     -> [(f32, f32, f32); 4] {
                        if fe {
                            let xx = ax1 + out;
                            [
                                p(xx, ya, az0 + a * bd),
                                p(xx, yb, az0 + b * bd),
                                p(xx, y0, az0 + b * bd),
                                p(xx, y0, az0 + a * bd),
                            ]
                        } else {
                            let zz = az1 + out;
                            [
                                p(ax0 + a * bw, ya, zz),
                                p(ax0 + b * bw, yb, zz),
                                p(ax0 + b * bw, y0, zz),
                                p(ax0 + a * bw, y0, zz),
                            ]
                        }
                    };
                    let fq = |a: f32, b: f32, y0: f32, y1: f32, out: f32| -> [(f32, f32, f32); 4] {
                        fqr(a, b, y0, y1, y1, out)
                    };
                    // Whether the ridge runs into this facade, which is
                    // what decides if it carries a gable above the eave.
                    let gabled = matches!(m.roof, Roof::Pitch { .. }) && (fe == along_x);
                    // Underside of the roof over a point along this
                    // wall. Both the backing and the gable courses read
                    // it, so neither can disagree with the pitch about
                    // where the wall has to stop.
                    let at_u = |u: f32| {
                        if fe {
                            wall_top(ax1, az0 + u * bd)
                        } else {
                            wall_top(ax0 + u * bw, az1)
                        }
                    };
                    // Solid backing behind the courses, so the joints
                    // never open onto the sky or onto the inside.
                    //
                    // Its top follows the roof. A single rectangle
                    // carried up to the ridge stands proud of a pitched
                    // roof everywhere except directly under the ridge
                    // itself, and past the roof's silhouette that
                    // corner showed through as a black triangular fin.
                    //
                    // Each piece now carries its two ends' own heights
                    // rather than the lower of them, so the top edge
                    // is the rake and not a flight of steps. A pitch
                    // breaks only at the ridge and the ridge is the
                    // middle of the face, which is a piece boundary,
                    // so the result is exact. A hip can break
                    // elsewhere, but a hip has no gable and this is
                    // all behind the courses there.
                    const NB: i32 = 12;
                    // Lifted from a near-black backing. Now that the
                    // joints are actually seen, a 40% backing read as a
                    // grid of slots cut through the wall rather than as
                    // mortar between stones.
                    let back = [
                        wallc[0] * 0.54 * dim,
                        wallc[1] * 0.52 * dim,
                        wallc[2] * 0.52 * dim,
                    ];
                    for g in 0..NB {
                        let (a, b) = (g as f32 / NB as f32, (g + 1) as f32 / NB as f32);
                        t.quad_behind(
                            fqr(a, b, foot - 0.4, at_u(a), at_u(b), 0.0),
                            shade(normal, back, occ * 0.5),
                        );
                    }
                    // Openings are measured out first so the courses
                    // can be laid *around* them. Drawn over the
                    // finished wall instead they lose the depth test to
                    // the stones, which stand proud of the wall plane
                    // by more than a window is recessed into it.
                    //
                    // Door and window go on the tiles the generator
                    // chose, so the way in is where the game says it is.
                    let (tx0, tz0, tx1, tz1) = m.tr;
                    let ntile = if fe { tz1 - tz0 + 1 } else { tx1 - tx0 + 1 };
                    let ntile = ntile.max(1);
                    let mut holes = [(0.0f32, 0.0f32, 0.0f32, 0.0f32, false); 8];
                    let mut nh = 0usize;
                    for k in 0..ntile.min(8) {
                        if m.open == Open::Blind {
                            break;
                        }
                        let (ttx, ttz) = if fe { (tx1, tz0 + k) } else { (tx0 + k, tz1) };
                        let u0 = k as f32 / ntile as f32;
                        let u1 = (k + 1) as f32 / ntile as f32;
                        let mid = (u0 + u1) * 0.5;
                        let wq = u1 - u0;
                        let door = m.open != Open::Lancet
                            && matches!(
                                tiles[at(ttx, ttz)],
                                Tile::DoorHouse | Tile::DoorRod | Tile::DoorSchool
                            );
                        if door {
                            // A warehouse's way in is a cart door: as
                            // wide as the bay and up to the eave, which
                            // is the whole reason the building reads as
                            // a shed rather than as a long cottage.
                            let w = if m.open == Open::Cart { 0.46 } else { 0.30 };
                            let h = if m.open == Open::Cart { 0.94 } else { 0.78 };
                            holes[nh] = (
                                mid - wq * w,
                                mid + wq * w,
                                foot - 0.4,
                                floor + (eave - floor) * h,
                                true,
                            );
                            nh += 1;
                        } else if m.open == Open::Slits {
                            // A barred slit, high and narrow, every
                            // other bay. Never narrower than a pixel on
                            // the wall, or it is noise rather than a
                            // slit.
                            if k % 2 == 1 {
                                continue;
                            }
                            let sw = (PX_WALL * 1.4 / len).max(wq * 0.12);
                            // Low, under the string course: everything
                            // above that line is the blind storey and
                            // putting a slit through it would undo the
                            // one thing that says blind.
                            holes[nh] = (
                                mid - sw,
                                mid + sw,
                                floor + (eave - floor) * 0.26,
                                floor + (eave - floor) * 0.50,
                                false,
                            );
                            nh += 1;
                        } else if m.open == Open::Lancet {
                            // Tall and narrow, in every bay. The width
                            // is the floor a wall member is allowed:
                            // asked for its true proportion a lancet
                            // comes out under a pixel and the whole
                            // run of them crawls along the wall.
                            let sw = (PX_WALL * 1.15 / len).max(wq * 0.11);
                            holes[nh] = (
                                mid - sw,
                                mid + sw,
                                floor + (eave - floor) * 0.22,
                                floor + (eave - floor) * 0.84,
                                false,
                            );
                            nh += 1;
                        } else if m.open == Open::Tiles
                            && r01(kx * 5 + k, kz * 5 + fe as i32, 0x9122) < 0.70
                        {
                            holes[nh] = (
                                mid - wq * 0.24,
                                mid + wq * 0.24,
                                floor + (eave - floor) * 0.34,
                                floor + (eave - floor) * 0.72,
                                false,
                            );
                            nh += 1;
                        }
                    }
                    let holes = &holes[..nh];
                    // How far the courses can bite past an opening,
                    // which is what the glass and the door leaf have to
                    // cover.
                    let (ou, oy) = (0.5 / (len * 2.6).max(3.0), (eave - floor) * 0.1);
                    // Courses. Stone lies in beds, sawn timber stands
                    // on end, so one grid serves both with different
                    // counts.
                    //
                    // Timber gets more than one row all the same. A
                    // board is one piece of wood from sill to eave, but
                    // the colour on it cannot be: at one row the key
                    // below has nothing in it that varies upward, so
                    // every board came out a single flat value its
                    // whole height and the facade read as a
                    // one-dimensional texture cloned down the wall.
                    // The rows are bands of grain here rather than
                    // joints, so nothing is cut between them.
                    //
                    // A board is also never thinner than two rendered
                    // pixels: at `len * 4.0` a long shed asked for
                    // boards under one pixel wide, and what reached the
                    // screen was one colour per pixel column.
                    let (nco, ncol) = if m.timber {
                        (
                            (((eave - floor) / 0.46) as i32).clamp(2, 6),
                            ((len / (PX_WALL * 2.0)) as i32).max(3),
                        )
                    } else {
                        (
                            (((eave - floor) * 3.4) as i32).clamp(3, 9),
                            ((len * 2.6) as i32).max(3),
                        )
                    };
                    // One element of the bond: its colour and how far
                    // it stands proud, for column `c` of course `r`.
                    //
                    // The gable above the eave asks the same question
                    // of the same grid, so a wall and the gable over it
                    // come out one piece of masonry carried up into the
                    // roof space rather than two materials butted
                    // together at the eave.
                    let stone = |c: i32, r: i32| -> ([f32; 3], f32) {
                        let key = (kx * 31 + c + fe as i32 * 7, kz * 31 + r);
                        // The board key, which holds down a whole
                        // board where the stone key is per stone.
                        let bkey = (key.0, kz * 31);
                        let mut cc = if m.timber {
                            // Value only, and more of it along the
                            // board than across it. `jit` pulls the hue
                            // about as well, and a wall whose every
                            // board had its own hue read as a painted
                            // palette rather than as sawn wood off one
                            // stack: the same trap the wall-walk flags
                            // hit.
                            let v = 1.0
                                + (r01(bkey.0, bkey.1, 0x9106) - 0.5) * 0.11
                                + (r01(key.0, key.1, 0x9109) - 0.5) * 0.09;
                            [wallc[0] * v, wallc[1] * v, wallc[2] * v]
                        } else {
                            jit(wallc, key.0, key.1, 0x9106, 0.13)
                        };
                        // One stone in seven is a darker one. Not on
                        // boards: a dark band part way up a board is a
                        // stain, and a dark whole board is the column
                        // this was reported for.
                        if !m.timber && hf(key.0, key.1, 0x9107) > 0.86 {
                            cc = [cc[0] * 0.80, cc[1] * 0.78, cc[2] * 0.80];
                        }
                        // A board stands proud as one piece; a stone
                        // stands proud on its own account.
                        let ok = if m.timber { bkey } else { key };
                        (cc, 0.006 + 0.016 * hf(ok.0, ok.1, 0x9108))
                    };
                    // Bed and perpend joints, never narrower than a
                    // pixel. They used to be a fiftieth of a tile,
                    // which is a fifth of a rendered pixel: the whole
                    // bond flickered as a field of dark specks while
                    // walking.
                    //
                    // `a` and `b` are fractions of the face, so a
                    // width wanted in world units has to be divided by
                    // the face's length to land there. The floor was
                    // not, so the joint grew with the building: past
                    // about five tiles of wall the margins taken off
                    // the two ends crossed in the middle and every
                    // stone came out an inverted sub-pixel sliver.
                    // Short of that it still read as a grid of slots
                    // with the odd stone in it, which is what the
                    // gable panel showed once it was coursed. Capped
                    // against the stone as well, so no count of
                    // courses can bring either back.
                    //
                    // Boards butt instead. A board is two pixels wide,
                    // so any gap between two of them is under one and
                    // would crawl; what separates them is the step in
                    // value across the joint, which is what a plank
                    // wall actually shows at this size.
                    let mj = if m.timber {
                        0.0
                    } else {
                        (0.004 + 0.006 / len)
                            .max(PX * 0.5 / len)
                            .min(0.22 / ncol as f32)
                    };
                    // Grain is not a joint: a bed cut between two bands
                    // would saw the boards into bricks.
                    let bedj = if m.timber { 0.0 } else { PX * 0.5 };
                    // Height of one course, which the gable reuses so
                    // the beds carry straight on over the eave.
                    let ch = (eave - floor + 0.14) / nco as f32;
                    for r in 0..nco {
                        // Bed joints wobble, but the wobble is a
                        // function of the course and not of position
                        // along the wall, so a joint stays one straight
                        // line end to end.
                        let bed = |k: i32| -> f32 {
                            let f = k as f32 / nco as f32;
                            let w = if k == 0 || k == nco {
                                0.0
                            } else {
                                (hf(k, fe as i32 + kx, 0x9105) - 0.5) * 0.06
                            };
                            floor - 0.14 + (eave - floor + 0.14) * f + w
                        };
                        let y0 = bed(r);
                        let y1 = bed(r + 1);
                        // Boards run the full height of the wall, so
                        // they never stagger: half a board of offset
                        // per row would jog every board sideways at
                        // each band of grain.
                        let offs = if m.timber {
                            0.0
                        } else {
                            0.5 / ncol as f32 * (r % 2) as f32
                        };
                        for c in -1..=ncol {
                            let a = (c as f32 / ncol as f32 + offs).clamp(0.0, 1.0);
                            let b = ((c + 1) as f32 / ncol as f32 + offs).clamp(0.0, 1.0);
                            if b - a < 0.3 / ncol as f32 {
                                continue;
                            }
                            // Drop a stone only when the opening takes
                            // most of it. Dropping every stone the
                            // opening so much as touches leaves a hole
                            // half a course wider than the window on
                            // all four sides.
                            if holes.iter().any(|h| {
                                (b.min(h.1) - a.max(h.0)) > (b - a) * 0.5
                                    && (y1.min(h.3) - y0.max(h.2)) > (y1 - y0) * 0.5
                            }) {
                                continue;
                            }
                            let (cc, out) = stone(c, r);
                            t.quad(
                                fq(a + mj, b - mj, y0 + bedj, y1 - bedj, out),
                                shade(normal, [cc[0] * dim, cc[1] * dim, cc[2] * dim], occ * 0.6),
                            );
                        }
                    }
                    // Wall above the eave on whichever pair of walls
                    // the ridge runs into, and all four of them when
                    // there is a parapet instead of a roof.
                    if gabled || matches!(m.roof, Roof::Flat { .. }) {
                        let gc = [wallc[0] * 1.06, wallc[1] * 1.04, wallc[2] * 0.98];
                        // The panel that closes against the pitch.
                        //
                        // Two pieces for a gable and one for a
                        // parapet, each carrying its own two corner
                        // heights, so the sloping edge is one straight
                        // line. It was twelve vertical slices capped
                        // at their lower end: that kept the panel
                        // under the roof, which is the thing that
                        // matters because a corner standing proud of
                        // the pitch shows past the roof's silhouette
                        // as a black fin, but it made every gable in
                        // every town a flight of steps. The corners
                        // sit on the rake exactly, so nothing stands
                        // proud and there is nothing left to step.
                        //
                        // A pitch bends only at the ridge, and the
                        // roof is the wall plus the same overhang at
                        // both ends, so the ridge is the middle of the
                        // face.
                        let mut gtop = eave;
                        let cut: &[f32] = if gabled {
                            &[0.0, 0.5, 1.0]
                        } else {
                            &[0.0, 1.0]
                        };
                        for w in cut.windows(2) {
                            let (a, b) = (w[0], w[1]);
                            let (ya, yb) = (at_u(a) - 0.03, at_u(b) - 0.03);
                            if ya.max(yb) <= eave {
                                continue;
                            }
                            gtop = gtop.max(ya.max(yb));
                            t.quad(
                                fqr(a, b, eave - 0.05, ya.max(eave), yb.max(eave), 0.004),
                                shade(normal, [gc[0] * dim, gc[1] * dim, gc[2] * dim], occ * 0.6),
                            );
                        }
                        // The bond, carried on up over that panel.
                        //
                        // The gable was one flat colour, so the wall
                        // under it read as stone and the triangle over
                        // it as something else entirely, joined at the
                        // eave. It is the same wall. Courses continue
                        // at the wall's own height and keep its
                        // staggering parity, so no bed and no perpend
                        // changes line at the eave.
                        //
                        // Laid over the panel rather than instead of
                        // it, so the thing that meets the pitch is
                        // still the panel. Each stone is cut by the
                        // rake at both its ends, which is what a
                        // course running into a gable's edge actually
                        // is, and never above it, so none can cross
                        // the slope.
                        let nrow = (((gtop - eave) / ch).ceil() as i32).clamp(0, 14);
                        for j in 0..nrow {
                            let r = nco + j;
                            let y0 = eave + ch * j as f32;
                            let y1 = y0 + ch;
                            let offs = if m.timber {
                                0.0
                            } else {
                                0.5 / ncol as f32 * (r % 2) as f32
                            };
                            for c in -1..=ncol {
                                let a = (c as f32 / ncol as f32 + offs).clamp(0.0, 1.0);
                                let b = ((c + 1) as f32 / ncol as f32 + offs).clamp(0.0, 1.0);
                                if b - a < 0.3 / ncol as f32 {
                                    continue;
                                }
                                let top = y0 + bedj + PX * 0.5;
                                let ya = y1.min(at_u(a) - 0.03).max(top);
                                let yb = y1.min(at_u(b) - 0.03).max(top);
                                if ya <= top && yb <= top {
                                    continue;
                                }
                                let (cc, out) = stone(c, r);
                                t.quad(
                                    fqr(a + mj, b - mj, y0 + bedj, ya - bedj, yb - bedj, out),
                                    shade(
                                        normal,
                                        [cc[0] * dim, cc[1] * dim, cc[2] * dim],
                                        occ * 0.6,
                                    ),
                                );
                            }
                        }
                    }
                    // String course between the storeys. A two-storey
                    // wall with nothing on it is a one-storey wall that
                    // happens to be tall, and at this size the band is
                    // the whole difference.
                    if let Some(by) = m.band {
                        let bh = PX_WALL * 1.1;
                        t.quad(
                            fq(0.0, 1.0, by, by + bh, 0.034),
                            shade(
                                V3::new(normal.x, 1.4, normal.z).norm(),
                                [wallc[0] * 1.14 * dim, wallc[1] * 1.1 * dim, wallc[2] * dim],
                                occ * 0.5,
                            ),
                        );
                    }
                    // Now fill the openings that were measured out
                    // above. How far behind they may sit is not a free
                    // choice: see `RECESS`.
                    for (hi, &(a, b, y0, y1, door)) in holes.iter().enumerate() {
                        let jamb = jit(
                            [0.40, 0.33, 0.26],
                            kx * 3 + hi as i32,
                            kz * 3 + fe as i32,
                            0x9120,
                            0.10,
                        );
                        let wq = b - a;
                        if door {
                            // Reveal round the opening, then the leaf.
                            t.quad(
                                fq(a - wq * 0.14, b + wq * 0.14, y0, y1 + 0.07, -RECESS * 0.4),
                                shade(
                                    normal,
                                    [jamb[0] * dim, jamb[1] * dim, jamb[2] * dim],
                                    occ * 0.5,
                                ),
                            );
                            let np = if m.open == Open::Cart { 6 } else { 4 };
                            for q in 0..np {
                                let p0 = a - ou + (wq + 2.0 * ou) * q as f32 / np as f32 + 0.003;
                                let p1 =
                                    a - ou + (wq + 2.0 * ou) * (q + 1) as f32 / np as f32 - 0.003;
                                let pc = jit(
                                    [0.33, 0.21, 0.13],
                                    kx * 7 + q,
                                    kz * 7 + hi as i32,
                                    0x9121,
                                    0.16,
                                );
                                t.quad(
                                    fq(p0, p1, y0, y1 + oy, -RECESS),
                                    shade(
                                        normal,
                                        [pc[0] * dim, pc[1] * dim, pc[2] * dim],
                                        occ * 0.7,
                                    ),
                                );
                            }
                            // Lintel over the head, and a step at the
                            // foot, so the door is a hole in a wall and
                            // not a rectangle painted on one. Dimmed
                            // with its own facade: lit flat out as a
                            // horizontal surface and with no dim on top
                            // it came out brighter than the roof.
                            t.quad(
                                fq(a - wq * 0.16, b + wq * 0.16, y1 + 0.02, y1 + 0.13, 0.030),
                                shade(
                                    V3::new(normal.x, 1.2, normal.z).norm(),
                                    [
                                        jamb[0] * 1.2 * dim,
                                        jamb[1] * 1.16 * dim,
                                        jamb[2] * 1.08 * dim,
                                    ],
                                    occ * 0.4,
                                ),
                            );
                            let (sa, sb) = (a - wq * 0.14, b + wq * 0.14);
                            let step = |u: f32, o: f32| -> (f32, f32) {
                                if fe {
                                    (ax1 + o, az0 + u * bd)
                                } else {
                                    (ax0 + u * bw, az1 + o)
                                }
                            };
                            let (q0, q1, q2, q3) = (
                                step(sa, 0.0),
                                step(sb, 0.0),
                                step(sb, 0.22),
                                step(sa, 0.22),
                            );
                            t.quad(
                                [
                                    p(q0.0, floor, q0.1),
                                    p(q1.0, floor, q1.1),
                                    p(q2.0, floor, q2.1),
                                    p(q3.0, floor, q3.1),
                                ],
                                shade(up, [0.54, 0.51, 0.46], occ * 0.6),
                            );
                        } else {
                            // Window. After dark the pane carries a
                            // lamp, which is what turns a cluster of
                            // boxes into a village.
                            //
                            // It fills the whole hole the courses left,
                            // not just the nominal opening: the course
                            // rule drops any stone the opening takes
                            // most of, and that reaches up to half a
                            // stone further out on every side.
                            let (pa, pb) = (a - ou, b + ou);
                            let (py0, py1) = (y0 - oy, y1 + oy);
                            let lamp = [0.98, 0.76, 0.38];
                            let dark = [0.070, 0.088, 0.115];
                            // A barred slit is not a lit room.
                            let lv = if m.open == Open::Slits {
                                0.0
                            } else {
                                night
                            };
                            let pane = [
                                dark[0] + (lamp[0] - dark[0]) * lv,
                                dark[1] + (lamp[1] - dark[1]) * lv,
                                dark[2] + (lamp[2] - dark[2]) * lv,
                            ];
                            // Two bands, the upper one darker, because
                            // the head of a reveal is in its own
                            // shadow. That shadow is the only cue
                            // available for "set into the wall": the
                            // recess itself is a fortieth of a pixel of
                            // parallax and shows nothing.
                            let head = py1 - (py1 - py0) * 0.32;
                            for (ya, yb, k) in [(py0, head, 1.0f32), (head, py1, 0.52)] {
                                let c = [pane[0] * k, pane[1] * k, pane[2] * k];
                                t.quad(
                                    fq(pa, pb, ya, yb, -RECESS),
                                    if lv > 0.25 {
                                        c
                                    } else {
                                        shade(normal, c, occ * 0.5)
                                    },
                                );
                            }
                            // Sill, lintel and two jambs, standing
                            // proud of the courses so the frame reads
                            // at this size, and laid on the edges of
                            // the pane rather than inside it so that
                            // the four of them close. Sized off
                            // `PX_WALL`, which is the rendered pixel on
                            // a wall face.
                            let fw = (PX_WALL * 1.25 / len).min(wq * 0.5);
                            let fh = (PX_WALL * 1.25).min((py1 - py0) * 0.3);
                            // Limewashed timber, iron on a slit, and
                            // dressed stone on a lancet. The dressing
                            // is as much of the cue as the proportion
                            // is: a tall opening in a white-painted
                            // domestic frame reads as a cottage window
                            // that happens to be tall.
                            let fbase = match m.open {
                                Open::Slits => [0.30 * dim, 0.29 * dim, 0.30 * dim],
                                Open::Lancet => [
                                    (wallc[0] * 1.22).min(0.92) * dim,
                                    (wallc[1] * 1.20).min(0.90) * dim,
                                    (wallc[2] * 1.16).min(0.88) * dim,
                                ],
                                _ => [0.72 * dim, 0.665 * dim, 0.565 * dim],
                            };
                            let fc = jit(
                                fbase,
                                kx * 3 + hi as i32,
                                kz * 3 + fe as i32,
                                0x9123,
                                0.08,
                            );
                            let fnrm = V3::new(normal.x, 0.85, normal.z).norm();
                            for (qa, qb, ya, yb, nrm, out) in [
                                // Sill, a ledge, so it catches the sky.
                                (
                                    pa,
                                    pb,
                                    py0,
                                    py0 + fh,
                                    V3::new(normal.x, 1.5, normal.z),
                                    0.042,
                                ),
                                (pa, pb, py1 - fh, py1, fnrm, 0.030),
                                (pa, pa + fw, py0, py1, fnrm, 0.030),
                                (pb - fw, pb, py0, py1, fnrm, 0.030),
                            ] {
                                t.quad(fq(qa, qb, ya, yb, out), shade(nrm.norm(), fc, occ * 0.5));
                            }
                        }
                    }
                }

                // ---- the roof ---------------------------------------
                if let Roof::Flat { parapet } = m.roof {
                    // A deck, set down behind the parapet so the
                    // parapet reads as standing above it.
                    //
                    // Laid in bays when it is sheet, because a flat
                    // roof shows the camera its whole area and one
                    // unbroken quad of it reads as a hole in the
                    // town rather than as a roof. Lead and tile keep
                    // the single plane: those are laid in sheets
                    // wider than a house.
                    let d = [roofc[0] * 0.9, roofc[1] * 0.9, roofc[2] * 0.92];
                    let nd = if matches!(m.skin, Skin::Sheet | Skin::Rust) {
                        ((bw / (PX_WALL * 2.4)) as i32).clamp(2, 32)
                    } else {
                        1
                    };
                    for k in 0..nd {
                        let (q0, q1) = (
                            ax0 + bw * k as f32 / nd as f32,
                            ax0 + bw * (k + 1) as f32 / nd as f32,
                        );
                        let c0 = if nd == 1 {
                            d
                        } else {
                            let v = if k % 2 == 0 { 1.10 } else { 0.84 };
                            let pc0 = jit(
                                d,
                                kx * 31 + k / 5,
                                kz * 31,
                                0x9132,
                                if m.skin == Skin::Rust { 0.24 } else { 0.07 },
                            );
                            [
                                (pc0[0] * v).min(1.0),
                                (pc0[1] * v).min(1.0),
                                (pc0[2] * v).min(1.0),
                            ]
                        };
                        t.quad(
                            [
                                p(q0, eave, az0),
                                p(q1, eave, az0),
                                p(q1, eave, az1),
                                p(q0, eave, az1),
                            ],
                            shade(up, c0, occ),
                        );
                    }
                    // A flat roof still has a fire under it. Without
                    // this a town that rolled a run of flat roofs lost
                    // its chimneys with them, and a skyline with no
                    // stacks on it is a model village.
                    if m.stack && r01(kx, kz, 0x9200) < 0.86 {
                        let f = 0.28 + 0.44 * r01(kx, kz, 0x9201);
                        chimney(
                            t,
                            ax0 + 0.5 + f * (bw - 1.0),
                            (mz + 0.24).min(az1 - 0.4),
                            eave - 0.04,
                            occ,
                            kx,
                            kz,
                        );
                    }
                    // Coping along the two visible parapet tops, which
                    // is the line that says parapet rather than a wall
                    // that stopped early.
                    let cop = [roofc[0] * 1.25, roofc[1] * 1.22, roofc[2] * 1.18];
                    for (qa, qb) in [
                        ((ax1, az0), (ax1, az1)),
                        ((ax0, az1), (ax1, az1)),
                    ] {
                        // Never thinner than a pixel, or the coping is
                        // a line of stray dots along the parapet.
                        let o = PX_WALL * 0.7;
                        let n = if qa.0 == qb.0 { (o, 0.0) } else { (0.0, o) };
                        t.quad(
                            [
                                p(qa.0 - n.1, eave + parapet, qa.1 - n.0),
                                p(qb.0 - n.1, eave + parapet, qb.1 - n.0),
                                p(qb.0 + n.0, eave + parapet, qb.1 + n.1),
                                p(qa.0 + n.0, eave + parapet, qa.1 + n.1),
                            ],
                            shade(up, cop, occ * 0.7),
                        );
                    }
                } else if !matches!(m.roof, Roof::Bare) {
                    // Pitched or hipped. Both are the same surface
                    // sampled on a grid, and the hips fall out of
                    // `roof_y` without a special case.
                    //
                    // The grid is cut to suit the covering rather than
                    // to one size, because the lining is what tells
                    // one covering from another at this scale: clay is
                    // read as courses lying across the slope, sheet
                    // metal as ridges running down it, thatch as
                    // neither. Nothing is cut finer than a rendered
                    // pixel: a corrugation at half a pixel is not a
                    // fine corrugation, it is a scatter of dots that
                    // crawls as the camera slides.
                    let span = if along_x { rx1 - rx0 } else { rz1 - rz0 };
                    let slant = (half * (1.0 + slope * slope).sqrt()).max(0.3);
                    //
                    // Each skin is only cut fine in the direction its
                    // own lining runs. The other direction is paying
                    // for nothing but the fold of a hip and the
                    // patch size of the jitter, and a roof cut fine
                    // both ways costs three times the quads to look
                    // the same.
                    let (wu, wv, vmin) = match m.skin {
                        Skin::Tile => (0.90, 0.60, 2),
                        Skin::Thatch => (0.55, 0.90, 2),
                        // Two pixels to the ridge and the valley
                        // together, which is as fine as a corrugation
                        // can be and still hold still. Nothing across
                        // it: a sheet is one length of metal from
                        // ridge to eave and has no course at all.
                        Skin::Sheet | Skin::Rust => (PX_WALL * 1.15, 2.20, 1),
                    };
                    let nu = ((span / wu) as i32).clamp(3, 72);
                    let nv = ((slant / wv) as i32).clamp(vmin, 5);
                    // A hip or a dome stands on all four walls at one
                    // height, `roof_y` on the wall line. A grid line
                    // that misses the wall line cuts a chord under the
                    // surface there, far under a dome's steep skirt, and
                    // the wall showed through it as a band round the
                    // roof. So the grid gets a line on the wall plate
                    // both ways: the oversail is its own row and its own
                    // end columns.
                    let (eu, ev) = if hip {
                        let ue = ((over / span.max(1e-3) * nu as f32).round() as i32).clamp(1, (nu - 1) / 2);
                        (ue, 1)
                    } else {
                        (0, 0)
                    };
                    let reach = if along_x { rz1 - rz0 } else { rx1 - rx0 } * 0.5;
                    let (uw, vw) = if hip {
                        ((over / span.max(1e-3)).clamp(0.0, 0.5), (1.0 - over / reach.max(1e-3)).clamp(0.0, 1.0))
                    } else {
                        (0.0, 1.0)
                    };
                    // Grid line `k` along the ridge, and row `k`
                    // from the ridge out to the eave.
                    let gu = |k: i32| -> f32 {
                        if k <= eu {
                            uw * k as f32 / eu.max(1) as f32
                        } else if k >= nu - eu {
                            1.0 - uw * (nu - k) as f32 / eu.max(1) as f32
                        } else {
                            uw + (1.0 - 2.0 * uw) * (k - eu) as f32 / (nu - 2 * eu) as f32
                        }
                    };
                    let gv = |k: i32| -> f32 {
                        if k <= nv {
                            vw * k as f32 / nv as f32
                        } else {
                            vw + (1.0 - vw) * (k - nv) as f32 / ev as f32
                        }
                    };
                    let nv = nv + ev;
                    // How far each course of tiles laps over the one
                    // below. The lap is the whole reason a tiled roof
                    // reads as tiled: it tilts every course a little
                    // shallower than the pitch and leaves a riser at
                    // its tail for the sun to miss.
                    let lap = if m.skin == Skin::Tile { 0.15 } else { 0.0 };
                    for side in [0i32, 1] {
                        // v runs from the ridge out to the eave, u
                        // along it.
                        let rp = |u: f32, v: f32| -> (f32, f32, f32) {
                            let (x, z) = if along_x {
                                let e = if side == 0 { rz0 } else { rz1 };
                                (rx0 + u * (rx1 - rx0), mz + v * (e - mz))
                            } else {
                                let e = if side == 0 { rx0 } else { rx1 };
                                (mx + v * (e - mx), rz0 + u * (rz1 - rz0))
                            };
                            (x, roof_y(x, z), z)
                        };
                        let lift = |q: (f32, f32, f32), dy: f32| (q.0, q.1 + dy, q.2);
                        for iv in 0..nv {
                            let (v0, v1) = (gv(iv), gv(iv + 1));
                            for iu in 0..nu {
                                let (u0, u1) = (gu(iu), gu(iu + 1));
                                let a = rp(u0, v0);
                                let b = rp(u1, v0);
                                let c = lift(rp(u1, v1), lap);
                                let d = lift(rp(u0, v1), lap);
                                // What the covering is lined with. A
                                // course darkens by its row, a
                                // corrugation by its column, and
                                // thatch by neither: it is combed, so
                                // it gets a faint column and a lot of
                                // jitter instead.
                                let (band, c0) = match m.skin {
                                    Skin::Tile => (
                                        if iv % 2 == 0 { 1.0 } else { 0.94 },
                                        jit(roofc, kx * 17 + iu, kz * 17 + iv + side * 5, 0x9130, 0.12),
                                    ),
                                    Skin::Thatch => (
                                        if iu % 2 == 0 { 1.0 } else { 0.96 },
                                        jit(roofc, kx * 17 + iu, kz * 17 + iv + side * 5, 0x9130, 0.16),
                                    ),
                                    // Sheet is pressed, so the ridge
                                    // and the valley are the same
                                    // metal at two angles: hard
                                    // contrast, no jitter inside a
                                    // panel. Panels are five ridges
                                    // wide and each one is laid by a
                                    // different hand.
                                    Skin::Sheet | Skin::Rust => {
                                        let panel = iu / 5;
                                        let seam = iu % 5 == 0;
                                        let v = if seam {
                                            0.66
                                        } else if iu % 2 == 0 {
                                            1.12
                                        } else {
                                            0.80
                                        };
                                        let mut pc0 = jit(
                                            roofc,
                                            kx * 31 + panel,
                                            kz * 31 + side,
                                            0x9132,
                                            if m.skin == Skin::Rust { 0.22 } else { 0.08 },
                                        );
                                        if m.skin == Skin::Rust {
                                            // A salvaged roof is not
                                            // one roof. Some panels
                                            // have gone to iron oxide
                                            // and some still carry the
                                            // paint they were scrapped
                                            // with, and that mismatch
                                            // is the whole difference
                                            // between a rusted roof
                                            // and a brown one.
                                            let g = r01(kx * 31 + panel, kz * 31 + side, 0x9133);
                                            let mix = if g < 0.38 { 0.70 } else { g * 0.22 };
                                            let keep = [0.31, 0.32, 0.29];
                                            for ci in 0..3 {
                                                pc0[ci] += (keep[ci] - pc0[ci]) * mix;
                                            }
                                        }
                                        (v, pc0)
                                    }
                                };
                                let e1 = V3::new(b.0 - a.0, b.1 - a.1, b.2 - a.2);
                                let e2 = V3::new(d.0 - a.0, d.1 - a.1, d.2 - a.2);
                                let nrm = e2.cross(e1).norm();
                                t.quad(
                                    [
                                        p(a.0, a.1, a.2),
                                        p(b.0, b.1, b.2),
                                        p(c.0, c.1, c.2),
                                        p(d.0, d.1, d.2),
                                    ],
                                    shade(
                                        nrm,
                                        [
                                            (c0[0] * band).min(1.0),
                                            (c0[1] * band).min(1.0),
                                            (c0[2] * band).min(1.0),
                                        ],
                                        occ,
                                    ),
                                );
                                // The riser at the tail of the course.
                                // Without it the lap is an open slot
                                // with the sky behind it. Not at the
                                // eave: the fascia is already there
                                // and is drawn up to the lap.
                                if lap > 0.0 && iv + 1 < nv {
                                    let (e, f) = (rp(u0, v1), rp(u1, v1));
                                    let rn = if along_x {
                                        V3::new(0.0, 0.25, if side == 0 { -1.0 } else { 1.0 })
                                    } else {
                                        V3::new(if side == 0 { -1.0 } else { 1.0 }, 0.25, 0.0)
                                    };
                                    t.quad(
                                        [
                                            p(d.0, d.1, d.2),
                                            p(c.0, c.1, c.2),
                                            p(f.0, f.1, f.2),
                                            p(e.0, e.1, e.2),
                                        ],
                                        shade(
                                            rn.norm(),
                                            [c0[0] * 0.66, c0[1] * 0.62, c0[2] * 0.60],
                                            occ,
                                        ),
                                    );
                                }
                            }
                        }
                        // Fascia under the eave, so the overhang has
                        // thickness and throws a line of shade onto the
                        // wall below it. Thatch is a foot of packed
                        // reed and has to show it; sheet is one skin
                        // thick and only needs the pixel that keeps
                        // the edge from crawling.
                        let fd = match m.skin {
                            Skin::Thatch => 0.22,
                            Skin::Sheet | Skin::Rust => PX_WALL,
                            Skin::Tile => 0.10,
                        };
                        let fa = [roofc[0] * 0.46, roofc[1] * 0.43, roofc[2] * 0.40];
                        let (ea, eb) = (rp(0.0, 1.0), rp(1.0, 1.0));
                        let fn2 = if along_x {
                            V3::new(0.0, 0.0, if side == 0 { -1.0 } else { 1.0 })
                        } else {
                            V3::new(if side == 0 { -1.0 } else { 1.0 }, 0.0, 0.0)
                        };
                        t.quad(
                            [
                                p(ea.0, ea.1 + lap, ea.2),
                                p(eb.0, eb.1 + lap, eb.2),
                                p(eb.0, eb.1 - fd, eb.2),
                                p(ea.0, ea.1 - fd, ea.2),
                            ],
                            shade(fn2, fa, occ * 0.8),
                        );
                        // Verge board down the sloping end of the roof,
                        // the camera-facing one only, and only on a
                        // gable: a hip has no verge.
                        if !hip {
                            // Half a lap proud of the plane, so a
                            // lapped course's tail does not saw
                            // through the board it is meant to die
                            // into.
                            let (va, vb) = (rp(1.0, 0.0), rp(1.0, 1.0));
                            t.quad(
                                [
                                    p(va.0, va.1 + lap * 0.5, va.2),
                                    p(vb.0, vb.1 + lap * 0.5, vb.2),
                                    p(vb.0, vb.1 - 0.09, vb.2),
                                    p(va.0, va.1 - 0.09, va.2),
                                ],
                                shade(
                                    if along_x {
                                        V3::new(1.0, 0.0, 0.0)
                                    } else {
                                        V3::new(0.0, 0.0, 1.0)
                                    },
                                    fa,
                                    occ * 0.8,
                                ),
                            );
                        }
                    }
                    // Ridge cap, straddling the peak. A hip's ridge is
                    // shorter than its plan by the depth of the two
                    // ends.
                    {
                        let rg = jit(
                            [roofc[0] * 0.78, roofc[1] * 0.74, roofc[2] * 0.72],
                            kx,
                            kz,
                            0x9131,
                            0.08,
                        );
                        let cut = if hip { half } else { 0.0 };
                        let (pa, pb) = if along_x {
                            ((rx0 + cut, mz), (rx1 - cut, mz))
                        } else {
                            ((mx, rz0 + cut), (mx, rz1 - cut))
                        };
                        // A ridge is capped with whatever the roof is
                        // covered in, so its size is the covering's:
                        // thatch is a rolled bolster of reed half a
                        // foot proud, sheet metal is one folded
                        // flashing and barely there.
                        let (rw, rh) = match m.skin {
                            Skin::Thatch => (0.16, 0.11),
                            Skin::Sheet | Skin::Rust => (0.085, 0.045),
                            Skin::Tile => (0.075, 0.055),
                        };
                        let (nx2, nz2) = if along_x { (0.0f32, rw) } else { (rw, 0.0f32) };
                        for sgn in [-1.0f32, 1.0] {
                            t.quad(
                                [
                                    p(pa.0, ridge + rh, pa.1),
                                    p(pb.0, ridge + rh, pb.1),
                                    p(pb.0 + nx2 * sgn, ridge - 0.02, pb.1 + nz2 * sgn),
                                    p(pa.0 + nx2 * sgn, ridge - 0.02, pa.1 + nz2 * sgn),
                                ],
                                shade(V3::new(nx2 * sgn, 0.6, nz2 * sgn).norm(), rg, occ * 0.9),
                            );
                        }
                    }
                    // Chimney, sitting on the roof rather than beside
                    // it.
                    if m.stack && r01(kx, kz, 0x9200) < 0.86 {
                        let f = 0.26 + 0.46 * r01(kx, kz, 0x9201);
                        let (cxp, czp) = if along_x {
                            (ax0 + 0.45 + f * (bw - 0.9), mz + 0.26)
                        } else {
                            (mx + 0.26, az0 + 0.45 + f * (bd - 0.9))
                        };
                        chimney(t, cxp, czp, roof_y(cxp, czp) - 0.06, occ, kx, kz);
                    }
                }
            };

            // ---- the shadow a mass throws ---------------------------
            //
            // One shadow for the whole mass, because that is how the
            // mass is built: a footprint per tile would throw a
            // staircase of little shadows out of the side of one house.
            //
            // A pitched roof is a prism and the box sweep only knows
            // boxes, so it is approximated by three slices of that
            // prism, each laid at the roof's real height over its own
            // edge, so the union steps up toward the ridge instead of
            // squaring the roof off at one height. At this sun that is
            // the difference between a house's shadow and a shipping
            // container's.
            let bshadow = |sh: &mut Mesh, m: &Mass| {
                if shadow <= 0.02 {
                    return;
                }
                let (ax0, az0, ax1, az1) = m.r;
                let (mx, mz) = ((ax0 + ax1) * 0.5, (az0 + az1) * 0.5);
                let gmid = ground(mx, mz).0;
                let (over, along_x, slope, flat) = match m.roof {
                    Roof::Pitch {
                        along_x,
                        slope,
                        over,
                    } => (over, along_x, slope, false),
                    Roof::Hip { slope, over } => (over, ax1 - ax0 >= az1 - az0, slope, false),
                    Roof::Dome { over } => (over, ax1 - ax0 >= az1 - az0, 0.7, false),
                    Roof::Flat { parapet } => (0.0, true, 0.0, parapet > 0.0),
                    Roof::Bare => (0.0, true, 0.0, true),
                };
                let (rx0, rx1) = (ax0 - over, ax1 + over);
                let (rz0, rz1) = (az0 - over, az1 + over);
                let half = if along_x { rz1 - rz0 } else { rx1 - rx0 } * 0.5;
                if flat {
                    footprint_box(
                        sh,
                        &cam,
                        &floor_at,
                        throw,
                        (rx0, rz0, rx1, rz1),
                        m.eave - gmid,
                        shadow,
                    );
                    return;
                }
                footprint_tent(
                    sh,
                    &cam,
                    &floor_at,
                    throw,
                    (rx0, rz0, rx1, rz1),
                    along_x,
                    m.eave - gmid,
                    m.eave + half * slope - gmid,
                    shadow,
                );
            };

            // ---- pieces the special kinds are made of ---------------
            //
            // A ten-sided prism reads as round at this size and costs
            // five visible faces; a true cylinder would cost a ring of
            // quads per course for an outline the rasteriser cannot
            // resolve anyway.
            const NSIDE: i32 = 10;
            let shaft = |t: &mut Mesh,
                         cx: f32,
                         cz: f32,
                         y0: f32,
                         y1: f32,
                         r0: f32,
                         r1: f32,
                         col: [f32; 3],
                         bands: i32,
                         alt: Option<[f32; 3]>| {
                for s in 0..NSIDE {
                    let a0 = s as f32 / NSIDE as f32 * TAU;
                    let a1 = (s + 1) as f32 / NSIDE as f32 * TAU;
                    let am = (a0 + a1) * 0.5;
                    let n = V3::new(am.cos(), 0.0, am.sin());
                    // Only the half the camera can see. The cut is a
                    // little past ninety degrees so a silhouette edge
                    // is never a missing face.
                    if n.dot(TOCAM) <= -0.12 {
                        continue;
                    }
                    for b in 0..bands {
                        let f0 = b as f32 / bands as f32;
                        let f1 = (b + 1) as f32 / bands as f32;
                        let (yb0, yb1) = (y0 + (y1 - y0) * f0, y0 + (y1 - y0) * f1);
                        let (rb0, rb1) = (r0 + (r1 - r0) * f0, r0 + (r1 - r0) * f1);
                        let base = match alt {
                            Some(c) if b % 2 == 1 => c,
                            _ => col,
                        };
                        // Calm jitter. A facet is already shaded by
                        // its own normal, which is the whole roundness
                        // cue; adding much colour noise on top turns a
                        // tower into a stack of mismatched drums.
                        let c = jit(base, kx * 13 + s, kz * 13 + b, 0x93A0, 0.03);
                        t.quad(
                            [
                                p(cx + a0.cos() * rb1, yb1, cz + a0.sin() * rb1),
                                p(cx + a1.cos() * rb1, yb1, cz + a1.sin() * rb1),
                                p(cx + a1.cos() * rb0, yb0, cz + a1.sin() * rb0),
                                p(cx + a0.cos() * rb0, yb0, cz + a0.sin() * rb0),
                            ],
                            shade(n, c, occ * 0.6),
                        );
                    }
                }
            };
            // A cone on the same polygon: a spire, a mill cap, a
            // shrine's canopy.
            let cone = |t: &mut Mesh, cx: f32, cz: f32, y0: f32, y1: f32, r: f32, sides: i32, col: [f32; 3]| {
                for s in 0..sides {
                    let a0 = s as f32 / sides as f32 * TAU;
                    let a1 = (s + 1) as f32 / sides as f32 * TAU;
                    let am = (a0 + a1) * 0.5;
                    let n = V3::new(am.cos() * 0.8, 0.5, am.sin() * 0.8).norm();
                    if n.dot(TOCAM) <= -0.12 {
                        continue;
                    }
                    let c = jit(col, kx * 19 + s, kz * 19, 0x93B0, 0.09);
                    t.v.push(Prim {
                        a: p(cx, y1, cz),
                        b: p(cx + a0.cos() * r, y0, cz + a0.sin() * r),
                        c: p(cx + a1.cos() * r, y0, cz + a1.sin() * r),
                        rgb: shade(n, c, occ * 0.7),
                        alpha: -1.0,
                        strict: false,
                        bias: 0.0,
                        pen: 0,
                    });
                }
            };
            // A square post, for a jetty, an arcade pier or a canopy.
            let post = |t: &mut Mesh, x: f32, z: f32, r: f32, y0: f32, y1: f32, col: [f32; 3]| {
                for (qx, qz, rx2, rz2, nx, nz) in [
                    (r, -r, r, r, 1.0f32, 0.0f32),
                    (r, r, -r, r, 0.0, 1.0),
                ] {
                    t.quad(
                        [
                            p(x + qx, y1, z + qz),
                            p(x + rx2, y1, z + rz2),
                            p(x + rx2, y0, z + rz2),
                            p(x + qx, y0, z + qz),
                        ],
                        shade(V3::new(nx, 0.0, nz), col, occ * 0.55),
                    );
                }
                t.quad(
                    [
                        p(x - r, y1, z - r),
                        p(x + r, y1, z - r),
                        p(x + r, y1, z + r),
                        p(x - r, y1, z + r),
                    ],
                    shade(up, [col[0] * 1.1, col[1] * 1.09, col[2] * 1.07], occ * 0.4),
                );
            };
            // Merlons round the top of a tower or a curtain, on the two
            // runs the camera can see. The gaps between them are what
            // reads as a battlement, so they are never narrower than a
            // rendered pixel.
            let crenels = |t: &mut Mesh,
                           bx0: f32,
                           bz0: f32,
                           bx1: f32,
                           bz1: f32,
                           y: f32,
                           h: f32,
                           col: [f32; 3]| {
                for along_x in [true, false] {
                    let span = if along_x { bx1 - bx0 } else { bz1 - bz0 };
                    // Four pixels to the step, not three. The gap
                    // between two merlons is a quarter of it, and at
                    // three it came out under a pixel: the battlement
                    // would have crawled along the wall as the camera
                    // slid.
                    let n = ((span / (PX_WALL * 4.0)) as i32).clamp(2, 5);
                    for k in 0..n {
                        let f0 = (k as f32 + 0.15) / n as f32;
                        let f1 = (k as f32 + 0.85) / n as f32;
                        let (qx0, qz0, qx1, qz1) = if along_x {
                            (bx0 + span * f0, bz1 - 0.14, bx0 + span * f1, bz1)
                        } else {
                            (bx1 - 0.14, bz0 + span * f0, bx1, bz0 + span * f1)
                        };
                        let c = jit(col, kx * 23 + k, kz * 23 + along_x as i32, 0x93C0, 0.07);
                        let nrm = if along_x {
                            V3::new(0.0, 0.0, 1.0)
                        } else {
                            V3::new(1.0, 0.0, 0.0)
                        };
                        t.quad(
                            [
                                p(qx1, y + h, qz1),
                                p(qx0, y + h, qz0),
                                p(qx0, y, qz0),
                                p(qx1, y, qz1),
                            ],
                            shade(nrm, c, occ * 0.6),
                        );
                        t.quad(
                            [
                                p(qx0, y + h, qz0),
                                p(qx1, y + h, qz1),
                                p(qx1 - 0.14 * nrm.x, y + h, qz1 - 0.14 * nrm.z),
                                p(qx0 - 0.14 * nrm.x, y + h, qz0 - 0.14 * nrm.z),
                            ],
                            shade(up, [c[0] * 1.08, c[1] * 1.07, c[2] * 1.05], occ * 0.4),
                        );
                    }
                }
            };

            // ---- what this one roofed itself with -------------------
            //
            // Rolled once for the building and applied to its masses
            // after the kind has built them. Once, because a town is
            // read as a group: what has to differ is one house from
            // the next, never one arm of an L from the other arm.
            // After, because what shape a building is is the kind's
            // business and what it is covered in is the householder's.
            //
            // The deck it is rolled off is the building's standing. A
            // roof is the most expensive thing a household owns and
            // the most visible thing it owns, so it has to say which
            // household this is: reed and salvaged sheet at one end of
            // the street, fired tile and slate at the other.
            //
            // Pitch comes off the covering rather than being rolled
            // beside it, because the covering is what decides how
            // steep a roof has to be. Thatch sheds by being steep and
            // has no choice; a lapped tile needs a slope but nothing
            // like as much; a sheet of iron can lie nearly flat, and
            // frequently does, which is where a flat roof comes from
            // without it being an arbitrary decision about a cottage.
            //
            // The identity buildings are not in here at all. A church
            // is slate, a rod shop and a school are the trade's blue
            // glaze, a smithy is a lead deck behind a parapet: those
            // are how the player tells them apart across a square and
            // they are not the householder's to roll.
            // Corrugated iron as it is actually found: galvanised and
            // still bright, painted once and faded, or weathered to
            // the colour of the dirt. Three of them, because a street
            // where every sheet roof is the same grey reads as one
            // supplier rather than as what people could get hold of.
            let sheetc = match (r01(kx, kz, 0x9112) * 3.0) as i32 {
                0 => jit([0.53, 0.56, 0.56], kx, kz, 0x9110, 0.05),
                1 => jit([0.34, 0.42, 0.36], kx, kz, 0x9110, 0.06),
                _ => jit([0.47, 0.45, 0.40], kx, kz, 0x9110, 0.06),
            };
            let rustc = jit([0.50, 0.27, 0.14], kx, kz, 0x9111, 0.07);
            let standing = match kind {
                BuildKind::DirtHut => Some(0),
                BuildKind::Cottage | BuildKind::LHouse | BuildKind::FishersHut => {
                    Some(if stilt { 0 } else { 1 })
                }
                BuildKind::TwoStorey | BuildKind::Tavern => Some(2),
                BuildKind::Warehouse | BuildKind::Boathouse => Some(3),
                _ => None,
            };

            // ---- the kinds ------------------------------------------
            //
            // Each one says what masses it is and what stands on them.
            // The defaults here are a cottage; a kind changes only what
            // makes it that kind.
            let base = Mass {
                r: (ax0, az0, ax1, az1),
                tr: (hx0, hz0, hx1, hz1),
                floor,
                foot,
                eave: floor + 1.48,
                roof: Roof::Pitch {
                    along_x: bw >= bd,
                    slope: 0.66,
                    over: 0.26,
                },
                open: Open::Tiles,
                wall: stone,
                roofc: clay,
                skin: Skin::Tile,
                timber: false,
                band: None,
                stack: true,
                salt: 0,
            };
            // A building standing in water is a plank box on driven
            // posts whatever else it is, so the platform is settled
            // before the kind is.
            let mut masses: [Option<Mass>; 4] = [None; 4];
            let mut nm = 0usize;
            let push = |m: Mass, masses: &mut [Option<Mass>; 4], nm: &mut usize| {
                if *nm < 4 {
                    masses[*nm] = Some(m);
                    *nm += 1;
                }
            };

            match kind {
                BuildKind::Cottage | BuildKind::FishersHut => {
                    push(
                        Mass {
                            eave: floor + if stilt { 1.34 } else { 1.48 },
                            wall: if stilt { plank } else { stone },
                            roofc: if stilt { thatch } else { clay },
                            skin: if stilt { Skin::Thatch } else { Skin::Tile },
                            timber: stilt,
                            stack: !stilt,
                            roof: Roof::Pitch {
                                along_x: bw >= bd,
                                slope: if stilt { 0.78 } else { 0.66 },
                                over: 0.26,
                            },
                            ..base
                        },
                        &mut masses,
                        &mut nm,
                    );
                }
                BuildKind::DirtHut => {
                    // Deliberately crude: low daub walls under a shaggy
                    // thatch that overhangs far enough to keep the rain
                    // off them, and no chimney at all.
                    push(
                        Mass {
                            eave: floor + 1.12,
                            wall: daub,
                            roofc: thatch,
                            skin: Skin::Thatch,
                            stack: false,
                            open: Open::Door,
                            roof: Roof::Pitch {
                                along_x: bw >= bd,
                                slope: 0.92,
                                over: 0.38,
                            },
                            ..base
                        },
                        &mut masses,
                        &mut nm,
                    );
                }
                BuildKind::TwoStorey => {
                    push(
                        Mass {
                            eave: floor + 2.42,
                            band: Some(floor + 1.28),
                            roof: Roof::Pitch {
                                along_x: bw >= bd,
                                slope: 0.92,
                                over: 0.24,
                            },
                            ..base
                        },
                        &mut masses,
                        &mut nm,
                    );
                }
                BuildKind::LHouse => {
                    // The bite is out of a back corner, so what is left
                    // is a full-depth arm beside it and a shallow foot
                    // under it. Two masses sharing an eave, with their
                    // ridges crossing over the elbow, which is the
                    // whole reason an L reads as an L from above.
                    let b = bld.unwrap();
                    let (nx0, _, nx1, ny1) = crate::world::l_notch(&b).unwrap_or((0, 0, 0, 0));
                    let west = nx0 == 0;
                    let (sx0, sx1) = if west {
                        (ax0 + (nx1 + 1) as f32, ax1)
                    } else {
                        (ax0, ax0 + nx0 as f32)
                    };
                    let foot_z = az0 + (ny1 + 1) as f32;
                    push(
                        Mass {
                            r: (sx0, az0, sx1, az1),
                            tr: (
                                sx0 as i32 + hx0 - ax0 as i32,
                                hz0,
                                sx1 as i32 + hx0 - ax0 as i32 - 1,
                                hz1,
                            ),
                            roof: Roof::Pitch {
                                along_x: false,
                                slope: 0.70,
                                over: 0.24,
                            },
                            ..base
                        },
                        &mut masses,
                        &mut nm,
                    );
                    let (fx0, fx1) = if west { (ax0, sx0) } else { (sx1, ax1) };
                    push(
                        Mass {
                            r: (fx0, foot_z, fx1, az1),
                            tr: (
                                fx0 as i32 + hx0 - ax0 as i32,
                                foot_z as i32 + hz0 - az0 as i32,
                                fx1 as i32 + hx0 - ax0 as i32 - 1,
                                hz1,
                            ),
                            roof: Roof::Pitch {
                                along_x: true,
                                slope: 0.70,
                                over: 0.24,
                            },
                            stack: false,
                            salt: 1,
                            ..base
                        },
                        &mut masses,
                        &mut nm,
                    );
                }
                BuildKind::Roman => {
                    // A low range right round an open court, each side
                    // leaning in toward it. The court itself is paved
                    // ground the player walks into, so nothing is built
                    // over it; only the bath standing in it is.
                    let rc = [0.56, 0.31, 0.24];
                    // The street range is kept deliberately low and the
                    // far one tall. At a thirty-four degree camera a
                    // range of even house height in front of a two-cell
                    // court hides the court completely, and a courtyard
                    // house you cannot see the courtyard of is a shed.
                    let low = floor + 0.92;
                    // North range, two cells deep, carrying the house
                    // door in its inner face.
                    push(
                        Mass {
                            r: (ax0, az0, ax1, az0 + 2.0),
                            tr: (hx0, hz0, hx1, hz0 + 1),
                            eave: low + 0.76,
                            roofc: rc,
                            roof: Roof::Pitch {
                                along_x: true,
                                slope: 0.44,
                                over: 0.22,
                            },
                            stack: false,
                            ..base
                        },
                        &mut masses,
                        &mut nm,
                    );
                    // South range, which the street entrance cuts
                    // through, and the two one-cell side ranges.
                    push(
                        Mass {
                            r: (ax0, az1 - 1.0, ax1, az1),
                            tr: (hx0, hz1, hx1, hz1),
                            eave: low,
                            roofc: rc,
                            roof: Roof::Pitch {
                                along_x: true,
                                slope: 0.44,
                                over: 0.22,
                            },
                            stack: false,
                            salt: 1,
                            ..base
                        },
                        &mut masses,
                        &mut nm,
                    );
                    for (k, (rx, tx)) in [(ax0, hx0), (ax1 - 1.0, hx1)].into_iter().enumerate() {
                        push(
                            Mass {
                                r: (rx, az0 + 2.0, rx + 1.0, az1 - 1.0),
                                tr: (tx, hz0 + 2, tx, hz1 - 1),
                                eave: low,
                                roofc: rc,
                                open: Open::Blind,
                                roof: Roof::Pitch {
                                    along_x: false,
                                    slope: 0.44,
                                    over: 0.22,
                                },
                                stack: false,
                                salt: 2 + k as i32,
                                ..base
                            },
                            &mut masses,
                            &mut nm,
                        );
                    }
                }
                BuildKind::Blacksmith => {
                    // No pitch at all: a flat roof behind a parapet,
                    // and a forge stack standing well above it.
                    push(
                        Mass {
                            eave: floor + 1.86,
                            wall: brickc,
                            roofc: lead,
                            roof: Roof::Flat { parapet: 0.30 },
                            ..base
                        },
                        &mut masses,
                        &mut nm,
                    );
                }
                BuildKind::Church => {
                    // Three masses of different height and width in a
                    // row, plus a porch across the near flank. The
                    // tower is raised in the detail pass because it
                    // carries everything else the kind has.
                    //
                    // A pitch far steeper than any house's is doing as
                    // much work here as the plan is: a village roof
                    // line is all one angle, and the one roof that
                    // breaks it is read as the important building
                    // before any of the detail is resolved.
                    let cp = church_plan((ax0, az0, ax1, az1), floor, var, door);
                    push(
                        Mass {
                            r: cp.nave,
                            tr: tr_of(cp.nave),
                            eave: cp.nave_eave,
                            wall: ashlar,
                            roofc: slate,
                            open: Open::Lancet,
                            roof: Roof::Pitch {
                                along_x: cp.along,
                                slope: cp.nave_slope,
                                over: cp.nave_over,
                            },
                            stack: false,
                            ..base
                        },
                        &mut masses,
                        &mut nm,
                    );
                    if let Some(ch) = cp.chancel {
                        push(
                            Mass {
                                r: ch,
                                tr: tr_of(ch),
                                eave: cp.chancel_eave,
                                wall: ashlar,
                                roofc: slate,
                                open: Open::Lancet,
                                roof: Roof::Pitch {
                                    along_x: cp.along,
                                    slope: cp.nave_slope,
                                    over: cp.nave_over * 0.8,
                                },
                                stack: false,
                                salt: 1,
                                ..base
                            },
                            &mut masses,
                            &mut nm,
                        );
                    }
                    if let Some(po) = cp.porch {
                        push(
                            Mass {
                                r: po,
                                tr: tr_of(po),
                                // Low enough to sit under the nave's
                                // eave: a porch whose ridge runs into
                                // the nave wall above the gutter is a
                                // second building leaning on the
                                // first.
                                eave: floor + 1.08,
                                wall: ashlar,
                                roofc: slate,
                                // The doorway is drawn with the rest
                                // of the kind: a church's way in is an
                                // arch, and the wall builder only
                                // knows square-headed leaves.
                                open: Open::Blind,
                                roof: Roof::Pitch {
                                    along_x: !cp.along,
                                    slope: 1.0,
                                    over: 0.16,
                                },
                                stack: false,
                                salt: 2,
                                ..base
                            },
                            &mut masses,
                            &mut nm,
                        );
                    }
                }
                BuildKind::Prison => {
                    // Squat, and a whole storey of blind wall above the
                    // eave line: the string course is where a roof
                    // would be on anything else, and there is nothing
                    // above it but wall and slits.
                    push(
                        Mass {
                            eave: floor + 2.64,
                            band: Some(floor + 1.52),
                            wall: [stone[0] * 0.86, stone[1] * 0.88, stone[2] * 0.92],
                            roofc: slate,
                            open: Open::Slits,
                            stack: false,
                            roof: Roof::Hip {
                                slope: 0.34,
                                over: 0.14,
                            },
                            ..base
                        },
                        &mut masses,
                        &mut nm,
                    );
                }
                BuildKind::Warehouse => {
                    // Long shed, one cart door, and vents along the
                    // ridge rather than a chimney.
                    push(
                        Mass {
                            eave: floor + 1.94,
                            wall: plank,
                            roofc: slate,
                            timber: true,
                            open: Open::Cart,
                            stack: false,
                            roof: Roof::Pitch {
                                along_x: bw >= bd,
                                slope: 0.56,
                                over: 0.30,
                            },
                            ..base
                        },
                        &mut masses,
                        &mut nm,
                    );
                }
                BuildKind::Tavern => {
                    // Two storeys with the upper one jettied out over
                    // the street, which is the south and east faces:
                    // those are the two the camera sees, so the
                    // overhang is the silhouette.
                    push(
                        Mass {
                            eave: floor + 1.44,
                            wall: [stone[0] * 0.94, stone[1] * 0.92, stone[2] * 0.9],
                            roof: Roof::Bare,
                            stack: false,
                            ..base
                        },
                        &mut masses,
                        &mut nm,
                    );
                    push(
                        Mass {
                            r: (ax0, az0, ax1 + 0.24, az1 + 0.24),
                            // Its own floor, not the ground. Left at
                            // the ground the upper storey's boards ran
                            // the whole height of the building and
                            // covered the storey they are jettied off.
                            floor: floor + 1.40,
                            foot: floor + 1.26,
                            eave: floor + 2.74,
                            wall: plank,
                            timber: true,
                            band: Some(floor + 1.42),
                            salt: 1,
                            roof: Roof::Pitch {
                                along_x: bw >= bd,
                                slope: 0.80,
                                over: 0.26,
                            },
                            ..base
                        },
                        &mut masses,
                        &mut nm,
                    );
                }
                BuildKind::Boathouse => {
                    // Gable end open to the water. The mass is the
                    // shed; the open end and the slipway out of it are
                    // built below.
                    push(
                        Mass {
                            eave: floor + 1.62,
                            wall: plank,
                            roofc: thatch,
                            skin: Skin::Thatch,
                            timber: true,
                            open: Open::Blind,
                            stack: false,
                            roof: Roof::Pitch {
                                along_x: bw >= bd,
                                slope: 0.72,
                                over: 0.28,
                            },
                            ..base
                        },
                        &mut masses,
                        &mut nm,
                    );
                }
                BuildKind::RodShop => {
                    // A shop, so it is built like the tavern: two
                    // storeys with the upper one jettied out over the
                    // south and east faces, which are the two the
                    // camera sees. The roof is the slate blue the
                    // fishing trade shares, and that plus the rod on
                    // the bracket is what tells it from an inn.
                    push(
                        Mass {
                            eave: floor + 1.40,
                            wall: [stone[0] * 0.96, stone[1] * 0.94, stone[2] * 0.92],
                            roof: Roof::Bare,
                            stack: false,
                            ..base
                        },
                        &mut masses,
                        &mut nm,
                    );
                    push(
                        Mass {
                            r: (ax0, az0, ax1 + 0.22, az1 + 0.22),
                            floor: floor + 1.36,
                            foot: floor + 1.22,
                            eave: floor + 2.56,
                            wall: plank,
                            roofc: bluetile,
                            timber: true,
                            band: Some(floor + 1.38),
                            salt: 1,
                            roof: Roof::Pitch {
                                along_x: bw >= bd,
                                slope: 0.78,
                                over: 0.28,
                            },
                            ..base
                        },
                        &mut masses,
                        &mut nm,
                    );
                }
                BuildKind::FishingSchool => {
                    // One hall, taller in the wall than a house and
                    // hipped rather than gabled, so the ridge is short
                    // and the rod standing on it has the whole roof to
                    // itself. Blue tile, limewashed walls: the school
                    // is meant to be the building you pick out of the
                    // square first, and it cannot do that in the same
                    // stone as its neighbours.
                    push(
                        Mass {
                            eave: floor + 1.90,
                            wall: jit([0.74, 0.73, 0.68], kx, kz, 0x910E, 0.04),
                            roofc: bluetile,
                            band: Some(floor + 1.12),
                            stack: false,
                            roof: Roof::Hip {
                                slope: 0.74,
                                over: 0.30,
                            },
                            ..base
                        },
                        &mut masses,
                        &mut nm,
                    );
                }
                BuildKind::MarketHall
                | BuildKind::Lighthouse
                | BuildKind::Watchtower
                | BuildKind::Mill
                | BuildKind::Shrine => {
                    // These have no walled mass at all: an arcade, a
                    // round tower, a plinth under a canopy. All built
                    // below.
                }
            }

            if let Some(st) = standing {
                // (covering, colour, shallowest, steepest, how often
                // it is not laid on a slope at all).
                let sel = r01(kx, kz, 0x9150);
                let (skin, rc, lo, hi, flatp) = match st {
                    0 => match sel {
                        s if s < 0.44 => (Skin::Thatch, thatch, 0.62, 0.92, 0.0),
                        s if s < 0.74 => (Skin::Rust, rustc, 0.16, 0.42, 0.40),
                        _ => (Skin::Sheet, sheetc, 0.16, 0.42, 0.40),
                    },
                    1 => match sel {
                        s if s < 0.32 => (Skin::Tile, clay, 0.40, 0.66, 0.0),
                        s if s < 0.54 => (Skin::Thatch, thatch, 0.60, 0.88, 0.0),
                        s if s < 0.70 => (Skin::Tile, slate, 0.38, 0.60, 0.0),
                        s if s < 0.86 => (Skin::Rust, rustc, 0.14, 0.40, 0.42),
                        _ => (Skin::Sheet, sheetc, 0.14, 0.40, 0.42),
                    },
                    2 => match sel {
                        s if s < 0.46 => (Skin::Tile, clay, 0.38, 0.62, 0.0),
                        s if s < 0.78 => (Skin::Tile, slate, 0.34, 0.58, 0.0),
                        _ => (Skin::Tile, lead, 0.0, 0.0, 1.0),
                    },
                    _ => match sel {
                        s if s < 0.36 => (Skin::Sheet, sheetc, 0.12, 0.34, 0.45),
                        s if s < 0.64 => (Skin::Rust, rustc, 0.12, 0.34, 0.45),
                        s if s < 0.86 => (Skin::Tile, slate, 0.30, 0.52, 0.0),
                        _ => (Skin::Thatch, thatch, 0.55, 0.80, 0.0),
                    },
                };
                let flat = r01(kx, kz, 0x9152) < flatp;
                let slope = lo + (hi - lo) * r01(kx, kz, 0x9151);
                // A hip now and then, because a street where every
                // roof is a gable has one silhouette repeated down
                // it however the pitches vary.
                let hipped = !flat && r01(kx, kz, 0x9153) < 0.26;
                // Rounded roofs on the better-built houses only, and a
                // gable turned to face the street on a fair share of
                // the rest, so a row of houses stops sharing one ridge.
                let domed = !flat && !hipped && st >= 2 && r01(kx, kz, 0x9156) < 0.30
                    || !flat && !hipped && st == 1 && r01(kx, kz, 0x9156) < 0.12;
                let turned = r01(kx, kz, 0x9157) < 0.40;
                let over = 0.16 + 0.22 * r01(kx, kz, 0x9154);
                for m in masses.iter_mut().flatten() {
                    let Roof::Pitch { along_x, .. } = m.roof else {
                        continue;
                    };
                    m.skin = skin;
                    m.roofc = rc;
                    m.roof = if flat {
                        // The wall carries the storey the pitch would
                        // have enclosed, or the house reads as one
                        // that lost its roof.
                        m.eave += 0.26;
                        Roof::Flat {
                            parapet: 0.18 + 0.22 * r01(kx, kz, 0x9155),
                        }
                    } else if hipped {
                        Roof::Hip { slope, over }
                    } else if domed {
                        Roof::Dome { over }
                    } else {
                        Roof::Pitch {
                            along_x: along_x ^ turned,
                            slope,
                            over,
                        }
                    };
                }
            }

            for m in masses.iter().flatten() {
                bshadow(sh, m);
            }

            // ---- platform and posts, over water only ----------------
            if stilt {
                let postc = [plank[0] * 0.44, plank[1] * 0.42, plank[2] * 0.40];
                t.quad(
                    [
                        p(ax0 - 0.18, floor, az0 - 0.18),
                        p(ax1 + 0.18, floor, az0 - 0.18),
                        p(ax1 + 0.18, floor, az1 + 0.18),
                        p(ax0 - 0.18, floor, az1 + 0.18),
                    ],
                    shade(up, plank, occ * 0.6),
                );
                for (px2, pz2) in [
                    (ax0 - 0.1, az0 - 0.1),
                    (ax1 + 0.1, az0 - 0.1),
                    (ax0 - 0.1, az1 + 0.1),
                    (ax1 + 0.1, az1 + 0.1),
                    (mx, az1 + 0.1),
                    (ax1 + 0.1, mz),
                ] {
                    post(t, px2, pz2, 0.075, sea - 0.62, floor, postc);
                }
            }

            for m in masses.iter().flatten() {
                bmass(t, m);
            }

            // ---- what makes each kind itself ------------------------
            match kind {
                BuildKind::Blacksmith => {
                    // Forge stack: square, brick, and much bigger than
                    // a house chimney, standing at the back of the flat
                    // roof where it clears the parapet.
                    let (sx, sz) = (ax0 + bw * 0.28, az0 + bd * 0.32);
                    let top = floor + 3.3;
                    post(t, sx, sz, 0.23, floor + 1.8, top, [brickc[0] * 0.9, brickc[1] * 0.86, brickc[2] * 0.84]);
                    post(t, sx, sz, 0.28, top - 0.14, top + 0.06, [brickc[0] * 1.1, brickc[1] * 1.05, brickc[2] * 1.0]);
                    // Smoke off the forge, on the same drift the
                    // chimneys use so the whole town's smoke agrees
                    // about the wind.
                    for k in 0..6 {
                        let ph = (wave * 0.19 + k as f32 * 0.17 + r01(kx, kz, 0x9204)) % 1.0;
                        let rise = ph * 1.5;
                        let rad = 0.09 + ph * 0.26;
                        let fade = (1.0 - ph) * 0.40 * (1.0 - occ * 0.4);
                        if fade < 0.02 {
                            continue;
                        }
                        let px2 = sx + wr.x * rise * 0.34 + (ph * 9.0 + k as f32).sin() * 0.04;
                        let pz2 = sz + wr.z * rise * 0.34;
                        let py2 = top + 0.1 + rise;
                        t.quad_blend(
                            [
                                p(px2 - wr.x * rad, py2 + rad, pz2 - wr.z * rad),
                                p(px2 + wr.x * rad, py2 + rad, pz2 + wr.z * rad),
                                p(px2 + wr.x * rad, py2 - rad, pz2 + wr.z * rad),
                                p(px2 - wr.x * rad, py2 - rad, pz2 - wr.z * rad),
                            ],
                            [0.46, 0.44, 0.44],
                            fade,
                        );
                    }
                }
                BuildKind::Church => {
                    // Everything that stands on the nave rather than
                    // being a nave: the tower, the parapet and
                    // pinnacles it is capped with, the spire springing
                    // from inside them, the buttresses down the flank,
                    // the arch into the porch and the crosses.
                    //
                    // A spire set straight on a wall head reads as a
                    // cone on a box however good the box is, because
                    // nothing in the silhouette marks where the one
                    // stops and the other starts. The parapet and the
                    // pinnacles are that mark.
                    let cp = church_plan((ax0, az0, ax1, az1), floor, var, door);
                    let (tx0, tz0, tx1, tz1) = cp.tower;
                    let top = cp.tower_eave;
                    let tower = Mass {
                        r: cp.tower,
                        tr: tr_of(cp.tower),
                        floor,
                        foot,
                        eave: top,
                        // Flat, which the mass builder reads as a deck
                        // behind a parapet: the coping along its two
                        // visible tops is the line the spire springs
                        // from.
                        roof: Roof::Flat {
                            parapet: cp.parapet,
                        },
                        // Pierced below rather than by the wall
                        // builder. A tower's openings are a belfry
                        // stage and one tall light, not a row of bays.
                        open: Open::Blind,
                        wall: ashlar,
                        // Pale, because this is the only mass whose
                        // "roof" is a walked deck between a parapet
                        // and the spire's foot. At lead's own value
                        // the corners the spire leaves uncovered read
                        // as holes punched in the top of the tower.
                        roofc: [lead[0] * 1.26, lead[1] * 1.24, lead[2] * 1.20],
                        // Lead sheet, so it is laid in courses like the
                        // slate below rather than corrugated.
                        skin: Skin::Tile,
                        timber: false,
                        // At the belfry floor, so the top of the tower
                        // reads as a stage standing on the shaft.
                        band: Some(top - 1.34),
                        stack: false,
                        salt: 3,
                    };
                    bshadow(sh, &tower);
                    bmass(t, &tower);
                    // A pointed opening on one of the two wall faces
                    // the camera can see. `fe` picks the face: true is
                    // the one at +x, false the one at +z, and `a0..a1`
                    // runs along it.
                    //
                    // Drawn proud of the courses rather than sunk into
                    // them. A recess deep enough to read is deeper
                    // than `RECESS` allows, and sunk any less the
                    // stones win the depth test and eat the opening.
                    let arch = |t: &mut Mesh,
                                fe: bool,
                                a0: f32,
                                a1: f32,
                                y0: f32,
                                y1: f32,
                                dark: [f32; 3]| {
                        let n = if fe {
                            V3::new(1.0, 0.0, 0.0)
                        } else {
                            V3::new(0.0, 0.0, 1.0)
                        };
                        let face = |a: f32, b: f32, q0: f32, q1: f32, o: f32| {
                            if fe {
                                [
                                    p(tx1 + o, q1, a),
                                    p(tx1 + o, q1, b),
                                    p(tx1 + o, q0, b),
                                    p(tx1 + o, q0, a),
                                ]
                            } else {
                                [
                                    p(a, q1, tz1 + o),
                                    p(b, q1, tz1 + o),
                                    p(b, q0, tz1 + o),
                                    p(a, q0, tz1 + o),
                                ]
                            }
                        };
                        // Dressed surround, a shade lighter than the
                        // wall, so the opening is a worked hole and
                        // not a stain.
                        let sur = (a1 - a0) * 0.30;
                        t.quad(
                            face(a0 - sur, a1 + sur, y0, y1 + sur, 0.024),
                            shade(
                                n,
                                [ashlar[0] * 1.14, ashlar[1] * 1.12, ashlar[2] * 1.08],
                                occ * 0.5,
                            ),
                        );
                        // Square below the springing, then a head that
                        // steps in to a point. Three steps: at this
                        // size a finer taper puts bands under half a
                        // pixel and some of them simply drop out.
                        let spring = y0 + (y1 - y0) * 0.72;
                        t.quad(face(a0, a1, y0, spring, 0.030), shade(n, dark, occ * 0.4));
                        const NA: i32 = 3;
                        let (c, hw) = ((a0 + a1) * 0.5, (a1 - a0) * 0.5);
                        for k in 0..NA {
                            let f0 = k as f32 / NA as f32;
                            let f1 = (k + 1) as f32 / NA as f32;
                            let w = hw * (1.0 - f1 * 0.92);
                            t.quad(
                                face(
                                    c - w,
                                    c + w,
                                    spring + (y1 - spring) * f0,
                                    spring + (y1 - spring) * f1,
                                    0.030,
                                ),
                                shade(n, dark, occ * 0.4),
                            );
                        }
                    };
                    let bel = [0.085, 0.095, 0.115];
                    // Belfry: a pair to a face. One opening in the
                    // middle of a wall reads as a hole knocked in it,
                    // a pair reads as a belfry.
                    for fe in [true, false] {
                        let (q0, q1) = if fe { (tz0, tz1) } else { (tx0, tx1) };
                        let span = q1 - q0;
                        for k in 0..2 {
                            let c = q0 + span * (k as f32 * 0.46 + 0.27);
                            let hw = (span * 0.115).max(PX_WALL * 1.1);
                            arch(t, fe, c - hw, c + hw, top - 1.16, top - 0.22, bel);
                        }
                        // One tall light down the shaft, because the
                        // storey under the belfry is otherwise the
                        // largest blank wall in the village.
                        let hw = (span * 0.082).max(PX_WALL * 1.1);
                        let c = q0 + span * 0.5;
                        let lit = [
                            0.09 + 0.80 * night,
                            0.10 + 0.62 * night,
                            0.13 + 0.30 * night,
                        ];
                        arch(t, fe, c - hw, c + hw, top - 3.25, top - 2.05, lit);
                    }
                    // Pinnacles. Sized off the rendered pixel rather
                    // than off the tower: at the true proportion they
                    // are a quarter of a pixel of stone and all four
                    // crawl as the camera slides.
                    let pr = (cp.ts * 0.070).max(PX_WALL * 0.95);
                    let pinc = [ashlar[0] * 1.08, ashlar[1] * 1.06, ashlar[2] * 1.02];
                    let ptop = top + cp.parapet + 0.46;
                    for (qx, qz) in [
                        (tx0 + pr, tz0 + pr),
                        (tx1 - pr, tz0 + pr),
                        (tx0 + pr, tz1 - pr),
                        (tx1 - pr, tz1 - pr),
                    ] {
                        post(t, qx, qz, pr, top - 0.30, ptop, pinc);
                        cone(t, qx, qz, ptop, ptop + 0.34, pr * 1.45, 4, pinc);
                    }
                    // Spire. Eight sides, because four reads as a
                    // tent. Set in from the parapet and springing at
                    // deck level, so its foot is behind the coping and
                    // the eye is given a join rather than a balance.
                    let (cx, cz) = ((tx0 + tx1) * 0.5, (tz0 + tz1) * 0.5);
                    let rad = cp.ts * 0.5 - 0.09;
                    cone(t, cx, cz, top, cp.spire, rad, 8, slate);
                    // A cross on the apex, and another on the chancel
                    // gable. Both members are sized off `PX_WALL`: a
                    // cross drawn to scale here is a half-pixel smudge
                    // and reads as dirt on the spire.
                    let crossc = [0.30, 0.29, 0.28];
                    let cross = |t: &mut Mesh, x: f32, z: f32, y: f32, h: f32| {
                        let r = PX_WALL * 0.62;
                        post(t, x, z, r, y - 0.05, y + h, crossc);
                        // The arm runs along the one horizontal world
                        // direction that is horizontal on screen, so
                        // the cross is seen as a cross from the only
                        // view the game has.
                        let (ex, ez) = (h * 0.30, -h * 0.30);
                        let ay = y + h * 0.66;
                        let ry = PX_WALL * 0.95;
                        let n = V3::new(0.707, 0.0, 0.707);
                        t.quad(
                            [
                                p(x - ex, ay + ry, z - ez),
                                p(x + ex, ay + ry, z + ez),
                                p(x + ex, ay - ry, z + ez),
                                p(x - ex, ay - ry, z - ez),
                            ],
                            shade(n, crossc, occ * 0.4),
                        );
                        let (ox, oz) = (ry * 0.9, ry * 0.9);
                        t.quad(
                            [
                                p(x - ex, ay + ry, z - ez),
                                p(x + ex, ay + ry, z + ez),
                                p(x + ex + ox, ay + ry, z + ez + oz),
                                p(x - ex + ox, ay + ry, z - ez + oz),
                            ],
                            shade(up, [0.42, 0.41, 0.39], occ * 0.4),
                        );
                    };
                    cross(t, cx, cz, cp.spire, 0.62);
                    if let Some((qx0, qz0, qx1, qz1)) = cp.chancel {
                        // On the gable apex at the outward end of the
                        // ridge, not on the middle of it: a cross
                        // standing halfway along a roof is a chimney.
                        let east = if cp.along { qx1 > tx1 } else { qz1 > tz1 };
                        let cnd = if cp.along { qz1 - qz0 } else { qx1 - qx0 };
                        let over = cp.nave_over * 0.8;
                        let u = if east {
                            (if cp.along { qx1 } else { qz1 }) + over
                        } else {
                            (if cp.along { qx0 } else { qz0 }) - over
                        };
                        let v = if cp.along {
                            (qz0 + qz1) * 0.5
                        } else {
                            (qx0 + qx1) * 0.5
                        };
                        let (gx, gz) = if cp.along { (u, v) } else { (v, u) };
                        let ridge = cp.chancel_eave + (cnd * 0.5 + over) * cp.nave_slope;
                        cross(t, gx, gz, ridge + 0.02, 0.38);
                    }
                    // Buttresses down the camera-facing flank of the
                    // nave, at the bay divisions, and clasping the
                    // tower's two near corners. Two stages rather than
                    // one: the mass builder draws a post's top as a
                    // lit horizontal face, so stacking a thinner stage
                    // on a thicker one gives the set-off for free, and
                    // the set-off is what tells a buttress from a
                    // pilaster.
                    let bc = [ashlar[0] * 1.04, ashlar[1] * 1.03, ashlar[2] * 1.0];
                    let buttress = |t: &mut Mesh, x: f32, z: f32, r: f32, y1: f32| {
                        let mid = floor + (y1 - floor) * 0.58;
                        post(t, x, z, r, foot - 0.3, mid, bc);
                        post(t, x, z, r * 0.66, mid, y1, bc);
                    };
                    let (nx0, nz0, nx1, nz1) = cp.nave;
                    let (nu0, nu1, nv1) = if cp.along {
                        (nx0, nx1, nz1)
                    } else {
                        (nz0, nz1, nx1)
                    };
                    let nl = nu1 - nu0;
                    let br = 0.19f32;
                    let nb = ((nl / 1.5).round() as i32).clamp(1, 4);
                    let porch_u = cp.porch.map(|q| {
                        if cp.along {
                            ((q.0 + q.2) * 0.5, q.2 - q.0)
                        } else {
                            ((q.1 + q.3) * 0.5, q.3 - q.1)
                        }
                    });
                    for k in 0..=nb {
                        let u = nu0 + nl * k as f32 / nb as f32;
                        // Never through the porch: a buttress standing
                        // in a doorway is a mistake the eye finds
                        // before it finds anything else.
                        if porch_u.is_some_and(|(pu, pw)| (u - pu).abs() < pw * 0.5 + br + 0.1) {
                            continue;
                        }
                        let (qx, qz) = if cp.along {
                            (u, nv1 + br * 0.55)
                        } else {
                            (nv1 + br * 0.55, u)
                        };
                        buttress(t, qx, qz, br, cp.nave_eave - 0.12);
                    }
                    // Clasping the tower's three corners the camera can
                    // see. The tower carries far more wall than the
                    // nave and would otherwise be the one unbraced
                    // thing in the model, and the pair on the
                    // silhouette edges is what keeps two storeys of
                    // blank ashlar from reading as a chimney.
                    for (qx, qz) in [
                        (tx1 - br * 0.5, tz1 - br * 0.5),
                        (tx1 - br * 0.5, tz0 + br * 0.5),
                        (tx0 + br * 0.5, tz1 - br * 0.5),
                    ] {
                        buttress(t, qx, qz, br * 1.15, top - 2.1);
                    }
                    // The way in: an arch under the porch gable, with
                    // a step at its foot. Drawn here rather than by
                    // the wall builder because a church's door is an
                    // arch and the wall builder only knows square
                    // heads.
                    if let Some((qx0, qz0, qx1, qz1)) = cp.porch {
                        let n = if cp.along {
                            V3::new(0.0, 0.0, 1.0)
                        } else {
                            V3::new(1.0, 0.0, 0.0)
                        };
                        let (a0, a1) = if cp.along { (qx0, qx1) } else { (qz0, qz1) };
                        let (c, hw) = ((a0 + a1) * 0.5, (a1 - a0) * 0.22);
                        let (dy0, dy1) = (floor, floor + 1.16);
                        let face = |a: f32, b: f32, y0: f32, y1: f32, o: f32| {
                            if cp.along {
                                [
                                    p(a, y1, qz1 + o),
                                    p(b, y1, qz1 + o),
                                    p(b, y0, qz1 + o),
                                    p(a, y0, qz1 + o),
                                ]
                            } else {
                                [
                                    p(qx1 + o, y1, a),
                                    p(qx1 + o, y1, b),
                                    p(qx1 + o, y0, b),
                                    p(qx1 + o, y0, a),
                                ]
                            }
                        };
                        t.quad(
                            face(c - hw * 1.42, c + hw * 1.42, dy0, dy1 + hw * 0.5, 0.024),
                            shade(
                                n,
                                [ashlar[0] * 1.14, ashlar[1] * 1.12, ashlar[2] * 1.08],
                                occ * 0.5,
                            ),
                        );
                        let dark = [0.075, 0.070, 0.062];
                        let spring = dy0 + (dy1 - dy0) * 0.70;
                        t.quad(face(c - hw, c + hw, dy0, spring, 0.030), shade(n, dark, occ * 0.3));
                        const NA: i32 = 3;
                        for k in 0..NA {
                            let f0 = k as f32 / NA as f32;
                            let f1 = (k + 1) as f32 / NA as f32;
                            let w = hw * (1.0 - f1 * 0.92);
                            t.quad(
                                face(
                                    c - w,
                                    c + w,
                                    spring + (dy1 - spring) * f0,
                                    spring + (dy1 - spring) * f1,
                                    0.030,
                                ),
                                shade(n, dark, occ * 0.3),
                            );
                        }
                        // Step, so the arch stands on something.
                        let st = |a: f32, o: f32| -> (f32, f32) {
                            if cp.along {
                                (a, qz1 + o)
                            } else {
                                (qx1 + o, a)
                            }
                        };
                        let (s0, s1) = (st(c - hw * 1.5, 0.0), st(c + hw * 1.5, 0.0));
                        let (s2, s3) = (st(c + hw * 1.5, 0.24), st(c - hw * 1.5, 0.24));
                        t.quad(
                            [
                                p(s0.0, floor, s0.1),
                                p(s1.0, floor, s1.1),
                                p(s2.0, floor, s2.1),
                                p(s3.0, floor, s3.1),
                            ],
                            shade(up, [0.56, 0.53, 0.48], occ * 0.6),
                        );
                    }
                }
                BuildKind::Lighthouse => {
                    // Tapering round tower, a gallery ring near the
                    // top, a glazed lantern on it and a small cap. The
                    // paint bands are what makes it read as a
                    // lighthouse rather than as a chimney.
                    let (cx, cz) = (mx, mz);
                    let r0 = (bw.min(bd) * 0.5 - 0.2).max(0.7);
                    let top = floor + 5.1;
                    let r1 = r0 * 0.62;
                    let white = [0.80, 0.78, 0.74];
                    let red = [0.58, 0.22, 0.18];
                    shaft(t, cx, cz, floor - 0.3, top, r0, r1, white, 5, Some(red));
                    // Gallery: a ring standing out past the shaft, with
                    // a rail on it.
                    let gr = r1 * 1.45;
                    shaft(t, cx, cz, top, top + 0.16, gr, gr, lead, 1, None);
                    shaft(
                        t,
                        cx,
                        cz,
                        top + 0.16,
                        top + 0.44,
                        gr * 0.98,
                        gr * 0.98,
                        [0.26, 0.27, 0.28],
                        1,
                        None,
                    );
                    // Lantern. Lit at night, which at sea is the only
                    // part of the building that matters.
                    let ly = top + 0.44;
                    let lamp = if night > 0.25 {
                        [1.0, 0.92, 0.62]
                    } else {
                        [0.62, 0.68, 0.72]
                    };
                    shaft(t, cx, cz, ly, ly + 0.74, r1 * 0.92, r1 * 0.92, lamp, 1, None);
                    cone(t, cx, cz, ly + 0.74, ly + 1.3, r1 * 1.1, 8, lead);
                    if shadow > 0.02 {
                        let g = ground(cx, cz).0;
                        footprint_box(
                            sh,
                            &cam,
                            &floor_at,
                            throw,
                            (cx - r0, cz - r0, cx + r0, cz + r0),
                            top - g,
                            shadow,
                        );
                    }
                }
                BuildKind::Watchtower => {
                    // Narrow, square and stone, with a battlement and
                    // no roof: it is a place to stand, not a room.
                    let inset = ((bw.min(bd)) * 0.5 - 0.85).max(0.1);
                    let (tx0, tz0, tx1, tz1) =
                        (ax0 + inset, az0 + inset, ax1 - inset, az1 - inset);
                    let top = floor + 4.0;
                    let tower = Mass {
                        r: (tx0, tz0, tx1, tz1),
                        tr: (hx0, hz0, hx1, hz1),
                        floor,
                        foot,
                        eave: top,
                        roof: Roof::Bare,
                        open: Open::Slits,
                        wall: [stone[0] * 0.92, stone[1] * 0.94, stone[2] * 0.98],
                        roofc: slate,
                        skin: Skin::Tile,
                        timber: false,
                        band: Some(floor + 2.2),
                        stack: false,
                        salt: 0,
                    };
                    bshadow(sh, &tower);
                    bmass(t, &tower);
                    // A deck inside the battlement, so the top is not
                    // an open box looking down into nothing.
                    t.quad(
                        [
                            p(tx0, top, tz0),
                            p(tx1, top, tz0),
                            p(tx1, top, tz1),
                            p(tx0, top, tz1),
                        ],
                        shade(up, [0.34, 0.31, 0.28], occ),
                    );
                    crenels(t, tx0, tz0, tx1, tz1, top, 0.42, ashlar);
                }
                BuildKind::Mill => {
                    // Round tower, a cap that oversails it, and four
                    // sails.
                    //
                    // The sails are built in the plane that faces the
                    // camera rather than in world space. A windmill
                    // modelled honestly turns edge-on for half of every
                    // revolution, and for that half it is a chimney;
                    // the viewpoint here never moves, so the plane that
                    // shows a sail is a fixed one and there is no
                    // reason to ever leave it.
                    let (cx, cz) = (mx, mz);
                    // A tall tower tapering to a domed cap, with a plinth,
                    // a gallery, a door and a window, so it stands over
                    // the roofs round it instead of sitting among them.
                    let r0 = (bw.min(bd) * 0.5 - 0.05).max(1.0);
                    let top = floor + 4.7;
                    let rt = r0 * 0.64;
                    let dark = [stone[0] * 0.30, stone[1] * 0.27, stone[2] * 0.25];
                    shaft(t, cx, cz, floor - 0.3, floor + 0.55, r0 * 1.10, r0 * 1.04, [stone[0] * 0.82, stone[1] * 0.80, stone[2] * 0.76], 8, None);
                    shaft(t, cx, cz, floor + 0.55, top, r0 * 1.0, rt, stone, 8, None);
                    // Gallery ring, a timber deck round the tower.
                    let gy = floor + 2.55;
                    let gr = r0 * 0.86 + 0.28;
                    shaft(t, cx, cz, gy, gy + 0.12, gr, gr, plank, 8, None);
                    shaft(t, cx, cz, gy + 0.12, gy + 0.2, gr * 0.9, gr * 0.9, [plank[0] * 0.7, plank[1] * 0.66, plank[2] * 0.6], 8, None);
                    // Door and a window, on the side the camera sees.
                    let fx = cx + TOCAM.x * (r0 * 0.96);
                    let fz = cz + TOCAM.z * (r0 * 0.96);
                    post(t, fx, fz, 0.17, floor, floor + 0.78, dark);
                    let wr = r0 * 0.80;
                    post(t, cx + TOCAM.x * wr, cz + TOCAM.z * wr, 0.10, floor + 3.35, floor + 3.8, dark);
                    // Domed cap, with a finial.
                    shaft(t, cx, cz, top, top + 0.16, rt * 1.30, rt * 1.30, [slate[0] * 0.8, slate[1] * 0.8, slate[2] * 0.8], 8, None);
                    cone(t, cx, cz, top + 0.16, top + 1.2, rt * 1.22, 10, slate);
                    post(t, cx, cz, 0.05, top + 1.2, top + 1.55, dark);
                    // The hub stands off the cap toward the viewer, so
                    // the sails clear the tower instead of being half
                    // buried in it.
                    let hub = (
                        cx + TOCAM.x * (rt * 1.1),
                        top + 0.45,
                        cz + TOCAM.z * (rt * 1.1),
                    );
                    let arm = 2.7f32;
                    // A mill is never not turning, and it turns faster
                    // the harder it blows.
                    //
                    // The old rate was a fifty-eight second revolution,
                    // which over a frame is a quarter of a degree: the
                    // sails were reported as static and they may as
                    // well have been. Still air is now about six
                    // seconds a turn and a storm about two, which at
                    // four sails is a shape repeating every half second
                    // at the worst of it - fast enough to read as
                    // driven, slow enough that the whips do not strobe
                    // against a 60Hz redraw.
                    //
                    // Rate in radians per simulation tick, which is
                    // what `phase` counts. Angle is taken in f64 and
                    // wrapped before it is narrowed: a session's worth
                    // of ticks times a rate this size runs an f32 out
                    // of fraction, and a sail that quantises is worse
                    // than one that does not move.
                    //
                    // Everything here is position, seed, weather and
                    // phase and nothing else. A mill that read a
                    // generator would shimmer, because the frame is
                    // only rebuilt when the scene fingerprint moves and
                    // two frames of the same scene have to agree.
                    let rate = (0.035 + 0.125 * wind.clamp(0.0, 1.0))
                        * (0.85 + 0.30 * r01(kx, kz, 0x9242));
                    let spin = ((phase * rate as f64) % std::f64::consts::TAU) as f32
                        + r01(kx, kz, 0x9240) * TAU;
                    // Screen right and screen up, as world vectors.
                    let sr = WRIGHT;
                    let su = V3::new(
                        -TOCAM.x * TOCAM.y,
                        1.0 - TOCAM.y * TOCAM.y,
                        -TOCAM.z * TOCAM.y,
                    )
                    .norm();
                    for k in 0..4 {
                        let a = spin + k as f32 * std::f32::consts::FRAC_PI_2;
                        let (sa, ca) = a.sin_cos();
                        // Along the arm, and across it.
                        let d = (
                            sr.x * ca + su.x * sa,
                            sr.y * ca + su.y * sa,
                            sr.z * ca + su.z * sa,
                        );
                        let q = (
                            -sr.x * sa + su.x * ca,
                            -sr.y * sa + su.y * ca,
                            -sr.z * sa + su.z * ca,
                        );
                        let c = jit(plank, kx * 29 + k, kz * 29, 0x9241, 0.07);
                        // The whip, from the hub to the tip, and the
                        // boarded sail cloth on one side of it. Both
                        // face the camera square on, so neither can
                        // come out thinner than it was asked for.
                        // Alternate sails are canvas, the others bare lattice.
                        let cloth = if k % 2 == 0 {
                            [0.86, 0.80, 0.66]
                        } else {
                            [c[0] * 1.18, c[1] * 1.14, c[2] * 1.04]
                        };
                        let wc = [c[0] * 0.62, c[1] * 0.56, c[2] * 0.5];
                        let mut parts = vec![
                            (0.12, arm, -0.055f32, 0.055f32, wc),
                            (arm * 0.22, arm, 0.055, 0.42, cloth),
                        ];
                        // Cross bars over the sail.
                        for f in [0.34f32, 0.50, 0.66, 0.82, 0.97] {
                            parts.push((arm * f - 0.035, arm * f + 0.035, -0.055, 0.42, wc));
                        }
                        for (r0a, r1a, qa, qb, col) in parts {
                            t.quad(
                                [
                                    p(
                                        hub.0 + d.0 * r0a + q.0 * qa,
                                        hub.1 + d.1 * r0a + q.1 * qa,
                                        hub.2 + d.2 * r0a + q.2 * qa,
                                    ),
                                    p(
                                        hub.0 + d.0 * r1a + q.0 * qa,
                                        hub.1 + d.1 * r1a + q.1 * qa,
                                        hub.2 + d.2 * r1a + q.2 * qa,
                                    ),
                                    p(
                                        hub.0 + d.0 * r1a + q.0 * qb,
                                        hub.1 + d.1 * r1a + q.1 * qb,
                                        hub.2 + d.2 * r1a + q.2 * qb,
                                    ),
                                    p(
                                        hub.0 + d.0 * r0a + q.0 * qb,
                                        hub.1 + d.1 * r0a + q.1 * qb,
                                        hub.2 + d.2 * r0a + q.2 * qb,
                                    ),
                                ],
                                shade(TOCAM, col, occ * 0.5),
                            );
                        }
                    }
                    if shadow > 0.02 {
                        let g = ground(cx, cz).0;
                        footprint_box(
                            sh,
                            &cam,
                            &floor_at,
                            throw,
                            (cx - r0, cz - r0, cx + r0, cz + r0),
                            top - g,
                            shadow,
                        );
                    }
                }
                BuildKind::MarketHall => {
                    // An arcade: piers round the edge with nothing
                    // between them, open floor under the lot, and a
                    // wide hipped roof over it. The shade it throws is
                    // what a market hall is.
                    //
                    // Where the piers stand is the generator's answer,
                    // not the renderer's: `market_pier` is the same
                    // call the tile mask makes, so a column the player
                    // bumps into is a column they can see and the open
                    // bays are ground they can actually walk through.
                    //
                    // The rise is held to about a storey instead of
                    // being scaled off the span. A house's pitch over a
                    // nine-cell hall is a three-unit pyramid: it stood
                    // taller than the church, it hid the far side of
                    // the square, and a triangle is all the building
                    // read as from the one spot every player stands in.
                    let over = 0.62;
                    let half = ((bw.min(bd) + over * 2.0) * 0.5).max(0.5);
                    let slope = (1.30 / half).clamp(0.20, 0.46);
                    let eave = floor + 2.62;
                    let piers = Mass {
                        r: (ax0, az0, ax1, az1),
                        tr: (hx0, hz0, hx1, hz1),
                        floor,
                        foot,
                        eave,
                        roof: Roof::Hip { slope, over },
                        open: Open::Arcade,
                        wall: stone,
                        roofc: clay,
                        skin: Skin::Tile,
                        timber: false,
                        band: None,
                        stack: false,
                        salt: 0,
                    };
                    bshadow(sh, &piers);
                    // No floor is laid under it. There used to be a
                    // paved slab a hand above the ground, and now that
                    // the cells are walkable it was doing two kinds of
                    // harm: it is a step the player walks through, and
                    // being an object quad it sat on top of the hall's
                    // own shadow and lit the inside of the arcade as
                    // if the roof were not there. The square's paving
                    // runs under the hall, in the shade the hall
                    // throws, which is what an arcade is for.
                    let pc = [stone[0] * 0.86, stone[1] * 0.85, stone[2] * 0.82];
                    let cap = [stone[0] * 1.02, stone[1] * 1.0, stone[2] * 0.96];
                    let b = bld.unwrap();
                    for iz in 0..=(hz1 - hz0) {
                        for ix in 0..=(hx1 - hx0) {
                            if !crate::world::market_pier(&b, ix, iz) {
                                continue;
                            }
                            let px2 = ax0 + ix as f32 + 0.5;
                            let pz2 = az0 + iz as f32 + 0.5;
                            // Base, shaft, capital. A bare square
                            // column reads as a fence post; the two
                            // wider courses are what make it masonry
                            // carrying a roof.
                            post(t, px2, pz2, 0.27, floor - 0.1, floor + 0.22, pc);
                            post(t, px2, pz2, 0.22, floor + 0.22, eave - 0.20, pc);
                            post(t, px2, pz2, 0.28, eave - 0.20, eave, cap);
                        }
                    }
                    // Trestles under the roof. The hall is open ground
                    // now, so what says it is a market and not a
                    // bandstand is that there is something standing in
                    // the shade of it.
                    //
                    // Strung along the near corner, which is the only
                    // part of the floor the camera can see under the
                    // roof at all: the view is fixed, the eave stands
                    // a storey and a half up, and that buys about two
                    // cells in from each of the two near sides. A
                    // trestle anywhere else is fill nobody ever sees.
                    for k in 0..3i32 {
                        let f = k as f32 / 2.0;
                        let tx = (ax1 - 0.9 - f * 1.6).clamp(ax0 + 0.7, ax1 - 0.7);
                        let tz = (az1 - 2.2 + f * 1.4).clamp(az0 + 0.7, az1 - 0.7);
                        let ty = floor + 0.78;
                        let (hw2, hd2) = (0.62, 0.30);
                        // Pale boards, not the dark timber the rest of
                        // the village is framed in. Under the roof
                        // there is no sun on them at all, and a dark
                        // trestle in that shade is a trestle nobody
                        // ever sees.
                        for (lx, lz) in [(-hw2 + 0.12, 0.0f32), (hw2 - 0.12, 0.0)] {
                            post(t, tx + lx, tz + lz, 0.07, floor, ty, [0.52, 0.40, 0.27]);
                        }
                        let bd2 = jit([0.74, 0.62, 0.44], kx + k, kz, 0x9261, 0.08);
                        t.quad(
                            [
                                p(tx - hw2, ty, tz - hd2),
                                p(tx + hw2, ty, tz - hd2),
                                p(tx + hw2, ty, tz + hd2),
                                p(tx - hw2, ty, tz + hd2),
                            ],
                            shade(up, bd2, occ * 0.7),
                        );
                        t.quad(
                            [
                                p(tx - hw2, ty, tz + hd2),
                                p(tx + hw2, ty, tz + hd2),
                                p(tx + hw2, ty - 0.07, tz + hd2),
                                p(tx - hw2, ty - 0.07, tz + hd2),
                            ],
                            shade(
                                V3::new(0.0, 0.0, 1.0),
                                [bd2[0] * 0.7, bd2[1] * 0.66, bd2[2] * 0.6],
                                occ * 0.7,
                            ),
                        );
                        // A crate on one trestle in three, so the row
                        // is not three of the same thing.
                        if r01(kx + k, kz, 0x9262) < 0.55 {
                            let cr = 0.17;
                            post(
                                t,
                                tx + (r01(kx + k, kz, 0x9263) - 0.5) * 0.5,
                                tz,
                                cr,
                                ty,
                                ty + cr * 1.7,
                                jit([0.62, 0.47, 0.30], kx + k, kz, 0x9264, 0.07),
                            );
                        }
                    }
                    // Now the roof, which the arcade carries.
                    bmass(t, &piers);
                }
                BuildKind::Shrine => {
                    // A stone plinth under a small canopy on four
                    // posts. The smallest thing in the game that is
                    // still a building, so it is mostly silhouette.
                    let (cx, cz) = (mx, mz);
                    let pr = (bw.min(bd) * 0.5 - 0.55).max(0.32);
                    // Plinth, two steps.
                    for (r, y0, y1) in [
                        (pr * 1.7, floor - 0.1, floor + 0.14),
                        (pr * 1.25, floor + 0.14, floor + 0.46),
                    ] {
                        post(t, cx, cz, r, y0, y1, [0.60, 0.57, 0.51]);
                    }
                    // The thing on the plinth, small and dark, so the
                    // canopy is sheltering something.
                    post(t, cx, cz, pr * 0.42, floor + 0.46, floor + 0.92, [0.33, 0.30, 0.27]);
                    // Four posts and a canopy on them.
                    let py = floor + 1.72;
                    let pr2 = pr * 1.55;
                    for (sx, sz) in [(-1.0f32, -1.0f32), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                        post(
                            t,
                            cx + sx * pr2,
                            cz + sz * pr2,
                            0.075,
                            floor,
                            py,
                            [plank[0] * 0.8, plank[1] * 0.78, plank[2] * 0.72],
                        );
                    }
                    // A square hipped canopy whose corners stand over the
                    // posts. `cone` with four sides puts its corners on
                    // the axes, between the posts: a diamond that
                    // touched none of them. Beams tie the posts first.
                    let beam = [plank[0] * 0.7, plank[1] * 0.66, plank[2] * 0.6];
                    for (sx, sz) in [(-1.0f32, -1.0f32), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                        post(t, cx + sx * pr2, cz + sz * pr2, 0.12, py - 0.2, py, beam);
                    }
                    let ov = pr2 + 0.34;
                    let apex = p(cx, py + 0.78, cz);
                    let c = [
                        p(cx - ov, py - 0.02, cz - ov),
                        p(cx + ov, py - 0.02, cz - ov),
                        p(cx + ov, py - 0.02, cz + ov),
                        p(cx - ov, py - 0.02, cz + ov),
                    ];
                    for (i, j, nx, nz) in [(1, 2, 1.0f32, 0.0f32), (2, 3, 0.0, 1.0), (3, 0, -1.0, 0.0), (0, 1, 0.0, -1.0)] {
                        t.quad(
                            [c[i], c[j], apex, apex],
                            shade(V3::new(nx * 0.6, 0.8, nz * 0.6).norm(), clay, occ),
                        );
                    }
                    if shadow > 0.02 {
                        let g = ground(cx, cz).0;
                        footprint_box(
                            sh,
                            &cam,
                            &floor_at,
                            throw,
                            (cx - pr2 - 0.34, cz - pr2 - 0.34, cx + pr2 + 0.34, cz + pr2 + 0.34),
                            py - g,
                            shadow,
                        );
                    }
                }
                BuildKind::Boathouse => {
                    // The gable end facing the water is open, and a
                    // slipway runs out of it down the bank. Which end
                    // is open is the plan's variant, because a
                    // boathouse has to face the water it was planned
                    // beside.
                    // Which end is open is settled by where the water
                    // is, not by the plan's variant. A boathouse is
                    // defined by the end it launches from, and a plan
                    // that rolled the wrong way gave one whose mouth
                    // faced the street with its slipway running up a
                    // bank. The plan's variant only breaks a tie.
                    let wet = |fx: i32, fz: i32| -> i32 {
                        let mut n = 0;
                        for k in 1..5 {
                            let (qx, qz) = (dx + fx * k, dy + fz * k);
                            if matches!(
                                tiles[at(qx, qz)],
                                Tile::Water | Tile::DeepWater | Tile::MineralWater | Tile::Seabed
                            ) {
                                n += 1;
                            }
                        }
                        n
                    };
                    // Camera-facing ends score a point on their own: an
                    // open gable the player cannot see might as well be
                    // a wall.
                    let ends = [
                        (true, true, wet(-1, 0)),
                        (true, false, wet(1, 0) + 1),
                        (false, true, wet(0, -1)),
                        (false, false, wet(0, 1) + 1),
                    ];
                    let mut pick = ends[if var & 1 == 0 { 1 } else { 3 }];
                    for e in ends {
                        if e.2 > pick.2 {
                            pick = e;
                        }
                    }
                    let (along, far) = (pick.0, pick.1);
                    let eave = floor + 1.62;
                    let mouth = [0.07, 0.08, 0.10];
                    // The dark of the inside, cut right up into the
                    // gable: without it the open end is a painted
                    // rectangle on a shed.
                    let (qa, qb, n) = if along {
                        let x = if far { ax0 - 0.01 } else { ax1 + 0.01 };
                        (
                            (x, az0 + 0.22),
                            (x, az1 - 0.22),
                            V3::new(if far { -1.0 } else { 1.0 }, 0.0, 0.0),
                        )
                    } else {
                        let z = if far { az0 - 0.01 } else { az1 + 0.01 };
                        (
                            (ax0 + 0.22, z),
                            (ax1 - 0.22, z),
                            V3::new(0.0, 0.0, if far { -1.0 } else { 1.0 }),
                        )
                    };
                    t.quad(
                        [
                            p(qa.0, eave + 0.42, qa.1),
                            p(qb.0, eave + 0.42, qb.1),
                            p(qb.0, floor, qb.1),
                            p(qa.0, floor, qa.1),
                        ],
                        shade(n, mouth, occ * 0.3),
                    );
                    // Slipway: boards running out of the mouth and down
                    // into the water, laid on the live ground so the
                    // ramp follows the bank.
                    let dirn = (n.x, n.z);
                    let plankc = [plank[0] * 1.06, plank[1] * 1.02, plank[2] * 0.96];
                    for k in 0..6 {
                        let f0 = k as f32 * 0.5;
                        let f1 = f0 + 0.42;
                        let (sx0, sz0) = (
                            (qa.0 + qb.0) * 0.5 + dirn.0 * f0,
                            (qa.1 + qb.1) * 0.5 + dirn.1 * f0,
                        );
                        let (sx1, sz1) = (
                            (qa.0 + qb.0) * 0.5 + dirn.0 * f1,
                            (qa.1 + qb.1) * 0.5 + dirn.1 * f1,
                        );
                        let hw = 0.62;
                        let (ox, oz) = (-dirn.1 * hw, dirn.0 * hw);
                        let y0 = ground_still(sx0, sz0).0.max(floor - 0.9) + 0.06;
                        let y1 = ground_still(sx1, sz1).0.max(floor - 0.9) + 0.06;
                        let y0 = y0.min(floor);
                        let y1 = y1.min(y0);
                        let c = jit(plankc, kx * 37 + k, kz * 37, 0x9250, 0.08);
                        t.quad(
                            [
                                p(sx0 - ox, y0, sz0 - oz),
                                p(sx0 + ox, y0, sz0 + oz),
                                p(sx1 + ox, y1, sz1 + oz),
                                p(sx1 - ox, y1, sz1 - oz),
                            ],
                            shade(up, c, occ * 0.7),
                        );
                    }
                }
                BuildKind::Tavern => {
                    // A sign on a bracket by the door, out over the
                    // street. The one thing on any of these buildings
                    // that says what goes on inside it.
                    let (sx, sz) = (ax1 + 0.72, az1 - bd * 0.28);
                    let iron = [0.22, 0.21, 0.20];
                    let y = floor + 1.95;
                    // A bar is the easiest thing in a scene to
                    // under-size, so the bracket is a pixel and a half
                    // deep rather than whatever looked right in metres.
                    let br = PX_WALL * 0.75;
                    t.quad(
                        [
                            p(ax1, y + br, sz),
                            p(sx + 0.08, y + br, sz),
                            p(sx + 0.08, y - br, sz),
                            p(ax1, y - br, sz),
                        ],
                        shade(V3::new(0.0, 0.0, 1.0), iron, occ * 0.5),
                    );
                    let bw2 = 0.36;
                    let bc = jit([0.46, 0.30, 0.16], kx, kz, 0x9260, 0.08);
                    t.quad(
                        [
                            p(sx - bw2, y - 0.08, sz),
                            p(sx + bw2, y - 0.08, sz),
                            p(sx + bw2, y - 0.66, sz),
                            p(sx - bw2, y - 0.66, sz),
                        ],
                        shade(V3::new(0.0, 0.0, 1.0), bc, occ * 0.5),
                    );
                    t.quad(
                        [
                            p(sx - bw2 * 0.5, y - 0.22, sz + 0.012),
                            p(sx + bw2 * 0.5, y - 0.22, sz + 0.012),
                            p(sx + bw2 * 0.5, y - 0.50, sz + 0.012),
                            p(sx - bw2 * 0.5, y - 0.50, sz + 0.012),
                        ],
                        shade(
                            V3::new(0.0, 0.0, 1.0),
                            if night > 0.25 {
                                [0.86, 0.66, 0.34]
                            } else {
                                [0.74, 0.62, 0.36]
                            },
                            occ * 0.4,
                        ),
                    );
                }
                BuildKind::Warehouse => {
                    // Roof vents along the ridge and a pair of boarded
                    // cart doors in the gable the camera can see.
                    //
                    // The plan's own door can fall on either of the two
                    // faces that point away, and a warehouse whose one
                    // distinguishing feature is on the far side is a
                    // long cottage. These are shut, so they promise
                    // nothing the collision map will not honour.
                    //
                    // Both read the shed's own mass rather than the
                    // constants the kind fed it. The pitch and the
                    // eave are rolled per building now, so a vent
                    // standing at a height worked out here would miss
                    // the ridge by however far the roll moved it.
                    let shed = masses[0].expect("the shed is the mass");
                    let (along, rise) = shed.roof.ridge(bw, bd);
                    let eave = shed.eave;
                    let ridge = eave + rise;
                    for k in 0..3 {
                        let f = (k as f32 + 1.0) / 4.0;
                        let (vx, vz) = if along {
                            (ax0 + f * bw, mz)
                        } else {
                            (mx, az0 + f * bd)
                        };
                        post(t, vx, vz, 0.19, ridge - 0.10, ridge + 0.34, lead);
                        cone(t, vx, vz, ridge + 0.34, ridge + 0.62, 0.30, 4, lead);
                    }
                    // The gable end, on whichever of the two visible
                    // faces the ridge runs into.
                    let (ga, gb, gn) = if along {
                        (
                            (ax1 + 0.012, az0 + bd * 0.5 - 0.95),
                            (ax1 + 0.012, az0 + bd * 0.5 + 0.95),
                            V3::new(1.0, 0.0, 0.0),
                        )
                    } else {
                        (
                            (ax0 + bw * 0.5 - 0.95, az1 + 0.012),
                            (ax0 + bw * 0.5 + 0.95, az1 + 0.012),
                            V3::new(0.0, 0.0, 1.0),
                        )
                    };
                    let dim = if along { 0.88 } else { 0.64 };
                    // The head goes up into the gable, but only as far
                    // as the gable goes. Over a shallow roof or a hip
                    // there is barely any gable there and a head set
                    // by a constant came out through the shingles.
                    let gabled = matches!(shed.roof, Roof::Pitch { .. });
                    let dtop = eave + if gabled { (rise * 0.5).min(0.30) } else { 0.0 };
                    // Two leaves with a joint down the middle and a
                    // header over them.
                    for (f0, f1) in [(0.0f32, 0.485f32), (0.515f32, 1.0f32)] {
                        for b in 0..5 {
                            let (b0, b1) = (b as f32 / 5.0, (b + 1) as f32 / 5.0);
                            let lerp = |f: f32, g: f32| {
                                (ga.0 + (gb.0 - ga.0) * f, ga.1 + (gb.1 - ga.1) * f, g)
                            };
                            let (xa, za, _) = lerp(f0 + (f1 - f0) * b0, 0.0);
                            // No gap between boards. One sized as a
                            // fraction of the gable came out at a
                            // fifteenth of a pixel, which is a line of
                            // stray dots rather than a joint; the
                            // per-board jitter does the work instead.
                            let (xb, zb, _) = lerp(f0 + (f1 - f0) * b1, 0.0);
                            let c = jit(
                                [0.31 * dim, 0.22 * dim, 0.15 * dim],
                                kx * 41 + b,
                                kz * 41 + f0 as i32,
                                0x9270,
                                0.14,
                            );
                            t.quad(
                                [
                                    p(xa, dtop, za),
                                    p(xb, dtop, zb),
                                    p(xb, floor, zb),
                                    p(xa, floor, za),
                                ],
                                shade(gn, c, occ * 0.7),
                            );
                        }
                    }
                    let hd = PX_WALL * 1.3;
                    for (y0, y1) in [(dtop, dtop + hd), (floor, floor + hd * 0.8)] {
                        t.quad(
                            [
                                p(ga.0 + gn.x * 0.03, y1, ga.1 + gn.z * 0.03),
                                p(gb.0 + gn.x * 0.03, y1, gb.1 + gn.z * 0.03),
                                p(gb.0 + gn.x * 0.03, y0, gb.1 + gn.z * 0.03),
                                p(ga.0 + gn.x * 0.03, y0, ga.1 + gn.z * 0.03),
                            ],
                            shade(
                                V3::new(gn.x, 1.0, gn.z).norm(),
                                [0.42 * dim, 0.36 * dim, 0.28 * dim],
                                occ * 0.5,
                            ),
                        );
                    }
                }
                BuildKind::Roman => {
                    // The bath in the court. The water itself is a tile
                    // the ground pass already draws, so what is built
                    // here is the kerb round it: without one the pool
                    // is a blue patch of ground.
                    let b = bld.unwrap();
                    let (w, h) = (b.w(), b.h());
                    let (bx0, by0, bx1, by1) = (1, 2, 2, h - 2);
                    let _ = w;
                    let (rx0, rz0) = (ax0 + bx0 as f32, az0 + by0 as f32);
                    let (rx1, rz1) = (ax0 + (bx1 + 1) as f32, az0 + (by1 + 1) as f32);
                    let kerb = [0.72, 0.70, 0.65];
                    for (qx0, qz0, qx1, qz1, n) in [
                        (rx0, rz0, rx1, rz0, V3::new(0.0, 0.0, -1.0)),
                        (rx0, rz1, rx1, rz1, V3::new(0.0, 0.0, 1.0)),
                        (rx0, rz0, rx0, rz1, V3::new(-1.0, 0.0, 0.0)),
                        (rx1, rz0, rx1, rz1, V3::new(1.0, 0.0, 0.0)),
                    ] {
                        let (ox, oz) = (n.x * 0.11, n.z * 0.11);
                        let ky = floor + 0.30;
                        t.quad(
                            [
                                p(qx0 - ox, ky, qz0 - oz),
                                p(qx1 - ox, ky, qz1 - oz),
                                p(qx1 + ox, ky, qz1 + oz),
                                p(qx0 + ox, ky, qz0 + oz),
                            ],
                            shade(up, kerb, occ * 0.7),
                        );
                        t.quad(
                            [
                                p(qx0 + ox, ky, qz0 + oz),
                                p(qx1 + ox, ky, qz1 + oz),
                                p(qx1 + ox, floor - 0.05, qz1 + oz),
                                p(qx0 + ox, floor - 0.05, qz0 + oz),
                            ],
                            shade(n, [kerb[0] * 0.8, kerb[1] * 0.79, kerb[2] * 0.76], occ * 0.6),
                        );
                    }
                }
                BuildKind::RodShop | BuildKind::FishingSchool => {
                    // Both are the fishing trade, so both get the same
                    // two things: a rod, and a sign that says which of
                    // the two it is. The rod is the whole point. The
                    // user asked for "a big fishing rod on top", and a
                    // rod is a line: at its real thickness it is a
                    // quarter of a pixel and crawls, so every member
                    // here is sized off `PX` rather than off metres.
                    let school = kind == BuildKind::FishingSchool;
                    // Pale cane, not the brown a rod really is: it has
                    // to tell against the sky behind it and against its
                    // own blue roof under it, and brown did neither.
                    let cane = jit([0.74, 0.58, 0.31], kx, kz, 0x9270, 0.05);
                    let iron = [0.22, 0.21, 0.20];
                    // A tapering bar between two points, as two blades
                    // at right angles: one facing south, one facing
                    // east, which are the two faces the camera has. A
                    // round limb would be nicer and is not reachable
                    // from here, and at one pixel across there is
                    // nothing between them to see.
                    let bar = |t: &mut Mesh,
                               a: (f32, f32, f32),
                               b: (f32, f32, f32),
                               ra: f32,
                               rb: f32,
                               col: [f32; 3]| {
                        for (nx, nz) in [(0.0f32, 1.0f32), (1.0f32, 0.0f32)] {
                            // Across the blade, in plan: perpendicular
                            // to its own normal.
                            let (ox, oz) = (nz, nx);
                            t.quad(
                                [
                                    p(a.0 - ox * ra, a.1, a.2 - oz * ra),
                                    p(a.0 + ox * ra, a.1, a.2 + oz * ra),
                                    p(b.0 + ox * rb, b.1, b.2 + oz * rb),
                                    p(b.0 - ox * rb, b.1, b.2 - oz * rb),
                                ],
                                shade(V3::new(nx, 0.0, nz), col, occ * 0.5),
                            );
                        }
                    };
                    // A float on the end of a line: red over white, and
                    // the one saturated thing on the building after the
                    // roof. Two stacked bars rather than a sphere,
                    // which at four pixels tall is the same picture.
                    let float = |t: &mut Mesh, cx: f32, cy: f32, cz: f32| {
                        bar(t, (cx, cy + 0.34, cz), (cx, cy, cz), 0.07, 0.21, [0.84, 0.18, 0.14]);
                        bar(t, (cx, cy, cz), (cx, cy - 0.32, cz), 0.21, 0.06, [0.93, 0.91, 0.86]);
                    };
                    if school {
                        // The rod stands on the ridge and rakes north
                        // and east, which is the direction that buys
                        // the most screen: at this camera, travel north
                        // and travel up both climb the frame, so a rod
                        // leaning that way reads as long where one
                        // leaning towards the viewer reads as a mast.
                        // Everything above the ridge is sky whichever
                        // way it leans, the ridge being the high point.
                        let along = bw >= bd;
                        let half = (if along { bd } else { bw }) * 0.5 + 0.30;
                        let ridge = floor + 1.90 + half * 0.74;
                        // A saddle on the ridge, so the rod is mounted
                        // and not growing out of the tiles.
                        post(t, mx, mz, 0.19, ridge - 0.12, ridge + 0.26, iron);
                        let butt = (mx, ridge + 0.18, mz);
                        let tip = (mx + 0.32, ridge + 4.45, mz - 1.55);
                        // Grip, then the blank, split at a third where
                        // a rod's taper actually changes. Both are
                        // well over a pixel for most of their length:
                        // a rod at its true thickness is a quarter of
                        // one, and that crawls rather than reads.
                        let lerp = |f: f32| {
                            (
                                butt.0 + (tip.0 - butt.0) * f,
                                butt.1 + (tip.1 - butt.1) * f,
                                butt.2 + (tip.2 - butt.2) * f,
                            )
                        };
                        let kne = lerp(0.26);
                        bar(t, butt, kne, 0.175, 0.135, [0.28, 0.20, 0.13]);
                        bar(t, kne, tip, 0.135, 0.075, cane);
                        // Line guides. Three bumps down the blank, each
                        // two pixels across, which is what stops the
                        // taper reading as a flagpole.
                        for k in 0..3 {
                            let g = lerp(0.40 + 0.20 * k as f32);
                            bar(
                                t,
                                (g.0 - 0.13, g.1 - 0.05, g.2 + 0.05),
                                (g.0 + 0.13, g.1 + 0.05, g.2 - 0.05),
                                0.105,
                                0.105,
                                [0.30, 0.28, 0.26],
                            );
                        }
                        // The reel: a short fat drum across the rod
                        // just above the grip, and the one part of a
                        // rod anybody recognises from a distance.
                        let r = lerp(0.18);
                        bar(
                            t,
                            (r.0 - 0.30, r.1 - 0.06, r.2 + 0.14),
                            (r.0 + 0.30, r.1 + 0.06, r.2 - 0.14),
                            0.185,
                            0.185,
                            [0.52, 0.50, 0.46],
                        );
                        // Line off the tip, hanging to a float that
                        // swings a little. The line is exactly one
                        // pixel wide, which is its floor.
                        let sw = (wave * 0.6 + r01(kx, kz, 0x9271) * TAU).sin() * 0.22;
                        let fy = tip.1 - 2.60;
                        bar(
                            t,
                            tip,
                            (tip.0 + sw, fy + 0.36, tip.2 + sw * 0.6),
                            PX,
                            PX,
                            [0.90, 0.88, 0.82],
                        );
                        float(t, tip.0 + sw, fy, tip.2 + sw * 0.6);
                    } else {
                        // The shop's rod is a trade sign, not a
                        // flagpole: it reaches out over the street on a
                        // bracket with a fish hanging off it.
                        //
                        // Mounted above the eave rather than on the
                        // wall under it. On the wall it was a brown
                        // line on a brown shaded face and disappeared;
                        // the jettied storey's roof overhangs half a
                        // cell past the wall, so anything lower than
                        // this is under it as well as against it.
                        let ey = floor + 2.72;
                        let zz = az1 - bd * 0.30;
                        let root = (ax1 + 0.58, ey, zz);
                        // Raked well up rather than held out level. At
                        // this camera a world unit east is seven pixels
                        // across and four down, and a unit of height is
                        // nearly nine up: a rod carried level reads as
                        // a six-pixel kink in the eave line, and only
                        // the height buys it any length on screen.
                        let tipx = (ax1 + 2.10, ey + 2.75, zz - 0.85);
                        // The bracket back to the gable, under the rod.
                        bar(t, (ax1 + 0.10, ey - 0.46, zz), root, 0.075, 0.075, iron);
                        bar(t, (ax1 + 0.10, ey - 0.46, zz), (ax1 + 0.10, ey + 0.30, zz), 0.075, 0.075, iron);
                        bar(t, root, tipx, 0.145, 0.075, cane);
                        bar(
                            t,
                            (root.0 - 0.10, root.1 + 0.16, root.2 + 0.12),
                            (root.0 + 0.30, root.1 + 0.28, root.2 - 0.12),
                            0.155,
                            0.155,
                            [0.52, 0.50, 0.46],
                        );
                        // Line off the tip, and a gilded fish on the
                        // end of it: the shop sign proper, and the one
                        // thing here that says what the rod is for.
                        let sw = (wave * 0.5 + r01(kx, kz, 0x9272) * TAU).sin() * 0.12;
                        let fy = tipx.1 - 1.42;
                        bar(
                            t,
                            tipx,
                            (tipx.0 + sw, fy + 0.28, tipx.2),
                            PX,
                            PX,
                            [0.90, 0.88, 0.82],
                        );
                        let gold = [0.86, 0.70, 0.24];
                        bar(
                            t,
                            (tipx.0 + sw - 0.62, fy - 0.08, tipx.2),
                            (tipx.0 + sw + 0.26, fy, tipx.2),
                            0.08,
                            0.30,
                            gold,
                        );
                        bar(
                            t,
                            (tipx.0 + sw + 0.26, fy, tipx.2),
                            (tipx.0 + sw + 0.64, fy + 0.04, tipx.2),
                            0.30,
                            0.10,
                            [gold[0] * 0.80, gold[1] * 0.78, gold[2] * 0.72],
                        );
                        // And a rack of rods stood against the wall
                        // beside the door, which is what tells the shop
                        // front from any other shop front.
                        let dcol = bld
                            .map(|b| ax0 + (b.door.0 - b.x0) as f32 + 0.5)
                            .unwrap_or(mx);
                        for k in 0..3 {
                            let rx = (dcol + 0.9 + 0.22 * k as f32).min(ax1 - 0.2);
                            bar(
                                t,
                                (rx, floor, az1 + 0.34),
                                (rx - 0.22, floor + 1.42, az1 + 0.04),
                                0.10,
                                PX,
                                jit(cane, kx * 11 + k, kz, 0x9273, 0.08),
                            );
                        }
                    }
                    // The sign on its bracket, over the street by the
                    // door: a blue board for the trade, with a pale
                    // panel on it that lights up after dark.
                    let (sx, sz) = (ax1 + 0.70, az1 - bd * 0.70);
                    let sy = floor + 1.28;
                    let br = PX_WALL * 0.75;
                    t.quad(
                        [
                            p(ax1, sy + br, sz),
                            p(sx + 0.08, sy + br, sz),
                            p(sx + 0.08, sy - br, sz),
                            p(ax1, sy - br, sz),
                        ],
                        shade(V3::new(0.0, 0.0, 1.0), iron, occ * 0.5),
                    );
                    let bw2 = 0.34;
                    t.quad(
                        [
                            p(sx - bw2, sy - 0.08, sz),
                            p(sx + bw2, sy - 0.08, sz),
                            p(sx + bw2, sy - 0.70, sz),
                            p(sx - bw2, sy - 0.70, sz),
                        ],
                        shade(V3::new(0.0, 0.0, 1.0), [0.14, 0.30, 0.56], occ * 0.5),
                    );
                    t.quad(
                        [
                            p(sx - bw2 * 0.52, sy - 0.24, sz + 0.012),
                            p(sx + bw2 * 0.52, sy - 0.24, sz + 0.012),
                            p(sx + bw2 * 0.52, sy - 0.54, sz + 0.012),
                            p(sx - bw2 * 0.52, sy - 0.54, sz + 0.012),
                        ],
                        shade(
                            V3::new(0.0, 0.0, 1.0),
                            if night > 0.25 {
                                [0.88, 0.82, 0.52]
                            } else {
                                [0.80, 0.78, 0.62]
                            },
                            occ * 0.4,
                        ),
                    );
                }
                _ => {}
            }
            return;
        }

        // ---- the two perimeter walls that are not coursed stone ----
        //
        // A hamlet's palisade is carpentry, not masonry, and a castle
        // turret is one model over a block of cells rather than one
        // per cell, so neither goes through the coursed builder.
        //
        // Both are keyed on their position along the run and on world
        // position, never on anything per-frame: the scene fingerprint
        // caches whole frames, and a wall that rolled differently each
        // time would shimmer and thrash the cache at once.
        //
        // A square post, with the two faces the camera sees split into
        // strips so a log shows grain rather than one flat colour.
        let log = |t: &mut Mesh,
                   cx: f32,
                   cz: f32,
                   r: f32,
                   y0: f32,
                   y1: f32,
                   tip: f32,
                   col: [f32; 3],
                   key: i32,
                   occ: f32| {
            for (si, (nx, nz)) in [(1.0f32, 0.0f32), (0.0, 1.0)].into_iter().enumerate() {
                let n = V3::new(nx, 0.0, nz);
                // Two strips to the face. Each is about three rendered
                // pixels across, which is the floor a stripe has to
                // clear to stay a stripe instead of a crawl of dots.
                for k in 0..2 {
                    let (a, b) = (-r + r * k as f32, -r + r * (k + 1) as f32);
                    let c = jit(col, key * 7 + k, si as i32, 0x5A13, 0.13);
                    let (px0, pz0, px1, pz1) = if nx > 0.0 {
                        (cx + r, cz + a, cx + r, cz + b)
                    } else {
                        (cx + a, cz + r, cx + b, cz + r)
                    };
                    t.quad(
                        [
                            p(px0, y1, pz0),
                            p(px1, y1, pz1),
                            p(px1, y0, pz1),
                            p(px0, y0, pz0),
                        ],
                        shade(n, c, occ * 0.6),
                    );
                }
            }
            // Pointed top. A flat-sawn palisade reads as a row of
            // fence posts; the point is most of what says "driven".
            let hi = [col[0] * 1.22, col[1] * 1.20, col[2] * 1.16];
            if tip > 0.01 {
                for (nx, nz) in [(1.0f32, 0.0f32), (0.0, 1.0)] {
                    let n = V3::new(nx * 0.7, 0.6, nz * 0.7).norm();
                    let (ax2, az2, bx, bz) = if nx > 0.0 {
                        (cx + r, cz - r, cx + r, cz + r)
                    } else {
                        (cx - r, cz + r, cx + r, cz + r)
                    };
                    t.quad(
                        [
                            p(cx, y1 + tip, cz),
                            p(ax2, y1, az2),
                            p(bx, y1, bz),
                            p(cx, y1 + tip, cz),
                        ],
                        shade(n, hi, occ * 0.5),
                    );
                }
            } else {
                t.quad(
                    [
                        p(cx - r, y1, cz - r),
                        p(cx + r, y1, cz - r),
                        p(cx + r, y1, cz + r),
                        p(cx - r, y1, cz + r),
                    ],
                    shade(up, hi, occ * 0.4),
                );
            }
        };
        let palisade = |t: &mut Mesh,
                        sh: &mut Mesh,
                        rc: &crate::world::WallCell,
                        x0: f32,
                        z0: f32,
                        gy: f32,
                        occ: f32,
                        shadow: f32| {
            let fat = rc.part != WallPart::Panel;
            if shadow > 0.02 {
                footprint_box(
                    sh,
                    &cam,
                    &floor_at,
                    throw,
                    (x0 + 0.16, z0 + 0.16, x0 + 0.84, z0 + 0.84),
                    rc.height(),
                    shadow,
                );
            }
            let bark = [0.42, 0.32, 0.21];
            // Two heavy uprights where the run wants a pier, three
            // lighter ones between: the change of rhythm is what reads
            // as structure in a fence that has no coursing to show it.
            let n = if fat { 2 } else { 3 };
            for k in 0..n {
                // Indexed off the run and not off the tile, so two
                // tiles of palisade never stack two logs in one place
                // nor leave a gap at the join.
                let g = rc.along * n + k;
                let f = (k as f32 + 0.5) / n as f32;
                let (cx, cz) = if rc.along_x {
                    (x0 + f, z0 + 0.5)
                } else {
                    (x0 + 0.5, z0 + f)
                };
                let r = if fat { 0.20 } else { 0.155 };
                let h = if fat {
                    1.74 + 0.12 * hf(g, 3, 0x5A11)
                } else {
                    1.18 + 0.30 * hf(g, 1, 0x5A11)
                };
                log(
                    t,
                    cx,
                    cz,
                    r,
                    gy - 0.08,
                    gy + h,
                    0.16 + 0.10 * hf(g, 2, 0x5A14),
                    bark,
                    g,
                    occ,
                );
            }
            // Two rails pegged across the uprights. Without them the
            // logs are a comb; with them it is a built thing.
            let rail = jit([0.34, 0.26, 0.18], rc.along, 0, 0x5A15, 0.10);
            for (ry, rh) in [(gy + 0.52, 0.11), (gy + 1.02, 0.11)] {
                let (nx, nz) = if rc.along_x { (0.0, 1.0) } else { (1.0, 0.0) };
                let n = V3::new(nx, 0.0, nz);
                // Pegged on the face the attacker is on. These used to
                // be nailed to whichever side pointed at the camera,
                // which put them inside the fence on half the runs,
                // and now that the fighting platform is hung there as
                // well they came up through its deck.
                let o = 0.175
                    * if rc.along_x {
                        rc.out.1 as f32
                    } else {
                        rc.out.0 as f32
                    };
                let (qx0, qz0, qx1, qz1) = if rc.along_x {
                    (x0, z0 + 0.5 + o, x0 + 1.0, z0 + 0.5 + o)
                } else {
                    (x0 + 0.5 + o, z0, x0 + 0.5 + o, z0 + 1.0)
                };
                t.quad(
                    [
                        p(qx0, ry + rh, qz0),
                        p(qx1, ry + rh, qz1),
                        p(qx1, ry, qz1),
                        p(qx0, ry, qz0),
                    ],
                    shade(n, rail, occ * 0.65),
                );
            }
            // ---- the fighting platform -----------------------------
            //
            // A palisade's wall-walk is carpentry too: a plank deck
            // hung on the inside of the stakes, with a handrail along
            // its open edge. The stakes themselves are the outer
            // parapet, which is why the deck sits below their tops.
            //
            // Like the masonry walk, every member spans the cell's
            // whole length along the run and butts into its
            // neighbour's, so the platform is one route and not a line
            // of separate landings. Across the run it is measured from
            // the stakes' own centreline, never from anything that
            // changes at a pier.
            let os = if rc.along_x { rc.out.1 } else { rc.out.0 } as f32;
            let into = -os;
            // Set clear of the stakes' inner face rather than tucked
            // behind it. A deck lying this close to edge-on covers
            // about twenty-one final pixels per world unit across the
            // run, so the half of it the stakes stood in front of was
            // the half that would have read, and what reached the
            // screen was a dotted line of board ends. Hung on brackets
            // it oversails the cell behind by a fifth, which is how
            // one of these was built anyway.
            let (dv0, dv1) = (0.5 + into * 0.17, 0.5 + into * 0.70);
            let deck = gy + 0.92;
            let plank = [0.64, 0.54, 0.39];
            let vq = |t: &mut Mesh, a: f32, b: f32, y0: f32, y1: f32, v: f32, c: [f32; 3]| {
                let (nx, nz) = if rc.along_x { (0.0, 1.0) } else { (1.0, 0.0) };
                let (qx0, qz0, qx1, qz1) = if rc.along_x {
                    (x0 + a, z0 + v, x0 + b, z0 + v)
                } else {
                    (x0 + v, z0 + a, x0 + v, z0 + b)
                };
                t.quad(
                    [
                        p(qx0, y1, qz0),
                        p(qx1, y1, qz1),
                        p(qx1, y0, qz1),
                        p(qx0, y0, qz0),
                    ],
                    shade(V3::new(nx, 0.0, nz), c, occ * 0.65),
                );
            };
            // Decking, two boards wide, running along the walk. Keyed
            // off the run so two cells never lay the same board twice
            // nor leave a gap where they meet.
            for j in 0..2 {
                let a = dv0 + (dv1 - dv0) * j as f32 / 2.0;
                let b = dv0 + (dv1 - dv0) * (j + 1) as f32 / 2.0;
                let c = jit(plank, rc.along * 5 + j, rc.along_x as i32, 0x5A16, 0.11);
                let (qx0, qz0, qx1, qz1) = if rc.along_x {
                    (x0, z0 + a.min(b), x0 + 1.0, z0 + a.max(b))
                } else {
                    (x0 + a.min(b), z0, x0 + a.max(b), z0 + 1.0)
                };
                t.quad(
                    [
                        p(qx0, deck, qz0),
                        p(qx1, deck, qz0),
                        p(qx1, deck, qz1),
                        p(qx0, deck, qz1),
                    ],
                    shade(up, [c[0] * 1.18, c[1] * 1.16, c[2] * 1.12], occ * 0.5),
                );
            }
            // The deck's own thickness, which is what stops it reading
            // as a painted stripe down the inside of the fence.
            vq(
                &mut *t,
                0.0,
                1.0,
                deck - 0.10,
                deck,
                dv1,
                [plank[0] * 0.40, plank[1] * 0.40, plank[2] * 0.44],
            );
            // Handrail: two bars the length of the cell, and posts on
            // the run's own index so a post never lands on a joint.
            //
            // Sawn and weathered rather than barked, which is the one
            // thing that stops the rail reading as another row of
            // stakes: at this size a member is told apart from its
            // neighbour by value long before it is told apart by
            // shape.
            let hand = jit([0.56, 0.47, 0.35], rc.along, 1, 0x5A18, 0.08);
            for (ry, rh) in [(deck + 0.22, 0.14), (deck + 0.50, 0.15)] {
                vq(&mut *t, 0.0, 1.0, ry, ry + rh, dv1 + into * 0.02, hand);
            }
            for k in 0..2 {
                let g = rc.along * 2 + k;
                let a = 0.22 + 0.5 * k as f32;
                let c = jit([0.44, 0.36, 0.26], g, 1, 0x5A17, 0.10);
                vq(&mut *t, a, a + 0.18, deck, deck + 0.65, dv1 + into * 0.05, c);
            }
        };

        // A watchtower, raised once over the block of cells the
        // generator reserved for it. Standing well above the curtain is
        // the whole job: it is the thing that breaks the skyline of a
        // town that would otherwise be a line of wall and some roofs.
        let turret = |t: &mut Mesh,
                      sh: &mut Mesh,
                      rc: &crate::world::WallCell,
                      wx: i32,
                      wy: i32,
                      x0: f32,
                      z0: f32,
                      (tw, tz): (i32, i32),
                      occ: f32,
                      shadow: f32| {
            let (fw, fz) = (tw as f32, tz as f32);
            // One level for the whole tower, read at the highest corner
            // the way a building's floor is. Following the slope corner
            // by corner would lean it.
            let mut gy = f32::MIN;
            for (sx, sz) in [
                (x0 + 0.5, z0 + 0.5),
                (x0 + fw - 0.5, z0 + 0.5),
                (x0 + 0.5, z0 + fz - 0.5),
                (x0 + fw - 0.5, z0 + fz - 0.5),
            ] {
                gy = gy.max(floor_at(sx, sz));
            }
            // Oversailing the curtain is what makes a turret a turret
            // and not a thicker piece of wall. Geometry only: the cells
            // under it are wall either way, so nothing the player can
            // walk on has moved.
            let o = 0.13;
            let (bx0, bz0, bx1, bz1) = (x0 - o, z0 - o, x0 + fw + o, z0 + fz + o);
            let h = rc.height();
            let top = gy + h;
            if shadow > 0.02 {
                footprint_box(
                    sh,
                    &cam,
                    &floor_at,
                    throw,
                    (bx0, bz0, bx1, bz1),
                    h,
                    shadow,
                );
            }
            let gran = jit([0.48, 0.47, 0.47], wx, wy, 0x5B01, 0.05);
            let dark = [gran[0] * 0.78, gran[1] * 0.78, gran[2] * 0.80];
            // Splayed plinth, then the shaft, then a corbelled head.
            // Three stages is the minimum that reads as a tower rather
            // than as a post; two of them are a couple of quads each.
            let plinth = gy + 0.42;
            let corbel = top - 0.30;
            // The two faces the camera sees, each coursed. `u` runs
            // along the face.
            for fe in [true, false] {
                let n = if fe {
                    V3::new(1.0, 0.0, 0.0)
                } else {
                    V3::new(0.0, 0.0, 1.0)
                };
                let dim = if fe { 0.88f32 } else { 0.64 };
                let span = if fe { bz1 - bz0 } else { bx1 - bx0 };
                let q = |a: f32, b: f32, y0: f32, y1: f32, out: f32| {
                    if fe {
                        let xx = bx1 + out;
                        [
                            p(xx, y1, bz0 + a * span),
                            p(xx, y1, bz0 + b * span),
                            p(xx, y0, bz0 + b * span),
                            p(xx, y0, bz0 + a * span),
                        ]
                    } else {
                        let zz = bz1 + out;
                        [
                            p(bx0 + a * span, y1, zz),
                            p(bx0 + b * span, y1, zz),
                            p(bx0 + b * span, y0, zz),
                            p(bx0 + a * span, y0, zz),
                        ]
                    }
                };
                // Plinth: one wider block, so the foot is not a line.
                t.quad(
                    q(0.0, 1.0, gy - 0.12, plinth, 0.07),
                    shade(n, [dark[0] * dim, dark[1] * dim, dark[2] * dim], occ * 0.6),
                );
                t.quad(
                    q(0.0, 1.0, plinth, plinth, 0.07),
                    shade(up, [gran[0] * 1.14, gran[1] * 1.13, gran[2] * 1.10], occ * 0.5),
                );
                // Backing, so a missing stone shows mortar and not sky.
                t.quad_behind(
                    q(0.0, 1.0, plinth, corbel, 0.0),
                    shade(n, [dark[0] * 0.5, dark[1] * 0.5, dark[2] * 0.55], occ * 0.5),
                );
                let nc = (((corbel - plinth) / 0.34) as i32).clamp(3, 8);
                let ns = ((span / 0.62) as i32).clamp(2, 6);
                for r in 0..nc {
                    let y0 = plinth + (corbel - plinth) * r as f32 / nc as f32;
                    let y1 = plinth + (corbel - plinth) * (r + 1) as f32 / nc as f32;
                    // Half-course offset on alternate rows, so the
                    // joints stagger and no vertical line runs the
                    // height of the tower.
                    let off = 0.5 / ns as f32 * (r % 2) as f32;
                    for k in -1..=ns {
                        let a = (k as f32 / ns as f32 + off).clamp(0.0, 1.0);
                        let b = ((k + 1) as f32 / ns as f32 + off).clamp(0.0, 1.0);
                        if b - a < 0.04 {
                            continue;
                        }
                        let key = (wx * 31 + k + fe as i32 * 97, wy * 31 + r);
                        let c = jit(gran, key.0, key.1, 0x5B02, 0.10);
                        let m = 0.014;
                        t.quad(
                            q(a + m, b - m, y0 + m, y1 - m, 0.004),
                            shade(n, [c[0] * dim, c[1] * dim, c[2] * dim], occ * 0.6),
                        );
                    }
                }
                // Corbel table under the parapet: the parapet has to
                // spring from something, or the merlons are balanced on
                // a box.
                t.quad(
                    q(0.0, 1.0, corbel, top, 0.10),
                    shade(n, [gran[0] * dim, gran[1] * dim, gran[2] * dim], occ * 0.55),
                );
                t.quad(
                    q(0.0, 1.0, corbel, corbel, 0.10),
                    shade(n, [dark[0] * dim * 0.7, dark[1] * dim * 0.7, dark[2] * dim * 0.74], occ * 0.5),
                );
                // A pair of slits, tall and narrow and never under a
                // rendered pixel wide.
                let sw = (PX_WALL * 1.2 / span).max(0.03);
                for k in 0..2 {
                    let cu = 0.34 + 0.32 * k as f32;
                    t.quad(
                        q(cu - sw, cu + sw, plinth + 0.34, corbel - 0.44, 0.012),
                        shade(n, [0.08, 0.09, 0.11], occ * 0.3),
                    );
                }
                // A doorway where the curtain's wall-walk arrives, at
                // the walk's own level.
                //
                // Without it the walk runs up to a blank face and
                // stops, which is the one thing a route from tower to
                // tower must not do; with it the tower is plainly what
                // the walk is going to. Only on a face a run of wall
                // actually reaches: a corner turret has two faces with
                // nothing but open country behind them, and a door
                // onto that is a door into the air.
                let reach = if fe {
                    (0..tz).any(|k| matches!(tiles[at(dx + tw, dy + k)], Tile::Wall))
                } else {
                    (0..tw).any(|k| matches!(tiles[at(dx + k, dy + tz)], Tile::Wall))
                };
                if reach {
                    let walk = gy + rc.tier.curtain() + 0.13;
                    // Wide and tall enough to read: the opening comes
                    // to about six rendered pixels across and six up,
                    // with jambs that clear a pixel in their own
                    // right.
                    let dw = (PX_WALL * 3.0 / span).min(0.34);
                    let jw = PX_WALL * 1.2 / span;
                    let cu = 0.5;
                    let hi = [gran[0] * 1.62, gran[1] * 1.58, gran[2] * 1.50];
                    // Dressed jambs and a lintel, standing proud, with
                    // the opening recessed behind them.
                    //
                    // A plain dark hole was the obvious thing and it
                    // disappeared: these two faces of a turret come out
                    // near black at this sun, so a shadow cut into one
                    // of them is a shadow on a shadow. What reads is
                    // the pale stone around the hole.
                    for (a, b) in [(cu - dw - jw, cu - dw), (cu + dw, cu + dw + jw)] {
                        t.quad(
                            q(a, b, walk - 0.05, walk + 0.86, 0.05),
                            shade(n, [hi[0] * dim, hi[1] * dim, hi[2] * dim], occ * 0.5),
                        );
                    }
                    t.quad(
                        q(
                            cu - dw - jw,
                            cu + dw + jw,
                            walk + 0.86,
                            walk + 1.00,
                            0.05,
                        ),
                        shade(n, [hi[0] * dim, hi[1] * dim, hi[2] * dim], occ * 0.45),
                    );
                    t.quad(
                        q(cu - dw, cu + dw, walk, walk + 0.86, 0.014),
                        shade(n, [0.09, 0.10, 0.12], occ * 0.3),
                    );
                }
            }
            // The wall-walk inside the parapet, which is the surface the
            // merlons stand on.
            let wy2 = top;
            t.quad(
                [
                    p(bx0 + 0.10, wy2, bz0 + 0.10),
                    p(bx1 - 0.10, wy2, bz0 + 0.10),
                    p(bx1 - 0.10, wy2, bz1 - 0.10),
                    p(bx0 + 0.10, wy2, bz1 - 0.10),
                ],
                shade(up, [gran[0] * 0.92, gran[1] * 0.92, gran[2] * 0.94], occ * 0.6),
            );
            // Merlons, on all four runs of the parapet.
            //
            // The previous version built the two runs on the camera's
            // side of the deck and dropped the other two as hidden
            // behind the tower's own mass. They are not: a parapet
            // stands *above* the deck, so what the far two show the
            // camera is their inner face, over the flagging. Leaving
            // them out is what made a turret read as fenced on the two
            // sides facing the player and open to the country on the
            // two facing out of the town, and it put the tower's
            // crenellation on the opposite edge of the walk from the
            // curtain's, which runs its merlons down the outward edge.
            //
            // So the cull is per face and not per run, which is what
            // `bar` does on the curtain: of a box standing on the
            // deck, the camera sees the +x and the +z side whichever
            // of the member's own faces those happen to be. For a near
            // merlon that is its outward face and its end at the
            // embrasure; for a far one its inward face and its end.
            let mh = 0.46;
            let d = 0.17;
            for along_x in [true, false] {
                let span = if along_x { bx1 - bx0 } else { bz1 - bz0 };
                let n = ((span / 0.52) as i32).clamp(3, 7);
                for far in [true, false] {
                    for k in 0..n {
                        if k % 2 == 1 {
                            continue; // the embrasure
                        }
                        let f0 = k as f32 / n as f32;
                        let f1 = (k + 1) as f32 / n as f32;
                        let (qx0, qz0, qx1, qz1) = if along_x {
                            let (a, b) = if far { (bz0, bz0 + d) } else { (bz1 - d, bz1) };
                            (bx0 + span * f0, a, bx0 + span * f1, b)
                        } else {
                            let (a, b) = if far { (bx0, bx0 + d) } else { (bx1 - d, bx1) };
                            (a, bz0 + span * f0, b, bz0 + span * f1)
                        };
                        // The run and the end of the ring both go into
                        // the key, or a corner merlon would be cut from
                        // the same stone twice over.
                        let c = jit(
                            gran,
                            wx * 41 + k,
                            wy * 41 + along_x as i32 + far as i32 * 7,
                            0x5B03,
                            0.07,
                        );
                        for (fe, dim) in [(true, 0.88f32), (false, 0.64f32)] {
                            let nrm = if fe {
                                V3::new(1.0, 0.0, 0.0)
                            } else {
                                V3::new(0.0, 0.0, 1.0)
                            };
                            let (fx0, fz0, fx1, fz1) = if fe {
                                (qx1, qz0, qx1, qz1)
                            } else {
                                (qx0, qz1, qx1, qz1)
                            };
                            t.quad(
                                [
                                    p(fx0, top + mh, fz0),
                                    p(fx1, top + mh, fz1),
                                    p(fx1, top, fz1),
                                    p(fx0, top, fz0),
                                ],
                                shade(nrm, [c[0] * dim, c[1] * dim, c[2] * dim], occ * 0.6),
                            );
                        }
                        t.quad(
                            [
                                p(qx0, top + mh, qz0),
                                p(qx1, top + mh, qz0),
                                p(qx1, top + mh, qz1),
                                p(qx0, top + mh, qz1),
                            ],
                            shade(up, [c[0] * 1.10, c[1] * 1.08, c[2] * 1.05], occ * 0.45),
                        );
                    }
                }
            }
        };

        if is_struct && !is_roof {
            // Rugged masonry. The previous version was a perfect grid of
            // identical bricks, which read as a conveyor belt. Three
            // things break that up, all borrowed from Cinderwatch's
            // strata walls: course heights wobble instead of dividing
            // evenly, each course is inset by its own amount so the face
            // is not a plane, and stones come from a small palette with
            // per-stone jitter. The top course is eroded so the wall has
            // a ruined lip rather than a machined edge.
            //
            // Landmarks are not villages. A drowned temple built out of
            // the same rubble course as a town rampart reads as a town
            // rampart that fell in a lake, which is what the Atlantis
            // ruins looked like. They get dressed ashlar instead: big
            // squared blocks, deep beds, and a cold green stone.
            //
            // A settlement's perimeter is a third thing again, and the
            // generator already knows which: `village_wall_at` reads
            // back the same answer `ring_wall_part` wrote the tiles
            // from, so nothing built here can disagree with what the
            // player walks into. A log palisade leaves the coursed
            // builder entirely; stone and castle keep it for the
            // curtain and stack their structure on top of it.
            let rampart = if tl == Tile::Wall && world.dim == Dimension::Surface {
                crate::world::village_wall_at(wx, wy, world.seed)
            } else {
                None
            };
            if let Some(rc) = rampart {
                if rc.tier == WallTier::Palisade {
                    palisade(&mut *t, sh, &rc, x0, z0, gy, occ, shadow);
                    return;
                }
            }
            // A rampart's crown stone, needed before the cap below as
            // well as by everything standing on the coping.
            let crown = rampart.map(|rc| match rc.tier {
                WallTier::Castle => [0.47f32, 0.465, 0.46],
                _ => [0.53, 0.48, 0.41],
            });
            let dressed = matches!(tl, Tile::LandmarkWall | Tile::LandmarkDoor);
            // The curtain of a rampart is flat-topped at the tier's own
            // height. Per-tile height noise is itself a seam: every
            // step between two neighbours leaves an unburied sliver of
            // face, and a sliver of face is the dotted line down the
            // middle of the wall this thing has already been reported
            // for. Everything that breaks the rectangle - coping, pier
            // heads, battlement, turrets - is stacked on the flat run
            // below rather than built into it.
            let hvar = match rampart {
                Some(_) => 1.0,
                None => 0.88 + 0.26 * fbm(wx as f32 * 0.17, wy as f32 * 0.17, 0x8801, 2),
            };
            let th = match rampart {
                Some(rc) => rc.tier.curtain(),
                None => th,
            };
            let top = gy + th * hvar;
            // Masonry that is not a house: a village rampart, a
            // landmark's curtain wall, a door standing on its own. One
            // box sweep per tile, which is right for these because they
            // are written tile by tile and the sweeps of a run overlap
            // into the single shadow the run throws. Keyed on the same
            // `hvar` the courses are, so the shadow is as tall as the
            // stone actually came out. Crags fall out here with a zero
            // height: they are the march's business.
            //
            // A rampart cell throws off what it actually puts in the
            // sky, which for a pier or a turret is well above the
            // curtain.
            let built = match rampart {
                Some(rc) => rc.height(),
                None => wall_h(tl) * hvar,
            };
            // A turret is one model over several cells, raised from the
            // low corner of its footprint. The rest of the footprint
            // draws nothing: built per cell it would come out four or
            // nine times over, each copy fighting the others for depth.
            if let Some(rc) = rampart {
                if let Some((tx, ty, tw, tz)) = rc.tower {
                    if (tx, ty) != (wx, wy) {
                        return;
                    }
                    turret(&mut *t, sh, &rc, wx, wy, x0, z0, (tw, tz), occ, shadow);
                    return;
                }
            }
            if built > 0.0 && shadow > 0.02 {
                footprint_box(
                    sh,
                    &cam,
                    &floor_at,
                    throw,
                    (x0, z0, x0 + 1.0, z0 + 1.0),
                    built,
                    shadow,
                );
            }
            // Inset only where the wall actually ends. Insetting every
            // side left a gap between neighbouring wall tiles, so a run
            // of them read as a row of separate teeth rather than one
            // continuous rampart.
            let solid = |ex: i32, ez: i32| {
                matches!(
                    tiles[at(dx + ex, dy + ez)],
                    Tile::Wall
                        | Tile::LandmarkWall
                        | Tile::Roof
                        | Tile::DoorHouse
                        | Tile::DoorRod
                        | Tile::DoorSchool
                        | Tile::LandmarkDoor
                )
            };
            // A rampart is pulled in from its cell across the run, so
            // the curtain is thinner than the ground it is written on
            // and the coping genuinely overhangs something. At the
            // full cell a one-thick village wall is a metre and a half
            // of masonry seen from above: the top face is then the
            // biggest thing on screen and the wall reads as a kerb.
            // Only across the run, because `solid` is false only
            // there: along it the faces stay flush and there is no
            // joint for a seam to form in.
            let i0 = match rampart {
                Some(rc) if rc.tier == WallTier::Castle => 0.06,
                Some(_) => 0.13,
                None => 0.035,
            };
            let ix0 = x0 + if solid(-1, 0) { 0.0 } else { i0 };
            let ix1 = x0 + 1.0 - if solid(1, 0) { 0.0 } else { i0 };
            let iz0 = z0 + if solid(0, -1) { 0.0 } else { i0 };
            let iz1 = z0 + 1.0 - if solid(0, 1) { 0.0 } else { i0 };

            // A castle curtain is not village rubble and not a drowned
            // temple either: big squared blocks, deep beds, cold grey,
            // and no erosion, because a town that can afford towers
            // can afford to keep its wall pointed.
            let keep = matches!(rampart, Some(rc) if rc.tier == WallTier::Castle);
            // Course boundaries, thinner near the top like settled stone.
            let mut lv: Vec<f32> = vec![top];
            {
                let mut y = top;
                let mut k = 0;
                while y > gy && lv.len() < 10 {
                    let thick = if dressed {
                        0.38 + 0.10 * hf(wx * 7 + k, wy * 7, 0x8802)
                    } else if keep {
                        0.30 + 0.07 * hf(wx * 7 + k, wy * 7, 0x8802)
                    } else {
                        0.16 + 0.17 * hf(wx * 7 + k, wy * 7, 0x8802)
                    };
                    y -= thick;
                    lv.push(y.max(gy));
                    k += 1;
                }
                if *lv.last().unwrap() > gy {
                    lv.push(gy);
                }
            }

            let palette = if dressed {
                [
                    [0.44, 0.52, 0.49],
                    [0.38, 0.47, 0.45],
                    [0.49, 0.56, 0.51],
                    [0.34, 0.43, 0.43],
                ]
            } else if keep {
                [
                    [0.52, 0.51, 0.50],
                    [0.45, 0.45, 0.46],
                    [0.57, 0.55, 0.53],
                    [0.41, 0.42, 0.44],
                ]
            } else {
                [
                    [0.56, 0.51, 0.43],
                    [0.49, 0.45, 0.39],
                    [0.60, 0.54, 0.45],
                    [0.44, 0.42, 0.40],
                ]
            };
            let mortar = [base[0] * 0.34, base[1] * 0.34, base[2] * 0.38];

            // Cap. On a rampart nothing of it is ever meant to show:
            // the coping, the parapets and the flagged walk are laid
            // over the top of it. What it is actually for up there is
            // to be the colour of any pixel the rasteriser's fill rule
            // drops at a joint between two of them, and the tile's
            // generic tan is the one colour it must not be. Tan grit
            // scattered down the middle of a grey walk is what that
            // looked like.
            let cap_rgb = shade(
                up,
                match crown {
                    Some(c) => [c[0] * 0.98, c[1] * 0.98, c[2] * 1.0],
                    None => [base[0] * 1.10, base[1] * 1.10, base[2] * 1.10],
                },
                occ,
            );
            t.quad(
                [
                    p(ix0, top, iz0),
                    p(ix1, top, iz0),
                    p(ix1, top, iz1),
                    p(ix0, top, iz1),
                ],
                cap_rgb,
            );

            // One parameterised face builder for both camera-facing sides:
            // `a`/`b` run 0..1 along the face, `out` pushes a piece proud
            // of (or recessed into) the wall plane.
            let face =
                |fe: bool, a: f32, b: f32, y0: f32, y1: f32, out: f32| -> [(f32, f32, f32); 4] {
                    if fe {
                        let xx = ix1 + out;
                        [
                            p(xx, y1, iz0 + a * (iz1 - iz0)),
                            p(xx, y1, iz0 + b * (iz1 - iz0)),
                            p(xx, y0, iz0 + b * (iz1 - iz0)),
                            p(xx, y0, iz0 + a * (iz1 - iz0)),
                        ]
                    } else {
                        let zz = iz1 + out;
                        [
                            p(ix0 + a * (ix1 - ix0), y1, zz),
                            p(ix0 + b * (ix1 - ix0), y1, zz),
                            p(ix0 + b * (ix1 - ix0), y0, zz),
                            p(ix0 + a * (ix1 - ix0), y0, zz),
                        ]
                    }
                };

            for (fe, dim) in [(true, 0.86f32), (false, 0.62f32)] {
                let normal = if fe {
                    V3::new(1.0, 0.0, 0.0)
                } else {
                    V3::new(0.0, 0.0, 1.0)
                };
                let q = |a: f32, b: f32, y0: f32, y1: f32, out: f32| face(fe, a, b, y0, y1, out);
                // A face buried in the next tile of the wall is capped
                // over, not detailed.
                //
                // Every tile stands on its own sample of the ground, so
                // a run of wall is a staircase of caps differing by a
                // fraction of a tile, and the only part of a buried
                // face ever on screen is the sliver where this tile
                // stands taller than its neighbour. Detailing that
                // sliver put the top course of stones in it, shaded
                // away from the sun and so near black: one speck of it
                // per tile, a dotted line down the middle of every
                // rampart in the village. A coping band cannot win the
                // argument either, because laying it proud of the
                // stones to beat them on depth also slides it *down*
                // the screen, out from under them. Facing the whole
                // joint with the cap's own stone makes a run read as
                // one rampart, and skips most of the geometry in a
                // thick wall into the bargain.
                if if fe { solid(1, 0) } else { solid(0, 1) } {
                    t.quad(q(0.0, 1.0, gy, top, 0.0), cap_rgb);
                    continue;
                }
                // Recessed mortar behind everything. Its top edge is
                // the cap's own edge, which the neighbouring tile's cap
                // starts from too, so it has to lose that depth tie.
                t.quad_behind(q(0.0, 1.0, gy, top, 0.0), shade(normal, mortar, occ * 0.5));

                let side = if fe { 11 } else { 0 };
                // Does the wall carry on past each end of this face?
                // The +x face runs along z, the +z face runs along x.
                let (cont_lo, cont_hi) = if fe {
                    (solid(0, -1), solid(0, 1))
                } else {
                    (solid(-1, 0), solid(1, 0))
                };
                for r in 0..lv.len().saturating_sub(1) {
                    let y1 = lv[r];
                    let y0 = lv[r + 1];
                    if y1 - y0 < 0.015 {
                        continue;
                    }
                    // Whole-course inset wobble: the face is not a plane.
                    let course_out = 0.006 + 0.020 * hf(wx * 13 + r as i32, wy * 13 + side, 0x8803);
                    let cols = if dressed {
                        1
                    } else if keep {
                        2
                    } else {
                        2 + (h2(wx * 5 + r as i32, wy * 5 + side, 0x8804) % 2) as i32
                    };
                    let offs = 0.5 / cols as f32 * (r % 2) as f32;
                    for cix in -1..=cols {
                        let a = (cix as f32 / cols as f32 + offs).clamp(0.0, 1.0);
                        let b = ((cix + 1) as f32 / cols as f32 + offs).clamp(0.0, 1.0);
                        if b - a < 0.05 {
                            continue;
                        }
                        // Carry the end stones over the tile edge
                        // wherever the wall continues.
                        //
                        // Each tile used to lay its bond inside its own
                        // 0..1 span with a mortar margin at both ends,
                        // so a run of wall had one joint at exactly the
                        // same place in every course, at every tile
                        // boundary: a continuous black line down the
                        // face per tile, which is the border the
                        // village walls were drawn with. Inside a tile
                        // the courses stagger and no such line forms.
                        let m0 = if a <= 0.0 && cont_lo { -0.012 } else { 0.016 };
                        let m1 = if b >= 1.0 && cont_hi { -0.012 } else { 0.016 };
                        let key = (wx * 29 + cix + side, wy * 29 + r as i32);
                        let roll = hf(key.0, key.1, 0x3C19);
                        // Erode the top course and chip a few elsewhere.
                        // Not on a rampart: its top is a coping course
                        // now, and a gnawed stone under it reads as a
                        // hole rather than as weathering.
                        let eroded = !dressed && rampart.is_none() && r == 0 && roll < 0.45;
                        if eroded && roll < 0.18 {
                            continue; // stone missing entirely
                        }
                        let chipped = roll > 0.88;
                        let mut c = palette[(h2(key.0, key.1, 0x8805) % 4) as usize];
                        c = jit(c, key.0, key.1, 0x3C19, 0.16);
                        if chipped {
                            c = [c[0] * 0.66, c[1] * 0.66, c[2] * 0.70];
                        }
                        let out = course_out + if chipped { -0.030 } else { 0.0 };
                        let drop = if eroded {
                            (y1 - y0) * (0.25 + 0.5 * roll)
                        } else {
                            0.0
                        };
                        let m = 0.016;
                        t.quad(
                            q(a + m0, b - m1, y0 + m * 0.5, y1 - drop - m * 0.5, out),
                            shade(normal, [c[0] * dim, c[1] * dim, c[2] * dim], occ * 0.6),
                        );
                        // Lit top lip of each stone, which is what makes
                        // a coursed wall read as stacked rather than
                        // printed on a flat surface.
                        if !eroded {
                            t.quad(
                                q(a + m0, b - m1, y1 - m * 0.5, y1 - m * 0.5, out),
                                shade(up, [c[0] * 1.25, c[1] * 1.25, c[2] * 1.22], occ * 0.6),
                            );
                        }
                    }
                }
            }

            // ---- what a rampart carries on top of the curtain -------
            //
            // Stacked on a flat run rather than built into it: see the
            // note on `hvar` above. Every band here spans the tile's
            // whole width along the run and butts against its
            // neighbour's, so a run of them is one continuous member
            // and not a line of separate caps.
            if let Some(rc) = rampart {
                // Crown stone: the curtain's own colour, not the tile's.
                // `base` is the generic wall tan, and a grey castle
                // curtain wearing a tan parapet reads as two buildings
                // stacked on each other.
                let cs = jit(crown.unwrap_or([0.5, 0.5, 0.5]), wx, wy, 0xA11D, 0.05);
                // Buttress, on the face the wall is seen from.
                //
                // The generator gives a pier an extra cell of depth and
                // spends it *inside* the ring, where the only part of
                // it on screen is a dark notch on the two runs whose
                // inner face the camera happens to see. A pillar the
                // player cannot see from outside the town is not a
                // pillar, so the mass that reads is built out instead:
                // geometry only, no tile moves, and it stops a third
                // of a cell short of anything.
                if rc.part == WallPart::Pier && rc.depth == 0 {
                    let bo = 0.30;
                    let e = 0.09;
                    let (ox, oz) = (rc.out.0 as f32, rc.out.1 as f32);
                    let (gx0, gz0, gx1, gz1) = if rc.along_x {
                        let (a, b) = if oz > 0.0 {
                            (iz1, iz1 + bo)
                        } else {
                            (iz0 - bo, iz0)
                        };
                        (ix0 + e, a, ix1 - e, b)
                    } else {
                        let (a, b) = if ox > 0.0 {
                            (ix1, ix1 + bo)
                        } else {
                            (ix0 - bo, ix0)
                        };
                        (a, iz0 + e, b, iz1 - e)
                    };
                    // A set-off below the coping, with the weathering
                    // sloping back into the wall face. Run to the top
                    // instead, a buttress is a lump; the slope is what
                    // says the water is meant to come off it.
                    let bt = top - 0.34;
                    let bc = jit([cs[0] * 1.04, cs[1] * 1.03, cs[2] * 1.01], wx * 11, wy * 11, 0x5C02, 0.05);
                    for (fe, dim) in [(true, 0.88f32), (false, 0.64f32)] {
                        let n = if fe {
                            V3::new(1.0, 0.0, 0.0)
                        } else {
                            V3::new(0.0, 0.0, 1.0)
                        };
                        // The face into the wall is never drawn.
                        if fe && ox < 0.0 && !rc.along_x {
                            continue;
                        }
                        if !fe && oz < 0.0 && rc.along_x {
                            continue;
                        }
                        let (qx0, qz0, qx1, qz1) = if fe {
                            (gx1, gz0, gx1, gz1)
                        } else {
                            (gx0, gz1, gx1, gz1)
                        };
                        t.quad(
                            [
                                p(qx0, bt, qz0),
                                p(qx1, bt, qz1),
                                p(qx1, gy - 0.10, qz1),
                                p(qx0, gy - 0.10, qz0),
                            ],
                            shade(n, [bc[0] * dim, bc[1] * dim, bc[2] * dim], occ * 0.6),
                        );
                    }
                    // The weathering: outer edge low, wall edge high.
                    let (wx0, wz0, wx1, wz1) = if rc.along_x {
                        if oz > 0.0 {
                            (gx0, gz0, gx1, gz0)
                        } else {
                            (gx0, gz1, gx1, gz1)
                        }
                    } else if ox > 0.0 {
                        (gx0, gz0, gx0, gz1)
                    } else {
                        (gx1, gz0, gx1, gz1)
                    };
                    let (ex0, ez0, ex1, ez1) = if rc.along_x {
                        if oz > 0.0 {
                            (gx0, gz1, gx1, gz1)
                        } else {
                            (gx0, gz0, gx1, gz0)
                        }
                    } else if ox > 0.0 {
                        (gx1, gz0, gx1, gz1)
                    } else {
                        (gx0, gz0, gx0, gz1)
                    };
                    let slope = V3::new(ox * 0.6, 0.8, oz * 0.6).norm();
                    t.quad(
                        [
                            p(wx0, bt + 0.26, wz0),
                            p(wx1, bt + 0.26, wz1),
                            p(ex1, bt, ez1),
                            p(ex0, bt, ez0),
                        ],
                        shade(slope, [bc[0] * 1.02, bc[1] * 1.01, bc[2] * 0.99], occ * 0.5),
                    );
                }
                // Does the run carry on past each end of this tile?
                // Along x the neighbours are at -1 and +1 in x.
                let (prev, next) = if rc.along_x {
                    (solid(-1, 0), solid(1, 0))
                } else {
                    (solid(0, -1), solid(0, 1))
                };
                // Everything above the curtain is laid out in run
                // coordinates: `u` along the run, `v` across it, `os`
                // pointing from the wall out of the settlement and
                // `into` the other way. Deriving the whole walk from
                // those two rather than from x and z is what keeps it to
                // one copy of the arithmetic; the buttress above shows
                // what four copies cost to read.
                let tn = rc.tier.thickness();
                let os = if rc.along_x { rc.out.1 } else { rc.out.0 } as f32;
                let into = -os;
                let (ru0, ru1) = if rc.along_x { (x0, x0 + 1.0) } else { (z0, z0 + 1.0) };
                let (rv0, rv1) = if rc.along_x { (z0, z0 + 1.0) } else { (x0, x0 + 1.0) };
                let (rvo, rvi) = if os > 0.0 { (rv1, rv0) } else { (rv0, rv1) };
                // The coping overhangs across the run and runs straight
                // through along it, which is how a real one is laid.
                //
                // Across the run it is measured off the cell's own edge
                // and never off the inset curtain face, because the
                // inset answers `solid` and `solid` changes at a pier:
                // keyed on it, the coping and everything standing on it
                // jog inward every few cells, and the walk's line would
                // be broken by exactly the thing it has to run through.
                // Only the curtain's two real faces carry the overhang;
                // between two courses of a thick wall the coping is
                // flush, or the pair overlap and two coplanar flagstones
                // fight for depth.
                let e = 0.055;
                let vout = if rc.depth == 0 { rvo + os * e } else { rvo };
                let vin = if rc.depth == tn - 1 { rvi - os * e } else { rvi };
                let cu0 = ru0 - if prev { 0.0 } else { e };
                let cu1 = ru1 + if next { 0.0 } else { e };
                let (cx0, cz0, cx1, cz1) = if rc.along_x {
                    (cu0, vout.min(vin), cu1, vout.max(vin))
                } else {
                    (vout.min(vin), cu0, vout.max(vin), cu1)
                };
                // Is the far side across the run a real face of the
                // curtain, or the flush joint into its next course? A
                // face on the joint is a dark band standing in the
                // middle of the walk, once per tile: the seam again.
                let far_real = if os > 0.0 {
                    rc.depth == 0
                } else {
                    rc.depth == tn - 1
                };
                let ch = 0.13;
                let cop = [cs[0] * 1.04, cs[1] * 1.03, cs[2] * 1.01];
                for (fe, dim) in [(true, 0.88f32), (false, 0.64f32)] {
                    // The joint into the next tile of the run is never
                    // faced: the coping is one height the whole way
                    // along, so a face there would be a mortar line at
                    // every tile boundary, which is the seam. It is
                    // `next` for both orientations, because the +x face
                    // of a run along x and the +z face of a run along z
                    // are both the run's forward end; testing `prev` for
                    // the second of them faced every joint down the two
                    // side runs and left the far end of each open.
                    let end = if fe { rc.along_x } else { !rc.along_x };
                    if end {
                        if next {
                            continue;
                        }
                    } else if !far_real {
                        continue;
                    }
                    let n = if fe {
                        V3::new(1.0, 0.0, 0.0)
                    } else {
                        V3::new(0.0, 0.0, 1.0)
                    };
                    let (qx0, qz0, qx1, qz1) = if fe {
                        (cx1, cz0, cx1, cz1)
                    } else {
                        (cx0, cz1, cx1, cz1)
                    };
                    t.quad(
                        [
                            p(qx0, top + ch, qz0),
                            p(qx1, top + ch, qz1),
                            p(qx1, top, qz1),
                            p(qx0, top, qz0),
                        ],
                        shade(n, [cop[0] * dim, cop[1] * dim, cop[2] * dim], occ * 0.6),
                    );
                }
                t.quad(
                    [
                        p(cx0, top + ch, cz0),
                        p(cx1, top + ch, cz0),
                        p(cx1, top + ch, cz1),
                        p(cx0, top + ch, cz1),
                    ],
                    shade(up, [cop[0] * 1.04, cop[1] * 1.03, cop[2] * 1.01], occ * 0.5),
                );
                let coped = top + ch;

                // ---- the wall-walk ------------------------------------
                //
                // The top of a rampart is a route, not a lid. A parapet
                // down each edge with a flagged walk between them is
                // what says a guard patrols it, and the whole point is
                // that the route runs from one tower to the next: every
                // member up here spans its tile's full length along the
                // run and butts into its neighbour's, so nothing
                // restarts at a tile boundary, at a pier, or where the
                // run arrives at a turret.
                //
                // One member standing on the walk, over `ua..ub` along
                // the run and `va..vb` across it, between two heights.
                // Only the two faces the camera can see are built. The
                // forward end face is skipped wherever the same member
                // carries on into the next tile, because that joint is
                // where a seam would form; `cont` is the member's own
                // answer and not the wall's, since a merlon ends in the
                // middle of a run while the wall does not.
                let bar = |t: &mut Mesh,
                           ua: f32,
                           ub: f32,
                           va: f32,
                           vb: f32,
                           y0: f32,
                           y1: f32,
                           cont: bool,
                           key: (i32, i32)| {
                    let (qx0, qz0, qx1, qz1) = if rc.along_x {
                        (ua.min(ub), va.min(vb), ua.max(ub), va.max(vb))
                    } else {
                        (va.min(vb), ua.min(ub), va.max(vb), ua.max(ub))
                    };
                    let c = jit(cs, key.0, key.1, 0x5C01, 0.06);
                    for (fe, dim) in [(true, 0.88f32), (false, 0.64f32)] {
                        // The face across the run is always on screen;
                        // the one along it is this member's end.
                        if fe == rc.along_x && cont {
                            continue;
                        }
                        let n = if fe {
                            V3::new(1.0, 0.0, 0.0)
                        } else {
                            V3::new(0.0, 0.0, 1.0)
                        };
                        let (fx0, fz0, fx1, fz1) = if fe {
                            (qx1, qz0, qx1, qz1)
                        } else {
                            (qx0, qz1, qx1, qz1)
                        };
                        t.quad(
                            [
                                p(fx0, y1, fz0),
                                p(fx1, y1, fz1),
                                p(fx1, y0, fz1),
                                p(fx0, y0, fz0),
                            ],
                            shade(n, [c[0] * dim, c[1] * dim, c[2] * dim], occ * 0.6),
                        );
                    }
                    t.quad(
                        [
                            p(qx0, y1, qz0),
                            p(qx1, y1, qz0),
                            p(qx1, y1, qz1),
                            p(qx0, y1, qz1),
                        ],
                        shade(up, [c[0] * 1.14, c[1] * 1.13, c[2] * 1.10], occ * 0.4),
                    );
                };
                // Parapet thicknesses as multiples of the one-pixel
                // floor, not as numbers that look about right. A member
                // lying across the run covers roughly the same screen
                // distance per world unit as one on a wall face - a
                // world unit along a ground axis is about eight rendered
                // pixels - so `PX_WALL` is the floor here too, and a
                // parapet under it comes out as a scatter of dots rather
                // than a parapet.
                let pt_out = PX_WALL * if tn > 1 { 1.9 } else { 1.6 };
                let pt_in = PX_WALL * 1.4;
                // Heights. A world unit up is about 8.6 rendered pixels,
                // so the castle's sill reads at under two and a merlon
                // over it at four and a half. The totals come off
                // `WallTier::parapet`, which is also what the cell's
                // shadow is thrown from.
                let p_out = rc.tier.parapet() - ch;
                let crenel = rc.tier == WallTier::Castle;
                let sill = if crenel { 0.20 } else { p_out };
                let merlon = p_out - sill;
                let p_in = 0.30;
                // Outer parapet, on the cell that carries the outer
                // face.
                if rc.depth == 0 {
                    let vb = vout + into * pt_out;
                    if rc.part == WallPart::Pier {
                        // A pier head, and the one member allowed to
                        // stand clear of the parapet's line, because a
                        // pier is meant to read as a column. It thickens
                        // *outward*, over the buttress below and on the
                        // face the town is seen from: thickened inward
                        // it would pinch the walk every few cells, and a
                        // walk that pinches is not a route. Its end
                        // faces are built either way, since the step up
                        // to it is real and not a joint.
                        bar(
                            &mut *t,
                            cu0,
                            cu1,
                            vout + os * 0.08,
                            vb,
                            coped,
                            coped + p_out + 0.24,
                            false,
                            (rc.along * 37, 5),
                        );
                    } else {
                        // A continuous sill, with the merlons standing
                        // on it rather than on the walk. Crenellation
                        // cut all the way down reads as a line of loose
                        // teeth at this size; on a sill a run of it
                        // reads as one parapet with gaps in it.
                        bar(
                            &mut *t,
                            cu0,
                            cu1,
                            vout,
                            vb,
                            coped,
                            coped + sill,
                            next,
                            (rc.along * 37, 1),
                        );
                        if crenel {
                            // Merlons indexed in half-cells off the
                            // run's own position: one cell of merlon,
                            // half a cell of embrasure, and because the
                            // index is global the pattern walks through
                            // a tile boundary instead of restarting at
                            // one. The colour key is the merlon's index
                            // and not the tile's, so one that straddles
                            // a boundary is a single stone.
                            for k in 0..2 {
                                let g = rc.along * 2 + k;
                                if g.rem_euclid(3) == 2 {
                                    continue;
                                }
                                let (ua, ub) = if k == 0 {
                                    (cu0, ru0 + 0.5)
                                } else {
                                    (ru0 + 0.5, cu1)
                                };
                                let on = (g + 1).rem_euclid(3) != 2;
                                // Started a touch below the sill's top,
                                // so the two faces overlap rather than
                                // meet: an edge two quads merely share
                                // loses the odd pixel to whatever is
                                // behind it, and behind the parapet is
                                // the sky.
                                bar(
                                    &mut *t,
                                    ua,
                                    ub,
                                    vout,
                                    vb,
                                    coped + sill - 0.02,
                                    coped + sill + merlon,
                                    on && (k == 0 || next),
                                    (g.div_euclid(3) * 37, 2),
                                );
                            }
                        }
                    }
                }
                // Inner parapet, on the innermost cell of the curtain.
                // Plain and lower than the outer one: it is there to
                // stop the fall, and crenellating the inside of a wall
                // would be facing the wrong enemy.
                if rc.depth == tn - 1 {
                    bar(
                        &mut *t,
                        cu0,
                        cu1,
                        vin,
                        vin + os * pt_in,
                        coped,
                        coped + p_in,
                        next,
                        (rc.along * 37, 3),
                    );
                }
                // The walk: flagstones between whatever this cell put at
                // its two edges, laid just clear of the coping so the
                // two do not fight for depth.
                //
                // Plain grey stone differing only in shade, and they
                // abut with no joint between them on purpose. A dark
                // joint on a half-cell pitch lands on every tile
                // boundary, and a dark line at every tile boundary is
                // the seam this wall has already been reported for.
                let wa = if rc.depth == 0 {
                    vout + into * pt_out
                } else {
                    vout
                };
                let wb = if rc.depth == tn - 1 {
                    vin + os * pt_in
                } else {
                    vin
                };
                if (wb - wa).abs() > 0.10 {
                    let nv = (((wb - wa).abs() / 0.42).round() as i32).clamp(1, 3);
                    // Walked stone, and a good deal darker than the
                    // parapet tops either side of it. Equal tones made
                    // the whole top one pale grey ramp with a serrated
                    // edge: it is the light-dark-light banding across
                    // the run that says one of these is a floor between
                    // two walls and not more of the same slab.
                    let flag = [cs[0] * 0.78, cs[1] * 0.78, cs[2] * 0.81];
                    // One undivided course of it first, with the flags
                    // laid over the top.
                    //
                    // Two abutting quads do not between them cover every
                    // pixel of the edge they share: the rasteriser's
                    // fill rule drops the odd one, and each dropped
                    // pixel fell through to the coping below, which is
                    // much the brighter stone. That put a dotted line
                    // along the walk at every flag joint, which is the
                    // scatter of dots this renderer keeps having to be
                    // defended from. A plain course of the flags' own
                    // colour behind them makes a dropped pixel land on
                    // something the same shade and vanish. It is
                    // stretched over any joint into a neighbouring cell
                    // for the same reason.
                    let bo = 0.03;
                    let (ba0, ba1) = (
                        cu0 - if prev { bo } else { 0.0 },
                        cu1 + if next { bo } else { 0.0 },
                    );
                    let (bb0, bb1) = (
                        wa - if rc.depth == 0 { 0.0 } else { into * bo },
                        wb + if rc.depth == tn - 1 { 0.0 } else { into * bo },
                    );
                    let (bx0, bz0, bx1, bz1) = if rc.along_x {
                        (ba0, bb0.min(bb1), ba1, bb0.max(bb1))
                    } else {
                        (bb0.min(bb1), ba0, bb0.max(bb1), ba1)
                    };
                    let by = coped + 0.015;
                    t.quad(
                        [
                            p(bx0, by, bz0),
                            p(bx1, by, bz0),
                            p(bx1, by, bz1),
                            p(bx0, by, bz1),
                        ],
                        shade(up, flag, occ * 0.55),
                    );
                    for k in 0..2 {
                        let (ua, ub) = if k == 0 {
                            (cu0, ru0 + 0.5)
                        } else {
                            (ru0 + 0.5, cu1)
                        };
                        for j in 0..nv {
                            let fa = wa + (wb - wa) * j as f32 / nv as f32;
                            let fb = wa + (wb - wa) * (j + 1) as f32 / nv as f32;
                            // Value only, the same shift on all three
                            // channels. `jit` pulls the hue about as
                            // well, and a flag that came out both pale
                            // and warm read as a spot of something
                            // else spilt on the walk rather than as
                            // another flag; the stone was asked to
                            // stay plain grey.
                            let v = 1.0
                                + (r01(
                                    (rc.along * 2 + k) * 13 + j,
                                    rc.depth * 7 + rc.along_x as i32,
                                    0x5C04,
                                ) - 0.5)
                                    * 0.19;
                            let mut c = [flag[0] * v, flag[1] * v, flag[2] * v];
                            // The flag against a parapet sits in its
                            // shade. Cheaper than a contact shadow and
                            // it is what rounds the walk off at both
                            // edges instead of leaving it a flat strip.
                            if nv > 1 && (j == 0 || j == nv - 1) {
                                c = [c[0] * 0.91, c[1] * 0.91, c[2] * 0.93];
                            }
                            let (qx0, qz0, qx1, qz1) = if rc.along_x {
                                (ua, fa.min(fb), ub, fa.max(fb))
                            } else {
                                (fa.min(fb), ua, fa.max(fb), ub)
                            };
                            let fy = coped + 0.035;
                            t.quad(
                                [
                                    p(qx0, fy, qz0),
                                    p(qx1, fy, qz0),
                                    p(qx1, fy, qz1),
                                    p(qx0, fy, qz1),
                                ],
                                shade(up, c, occ * 0.55),
                            );
                        }
                    }
                }

                // ---- the watch ----------------------------------------
                //
                // Guards, on the walk the parapets were built to fence.
                // A rampart with a continuous route along it and nobody
                // on it is a model of a rampart.
                //
                // Three things make this different from the villagers
                // below, and all three come out of the fact that a
                // patrol *travels*:
                //
                //  1. The route is the beat, not the cell.
                //     `wall_beat_at` reports the clear stretch between
                //     the two things a guard has to turn at - a turret
                //     or a gateway - and the guard is a wave along it.
                //     He is drawn by whichever cell he happens to be
                //     over, which is why nothing here is owned by a
                //     tile and why only the outer course raises one: on
                //     a two-thick curtain the inner course would put a
                //     second man in the same boots.
                //  2. Everything about him is hashed on the *beat*,
                //     never on the cell. Keyed on the cell, his tunic
                //     and his height would change as he walked from one
                //     to the next.
                //  3. The stride is driven by distance covered rather
                //     than by a clock, so the legs cannot skate: one
                //     gait cycle per `stride_of` of walk, which is the
                //     same rule and the same number the street walks
                //     to.
                if rc.depth == 0 && rc.tier != WallTier::Palisade {
                    // Across the run: the middle of the walk, which on
                    // a two-thick curtain is over the joint between the
                    // two courses rather than inside either. Measured
                    // off the same parapet thicknesses the members were
                    // built from, so a guard cannot end up standing in
                    // a merlon however those are retuned.
                    let s0 = -e + pt_out;
                    let s1 = tn as f32 + e - pt_in;
                    let vmid = rvo - os * (s0 + s1) * 0.5;
                    let fy = coped + 0.035;
                    let walkf = |_x: f32, _z: f32| fy;
                    for g in watch_on(&rc, wave, world.seed, wx, wy) {
                        let gu = ru0 + (g.u - rc.along as f32);
                        let (gx, gz) = if rc.along_x {
                            (gu, vmid)
                        } else {
                            (vmid, gu)
                        };
                        let site = Site {
                            cam: &cam,
                            shade: &shade,
                            ground: &walkf,
                            cx: gx,
                            cz: gz,
                            gy: fy,
                            wx,
                            wy,
                            // Same softening the street gets: a figure
                            // four pixels across in full shade is a
                            // silhouette, and the livery is how the
                            // watch reads as the watch.
                            occ: occ * 0.45,
                            wave,
                            detail: true,
                            throw,
                            // Thrown onto the walk rather than onto the
                            // ground forty feet below, which is what
                            // the flat `walkf` above is for.
                            shadow: shadow * 0.6,
                            turn: SOUTH,
                        };
                        site.person(&mut *t, sh, &g.folk);
                    }
                }
            }

            // ---- openings -------------------------------------------
            //
            // Windows and doors go only on walls that belong to a
            // building; punched into a field boundary they read as a
            // mistake. The panes are the one place the diorama answers
            // the day cycle directly: after dark they carry a lamp,
            // which is what turns a cluster of boxes into a village.
            //
            // A perimeter wall is never a house however close it
            // stands to one: a town rampart with a cottage built
            // against the inside of it used to grow that cottage's
            // windows.
            let house = rampart.is_none()
                && (-1..=1i32)
                    .any(|a| (-1..=1i32).any(|b| matches!(tiles[at(dx + a, dy + b)], Tile::Roof)));
            let is_door = matches!(
                tl,
                Tile::DoorHouse | Tile::DoorRod | Tile::DoorSchool | Tile::LandmarkDoor
            );
            if house || is_door {
                let night = 1.0 - ((sun.0 + sun.1 + sun.2) / 3.0).clamp(0.0, 1.0);
                for (fe, dim) in [(true, 0.86f32), (false, 0.62f32)] {
                    if if fe { solid(1, 0) } else { solid(0, 1) } {
                        continue;
                    }
                    let normal = if fe {
                        V3::new(1.0, 0.0, 0.0)
                    } else {
                        V3::new(0.0, 0.0, 1.0)
                    };
                    let jamb = jit([0.40, 0.33, 0.26], wx * 3 + fe as i32, wy * 3, 0x8820, 0.12);
                    if is_door {
                        // Plank door, recessed under a lintel.
                        let (a, b) = (0.24, 0.76);
                        let dh = gy + (top - gy) * 0.74;
                        t.quad(
                            face(fe, a - 0.06, b + 0.06, gy, dh + 0.05, 0.028),
                            shade(
                                normal,
                                [jamb[0] * dim, jamb[1] * dim, jamb[2] * dim],
                                occ * 0.6,
                            ),
                        );
                        const NP: i32 = 3;
                        for k in 0..NP {
                            let u0 = a + (b - a) * k as f32 / NP as f32 + 0.008;
                            let u1 = a + (b - a) * (k + 1) as f32 / NP as f32 - 0.008;
                            let pc = jit(
                                [0.30, 0.19, 0.12],
                                wx * 7 + k,
                                wy * 7 + fe as i32,
                                0x8821,
                                0.18,
                            );
                            t.quad(
                                face(fe, u0, u1, gy, dh, 0.012),
                                shade(normal, [pc[0] * dim, pc[1] * dim, pc[2] * dim], occ * 0.7),
                            );
                        }
                    } else if r01(wx * 5 + fe as i32, wy * 5, 0x8822) < 0.62 {
                        // Window: a recessed pane inside a proud frame.
                        let w0 = 0.30 + 0.10 * r01(wx, wy + fe as i32, 0x8823);
                        let w1 = 1.0 - w0;
                        let y0 = gy + (top - gy) * 0.34;
                        let y1 = gy + (top - gy) * 0.70;
                        let lamp = [0.98, 0.76, 0.38];
                        let dark = [0.10, 0.13, 0.17];
                        let pane = [
                            dark[0] + (lamp[0] - dark[0]) * night,
                            dark[1] + (lamp[1] - dark[1]) * night,
                            dark[2] + (lamp[2] - dark[2]) * night,
                        ];
                        t.quad(
                            face(fe, w0, w1, y0, y1, -0.012),
                            // A lit pane is its own light source, so it
                            // ignores the sun and the shadow entirely.
                            if night > 0.25 {
                                pane
                            } else {
                                shade(normal, pane, occ * 0.5)
                            },
                        );
                        // Frame: sill, lintel and two jambs.
                        let fr = 0.035;
                        for (a, b, ya, yb) in [
                            (w0 - 0.04, w1 + 0.04, y0 - fr, y0),
                            (w0 - 0.04, w1 + 0.04, y1, y1 + fr),
                            (w0 - 0.04, w0, y0, y1),
                            (w1, w1 + 0.04, y0, y1),
                        ] {
                            t.quad(
                                face(fe, a, b, ya, yb, 0.030),
                                shade(
                                    up,
                                    [jamb[0] * 1.15, jamb[1] * 1.12, jamb[2] * 1.05],
                                    occ * 0.5,
                                ),
                            );
                        }
                    }
                }
            }
            let _ = sf;
        }

        // ---- plank deck --------------------------------------------
        //
        // A pier is a flat timber platform on posts, so it is built as
        // one: a deck surface of individual boards with gaps, and legs
        // dropping into the water. Nothing about it is terrain.
        if is_span {
            let sp = bridge::Span {
                h: span,
                x0,
                z0,
                wx,
                wy,
                cam: &cam,
                shade: &shade,
                ground: &|x: f32, z: f32| ground_still(x, z).0,
                nb: &|da: i32, dc: i32| {
                    let (ex, ez) = if span.bridge & crate::hydro::BRIDGE_EW != 0 { (da, dc) } else { (dc, da) };
                    flow[at(dx + ex, dy + ez)]
                },
                occ: shadowed(&occh, &at, radius, dx, dy, bridge::WATER + DECK_RISE, sun_dir, throw.soft) * 0.6,
                lamp,
                wave,
            };
            sp.build(t, gl);
            if is_deck && shadow > 0.02 {
                let top = bridge::WATER + bridge::deck_rise(&span, 0.5, 0.5) - floor_at(x0 + 0.5, z0 + 0.5);
                footprint_box(sh, &cam, &floor_at, throw, (x0, z0, x0 + 1.0, z0 + 1.0), top, shadow);
            }
        } else if is_deck {
            let deck = gy + DECK_RISE;
            // The deck is a square slab, so it takes the box sweep
            // rather than the lozenge - and a jetty is tens of tiles
            // long, which makes it the one caster in the frame where
            // six triangles against thirty is worth having. It is also
            // the shadow that most obviously has to ride the swell
            // rather than lie flat across it.
            if shadow > 0.02 {
                footprint_box(
                    sh,
                    &cam,
                    &floor_at,
                    throw,
                    (x0, z0, x0 + 1.0, z0 + 1.0),
                    0.62,
                    shadow,
                );
            }
            // Shadow must be sampled at the deck's own height. Testing
            // it at the water line put the whole pier in the bank's
            // shadow and rendered it almost black.
            let occ = shadowed(&occh, &at, radius, dx, dy, deck, sun_dir, throw.soft);
            let board = jit([0.46, 0.32, 0.19], wx, wy, 0x7001, 0.14);
            const NB: i32 = 4;
            let bw = 1.0 / NB as f32;
            // Boards run along whichever axis the pier is longer on, so
            // a walkway reads as planks laid end to end.
            let along_x = matches!(tiles[at(dx + 1, dy)], Tile::Dock)
                || matches!(tiles[at(dx - 1, dy)], Tile::Dock);
            let open =
                |ex: i32, ez: i32| !matches!(tiles[at(dx + ex, dy + ez)], Tile::Dock);
            // Solid soffit under the boards. The gaps between boards are
            // a fraction of a pixel wide at this scale, so without
            // something behind them the sea showed through as blue
            // speckle scattered across the whole pier.
            t.quad(
                [
                    p(x0 - 0.02, deck - 0.012, z0 - 0.02),
                    p(x0 + 1.02, deck - 0.012, z0 - 0.02),
                    p(x0 + 1.02, deck - 0.012, z0 + 1.02),
                    p(x0 - 0.02, deck - 0.012, z0 + 1.02),
                ],
                shade(
                    up,
                    [board[0] * 0.52, board[1] * 0.49, board[2] * 0.46],
                    occ * 0.6,
                ),
            );
            for b in 0..NB {
                // Plank colour is keyed on the board's own line across
                // the world, not on (tile, board index). Keying it per
                // tile restarted the pattern at every tile edge, which
                // painted a one-tile grid onto what is supposed to be a
                // continuous run of timber. The slow term along the
                // plank gives it a length, so boards still vary.
                let (ck0, ck1) = if along_x {
                    (wx.div_euclid(4), wy * NB + b)
                } else {
                    (wx * NB + b, wy.div_euclid(4))
                };
                let c = jit(board, ck0, ck1, 0x7002, 0.16);
                let a0 = b as f32 * bw + 0.006;
                let a1 = (b + 1) as f32 * bw - 0.006;
                let q = if along_x {
                    [
                        p(x0, deck, z0 + a0),
                        p(x0 + 1.0, deck, z0 + a0),
                        p(x0 + 1.0, deck, z0 + a1),
                        p(x0, deck, z0 + a1),
                    ]
                } else {
                    [
                        p(x0 + a0, deck, z0),
                        p(x0 + a1, deck, z0),
                        p(x0 + a1, deck, z0 + 1.0),
                        p(x0 + a0, deck, z0 + 1.0),
                    ]
                };
                t.quad(q, shade(up, c, occ * 0.6));
            }
            // Edge fascia, so the deck has thickness. Behind the
            // boards: it starts on the deck plane the next tile's
            // boards start on, so it has to lose that depth tie.
            let fa = [board[0] * 0.62, board[1] * 0.62, board[2] * 0.62];
            t.quad_behind(
                [
                    p(x0, deck, z0 + 1.0),
                    p(x0 + 1.0, deck, z0 + 1.0),
                    p(x0 + 1.0, deck - 0.10, z0 + 1.0),
                    p(x0, deck - 0.10, z0 + 1.0),
                ],
                shade(V3::new(0.0, 0.0, 1.0), fa, occ * 0.6),
            );
            t.quad_behind(
                [
                    p(x0 + 1.0, deck, z0),
                    p(x0 + 1.0, deck, z0 + 1.0),
                    p(x0 + 1.0, deck - 0.10, z0 + 1.0),
                    p(x0 + 1.0, deck - 0.10, z0),
                ],
                shade(V3::new(1.0, 0.0, 0.0), fa, occ * 0.6),
            );
            // Joint coping, for the same reason the wall cap has one:
            // each tile reads the seabed under its own centre, so two
            // boards meeting at a tile edge are a hair apart in height
            // and the fascia in that step drew a dark line across the
            // pier at every joint. Facing it with the boards' own colour
            // carries the deck over the step instead.
            for (ex, ez) in [(1i32, 0i32), (0, 1)] {
                if open(ex, ez) {
                    continue;
                }
                let (ax, az) = (x0 + ex as f32, z0 + ez as f32);
                let (bx, bz) = (x0 + 1.0, z0 + 1.0);
                t.quad(
                    [
                        p(ax, deck, az),
                        p(bx, deck, bz),
                        p(bx, deck - 0.06, bz),
                        p(ax, deck - 0.06, az),
                    ],
                    shade(up, board, occ * 0.6),
                );
            }
            // Pylons.
            //
            // On the open edges of the jetty, not on a lattice through
            // the middle: a post under the centre of a deck tile is
            // hidden by the deck above it, which is why the pier looked
            // like it was floating. They are carried well below the
            // waterline too, so they read as driven into the seabed
            // rather than resting on the surface.
            let post = [board[0] * 0.46, board[1] * 0.44, board[2] * 0.42];
            for (ex, ez) in [(1i32, 0i32), (0, 1), (-1, 0), (0, -1)] {
                if !open(ex, ez) {
                    continue;
                }
                // Two per open edge, set in from the corners, and only
                // every other tile along a run so a long pier is not a
                // fence.
                for side in [0.26f32, 0.74] {
                    let (pxc, pzc) = if ex != 0 {
                        (x0 + 0.5 + ex as f32 * 0.42, z0 + side)
                    } else {
                        (x0 + side, z0 + 0.5 + ez as f32 * 0.42)
                    };
                    if (wx * 2 + wy * 3 + (side * 10.0) as i32) % 2 != 0 {
                        continue;
                    }
                    let r = 0.085;
                    for (ax, az, bx2, bz2, nx, nz) in [
                        (-r, -r, r, -r, 0.0f32, -1.0f32),
                        (r, -r, r, r, 1.0, 0.0),
                        (r, r, -r, r, 0.0, 1.0),
                        (-r, r, -r, -r, -1.0, 0.0),
                    ] {
                        t.quad(
                            [
                                p(pxc + ax, deck - 0.06, pzc + az),
                                p(pxc + bx2, deck - 0.06, pzc + bz2),
                                p(pxc + bx2, gy - 0.62, pzc + bz2),
                                p(pxc + ax, gy - 0.62, pzc + az),
                            ],
                            shade(V3::new(nx, 0.0, nz), post, occ * 0.45),
                        );
                    }
                }
            }
        }

        // ---- pitched roof ------------------------------------------
        //
        // Height rises with distance into the roof mass, so a run of
        // roof tiles forms a ridge and the ends hip down automatically.
        // Drawing each one as its own box is what made them read as a
        // row of pyramids.
        if is_roof {
            let rf = |ex: i32, ez: i32| matches!(tiles[at(dx + ex, dy + ez)], Tile::Roof);
            // Depth: 1 at the eaves, 2 one tile in. Enough for the two
            // and three tile wide houses this world builds.
            let depth = |ex: i32, ez: i32| -> f32 {
                if !rf(ex, ez) {
                    return 0.0;
                }
                let inner = rf(ex + 1, ez) && rf(ex - 1, ez) && rf(ex, ez + 1) && rf(ex, ez - 1);
                if inner {
                    2.0
                } else {
                    1.0
                }
            };
            // Corner height is the mean depth of the four tiles meeting
            // there, which gives ridges along the middle and hips at the
            // ends without any special cases.
            let corner = |cx: i32, cz: i32| -> f32 {
                let d =
                    depth(cx - 1, cz - 1) + depth(cx, cz - 1) + depth(cx - 1, cz) + depth(cx, cz);
                gy + 1.30 + d * 0.5 * 0.34
            };
            let occ = shadowed(&occh, &at, radius, dx, dy, gy + 1.6, sun_dir, throw.soft);
            let tile_c = jit([0.42, 0.22, 0.18], wx, wy, 0x7101, 0.13);
            let y00 = corner(0, 0);
            let y10 = corner(1, 0);
            let y11 = corner(1, 1);
            let y01 = corner(0, 1);
            let hv = |uu: f32, vv: f32| {
                (y00 * (1.0 - uu) + y10 * uu) * (1.0 - vv) + (y01 * (1.0 - uu) + y11 * uu) * vv
            };
            // Eaves overhang the walls wherever the roof mass ends, which
            // is most of what separates a roof from a lid.
            const OH: f32 = 0.13;
            let ex0 = if rf(-1, 0) { 0.0 } else { -OH };
            let ex1 = if rf(1, 0) { 1.0 } else { 1.0 + OH };
            let ez0 = if rf(0, -1) { 0.0 } else { -OH };
            let ez1 = if rf(0, 1) { 1.0 } else { 1.0 + OH };
            let xa = |u: f32| x0 + ex0 + u * (ex1 - ex0);
            let za = |v: f32| z0 + ez0 + v * (ez1 - ez0);

            // Shingle courses across the slope. Alternate courses are
            // darkened so the roof bands even where two adjacent shingles
            // happen to jitter to the same colour.
            const NS: i32 = 4;
            let st2 = 1.0 / NS as f32;
            for sj in 0..NS {
                for si in 0..NS {
                    let u0 = si as f32 * st2;
                    let u1 = u0 + st2;
                    let v0 = sj as f32 * st2;
                    let v1 = v0 + st2;
                    let band = if (si + sj) % 2 == 0 { 1.0 } else { 0.90 };
                    let c0 = jit(tile_c, wx * 17 + si, wy * 17 + sj, 0x7102, 0.17);
                    let c = [c0[0] * band, c0[1] * band, c0[2] * band];
                    let a = (xa(u0), hv(u0, v0), za(v0));
                    let b = (xa(u1), hv(u1, v0), za(v0));
                    let cc2 = (xa(u1), hv(u1, v1), za(v1));
                    let d = (xa(u0), hv(u0, v1), za(v1));
                    let e1 = V3::new(b.0 - a.0, b.1 - a.1, b.2 - a.2);
                    let e2 = V3::new(d.0 - a.0, d.1 - a.1, d.2 - a.2);
                    let nrm = e2.cross(e1).norm();
                    t.quad(
                        [
                            p(a.0, a.1, a.2),
                            p(b.0, b.1, b.2),
                            p(cc2.0, cc2.1, cc2.2),
                            p(d.0, d.1, d.2),
                        ],
                        shade(nrm, c, occ),
                    );
                }
            }

            // Fascia board under each overhanging edge, so the eave has
            // thickness and throws a line of shade onto the wall.
            let fasc = [tile_c[0] * 0.45, tile_c[1] * 0.42, tile_c[2] * 0.40];
            for (fe, over) in [(true, ex1 > 1.0), (false, ez1 > 1.0)] {
                if !over {
                    continue;
                }
                let (n, a, b) = if fe {
                    (
                        V3::new(1.0, 0.0, 0.0),
                        (xa(1.0), za(0.0)),
                        (xa(1.0), za(1.0)),
                    )
                } else {
                    (
                        V3::new(0.0, 0.0, 1.0),
                        (xa(0.0), za(1.0)),
                        (xa(1.0), za(1.0)),
                    )
                };
                let (ya, yb) = if fe { (y10, y11) } else { (y01, y11) };
                t.quad(
                    [
                        p(a.0, ya, a.1),
                        p(b.0, yb, b.1),
                        p(b.0, yb - 0.09, b.1),
                        p(a.0, ya - 0.09, a.1),
                    ],
                    shade(n, fasc, occ * 0.8),
                );
            }

            // Ridge cap: a capping beam along whichever tile edge sits
            // highest. On a hipped roof that traces the ridge and the
            // hips with no special cases, because the hips *are* the
            // locally highest edges.
            let peak = y00.max(y10).max(y11).max(y01);
            let ridge = jit([0.33, 0.18, 0.15], wx, wy, 0x7104, 0.10);
            for (pa, pb, ya, yb) in [
                ((x0, z0), (x0 + 1.0, z0), y00, y10),
                ((x0 + 1.0, z0), (x0 + 1.0, z0 + 1.0), y10, y11),
                ((x0 + 1.0, z0 + 1.0), (x0, z0 + 1.0), y11, y01),
                ((x0, z0 + 1.0), (x0, z0), y01, y00),
            ] {
                if ya < peak - 0.02 || yb < peak - 0.02 {
                    continue;
                }
                // Straddle the edge: a narrow gable both sides of it.
                let nx2 = (pb.1 - pa.1) * 0.055;
                let nz2 = -(pb.0 - pa.0) * 0.055;
                for s in [-1.0f32, 1.0] {
                    t.quad(
                        [
                            p(pa.0, ya + 0.055, pa.1),
                            p(pb.0, yb + 0.055, pb.1),
                            p(pb.0 + nx2 * s, yb - 0.01, pb.1 + nz2 * s),
                            p(pa.0 + nx2 * s, ya - 0.01, pa.1 + nz2 * s),
                        ],
                        shade(V3::new(nx2 * s, 0.5, nz2 * s).norm(), ridge, occ * 0.85),
                    );
                }
            }

            // ---- chimney --------------------------------------------
            //
            // One per roof mass, anchored to the corner tile with no roof
            // to the north or west. That corner is unique for any
            // rectangular roof, so the stack lands in the same place
            // every frame without the renderer tracking building identity.
            if !rf(-1, 0) && !rf(0, -1) && r01(wx, wy, 0x7200) < 0.82 {
                chimney(t, x0 + 0.80, z0 + 0.80, hv(0.80, 0.80) - 0.06, occ, wx, wy);
            }
            // Gable walls under any open eave, so the roof sits on the
            // house instead of floating. Drawn at the wall line, not the
            // eave line, so the overhang still reads as an overhang.
            let wallc = jit([0.50, 0.45, 0.38], wx, wy, 0x7103, 0.10);
            for (ex, ez, nx, nz) in [(1i32, 0i32, 1.0f32, 0.0f32), (0, 1, 0.0, 1.0)] {
                if rf(ex, ez) {
                    continue;
                }
                let (ya, yb, pa, pb) = if ex == 1 {
                    (y10, y11, (x0 + 1.0, z0), (x0 + 1.0, z0 + 1.0))
                } else {
                    (y01, y11, (x0, z0 + 1.0), (x0 + 1.0, z0 + 1.0))
                };
                t.quad(
                    [
                        p(pa.0, ya, pa.1),
                        p(pb.0, yb, pb.1),
                        p(pb.0, gy, pb.1),
                        p(pa.0, gy, pa.1),
                    ],
                    shade(V3::new(nx, 0.0, nz), wallc, occ * 0.7),
                );
            }
        }

        // ---- loose stone --------------------------------------------
        //
        // A rock is one or more angular hulls sitting on the ground, not
        // a block of coursed masonry. Sending it through the wall
        // builder gave every rock the same flat top and the same brick
        // courses, which is why a boulder field read as a row of sheds.
        if is_rock {
            let stal = matches!(tl, Tile::Stalagmite);
            // Stones spill toward their neighbours rather than sitting
            // dead centre, so a cluster of rock tiles reads as an
            // outcrop and not as eggs in a carton.
            let cx = x0 + 0.5 + (r01(wx, wy, 0x5101) - 0.5) * 0.34;
            let cz = z0 + 0.5 + (r01(wx, wy, 0x5102) - 0.5) * 0.34;
            // Touching rock grows the hull, so adjacent tiles merge into
            // one mass instead of leaving a visible grid of gaps.
            let crowd = [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)]
                .iter()
                .filter(|(a, b)| is_boulder(tiles[at(dx + a, dy + b)]))
                .count() as f32;
            let wide = match tl {
                Tile::BigRock => 0.60,
                Tile::MediumRock => 0.52,
                Tile::Stalagmite => 0.26,
                _ => 0.44,
            };
            let rad = wide * (0.82 + 0.40 * r01(wx, wy, 0x5103)) * (1.0 + 0.10 * crowd);
            // Squat, and squatter still when the stone stands alone.
            // The ground mesh already rises under a rock tile, so a hull
            // as tall as the tile height stacks two lifts on top of each
            // other and a lone boulder comes out as a headstone. Mass
            // climbing with the crowd is also what lets a run of rock
            // tiles build into a crag instead of a line of lumps.
            let mass = if stal { 1.0 } else { 0.60 + 0.17 * crowd };
            let tall = th
                * mass
                * (if stal {
                    1.05
                } else {
                    0.58 + 0.36 * r01(wx, wy, 0x5104)
                });
            // Rounded or sharp, and most of a field is somewhere between.
            let sharp = if stal {
                0.95
            } else {
                (r01(wx, wy, 0x5105) * 1.35 - 0.12).clamp(0.0, 1.0)
            };
            // One lozenge for the whole outcrop, including the second
            // mass and the chips: they sit inside the main hull's own
            // shadow at any sun this world has, and a shadow per lump
            // would be three times the fill for an edge nobody can
            // pick out.
            //
            // Not for a stalagmite, which is the one loose stone the
            // terrain still raises a mound under, so the march already
            // throws its shadow: see `crag_h`.
            if !stal {
                cast_lozenge(sh, cx, cz, rad * 0.86, tall * 0.55, rad * 0.70, shadow);
            }
            let sides = 7;
            boulder(
                &mut t,
                &cam,
                V3::new(cx, gy, cz),
                rad,
                tall,
                sharp,
                sides,
                h2(wx, wy, 0x5110),
                base,
                occ,
                &shade,
            );
            // A second mass leaning on the first on the bigger stones,
            // so a boulder is a broken lump rather than one tidy cone.
            if !stal && r01(wx, wy, 0x5106) < 0.55 {
                let a = r01(wx, wy, 0x5107) * TAU;
                let d = rad * (0.55 + 0.30 * r01(wx, wy, 0x5108));
                let (sx, sz) = (cx + a.cos() * d, cz + a.sin() * d);
                boulder(
                    &mut t,
                    &cam,
                    V3::new(sx, ground(sx, sz).0, sz),
                    rad * 0.62,
                    tall * (0.45 + 0.28 * r01(wx, wy, 0x5109)),
                    (sharp + 0.25).min(1.0),
                    6,
                    h2(wx, wy, 0x5111),
                    [base[0] * 0.93, base[1] * 0.94, base[2] * 0.97],
                    occ,
                    &shade,
                );
            }
            // Spalled chips around the foot.
            if !stal {
                for k in 0..3 {
                    if r01(wx * 7 + k, wy * 7, 0x510A) < 0.55 {
                        continue;
                    }
                    let a = (k as f32 / 3.0 + r01(wx, wy, 0x510B)) * TAU;
                    let d = rad * (1.05 + 0.75 * r01(wx + k, wy, 0x510C));
                    let (sx, sz) = (cx + a.cos() * d, cz + a.sin() * d);
                    boulder(
                        &mut t,
                        &cam,
                        V3::new(sx, ground(sx, sz).0, sz),
                        0.06 + 0.08 * r01(wx, wy + k, 0x510D),
                        0.07 + 0.12 * r01(wx - k, wy, 0x510E),
                        0.8,
                        4,
                        h2(wx * 3 + k, wy * 3, 0x5112),
                        [base[0] * 0.84, base[1] * 0.85, base[2] * 0.90],
                        occ,
                        &shade,
                    );
                }
            }
        }

        if is_cactus {
            // Off-centre for the same reason trunks are: a stand of
            // cacti on tile centres is a grid of fenceposts.
            let cx = x0 + 0.5 + (r01(wx, wy, 0x6201) - 0.5) * 0.46;
            let cz = z0 + 0.5 + (r01(wx, wy, 0x6202) - 0.5) * 0.46;
            let gy = ground(cx, cz).0;
            // `th` is what `solid_h` already told the shadow field this
            // tile is worth, so the plant and its shadow cannot
            // disagree about how tall it is.
            let tall = th * (0.78 + 0.44 * r01(wx, wy, 0x6203));
            cactus(
                &mut t,
                &cam,
                V3::new(cx, gy, cz),
                tall,
                h2(wx, wy, 0x6204),
                occ,
                &shade,
            );
            cast_lozenge(sh, cx, cz, 0.13, tall, 0.11, shadow);
        }

        if is_tree(tl) {
            // Trunks stand off-centre, so a stand of trees is not a grid
            // of fenceposts.
            let cx = x0 + 0.5 + (r01(wx, wy, 0x6001) - 0.5) * 0.42;
            let cz = z0 + 0.5 + (r01(wx, wy, 0x6002) - 0.5) * 0.42;
            // Species is chosen from the neighbourhood as well as the
            // hash: palms want a beach behind them and firs want the
            // high ground, and a palm in a pine wood reads as a bug.
            let mut sandy = false;
            let mut cold = false;
            for (a, b) in [(-2i32, 0i32), (2, 0), (0, -2), (0, 2), (-1, -1), (1, 1)] {
                match tiles[at(dx + a, dy + b)] {
                    Tile::Sand | Tile::Seabed => sandy = true,
                    Tile::Mountain | Tile::MountainSnow => cold = true,
                    _ => {}
                }
            }
            let tundra = matches!(world.dim, Dimension::Surface)
                && crate::world::cached_biome_at(wx, wy, world.seed) == Biome::Tundra;
            let kind = tree_kind(wx, wy, sandy, cold, tundra);
            // Per-instance variation. Everything below scales off these
            // four, so no two trees of one species share a silhouette.
            let hs = 0.78 + 0.56 * r01(wx, wy, 0x6003);
            let rs = 0.82 + 0.44 * r01(wx, wy, 0x6006);
            let la = r01(wx, wy, 0x6007) * TAU;
            let lean = 0.10 + 0.16 * r01(wx, wy, 0x6008);
            // A flock that has just left it sets it rocking.
            let (kx, kz) = shakes.iter().find(|s| s.0 == wx && s.1 == wy).map_or((0.0, 0.0), |s| s.2);
            let (lx, lz) = (la.cos() * lean + kx, la.sin() * lean + kz);
            let hue = (r01(wx, wy, 0x6104) - 0.5) * 0.11;
            // Stunted by the cold: half height in the tundra.
            let tall = hs
                * if tundra { 0.5 } else { 1.0 }
                * match kind {
                    Tree::Conifer => 1.95,
                    Tree::Broadleaf => 1.45,
                    Tree::Birch => 1.75,
                    Tree::Dead => 1.35,
                    Tree::Palm => 1.90,
                    Tree::Bush => 0.62,
                };
            // Canopy occlusion has to be sampled at the canopy, not at the
            // roots. Testing the whole tree at ground height put every
            // tree standing near a wall or a bank into full shadow, so the
            // leaves rendered at ambient only and the tree read as a bare
            // stump - except near the edge of the sampled window, where
            // the shadow ray marched out of bounds and gave up.
            let occ_leaf = shadowed(&occh, &at, radius, dx, dy, gy + tall * 0.85, sun_dir, throw.soft);
            // What the crown looks like to the sun: one ball standing
            // in for the whole canopy, at the height of its mass rather
            // than of its tip, and leaning the way the tree leans. A
            // bare tree lets most of the light past, so its shadow is
            // a hint rather than a hole.
            let (crown_y, crown_r, thick) = match kind {
                Tree::Conifer => (tall * 0.56, 0.46 * rs, 1.0),
                Tree::Broadleaf => (tall * 0.80, 0.70 * rs, 1.0),
                Tree::Birch => (tall * 0.76, 0.50 * rs, 0.92),
                Tree::Dead => (tall * 0.62, 0.34 * rs, 0.50),
                Tree::Palm => (tall * 0.98, 0.76 * rs, 0.72),
                Tree::Bush => (tall * 0.68, 0.40 * rs, 1.0),
            };
            let cf = (crown_y / tall) * (crown_y / tall);
            cast_lozenge(
                sh,
                cx + lx * cf,
                cz + lz * cf,
                0.20 * rs,
                crown_y,
                crown_r,
                shadow * thick,
            );
            let bark = match kind {
                Tree::Birch => jit([0.80, 0.75, 0.63], wx, wy, 0x6004, 0.07),
                Tree::Dead => jit([0.37, 0.31, 0.25], wx, wy, 0x6004, 0.14),
                Tree::Palm => jit([0.48, 0.37, 0.24], wx, wy, 0x6004, 0.14),
                _ => jit([0.33, 0.23, 0.15], wx, wy, 0x6004, 0.18),
            };
            // Foliage cast. One green is what made the old canopy read
            // as AstroTurf: a wood wants a yellow-green and a blue-green
            // next to the ordinary one, and the odd tree already
            // turning. Conifers get the cool half only, because a fir in
            // autumn colours reads as a bug rather than as a season.
            let cast = if kind == Tree::Conifer {
                match h2(wx, wy, 0x6105) % 4 {
                    0 => [0.84, 0.96, 1.12],
                    1 => [1.10, 1.02, 0.86],
                    2 => [0.92, 1.06, 0.94],
                    _ => [1.0, 1.0, 1.0],
                }
            } else {
                match h2(wx, wy, 0x6105) % 12 {
                    0..=3 => [1.0, 1.0, 1.0],
                    4..=5 => [1.18, 1.03, 0.76],
                    6..=7 => [0.80, 0.95, 1.14],
                    8 => [0.90, 1.12, 0.88],
                    9 => [1.34, 1.06, 0.62],
                    10 => [1.80, 1.14, 0.44],
                    _ => [1.40, 1.00, 0.62],
                }
            };
            let tint = |k: i32, l: [f32; 3]| {
                let c = jit(l, wx * 3 + k, wy * 3, 0x6103, 0.11);
                [
                    (c[0] * cast[0]).min(1.0),
                    (c[1] * cast[1]).min(1.0),
                    (c[2] * cast[2]).min(1.0),
                ]
            };
            let foot = V3::new(cx, gy, cz);
            // Point on the trunk axis at height fraction `f`, carrying
            // the lean quadratically so the base stays planted.
            let ax = |f: f32| V3::new(cx + lx * f * f, gy + tall * f, cz + lz * f * f);

            match kind {
                Tree::Conifer => {
                    // Root flare, then a long taper. One box of constant
                    // width is what made the old trunk read as dowel.
                    limb(
                        &mut t,
                        &cam,
                        foot,
                        ax(0.13),
                        0.125 * rs,
                        0.072 * rs,
                        4,
                        bark,
                        occ,
                        &shade,
                    );
                    limb(
                        &mut t,
                        &cam,
                        ax(0.13),
                        ax(1.0),
                        0.072 * rs,
                        0.014,
                        4,
                        bark,
                        occ,
                        &shade,
                    );
                    let nt = 5;
                    let dark = [0.11 + hue * 0.3, 0.27 + hue, 0.14 - hue * 0.3];
                    for k in 0..nt {
                        let f = k as f32 / (nt - 1) as f32;
                        let c0 = ax(0.24 + 0.68 * f);
                        let rad =
                            0.56 * rs * (1.0 - 0.68 * f) * (0.86 + 0.28 * hf(wx + k, wy, 0x6102));
                        let lit = 1.0 + 0.16 * f;
                        bough(
                            &mut t,
                            &cam,
                            c0,
                            rad,
                            tall * (0.30 - 0.11 * f),
                            6,
                            h2(wx, wy, 0x6110 + k as u32),
                            tint(k, [dark[0] * lit, dark[1] * lit, dark[2] * lit]),
                            occ_leaf * (1.0 - 0.22 * f),
                            true,
                            &shade,
                        );
                    }
                }
                Tree::Broadleaf => {
                    let fkf = 0.38 + 0.10 * r01(wx, wy, 0x6009);
                    limb(
                        &mut t,
                        &cam,
                        foot,
                        ax(0.12),
                        0.17 * rs,
                        0.105 * rs,
                        5,
                        bark,
                        occ,
                        &shade,
                    );
                    limb(
                        &mut t,
                        &cam,
                        ax(0.12),
                        ax(fkf),
                        0.105 * rs,
                        0.075 * rs,
                        5,
                        bark,
                        occ,
                        &shade,
                    );
                    // A real fork: boughs out of one point, each
                    // carrying its own mass of leaves, so the crown is
                    // attached to the tree instead of balanced on it.
                    let fk = ax(fkf);
                    let nb = 3;
                    let green = [0.16 + hue * 0.5, 0.36 + hue, 0.15 - hue * 0.4];
                    for k in 0..nb {
                        let a = (k as f32 / nb as f32 + r01(wx, wy, 0x600A)) * TAU;
                        let out = 0.36 * rs * (0.65 + 0.70 * hf(wx, wy + k, 0x600B));
                        let tip = V3::new(
                            fk.x + a.cos() * out + lx * 0.35,
                            gy + tall * (0.70 + 0.15 * hf(wx + k, wy, 0x600C)),
                            fk.z + a.sin() * out + lz * 0.35,
                        );
                        limb(
                            &mut t,
                            &cam,
                            fk,
                            tip,
                            0.07 * rs,
                            0.03 * rs,
                            4,
                            bark,
                            occ,
                            &shade,
                        );
                        blob(
                            &mut t,
                            &cam,
                            V3::new(tip.x, tip.y + 0.13 * rs, tip.z),
                            0.52 * rs * (0.82 + 0.36 * hf(wx + k, wy + k, 0x600D)),
                            0.36 * rs,
                            6,
                            h2(wx, wy, 0x6120 + k as u32),
                            tint(k, green),
                            occ_leaf,
                            &shade,
                        );
                    }
                    // Cap mass over the fork, closing the hole the
                    // boughs leave in the middle of the crown.
                    blob(
                        &mut t,
                        &cam,
                        V3::new(fk.x + lx * 0.4, gy + tall * 0.94, fk.z + lz * 0.4),
                        0.46 * rs,
                        0.30 * rs,
                        6,
                        h2(wx, wy, 0x6124),
                        tint(7, [green[0] * 1.14, green[1] * 1.12, green[2] * 1.10]),
                        occ_leaf * 0.8,
                        &shade,
                    );
                }
                Tree::Birch => {
                    // Banded bark from stacked segments with their own
                    // tone. Cheaper than painting marks on, and at this
                    // pixel size it reads the same.
                    for k in 0..4 {
                        let f0 = k as f32 * 0.17;
                        let d = if hf(wx + k, wy, 0x600E) < 0.38 {
                            0.64
                        } else {
                            1.0
                        };
                        limb(
                            &mut t,
                            &cam,
                            ax(f0),
                            ax(f0 + 0.17),
                            0.082 * rs * (1.0 - f0 * 0.5),
                            0.082 * rs * (1.0 - (f0 + 0.17) * 0.5),
                            4,
                            [bark[0] * d, bark[1] * d, bark[2] * d],
                            occ,
                            &shade,
                        );
                    }
                    limb(
                        &mut t,
                        &cam,
                        ax(0.68),
                        ax(0.96),
                        0.045 * rs,
                        0.014,
                        4,
                        bark,
                        occ,
                        &shade,
                    );
                    // Narrow upright crown: masses stacked, not balled,
                    // which is what gives a birch its slim read next to
                    // the broadleaf beside it.
                    let green = [0.27 + hue, 0.45 + hue, 0.17 - hue * 0.4];
                    let nm = 3;
                    for k in 0..nm {
                        let c0 = ax(0.60 + 0.18 * k as f32);
                        blob(
                            &mut t,
                            &cam,
                            V3::new(
                                c0.x + (hf(wx + k, wy, 0x600F) - 0.5) * 0.22,
                                c0.y,
                                c0.z + (hf(wx, wy + k, 0x6010) - 0.5) * 0.22,
                            ),
                            0.42 * rs * (1.16 - 0.22 * k as f32),
                            0.28 * rs,
                            6,
                            h2(wx, wy, 0x6130 + k as u32),
                            tint(k, green),
                            occ_leaf * (1.0 - 0.1 * k as f32),
                            &shade,
                        );
                    }
                }
                Tree::Dead => {
                    limb(
                        &mut t,
                        &cam,
                        foot,
                        ax(0.16),
                        0.18 * rs,
                        0.10 * rs,
                        5,
                        bark,
                        occ,
                        &shade,
                    );
                    let fkf = 0.42;
                    limb(
                        &mut t,
                        &cam,
                        ax(0.16),
                        ax(fkf),
                        0.10 * rs,
                        0.07 * rs,
                        4,
                        bark,
                        occ,
                        &shade,
                    );
                    // Snapped leader: the trunk ends in a break rather
                    // than tapering politely to nothing.
                    limb(
                        &mut t,
                        &cam,
                        ax(fkf),
                        ax(fkf + 0.22 + 0.2 * r01(wx, wy, 0x6011)),
                        0.07 * rs,
                        0.022,
                        4,
                        bark,
                        occ,
                        &shade,
                    );
                    let fk = ax(fkf);
                    let nb = 4;
                    for k in 0..nb {
                        let a = (k as f32 / nb as f32 + r01(wx, wy, 0x6012)) * TAU;
                        let out = 0.44 * rs * (0.55 + 0.85 * hf(wx + k, wy, 0x6013));
                        let rise = tall * (0.24 + 0.32 * hf(wx, wy + k, 0x6014));
                        let (ca, sa) = (a.cos(), a.sin());
                        let mid = V3::new(
                            fk.x + ca * out * 0.58,
                            fk.y + rise * 0.62,
                            fk.z + sa * out * 0.58,
                        );
                        let tip = V3::new(fk.x + ca * out, fk.y + rise, fk.z + sa * out);
                        limb(
                            &mut t,
                            &cam,
                            fk,
                            mid,
                            0.080 * rs,
                            0.050 * rs,
                            3,
                            bark,
                            occ,
                            &shade,
                        );
                        limb(
                            &mut t,
                            &cam,
                            mid,
                            tip,
                            0.050 * rs,
                            0.018,
                            3,
                            bark,
                            occ,
                            &shade,
                        );
                        if k % 2 == 0 {
                            let twig = V3::new(
                                mid.x - sa * out * 0.40,
                                mid.y + rise * 0.30,
                                mid.z + ca * out * 0.40,
                            );
                            limb(
                                &mut t,
                                &cam,
                                mid,
                                twig,
                                0.038 * rs,
                                0.012,
                                3,
                                bark,
                                occ,
                                &shade,
                            );
                        }
                    }
                }
                Tree::Palm => {
                    // The bend is most of the read. A straight palm
                    // looks like a brush standing on its handle.
                    let ba = r01(wx, wy, 0x6015) * TAU;
                    let bend = 0.34 + 0.26 * r01(wx, wy, 0x6016);
                    let (bx, bz) = (ba.cos() * bend, ba.sin() * bend);
                    let seg = |f: f32| V3::new(cx + bx * f * f, gy + tall * f, cz + bz * f * f);
                    let ns = 4;
                    for k in 0..ns {
                        let f0 = k as f32 / ns as f32;
                        let f1 = (k + 1) as f32 / ns as f32;
                        // Ringed trunk, from the per-segment tone.
                        let d = 0.86 + 0.26 * hf(wx + k, wy, 0x6017);
                        limb(
                            &mut t,
                            &cam,
                            seg(f0),
                            seg(f1),
                            0.10 * rs * (1.0 - 0.42 * f0),
                            0.10 * rs * (1.0 - 0.42 * f1),
                            4,
                            [bark[0] * d, bark[1] * d, bark[2] * d],
                            occ,
                            &shade,
                        );
                    }
                    let crown = seg(1.0);
                    let nf = 8;
                    let green = [0.22 + hue, 0.43 + hue, 0.17 - hue * 0.4];
                    for k in 0..nf {
                        let a = (k as f32 / nf as f32 + r01(wx, wy, 0x6018)) * TAU;
                        let (sa, ca) = a.sin_cos();
                        let ln = 0.96 * rs * (0.78 + 0.44 * hf(wx + k, wy, 0x6019));
                        // Arch up then droop: two panels, so the frond
                        // is a curve rather than a kink.
                        let m = V3::new(
                            crown.x + ca * ln * 0.46,
                            crown.y + 0.24 * rs,
                            crown.z + sa * ln * 0.46,
                        );
                        let e = V3::new(crown.x + ca * ln, crown.y - 0.32 * rs, crown.z + sa * ln);
                        let off = |pp: V3, w: f32| {
                            (
                                V3::new(pp.x - sa * w, pp.y, pp.z + ca * w),
                                V3::new(pp.x + sa * w, pp.y, pp.z - ca * w),
                            )
                        };
                        let (a0, b0) = off(crown, 0.028);
                        let (a1, b1) = off(m, 0.19 * rs);
                        let (a2, b2) = off(e, 0.055 * rs);
                        let fc = tint(k, green);
                        sheet(&mut t, &cam, &[a0, a1, b1, b0], fc, occ_leaf, &shade);
                        sheet(
                            &mut t,
                            &cam,
                            &[a1, a2, b2, b1],
                            [fc[0] * 0.88, fc[1] * 0.92, fc[2] * 0.88],
                            occ_leaf,
                            &shade,
                        );
                    }
                }
                Tree::Bush => {
                    limb(
                        &mut t,
                        &cam,
                        foot,
                        ax(0.55),
                        0.055 * rs,
                        0.028 * rs,
                        3,
                        bark,
                        occ,
                        &shade,
                    );
                    let green = [0.19 + hue, 0.38 + hue, 0.15 - hue * 0.4];
                    let nm = 3;
                    for k in 0..nm {
                        let a = (k as f32 / nm as f32 + r01(wx, wy, 0x601A)) * TAU;
                        let d = if nm == 1 { 0.0 } else { 0.20 * rs };
                        blob(
                            &mut t,
                            &cam,
                            V3::new(
                                cx + a.cos() * d,
                                gy + tall * (0.62 + 0.26 * hf(wx + k, wy, 0x601B)),
                                cz + a.sin() * d,
                            ),
                            0.38 * rs,
                            0.22 * rs,
                            6,
                            h2(wx, wy, 0x6140 + k as u32),
                            tint(k, green),
                            occ_leaf,
                            &shade,
                        );
                    }
                }
            }
        }

        if dx == 0 && dy == 0 {
            // The player, built from the same figure as everyone else.
            // He used to be a red box with a smaller pale box on top,
            // which was fine while he was the only person in the world
            // and became the odd one out the moment he was not.
            //
            // His own motion is real, so none of `folk_at`'s wandering
            // applies: the offset is the slide between tiles the input
            // layer already hands over, the facing is the way he is
            // pointed, and the stride is driven by how fast that slide
            // is going.
            let walk_at = |x: f32, z: f32| stand(x, z, x.floor() as i32, z.floor() as i32);
            let site = Site {
                cam: &cam,
                shade: &shade,
                ground: &walk_at,
                cx: x0 + 0.5,
                cz: z0 + 0.5,
                gy: walk_at(x0 + 0.5 + slx, z0 + 0.5 + slz),
                wx,
                wy,
                occ: occ * 0.4,
                wave,
                detail: true,
                throw,
                // The player's shadow is thrown separately, after the
                // props: see below. Zero here or it lands twice.
                shadow: 0.0,
                turn: SOUTH,
            };
            let fl = (slx * slx + slz * slz).sqrt();
            // Facing, in order of what is actually known: the way he
            // is sliding, else the way the rod is pointed, else south
            // at the camera. There is no general facing in `Marks` and
            // this is not the place to add one.
            let face = match (fl > 1e-3, marks.cast) {
                (true, _) => (slx / fl, slz / fl),
                (false, Some(cv)) => {
                    let (fx, fz) = cv.facing;
                    let m = (((fx * fx + fz * fz) as f32).sqrt()).max(1.0);
                    (fx as f32 / m, fz as f32 / m)
                }
                _ => (0.0, 1.0),
            };
            site.person(
                &mut *t,
                &mut Mesh::default(),
                &Folk {
                    off: (slx, slz),
                    face,
                    // Stride off the slide, so he walks when he walks.
                    // `slide` runs 1 to 0 across a step, so the phase
                    // has to be read off its magnitude rather than
                    // integrated: there is no state to integrate with.
                    step: (1.0 - fl) * std::f32::consts::PI * 2.0,
                    gait: (fl * 3.0).min(1.0),
                    tall: FOLK_H,
                    build: 1.0,
                    tunic: [0.72, 0.29, 0.25],
                    trouser: [0.26, 0.23, 0.22],
                    skin: [0.84, 0.72, 0.56],
                    // Fixed, and the one figure in the world that
                    // never rerolls: the player has to be the same
                    // person in every town he walks into.
                    hair: [0.24, 0.15, 0.09],
                    // Cropped, not a mop. He is the one figure the
                    // player looks at every frame, and the mop takes
                    // the brow with it: on him it is worth the pixel
                    // of face the shorter cut leaves showing.
                    cut: 1,
                    beard: 0,
                    hat: None,
                    // Always, and it is the one thing that picks him
                    // out of a crowd he is otherwise cut from: every
                    // other pack in the world is on someone standing
                    // still.
                    pack: Some(([0.33, 0.25, 0.17], [0.52, 0.44, 0.32])),
                    // The player's own tackle is drawn after the
                    // objects, out of `marks.cast`, and is a great
                    // deal more than a stick: see the rod section.
                    kit: Kit::None,
                    work: 0.0,
                },
            );
        }
    };
    let no = oorder.len().div_ceil(BLOCK);
    let mut omeshes = meshes(std::mem::take(&mut pool.o), no);
    let mut shmeshes = meshes(std::mem::take(&mut pool.sh), no);
    let mut glmeshes = meshes(std::mem::take(&mut pool.gl), no);
    let build_o = || {
        omeshes
            .par_iter_mut()
            .zip(shmeshes.par_iter_mut())
            .zip(glmeshes.par_iter_mut())
            .zip(oorder.par_chunks(BLOCK))
            .for_each(|(((m, sh), gl), blk)| {
                m.reset();
                sh.reset();
                gl.reset();
                for &(dx, dy) in blk {
                    object(m, sh, gl, dx, dy);
                }
                m.seal(fill_bands);
                sh.seal(shadow_bands);
            });
    };
    // Scatter and props are built while the ground is rasterised: the
    // builds read nothing the framebuffer holds, and overlapping them
    // fills the pool's idle tails between passes.
    rayon::join(|| t.fill(&gmeshes), || rayon::join(build_s, build_o));
    lap("ground+builds");
    t.fill(&smeshes);
    lap("scatter");
    // Shadows go down after the ground and the scatter and before the
    // props, which is what keeps a shadow off the thing that threw it:
    // the props are opaque and drawn afterwards, so the rule costs
    // nothing but the ordering.
    t.shadow(&shmeshes, shadow_mul);

    lap("castshadow");
    t.fill(&omeshes);
    if glmeshes.iter().any(|m| !m.v.is_empty()) {
        t.fill(&glmeshes);
    }

    // The player's shadow goes down *after* the props rather than with
    // them, and it is the one exception worth the second pass. The only
    // surface in the game that someone stands on which is an object
    // rather than terrain is a jetty deck, and a jetty is where a
    // fishing game is played: thrown with the rest, their shadow landed
    // on the water under the planks and the planks were drawn over it.
    if sun_up > 0.02 {
        let (pcx, pcz) = (0.5 + slx, 0.5 + slz);
        let mut sh = Mesh::default();
        footprint(
            &mut sh,
            &cam,
            &|x, z| stand(x, z, x.floor() as i32, z.floor() as i32),
            throw,
            (pcx, pcz),
            0.15,
            0.52,
            0.12,
            sun_up * 0.9,
        );
        t.shadow(std::slice::from_ref(&sh), shadow_mul);
    }

    lap("objects");
    if surface {
        let bobber = marks.cast.and_then(|cv| {
            let age = phase - cv.flew_at - FLIGHT;
            (cv.charge.is_none() && age >= 0.0).then(|| {
                (
                    (cv.bobber.0 - player.0) as f32 + 0.5,
                    (cv.bobber.1 - player.1) as f32 + 0.5,
                    age,
                )
            })
        });
        let look = fauna::Look {
            ground: &|x, z| ground(x, z).0,
            light: shade(V3::new(0.35, 0.8, 0.45).norm(), [1.0; 3], 0.0),
            bobber,
        };
        fauna::draw(&fenv, &mut t, &look);
        lap("fauna");
    }
    // ---- rod, line and bobber -----------------------------------------
    //
    // The cast used to live entirely in a text panel. Putting the tackle
    // into the world means the player watches the water they are actually
    // fishing, which is most of the point of having a world to look at.
    if let Some(cv) = marks.cast {
        let pr = |x: f32, y: f32, z: f32| cam.project(V3::new(x, y, z));
        // Everything here is a thin stick seen from a fixed camera, so a
        // billboarded quad along the camera's right is both cheaper and
        // more legible than a prism: a rod a centimetre thick would
        // otherwise vanish between pixels at some angles.
        // Thickened in *screen* space, perpendicular to the segment's own
        // direction. Billboarding along the camera's right instead leaves
        // a gap at every joint when the line runs diagonally, which turned
        // the monofilament into a dashed line. `w` is a half-width in
        // rendered pixels, which is also the only unit that makes sense
        // for something this thin.
        let strut =
            |t: &mut Target, a: (f32, f32, f32), b: (f32, f32, f32), w: f32, c: [f32; 3]| {
                let (ax, ay, az) = pr(a.0, a.1, a.2);
                let (bx, by, bz) = pr(b.0, b.1, b.2);
                let (ex, ey) = (bx - ax, by - ay);
                let l = (ex * ex + ey * ey).sqrt().max(1e-4);
                let (nx, ny) = (-ey / l * w, ex / l * w);
                t.quad(
                    [
                        (ax + nx, ay + ny, az),
                        (bx + nx, by + ny, bz),
                        (bx - nx, by - ny, bz),
                        (ax - nx, ay - ny, az),
                    ],
                    c,
                );
            };

        let (phx, phz) = (0.5 + slx, 0.5 + slz);
        let pgy = stand(phx, phz, phx.floor() as i32, phz.floor() as i32);
        let fl = ((cv.facing.0 * cv.facing.0 + cv.facing.1 * cv.facing.1) as f32)
            .sqrt()
            .max(1.0);
        let (fdx, fdz) = (cv.facing.0 as f32 / fl, cv.facing.1 as f32 / fl);

        // How long ago the line was released, in ticks. Zero and below
        // while winding up, because nothing has been thrown yet.
        let age = (phase - cv.flew_at).max(0.0);
        // How far through the throw the bobber is, 0 at the rod tip and
        // 1 the moment it hits the water.
        let fly = (age / FLIGHT).clamp(0.0, 1.0) as f32;

        // Wind-up pulls the tip back over the shoulder and the release
        // whips it forward, so the rod reads as loaded rather than as a
        // stick glued to the player.
        //
        // The whip is the back half of that: at the instant of release
        // the rod is still unloading, so it carries on past where it
        // rests and springs back over the flight. Without it the tip
        // snaps to the resting angle on the frame the line goes out and
        // the throw looks like the bobber was dropped.
        let ang = match cv.charge {
            Some(c) => -0.50 + 1.70 * c,
            None => 0.78 + 0.46 * (1.0 - fly) * (1.0 - fly),
        };
        let (sa, ca) = ang.sin_cos();
        // Held out to one side, the way anyone actually holds a rod.
        // Pointing it straight down the facing axis put it exactly
        // behind its own line from this camera, and the two merged into
        // a single streak.
        const LEAN: f32 = 0.62;
        let (ls, lc) = LEAN.sin_cos();
        let (rdx, rdz) = (fdx * lc - fdz * ls, fdx * ls + fdz * lc);
        let hand = (phx + rdx * 0.16, pgy + 0.43, phz + rdz * 0.16);
        const RL: f32 = 1.35;
        // Point `u` of the way up the blank, 0 at the butt, 1 at the tip.
        let along = |u: f32| {
            (
                hand.0 + rdx * RL * sa * u,
                hand.1 + RL * ca * u,
                hand.2 + rdz * RL * sa * u,
            )
        };
        let tip = along(1.0);
        // Cork grip, then a tapering blank.
        // Widths are in tiles, and one tile is about fifteen rendered
        // pixels, so a realistically thin rod would be a third of a pixel
        // wide and simply alias away. These are sized to read.
        // A real blank is near-black, which against a dark deck at this
        // resolution is no rod at all. Lifted to a pewter grey with a
        // lighter edge so the silhouette survives.
        strut(&mut t, along(0.0), along(0.16), 1.9, [0.46, 0.33, 0.20]);
        // Reel seat, just enough of a lump to say which end you hold.
        strut(&mut t, along(0.16), along(0.24), 2.6, [0.30, 0.31, 0.34]);
        for k in 0..4 {
            let (u0, u1) = (0.24 + 0.19 * k as f32, 0.24 + 0.19 * (k + 1) as f32);
            let w = 1.5 - 0.22 * k as f32;
            let v = 0.52 - 0.045 * k as f32;
            strut(&mut t, along(u0), along(u1), w, [v, v * 0.95, v * 1.02]);
            strut(
                &mut t,
                along(u0),
                along(u1),
                w * 0.38,
                [v * 1.5, v * 1.5, v * 1.45],
            );
        }

        // Where the terminal tackle is. Still at the rod while winding
        // up; out on the water once the line has gone.
        // A jetty tile counts as castable water in the fishing rules, and
        // casting along the pier is the commonest thing a player does, so
        // the float regularly lands on one. It cannot float through the
        // planks: slide it to the open water alongside instead of leaving
        // it hidden under the deck.
        let (bl_x, bl_z) = {
            let (bx, bz) = (cv.bobber.0 - player.0, cv.bobber.1 - player.1);
            let decked =
                |ex: i32, ez: i32| matches!(tiles[at(bx + ex, bz + ez)], Tile::Dock);
            let mut off = (0.0f32, 0.0f32);
            if decked(0, 0) {
                // Nearest open water, preferring the way the player is
                // facing. A wide jetty has no open water next door and
                // that is exactly where people fish from, so a
                // single-ring check is not enough.
                let mut best: Option<(f32, i32, i32)> = None;
                for ez in -4..=4i32 {
                    for ex in -4..=4i32 {
                        if decked(ex, ez) || hgt[at(bx + ex, bz + ez)] >= 0.2 {
                            continue;
                        }
                        let d = (((ex * ex + ez * ez) as f32).sqrt())
                            - 0.8 * (ex as f32 * fdx + ez as f32 * fdz).max(0.0);
                        if best.is_none_or(|(bd, _, _)| d < bd) {
                            best = Some((d, ex, ez));
                        }
                    }
                }
                if let Some((_, ex, ez)) = best {
                    off = (ex as f32 * 0.92, ez as f32 * 0.92);
                }
            }
            (bx as f32 + 0.5 + off.0, bz as f32 + 0.5 + off.1)
        };
        let line_c = [0.78, 0.80, 0.74];
        if let Some(ch) = cv.charge {
            // Slack line hanging off the tip, swinging with the rod.
            let end = (tip.0 - rdx * 0.12, tip.1 - 0.52, tip.2 - rdz * 0.12);
            strut(&mut t, tip, end, 0.62, line_c);

            // Power gauge, standing in the world over the player's head.
            //
            // Built as solid blocks rather than painted on the screen so
            // it belongs to the scene: it sits in the same projection as
            // everything else, takes the same camera, and is occluded by
            // anything in front of it. A flat overlay at this camera
            // angle reads as a sticker on the lens.
            //
            // The whole bar yaws slowly through a few degrees. That is
            // the only motion, and it is deliberately small: it is there
            // so the blocks part and shear against each other and you
            // read them as solid, not to animate anything.
            // Resting along screen-horizontal, which in this projection
            // is world +x/-z, so the five blocks spread across the
            // picture instead of marching away into it. At the first
            // angle tried they foreshortened into each other and the
            // bar read as one smear with a colour ramp down it.
            let yaw = -std::f32::consts::FRAC_PI_4 + 0.20 * ((phase * 0.055) as f32).sin();
            let (sy, cy) = yaw.sin_cos();
            // Along the bar, and across its depth.
            let (ux, uz) = (cy, sy);
            let (vx, vz) = (-sy, cy);
            // Segment and gap are sized off the rendered pixel: a block
            // thinner than one is a dot that winks in and out as the
            // camera slides, which is the one thing this must not do
            // while the player is holding a button down watching it.
            // Sized against the player, who is about eight rendered
            // pixels tall: a first pass at a fifth of this came out six
            // pixels wide in total and was unreadable, and half of it
            // was lost behind a bush. The bar is deliberately wider
            // than the figure so it clears whatever the player is
            // standing in.
            const SEGS: i32 = 5;
            const SEG_W: f32 = 0.40;
            // The gap has to clear a rendered pixel too, or the blocks
            // fuse into one bar and the segmentation is lost.
            const GAP: f32 = 0.20;
            const HALF_H: f32 = 0.22;
            const HALF_D: f32 = 0.16;
            let span = SEGS as f32 * SEG_W + (SEGS - 1) as f32 * GAP;
            let gy0 = pgy + 1.55;
            // A block, six faces, each shaded by which way it looks so
            // the form reads without a light to hand.
            let mut blk = |cx: f32, cz: f32, hu: f32, col: [f32; 3]| {
                let c = |su: f32, sv: f32, sh: f32| {
                    pr(
                        cx + ux * hu * su + vx * HALF_D * sv,
                        gy0 + HALF_H * sh,
                        cz + uz * hu * su + vz * HALF_D * sv,
                    )
                };
                let dim = |k: f32| [col[0] * k, col[1] * k, col[2] * k];
                // Top, then the four sides. The underside is never seen
                // from a camera that looks down.
                t.quad([c(-1., -1., 1.), c(1., -1., 1.), c(1., 1., 1.), c(-1., 1., 1.)], dim(1.0));
                t.quad([c(-1., 1., 1.), c(1., 1., 1.), c(1., 1., -1.), c(-1., 1., -1.)], dim(0.62));
                t.quad([c(1., -1., 1.), c(1., 1., 1.), c(1., 1., -1.), c(1., -1., -1.)], dim(0.78));
                t.quad([c(-1., -1., 1.), c(-1., 1., 1.), c(-1., 1., -1.), c(-1., -1., -1.)], dim(0.50));
                t.quad([c(-1., -1., 1.), c(1., -1., 1.), c(1., -1., -1.), c(-1., -1., -1.)], dim(0.44));
            };
            for i in 0..SEGS {
                let t0 = (i as f32 + 0.5) / SEGS as f32;
                let off = -span * 0.5 + i as f32 * (SEG_W + GAP) + SEG_W * 0.5;
                let (cx, cz) = (phx + ux * off, phz + uz * off);
                // Lit segments run the gauge ramp so the bar says how
                // hard the throw is as well as how far along it is.
                let col = if t0 <= ch {
                    let r = (t0 / 0.5).min(1.0);
                    [0.30 + 0.62 * r, 0.82 - 0.26 * r, 0.26]
                } else {
                    [0.13, 0.15, 0.18]
                };
                blk(cx, cz, SEG_W * 0.5, col);
            }
        } else {
            let (bw, _) = ground(bl_x, bl_z);
            // A fish on the line pulls the float under and lets it bounce
            // back, so the bite is visible in the world and not only in
            // the text log.
            let dip = if cv.biting {
                0.085 * (0.45 + 0.55 * ((phase * 0.55) as f32).sin())
            } else {
                0.0
            };
            // Where the float sits once it is fishing.
            let rest = (bl_x, bw + 0.045 - dip, bl_z);

            // The throw.
            //
            // The bobber used to simply exist at its destination the
            // frame the line went out. It now leaves the rod tip and
            // flies there: horizontal travel linear, because nothing
            // slows it down, and height the straight line between the
            // two ends plus a parabola, which is what a thrown weight
            // does. The arc grows with the distance, so a long cast is
            // lobbed and a flick at the next tile is not.
            //
            // Timed off `cv.flew_at` against the renderer's own
            // continuous clock, so this is the picture catching up with
            // the fishing rules rather than the rules waiting on the
            // picture: the line is already fishing while it is in the
            // air, exactly as it was before.
            let reach =
                ((rest.0 - tip.0) * (rest.0 - tip.0) + (rest.2 - tip.2) * (rest.2 - tip.2)).sqrt();
            let bob = if fly < 1.0 {
                let arc = (0.26 + 0.30 * reach) * 4.0 * fly * (1.0 - fly);
                (
                    tip.0 + (rest.0 - tip.0) * fly,
                    tip.1 + (rest.1 - tip.1) * fly + arc,
                    tip.2 + (rest.2 - tip.2) * fly,
                )
            } else {
                rest
            };
            let (bx3, by, bz3) = bob;

            // Line, sagging between tip and float. A straight segment
            // reads as a wire; the sag is what makes it monofilament.
            // In the air there is almost none of it: line running off a
            // reel behind a weight is pulled straight, and the belly
            // only forms once the bobber has landed.
            const NL: i32 = 9;
            let sag = if fly < 1.0 {
                0.02 + 0.15 * fly
            } else if cv.biting {
                0.07
            } else {
                0.17
            };
            let lp = |k: i32| {
                let u = k as f32 / NL as f32;
                (
                    tip.0 + (bob.0 - tip.0) * u,
                    tip.1 + (bob.1 - tip.1) * u - sag * 4.0 * u * (1.0 - u),
                    tip.2 + (bob.2 - tip.2) * u,
                )
            };
            for k in 0..NL {
                strut(&mut t, lp(k), lp(k + 1), 0.60, line_c);
            }

            // Float: red over white, with a stem, like every bobber ever
            // moulded.
            let br = 0.165;
            for (y0, y1, rad, col) in [
                (by - br * 0.9, by, br, [0.92, 0.93, 0.90f32]),
                (by, by + br * 1.15, br, [0.86, 0.22, 0.18]),
            ] {
                for (ax, az, bx2, bz2, nx, nz) in [
                    (-rad, -rad, rad, -rad, 0.0f32, -1.0f32),
                    (rad, -rad, rad, rad, 1.0, 0.0),
                    (rad, rad, -rad, rad, 0.0, 1.0),
                    (-rad, rad, -rad, -rad, -1.0, 0.0),
                ] {
                    t.tri(
                        pr(bx3 + ax * 0.55, y0, bz3 + az * 0.55),
                        pr(bx3 + bx2 * 0.55, y0, bz3 + bz2 * 0.55),
                        pr(bx3 + (ax + bx2) * 0.5, y1, bz3 + (az + bz2) * 0.5),
                        shade(V3::new(nx, 0.5, nz).norm(), col, 0.0),
                    );
                }
            }
            strut(
                &mut t,
                (bx3, by + br * 1.1, bz3),
                (bx3, by + br * 2.1, bz3),
                0.70,
                [0.20, 0.20, 0.22],
            );

            // One ring lying on the water around the point of impact.
            // Shared by the splash and by the ripples that follow it so
            // the two cannot disagree about where the water is.
            let ring = |t: &mut Target, rad: f32, w: f32, col: [f32; 3], a: f32| {
                const NR: i32 = 10;
                for s in 0..NR {
                    let (t0, t1) = (
                        s as f32 / NR as f32 * TAU,
                        (s + 1) as f32 / NR as f32 * TAU,
                    );
                    let q = [
                        (rad * t0.cos(), rad * t0.sin()),
                        (rad * t1.cos(), rad * t1.sin()),
                        ((rad - w) * t1.cos(), (rad - w) * t1.sin()),
                        ((rad - w) * t0.cos(), (rad - w) * t0.sin()),
                    ]
                    .map(|(ox, oz)| {
                        let (lx, lz) = (bl_x + ox, bl_z + oz);
                        pr(lx, ground(lx, lz).0 + 0.015, lz)
                    });
                    t.quad_blend(q, col, a);
                }
            };

            // The splash, for the few ticks after the bobber arrives: a
            // crown of droplets thrown up and falling back, over a white
            // ring running out from under it. Keyed on the age of the
            // throw, so it happens where and when the float lands rather
            // than on a clock that has been running since the game
            // started.
            let sp = ((age - FLIGHT) / SPLASH) as f32;
            if (0.0..1.0).contains(&sp) {
                ring(
                    &mut t,
                    0.12 + sp * 0.70,
                    0.13,
                    [0.97, 0.99, 1.00],
                    0.85 * (1.0 - sp) * (1.0 - sp),
                );
                // The crown, over in the first half of the splash: water
                // thrown up by the hit is back down long before the ring
                // has finished running out.
                let cs = (sp * 2.2).min(1.0);
                for k in 0..8 {
                    let a = k as f32 * (TAU / 8.0) + 0.4;
                    let (sa2, ca2) = a.sin_cos();
                    // Thrown out at a fixed speed and pulled back down,
                    // so a droplet is a real little parabola and the
                    // crown opens as it rises.
                    let up = (0.22 + 0.16 * hf(k, 1, 0x4B0B)) * cs * (1.0 - cs) * 4.0;
                    let out = 0.06 + (0.26 + 0.18 * hf(k, 0, 0x4B0B)) * cs;
                    let (dx3, dz3) = (ca2 * out, sa2 * out);
                    strut(
                        &mut t,
                        (bl_x + dx3, rest.1 + up, bl_z + dz3),
                        (bl_x + dx3, rest.1 + up + 0.07 + 0.05 * (1.0 - cs), bl_z + dz3),
                        1.15,
                        [0.95, 0.98, 0.99],
                    );
                }
            }

            // The bite mark: a solid exclamation point standing over the
            // float, turning on the spot.
            //
            // Built as real boxes rather than painted as a sprite, so it
            // has thickness and the spin reads: at a quarter turn you
            // see the edge of the stem and at a half turn its back. It
            // bounces in on an overshoot rather than sliding, because a
            // mark that arrives at its resting height is a mark the eye
            // does not catch, and it pulses toward white, which is the
            // part that carries at this pixel size.
            //
            // Lit by its own key light, not by the sun. It is a signal
            // to the player, and a signal that goes dark at night or
            // turns its unlit side to the camera every half second is
            // not doing its job.
            if cv.biting {
                let bite = (phase - cv.bit_at).max(0.0) as f32;
                // Critically damped overshoot: 0 at the instant of the
                // bite, past 1 a fifth of a second later, settled soon
                // after. Drives the height and the size together so the
                // mark springs out of the float.
                let pop = 1.0 - (-0.30 * bite).exp() * (0.70 * bite).cos();
                let sz = pop.max(0.05);
                // Idle bob once the bounce has run out, so it never sits
                // perfectly still.
                let lift = 0.52 + 0.50 * pop + 0.03 * (bite * 0.30).sin();
                let (spin_s, spin_c) = (bite * 0.26).sin_cos();
                // Red, pulsing toward white and back about every three
                // seconds. Not all the way to white: the mark is often
                // over foam, and a white glyph on a breaker is a glyph
                // nobody can find.
                let w = (0.5 - 0.5 * (bite * 0.46).cos()) * 0.82;
                let col = [
                    0.93 + 0.07 * w,
                    0.15 + 0.80 * w,
                    0.11 + 0.82 * w,
                ];
                const KEY: V3 = V3 {
                    x: 0.42,
                    y: 0.74,
                    z: -0.52,
                };
                let lamp = |n: V3, c: [f32; 3], _occ: f32| -> [f32; 3] {
                    let k = 0.62 + 0.38 * n.dot(KEY).max(0.0);
                    [c[0] * k, c[1] * k, c[2] * k]
                };
                // One box of the glyph, turned about the vertical by the
                // spin. `hx0`/`hx1` taper it, which is what makes the
                // stem a stem and not a post.
                let mut bar = |y0: f32, y1: f32, hx0: f32, hx1: f32, hz: f32, c: [f32; 3]| {
                    let ctr = V3::new(bx3, (y0 + y1) * 0.5, bz3);
                    let v = |ox: f32, oy: f32, oz: f32| {
                        V3::new(
                            bx3 + ox * spin_c - oz * spin_s,
                            oy,
                            bz3 + ox * spin_s + oz * spin_c,
                        )
                    };
                    let p8 = [
                        v(-hx0, y0, -hz),
                        v(hx0, y0, -hz),
                        v(hx0, y0, hz),
                        v(-hx0, y0, hz),
                        v(-hx1, y1, -hz),
                        v(hx1, y1, -hz),
                        v(hx1, y1, hz),
                        v(-hx1, y1, hz),
                    ];
                    for f in [
                        [0, 1, 2, 3],
                        [4, 7, 6, 5],
                        [0, 4, 5, 1],
                        [1, 5, 6, 2],
                        [2, 6, 7, 3],
                        [3, 7, 4, 0],
                    ] {
                        // Path-qualified: the ground pass further up
                        // binds its own `facet`.
                        crate::iso::facet(
                            &mut t,
                            &cam,
                            &[p8[f[0]], p8[f[1]], p8[f[2]], p8[f[3]]],
                            ctr,
                            c,
                            0.0,
                            &lamp,
                        );
                    }
                };
                let foot = by + br * 1.5 + lift;
                // A slab, not a post. The glyph is an extruded `!`:
                // wide across, thin through. That is what makes the
                // spin read, because a box with a square plan looks the
                // same from every quarter turn and a flat one does not.
                // Sized against the rendered pixel, so the thin edge is
                // still over a pixel wide when it turns side on.
                // Scaled up about twofold from the first version, which
                // stood eight rendered pixels tall and one or two
                // across. It is the one mark the player has to catch
                // out of the corner of an eye, often over moving foam,
                // so it has to be legible before it is tasteful.
                let hz = (0.150 * sz).max(PX * 0.8);
                let dot_h = 0.34 * sz;
                let dr = (0.260 * sz).max(PX * 0.9);
                // Dot at the bottom, then a gap, then the tapered stem.
                bar(foot, foot + dot_h, dr, dr, hz, col);
                let s0 = foot + dot_h + 0.30 * sz;
                bar(
                    s0,
                    s0 + 1.16 * sz,
                    (0.200 * sz).max(PX * 0.8),
                    (0.350 * sz).max(PX * 1.0),
                    hz,
                    col,
                );
            }

            // Ripples spreading from the float. Blended, so they lie on
            // the water rather than painting over it. Nothing before the
            // bobber has landed: a float in the air is not disturbing
            // anything.
            if fly >= 1.0 {
                for k in 0..3 {
                    let ph = (((age - FLIGHT) * 0.035 + k as f64 * 0.34) % 1.0).max(0.02) as f32;
                    let rad = 0.18 + ph * (if cv.biting { 0.70 } else { 0.46 });
                    let a = (1.0 - ph) * if cv.biting { 0.34 } else { 0.20 };
                    if a < 0.015 {
                        continue;
                    }
                    ring(&mut t, rad, 0.075, [0.80, 0.86, 0.88], a);
                }
            }
        }
    }

    // ---- focus outline -------------------------------------------------
    //
    // A usable thing gets a line round its own silhouette, not a ring on
    // the ground under it. The object pass is deterministic per tile, so
    // the focused tile's geometry is simply built a second time and
    // tested against the finished depth buffer: what passes is the part
    // of the object the frame shows. Tiles with no geometry of their own
    // (a forage spot on bare ground) keep the ground ring below.
    let mut focus_ring = marks.focus;
    let grey = marks.hover_obj.filter(|&h| Some(h) != marks.focus);
    for (mark, rgb, is_focus) in [
        (grey, [0.70, 0.72, 0.76], false),
        (marks.focus, [1.00, 0.84, 0.26], true),
    ] {
        let Some((fx, fz)) = mark else { continue };
        let (dx, dz) = (fx - player.0, fz - player.1);
        if dx.abs() < radius && dz.abs() < radius {
            let (mut m, mut sh, mut gl) = (Mesh::default(), Mesh::default(), Mesh::default());
            object(&mut m, &mut sh, &mut gl, dx, dz);
            let mask = t.cover(&m.v);
            if mask.iter().any(|&b| b) {
                t.outline(&mask, rgb);
                if is_focus {
                    focus_ring = None;
                }
            }
        }
    }

    // ---- tile markers -------------------------------------------------
    //
    // Click-to-move feedback. Drawn last, blended rather than painted, and
    // lifted just clear of the ground so the outline follows the terrain
    // it sits on instead of slicing through a slope. The hover ring is a
    // shadow on the grass; the target ring is a lamp, so it stays legible
    // on sand, stone and water alike.
    for (mark, rgb, alpha, thick, lift, on_top) in [
        (
            marks.hover,
            [0.02, 0.03, 0.05f32],
            0.60f32,
            0.105f32,
            0.035f32,
            false,
        ),
        (marks.target, [1.00, 0.84, 0.26f32], 0.94, 0.115, 0.055, false),
        (focus_ring, [1.00, 0.84, 0.26f32], 0.94, 0.115, 0.055, true),
    ] {
        let Some((mtx, mty)) = mark else { continue };
        let (dx, dy) = (mtx - player.0, mty - player.1);
        if dx.abs() > gr - 1 || dy.abs() > gr - 1 {
            continue;
        }
        let (x0, z0) = (dx as f32, dy as f32);
        // Ride the deck, not the seabed under it. A pier is the one
        // walkable surface that is an object rather than terrain, so
        // without this the outline was drawn underwater and hidden by
        // the boards above it. It has to be *flat* across the tile too,
        // the way the boards are: following the swell under the pier
        // left the ring dipping in and out of the deck it sits on.
        let span = flow[at(dx, dy)];
        let dock = matches!(tiles[at(dx, dy)], Tile::Dock);
        let deck_y = (dock && !span.deck()).then(|| ground(x0 + 0.5, z0 + 0.5).0 + 0.62);
        // A bridge deck slopes with its arch, and so does the ring.
        let hq = |lx: f32, lz: f32| {
            if dock && span.deck() {
                return bridge::WATER + bridge::deck_rise(&span, lx - x0, lz - z0) + lift;
            }
            deck_y.unwrap_or_else(|| ground(lx, lz).0) + lift
        };
        const NM: i32 = 5;
        // Four edges, the two running in z inset by `thick` at both ends
        // so no two segments overlap: a blended quad drawn twice would
        // leave darker corners.
        for e in 0..4 {
            let (lo, hi) = if e % 2 == 0 {
                (0.0, 1.0)
            } else {
                (thick, 1.0 - thick)
            };
            for k in 0..NM {
                let s0 = lo + (hi - lo) * k as f32 / NM as f32;
                let s1 = lo + (hi - lo) * (k + 1) as f32 / NM as f32;
                let pts: [(f32, f32); 4] = match e {
                    0 => [(s0, 0.0), (s1, 0.0), (s1, thick), (s0, thick)],
                    1 => [(1.0, s0), (1.0, s1), (1.0 - thick, s1), (1.0 - thick, s0)],
                    2 => [(s0, 1.0), (s1, 1.0), (s1, 1.0 - thick), (s0, 1.0 - thick)],
                    _ => [(0.0, s0), (0.0, s1), (thick, s1), (thick, s0)],
                };
                let q = pts.map(|(u, v)| {
                    let (lx, lz) = (x0 + u, z0 + v);
                    let p = cam.project(V3::new(lx, hq(lx, lz), lz));
                    // Wins every depth test: the focus ring is a
                    // selection, read through what stands on the tile.
                    if on_top { (p.0, p.1, -1.0e6) } else { p }
                });
                t.quad_blend(q, rgb, alpha);
            }
        }
    }

    lap("overlays");
    // ---- weather in the air -------------------------------------------
    //
    // Rain is a field of short streaks, and the whole difficulty is that
    // it must be a field *in the world* and not a pattern on the glass.
    //
    // Every drop is one lattice cell's worth of rain, and the lattice is
    // indexed in absolute world tiles, exactly as the terrain's own
    // vertex jitter and the coastline noise are. A drop's position is a
    // pure function of its world cell, its layer and `phase`: the camera
    // appears in none of it. Walk a step and the same drops are in the
    // same places; what changes is which cells are on screen. That is
    // the difference between rain and a screen-space overlay, and it is
    // what `rain_does_not_swim_with_the_camera` asserts and what
    // `dump_stability` shows.
    //
    // A drop falls to the top of whatever is standing on its cell rather
    // than to a fixed height under the camera, which settles three
    // things at once. The slab of rain sits the same distance above the
    // ground everywhere, so a hillside is not drier than a valley; the
    // camera's own ground height never enters the drop's position, so
    // stepping onto a bank does not jolt the entire rainfield through
    // its cycle; and a cell with something built on it has its rain
    // land on top of that. A building's plan is wall, door and roof
    // tiles the whole way across, so the whole of it is cover and
    // nothing falls inside one or through one. Masonry is the only
    // cover the tile field knows about, which is exactly the cover the
    // rain respects: a tree does not keep it off, and it should not.
    //
    // Depth comes from the drop's real world position, so rain in front
    // of a house is drawn and rain behind it is not.
    let rain = air.rain.clamp(0.0, 1.0);
    let snowfall = air.snow.clamp(0.0, 1.0);
    if rain > 0.004 || snowfall > 0.004 {
        // How far above the ground the rainfield reaches. Deliberately
        // modest: it is the vertical distance a drop travels, so it is
        // also how far up the screen the field is spread, and the tile
        // window only overhangs the top edge of the view by so much. A
        // taller slab means the topmost rows of tiles have drops that
        // land on screen from cells that were culled, and the frame
        // comes out with a dry band across the top.
        const FALL: f32 = 6.0;
        // One world direction for all of it, and the same one the swell
        // runs along: both are made by the same weather, so rain that
        // leaned one way while the sea ran the other would read as two
        // unrelated effects in one picture.
        let (bx, bz) = SWELL_DIR;
        let up = V3::new(0.0, 1.0, 0.0);
        // ---- splashes -------------------------------------------------
        //
        // A ring thrown out where a drop lands, and the one thing that
        // makes the rain belong to the ground rather than hang in front
        // of it.
        //
        // Deterministic, and in the same way the drops are. A splash is
        // a hash over its world cell and a bucket of time, so the whole
        // population is a pure function of `phase`: no particles, no
        // list to carry between frames, nothing to go out of step when
        // the fingerprint skips a frame. The tumbleweed is the
        // precedent. Each cell gets one bucket every `LIFE` ticks, with
        // its own offset, so the impacts are scattered through time
        // rather than all landing on the same beat; the bucket number
        // goes into the salt, so a cell's next splash is somewhere else
        // in the cell.
        //
        // Nothing under a roof. Same cover test the falling rain uses,
        // from the same field, so a splash cannot appear on a floor the
        // rain above it never reached.
        if rain > 0.02 {
            // Ticks between a cell's splashes, and the fraction of that
            // the ring is actually up for. A splash is a fast thing:
            // spread over the whole cycle it is a dim smudge that is
            // always there, which reads as speckle on the ground
            // rather than as water hitting it.
            const LIFE: f64 = 8.0;
            // One impact a cell at a time, even in a cloudburst. A
            // second slot was tried and a storm came out with a ring
            // on every tile at once, which tiles: the rings stop
            // reading as separate impacts and start reading as a
            // pattern laid over the ground. A storm gets its weight
            // from the air instead, where there is room for it.
            const PER: u32 = 1;
            let mut rings: Vec<Ring> = Vec::with_capacity(1024);
            for dz in -gr..=gr {
                for dx in -gr..=gr {
                    let (fsx, fsy) = flat_screen(dx as f32 + 0.5, dz as f32 + 0.5);
                    if fsx < -tile_px
                        || fsx > lw as f32 + tile_px
                        || fsy < -tile_px * 3.0
                        || fsy > lh as f32 + tile_px * 2.0
                    {
                        continue;
                    }
                    let k0 = at(dx, dz);
                    if occh[k0] > hgt[k0] + 0.25 {
                        continue;
                    }
                    let deck = matches!(tiles[k0], Tile::Dock);
                    // Rain on open water rings outward and lingers; on
                    // anything solid it is a small quick spatter. One
                    // ring for both made every surface splash alike.
                    // How many cells splash at all is well under one,
                    // for the reason `PER` is.
                    let pond = !deck && hgt[k0] < 0.2;
                    let (show, dens) = if pond {
                        (0.70f32, 0.08 + 0.17 * rain)
                    } else {
                        (0.22f32, 0.05 + 0.12 * rain)
                    };
                    let (wx, wz) = (player.0 + dx, player.1 + dz);
                    for sl in 0..PER {
                        let o = h2(wx, wz, 0x5F1A_0000 + sl * 0x3B9) & 0xFFFF;
                        let tt = phase / LIFE + o as f64 / 65536.0;
                        let bucket = tt.floor();
                        let age = (tt - bucket) as f32;
                        let g = h2(
                            wx,
                            wz,
                            (bucket as i64 as u32)
                                .wrapping_mul(0x9E37_79B9)
                                .wrapping_add(0x7E31 + sl),
                        );
                        if (g & 0xFF) as f32 * (1.0 / 256.0) > dens {
                            continue;
                        }
                        let lx = dx as f32 + ((g >> 8) & 0xFF) as f32 * (1.0 / 256.0);
                        let lz = dz as f32 + ((g >> 16) & 0xFF) as f32 * (1.0 / 256.0);
                        // Rides the planks on a jetty, and the swell on
                        // open water: a ring that sat at mean sea level
                        // would sink into every trough.
                        let gy = if deck {
                            ground_still(lx, lz).0 + DECK_RISE
                        } else {
                            ground(lx, lz).0
                        };
                        // Opens from a point, which is the impact
                        // itself: at a radius under a pixel `ring`
                        // draws the whole disc and the splash starts as
                        // the flash it should. It then holds its
                        // weight while it spreads and goes at the end,
                        // rather than fading from the instant it lands
                        // - the ring is the part worth seeing and a
                        // square-law fade spends the whole splash
                        // before it has opened.
                        let la = age / show;
                        if la >= 1.0 {
                            continue;
                        }
                        // Sized off the same hash as the position, so
                        // no two impacts are the same stamp. A field of
                        // identical ellipses is as much a giveaway as a
                        // field of identical streaks.
                        let sz = 0.70 + 0.60 * ((g >> 24) & 0xFF) as f32 * (1.0 / 256.0);
                        let r = if pond { 0.05 + 0.27 * la } else { 0.03 + 0.09 * la } * sz;
                        let fade = 1.0 - la * la;
                        let lift = cam.project(V3::new(lx, gy + 0.05, lz));
                        rings.push(Ring {
                            cx: lift.0,
                            cy: lift.1,
                            rx: r * scale,
                            ry: r * scale * sp,
                            d: lift.2,
                            rgb: shade(up, [0.97, 0.99, 1.02], occ_at(lx, lz)),
                            alpha: fade * if pond { 0.20 + 0.16 * rain } else { 0.34 + 0.22 * rain },
                            thick: if pond { 1.0 } else { 1.5 },
                        });
                    }
                }
            }
            t.weather(&rings, &[]);
        }
        // Screen size of one world unit, needed to turn a streak length
        // in world units into the pixels the rasteriser floors at one.
        for pass in 0..2 {
            let flake = pass == 1;
            let amount = if flake { snowfall } else { rain };
            let raw = if flake { air.snow } else { air.rain };
            let trend = if flake { air.snow_trend } else { air.rain_trend };
            // Slots of the lattice, each with its own salt: one drop a
            // tile is a thin shower and the honest way to thicken it is
            // more drops, not fatter ones. Fattening a streak past a
            // pixel or two reads as sleet rather than rain. Each slot
            // has its own threshold, so heavier rain fills slots one
            // drop at a time instead of stepping a whole layer in.
            const LAYERS: i32 = 3;
            // Continuous down to nothing, so the last drops of a shower
            // thin out rather than all going at once.
            let share = |a: f32| -> f32 {
                let a = a.clamp(0.0, 1.0);
                if flake {
                    0.40 * a.powf(0.6)
                } else {
                    0.42 * a.powf(0.6)
                }
            };
            // World units of fall a tick. Snow is an order slower, and
            // that one figure is most of what makes it read as snow.
            // Fixed per kind, not off the amount: a drop's place is the
            // clock times this, so a speed that eased with the weather
            // would jump every drop on every frame of a change.
            let speed = if flake { 0.08 } else { 1.20 };
            // Length of the streak, up its own path. Longer than a
            // frame's travel on purpose: a drop drawn as the distance it
            // actually covers in a sixtieth of a second is a dot, and
            // the eye reads falling water as a line.
            let len = if flake {
                0.06 + 0.03 * amount
            } else {
                0.45 + 0.30 * amount
            };
            // Sideways travel per unit of fall. Snow is light enough to
            // be carried much further by the same air.
            let lean = if flake {
                0.20 + 0.80 * air.wind
            } else {
                0.15 + 1.00 * air.wind
            };
            let half = if flake { 0.55 } else { 0.62 };
            let alpha = if flake {
                (0.22 + 0.16 * amount).min(0.45)
            } else {
                0.12 + 0.10 * amount
            };
            // Lit through the same path as everything else, so rain at
            // dusk is the colour dusk makes it rather than a fixed
            // grey, and night rain is barely there.
            let base = if flake {
                [0.92, 0.94, 0.98]
            } else {
                [0.54, 0.62, 0.74]
            };
            let mut col3 = shade(up, base, 0.0);
            for c in col3.iter_mut() {
                *c = c.clamp(0.0, 1.0);
            }
            // Cycles a tick. Kept in f64 and wrapped before it is
            // narrowed: `phase` is tick count and a long session puts
            // enough ticks in it that an f32 would stop resolving the
            // fraction, which is the one part of it the motion is.
            let rate = speed as f64 / FALL as f64;
            // Ticks one drop takes to fall.
            let fall_ticks = (1.0 / rate) as f32;
            // Nothing falling now and nothing set off within one fall.
            if raw.max(raw - trend * fall_ticks) <= 0.004 {
                continue;
            }
            let tbase = (phase * rate).rem_euclid(1.0) as f32;
            let mut flecks: Vec<Fleck> = Vec::with_capacity(2048);
            // Margins for the tile pre-cull, in low-res pixels. A cell
            // below the view can still have rain above it that lands on
            // screen, and the lean carries a drop sideways on the way
            // down, so the slack is the slab's own height and drift.
            // Read off the camera rather than written down: a world
            // unit of height and a world unit along an axis are
            // different numbers of pixels, and both change with the
            // tile size.
            let mup = FALL * cam.ry.y.abs() + tile_px;
            let mwide = FALL * lean * cam.rx.x.abs() + tile_px;
            for dz in -radius..=radius {
                for dx in -radius..=radius {
                    let (fsx, fsy) = flat_screen(dx as f32 + 0.5, dz as f32 + 0.5);
                    if fsx < -mwide
                        || fsx > lw as f32 + mwide
                        || fsy < -mup
                        || fsy > lh as f32 + tile_px
                    {
                        continue;
                    }
                    // Where this cell's rain lands: the top of whatever
                    // stands on it, so a roof catches its own rain.
                    let land = occh[at(dx, dz)];
                    let (wx, wz) = (player.0 + dx, player.1 + dz);
                    for lyr in 0..LAYERS {
                        let salt = 0x9A17_0000 + (lyr as u32) * 0x0002_F1B5 + (flake as u32) * 7;
                        let k = h2(wx, wz, salt);
                        // Four numbers out of one hash: where in the
                        // cell the drop lands, how far through its fall
                        // it is at `phase` zero, and one spare that
                        // varies its weight. Splitting the bits rather
                        // than hashing four times, because this is the
                        // inner loop of the frame's widest pass.
                        let jx = (k & 0xFF) as f32 / 256.0;
                        let jz = ((k >> 8) & 0xFF) as f32 / 256.0;
                        let off = ((k >> 16) & 0x3FF) as f32 / 1024.0;
                        // A field of identical streaks reads as a
                        // screen door. Real rain has drops at every
                        // distance and every size, and since this
                        // camera is orthographic none of that comes out
                        // of the projection: it has to be put in.
                        let var = ((k >> 26) & 0x3F) as f32 / 64.0;
                        let age = (tbase + off).fract();
                        // Drawn at the amount there was when this drop
                        // set off: see `Air::rain_trend`.
                        let at_start = raw - trend * age * fall_ticks;
                        let pick = (h2(wx, wz, salt ^ 0x51ED) & 0xFFFF) as f32 / 65536.0;
                        if pick >= share(at_start) {
                            continue;
                        }
                        // Still to fall, in world units. The drop drifts
                        // downwind as it descends, so it is placed
                        // *upwind* of its cell by what it has left to
                        // travel: that way the landing points stay one
                        // to a cell however hard it is blowing.
                        let rem = FALL * (1.0 - age);
                        let hy = land + rem;
                        let dr = lean * rem;
                        let hx = dx as f32 + jx + bx * dr;
                        let hz = dz as f32 + jz + bz * dr;
                        let dl = len * (0.75 + 0.50 * var);
                        let a = cam.project(V3::new(hx, hy, hz));
                        let b = cam.project(V3::new(
                            hx + bx * lean * dl,
                            hy + dl,
                            hz + bz * lean * dl,
                        ));
                        if a.0.max(b.0) < 0.0
                            || a.0.min(b.0) > lw as f32
                            || a.1.max(b.1) < 0.0
                            || a.1.min(b.1) > lh as f32
                        {
                            continue;
                        }
                        flecks.push(Fleck {
                            a,
                            b,
                            rgb: col3,
                            alpha: alpha * (0.55 + 0.90 * var),
                            half,
                        });
                    }
                }
            }
            t.weather(&[], &flecks);
        }
    }
    lap("weather");
    // ---- murk ----------------------------------------------------------
    //
    // Fog and a blizzard's whiteout are the same effect: air that is
    // not transparent, so the further through it you look the less of
    // what is back there survives. The camera is orthographic, so
    // "further" is not a distance from an eye point but a distance
    // along the view axis, which is what the depth buffer already
    // holds; that makes this a mix toward one colour by a function of
    // depth and nothing more.
    //
    // Up the screen, in practice, because that is what depth means in
    // this projection. Which is how fog reads in a picture like this
    // anyway: the far side of the valley goes first.
    //
    // The sky has no geometry and therefore infinite depth, so it takes
    // the murk in full and the frame loses its horizon, which is
    // exactly what a fog does.
    let haze = air.haze.clamp(0.0, 1.0);
    // Scaled off what the frame actually spans in depth, not off a
    // number someone measured once at one window size. Walking up the
    // screen is walking back along both ground axes at once, so the
    // depth a pixel of screen height is worth is the ratio of what
    // that step does to the depth axis against what it does to the
    // vertical; half a frame of those is the distance from the middle
    // of the view to the top of it.
    //
    // Clear at the player's feet and thickest at the top edge. A fog
    // that starts at the camera is a dirty lens, not weather.
    let span = (lh as f32 * 0.5
        * ((cam.rz.x + cam.rz.z) / (cam.ry.x + cam.ry.z)).abs())
    .max(1.0);
    let haze_far = span;
    let haze_near = -0.2 * span;
    let haze_col = {
        // Lit like everything else, so fog at dusk is the colour dusk
        // makes it. Dimmed a little against a surface of the same
        // albedo: fog is self-shadowing, and a bank of it that came out
        // brighter than the lit ground behind it read as a white hole.
        let c = shade(V3::new(0.0, 1.0, 0.0), [0.70, 0.73, 0.78], 0.0);
        [
            (c[0] * 0.90).clamp(0.0, 1.0),
            (c[1] * 0.90).clamp(0.0, 1.0),
            (c[2] * 0.90).clamp(0.0, 1.0),
        ]
    };
    // ---- resolve ----
    //
    // Vignette, dither and gamma are all applied at the *render*
    // resolution, then the result is block-copied up. Doing it per final
    // pixel meant three `powf` calls across 1.25M pixels, which on its
    // own cost more than the whole rasteriser. It also suits the look:
    // the dither pattern scales with the pixels instead of crawling
    // underneath them.
    const BAYER: [[f32; 4]; 4] = [
        [0.0, 8.0, 2.0, 10.0],
        [12.0, 4.0, 14.0, 6.0],
        [3.0, 11.0, 1.0, 9.0],
        [15.0, 7.0, 13.0, 5.0],
    ];
    // Gamma lookup. The curve is fixed, so there is no reason to evaluate
    // it per pixel.
    static GAMMA: std::sync::OnceLock<[u8; 1024]> = std::sync::OnceLock::new();
    let gamma = GAMMA.get_or_init(|| {
        let mut g = [0u8; 1024];
        for (i, v) in g.iter_mut().enumerate() {
            *v = ((i as f32 / 1023.0).powf(1.0 / 1.9) * 255.0) as u8;
        }
        g
    });

    let lcx = lw as f32 * 0.5;
    let lcy = lh as f32 * 0.5;
    let inv_r2 = 1.0 / (lcx * lcx + lcy * lcy);
    let vigx: Vec<f32> = (0..lw)
        .map(|x| {
            let ddx = x as f32 - lcx;
            ddx * ddx
        })
        .collect();
    // Pixels nothing was drawn on: the void past the tile window.
    #[cfg(test)]
    tests::VOID.with(|v| v.set(t.depth.iter().filter(|d| d.is_infinite()).count()));

    // Post and point upscale in one pass. Each rendered row is finished
    // once (murk, vignette, dither, gamma) into a row of packed pixels,
    // expanded through a column table into the first output row it
    // covers, and copied to the rest. No intermediate image, and the
    // output is written once, straight into the buffer the terminal
    // reads.
    //
    // The glide moves which output rows a rendered row covers, so the
    // output is cut into runs by source row first. `src` is monotone,
    // so every run is contiguous.
    let src = |o: i32, g: i32, n: i32| ((o + g).div_euclid(RES_DIV) + MARGIN).clamp(0, n - 1);
    let cols: Vec<u32> = (0..w).map(|x| src(x, view.glide.0, lw) as u32).collect();
    let stride = (w * 4) as usize;
    let mut runs: Vec<(usize, &mut [u8])> = Vec::with_capacity(lh as usize);
    {
        let mut rest = out;
        let mut y = 0;
        while y < h {
            let r = src(y, view.glide.1, lh);
            let mut y1 = y + 1;
            while y1 < h && src(y1, view.glide.1, lh) == r {
                y1 += 1;
            }
            let (head, tail) = std::mem::take(&mut rest).split_at_mut((y1 - y) as usize * stride);
            runs.push((r as usize, head));
            rest = tail;
            y = y1;
        }
    }
    let dx0 = snap_x.rem_euclid(4) as usize;
    runs.into_par_iter().for_each(|(y, dst)| {
        let ddy2 = (y as f32 - lcy).powi(2);
        // Dither keyed on the world pixel, not the screen one: a
        // screen-fixed pattern swims over the scene as it scrolls.
        let bay = &BAYER[(y as i64 - snap_y).rem_euclid(4) as usize];
        let crow = &t.col[y * lw as usize..][..lw as usize];
        let drow = &t.depth[y * lw as usize..][..lw as usize];
        let mut row = vec![0u32; lw as usize];
        for x in 0..lw as usize {
            let vig = 1.0 - 0.52 * ((vigx[x] + ddy2) * inv_r2);
            let b = bay[(x + dx0) & 3] * (1.0 / 16.0) - 0.5;
            let mut c = crow[x];
            // Murk, folded in here because this is the one pass that has
            // both the finished colour and the depth it was written at.
            if haze > 0.004 {
                let m = haze * smoothab(haze_near, haze_far, drow[x]);
                for k in 0..3 {
                    c[k] += (haze_col[k] - c[k]) * m;
                }
            }
            let ch = |k: usize| gamma[(((c[k] * vig + b * 0.022).clamp(0.0, 1.0)) * 1023.0) as usize] as u32;
            row[x] = ch(0) | ch(1) << 8 | ch(2) << 16 | 0xFF00_0000;
        }
        let wide: Vec<u32> = cols.iter().map(|&sc| row[sc as usize]).collect();
        // SAFETY: a u32 slice viewed as its bytes.
        let wide = unsafe { std::slice::from_raw_parts(wide.as_ptr().cast::<u8>(), stride) };
        for d in dst.chunks_exact_mut(stride) {
            stream_copy(d, wide);
        }
    });
    lap("post+upscale");
    TILE_WIN.with(|c| c.set(Some(win)));
    MESH_POOL.with(|c| c.set(Some(MeshPool { g: gmeshes, s: smeshes, o: omeshes, sh: shmeshes, gl: glmeshes })));
}

#[cfg(test)]
mod tests {
    /// Heavy rain leaves most of the view visible. It used to put a
    /// streak or a ring over about half the screen at once, which read
    /// as a curtain rather than as weather.
    #[test]
    fn heavy_rain_leaves_the_view_visible() {
        let _turn = HEAVY.lock().unwrap_or_else(|e| e.into_inner());
        let world = World::new(0xDEAD_BEEF);
        let (w, h) = (420, 300);
        let shot = |air: Air| render(&world, (0, 2), w, h, (1.0, 1.0, 1.0), 13.0, 40.0, air, Marks::default());
        let dry = shot(Air::wind(0.45));
        let storm = shot(Air { wind: 1.0, rain: 1.0, ..Air::wind(1.0) });
        let (mut hit, mut n) = (0, 0);
        for (a, b) in dry.px.chunks_exact(4).zip(storm.px.chunks_exact(4)) {
            n += 1;
            if (0..3).any(|k| a[k].abs_diff(b[k]) > 8) {
                hit += 1;
            }
        }
        let frac = hit as f64 / n as f64;
        println!("storm covers {:.1}% of the view", frac * 100.0);
        assert!(frac < 0.22, "storm covers {:.1}% of the view", frac * 100.0);
    }

    /// A click resolves to the tile drawn under the pointer, whatever
    /// the walk slide is doing. Every tile centre on screen is projected
    /// through the frame's camera and picked back.
    #[test]
    fn a_click_lands_on_the_tile_under_the_pointer() {
        let world = World::new(0xDEAD_BEEF);
        let sp = crate::player::Player::spawn();
        let (w, h) = (1184, 752);
        for (player, slide) in [
            ((sp.x, sp.y), (0.0f32, 0.0f32)),
            ((sp.x, sp.y), (0.7, 0.0)),
            ((sp.x, sp.y), (0.0, -0.45)),
            ((0, 2), (-0.3, 0.3)),
        ] {
            let view = View::new(&world, player, w, h, slide);
            let cam = view.cam;
            let (mut ok, mut n) = (0, 0);
            for dz in -12..=12 {
                for dx in -12..=12 {
                    let (x, z) = (player.0 + dx, player.1 + dz);
                    let y = walk_h(&world, x, z);
                    let p = cam.project(V3::new(dx as f32 + 0.5, y, dz as f32 + 0.5));
                    let (px, py) = view.to_out(p.0, p.1);
                    if px < 0.0 || py < 0.0 || px >= w as f32 || py >= h as f32 {
                        continue;
                    }
                    n += 1;
                    if pick(&world, player, w, h, slide, px, py) == (x, z) {
                        ok += 1;
                    }
                }
            }
            // Not quite all: a tile centre behind a cliff edge shares its
            // pixel with the cliff top in front of it.
            assert!(ok * 100 >= n * 97, "slide {slide:?}: {ok} of {n} picked right");
        }
    }

    /// Walking glides the picture a monitor pixel at a time. A fixed
    /// world point, followed across a slide in small steps, lands within
    /// a pixel of where an unsnapped camera would put it, and never
    /// jumps by more than the step itself moves it.
    #[test]
    fn the_picture_glides_in_output_pixels() {
        let world = World::new(0xDEAD_BEEF);
        let player = (0, 2);
        let (w, h) = (1184, 752);
        // Off the pixel grid: a point that projects onto a pixel edge
        // flips between the two pixels on rounding noise alone.
        let p = V3::new(2.3, 0.0, 1.6);
        let r = RES_DIV as f32;
        let at = |slide: (f32, f32)| {
            let v = View::new(&world, player, w, h, slide);
            let q = v.cam.project(p);
            // Where the drawn pixel's block lands on the output.
            let (lx, ly) = (q.0.floor(), q.1.floor());
            v.to_out(lx, ly)
        };
        let truth = |slide: (f32, f32)| {
            let (fw, fh) = (w as f32 / r + 2.0 * MARGIN as f32, h as f32 / r + 2.0 * MARGIN as f32);
            let scale = TILE_PX / r / std::f32::consts::SQRT_2;
            let mut c = Cam::new(fw, fh, scale, V3::new(0.5 + slide.0, 0.0, 0.5 + slide.1));
            c.origin.y = View::new(&world, player, w, h, slide).cam.origin.y;
            let q = c.project(p);
            ((q.0 - MARGIN as f32) * r, (q.1 - MARGIN as f32) * r)
        };
        for axis in 0..2 {
            let mut last: Option<(f32, f32)> = None;
            for k in 0..=60 {
                let s = k as f32 / 60.0;
                let slide = if axis == 0 { (s, 0.0) } else { (0.0, s) };
                let (x, y) = at(slide);
                let (tx, ty) = truth(slide);
                // The drawn block's corner sits within a block of the
                // true point, and the glide keeps it there at every step.
                assert!((x - tx).abs() <= r + 1.0 && (y - ty).abs() <= r + 1.0, "slide {slide:?}: drawn ({x},{y}) true ({tx},{ty})");
                if let Some((lx, ly)) = last {
                    let step = (x - lx).abs().max((y - ly).abs());
                    assert!(step <= 2.0, "slide {slide:?} jumped {step} px");
                }
                last = Some((x, y));
            }
        }
    }

    /// The hover sprite is a ring round the tile the frame draws there:
    /// the tile's projected centre falls inside the sprite and is clear,
    /// and the ring itself is ink.
    #[test]
    fn the_hover_sprite_rings_its_tile() {
        let world = World::new(0xDEAD_BEEF);
        let sp = crate::player::Player::spawn();
        let player = (sp.x, sp.y);
        let (w, h) = (1184, 752);
        for (slide, tile) in [((0.0, 0.0), (player.0 + 2, player.1 + 1)), ((0.6, 0.0), (player.0 - 3, player.1 + 2))] {
            let s = hover_sprite(&world, player, w, h, slide, tile).expect("on screen");
            // Through `pick`, the sprite's middle is the tile it rings.
            let (mx, my) = (s.x + s.w / 2, s.y + s.h / 2);
            assert_eq!(pick(&world, player, w, h, slide, mx as f32, my as f32), tile);
            let a = |x: i32, y: i32| s.px[((y * s.w + x) * 4 + 3) as usize];
            assert_eq!(a(s.w / 2, s.h / 2), 0, "the middle is clear");
            assert!(s.px.chunks_exact(4).filter(|p| p[3] > 0).count() > 50, "the ring is drawn");
        }
    }

    /// The wet-cell cache answers for the world cell asked about, however
    /// far the player has walked since it was filled. It was keyed on the
    /// cell's offset from the player, so after a walk it handed back the
    /// answer for wherever the player used to be, and the sea changed how
    /// rough it was as the player came toward it.
    #[test]
    fn the_wet_cell_cache_is_keyed_on_the_world() {
        let world = World::new(0xDEAD_BEEF);
        let truth = |wx: i32, wz: i32| tile_h(world.get_cached(wx, wz), wx, wz) < 0.2;
        let mut checked = 0;
        for k in 0..400 {
            let (ci, cj) = (k % 20 - 10, k / 20 - 10);
            // The same offset from two players far apart: one on the
            // spawn coast, one well inland of it.
            for base in [(0, 2), (900, -700)] {
                let (wx, wz) = (base.0 + ci * 4 + 2, base.1 + cj * 4 + 2);
                assert_eq!(cell_is_wet(&world, wx, wz), truth(wx, wz), "cell at {wx},{wz}");
                checked += 1;
            }
        }
        assert_eq!(checked, 800);
    }

    thread_local! {
        /// Pixels the last `render` on this thread drew nothing on.
        pub(super) static VOID: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// Held by the frame-time test and by the tests that render, so the
    /// timing measures a frame and not its neighbours.
    static HEAVY: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// Every pixel of the view gets drawn, at any window size and with
    /// the camera slid to either end of a step. A tile window too small
    /// for the screen shows as empty corners.
    #[test]
    fn the_view_has_no_void_at_its_corners() {
        let _turn = HEAVY.lock().unwrap_or_else(|e| e.into_inner());
        let world = World::new(0xDEAD_BEEF);
        for (w, h) in [(1184, 752), (1500, 1000), (2100, 1500), (2400, 1500), (2600, 900)] {
            for slide in [(0.0f32, 0.0f32), (0.9, 0.0), (-0.9, 0.0), (0.0, 0.9), (0.0, -0.9)] {
                let _ = render(
                    &world,
                    (0, 2),
                    w,
                    h,
                    (1.0, 1.0, 1.0),
                    13.0,
                    40.0,
                    Air::wind(0.35),
                    Marks {
                        slide,
                        ..Marks::default()
                    },
                );
                let n = VOID.with(|v| v.get());
                assert_eq!(n, 0, "{w}x{h} slide {slide:?}: {n} empty pixels");
            }
        }
    }

    use super::*;

    /// The renderer runs inside a 20fps tick, so a frame has 50ms total
    /// for world simulation, the terminal diff and this. Anything near
    /// that budget stalls the game and, because the framebuffer goes to
    /// the compositor, the desktop with it.
    /// Dump a frame to /tmp for visual inspection without putting a
    /// window over whatever the user is doing.
    #[test]
    #[ignore]
    fn dump_frame() {
        use std::io::Write;
        let world = World::new(0xDEAD_BEEF);
        let (w, h) = (1332, 940);
        let c = render(
            &world,
            (0, 2),
            w,
            h,
            (1.0, 1.0, 1.0),
            13.0,
            110.0,
            Air::wind(0.35),
            Marks {
                hover: Some((2, 1)),
                focus: None,
                hover_obj: None,
                target: Some((-2, 4)),
                cast: Some(CastView {
                    bobber: (0, 6),
                    facing: (0, 1),
                    charge: None,
                    biting: true,
                    flew_at: 0.0,
                    bit_at: 0.0,
                }),
                slide: (0.0, 0.0),
            },
        );
        let mut f = std::fs::File::create("/tmp/fishcli-frame.ppm").unwrap();
        write!(f, "P6\n{w} {h}\n255\n").unwrap();
        let rgb: Vec<u8> =
            c.px.chunks_exact(4)
                .flat_map(|p| [p[0], p[1], p[2]])
                .collect();
        f.write_all(&rgb).unwrap();
    }

    /// Four frames of the nearest whirlpool, a third of a second apart.
    /// Whirlpools are sparse and there is never one at spawn, so without
    /// this you cannot look at the thing you are tuning; and a single
    /// still cannot tell you whether it is turning.
    #[test]
    #[ignore]
    fn dump_vortex() {
        use std::io::Write;
        let world = World::new(0xDEAD_BEEF);
        let vs = vortices(&world, (0, 2), 260);
        let v = vs.first().copied().expect("no vortex near spawn");
        // Stand off a little, so the player is not in the eye.
        let p = (v.x.round() as i32 - 10, v.z.round() as i32 - 10);
        println!(
            "vortex at {:.0},{:.0} r {:.1} spin {}",
            v.x, v.z, v.r, v.spin
        );
        let (w, h) = (1332, 940);
        for (n, tick) in [(0u32, 0.0f64), (1, 13.0), (2, 26.0), (3, 39.0)] {
            let c = render(
                &world,
                p,
                w,
                h,
                (1.0, 1.0, 1.0),
                13.0,
                tick,
                Air::wind(0.35),
                Marks::default(),
            );
            let mut f = std::fs::File::create(format!("/tmp/fishcli-vortex-{n}.ppm")).unwrap();
            write!(f, "P6\n{w} {h}\n255\n").unwrap();
            let rgb: Vec<u8> =
                c.px.chunks_exact(4)
                    .flat_map(|p| [p[0], p[1], p[2]])
                    .collect();
            f.write_all(&rgb).unwrap();
        }
    }

    #[test]
    #[ignore]
    fn dump_forest() {
        use std::io::Write;
        let world = World::new(0xDEAD_BEEF);
        let mut best = (0, 2);
        'o: for r in 1..40 {
            for dy in -r..=r {
                for dx in -r..=r {
                    if is_tree(world.get_cached(dx, 2 + dy)) {
                        best = (dx, 2 + dy);
                        break 'o;
                    }
                }
            }
        }
        println!("forest at {best:?}");
        let (w, h) = (1332, 940);
        let c = render(
            &world,
            best,
            w,
            h,
            (1.0, 1.0, 1.0),
            13.0,
            40.0,
            Air::wind(0.35),
            Marks::default(),
        );
        let mut f = std::fs::File::create("/tmp/fishcli-forest.ppm").unwrap();
        write!(f, "P6\n{w} {h}\n255\n").unwrap();
        let rgb: Vec<u8> =
            c.px.chunks_exact(4)
                .flat_map(|p| [p[0], p[1], p[2]])
                .collect();
        f.write_all(&rgb).unwrap();
    }

    /// Per-stage cost in the three village views, at the canvas size a
    /// default 8x16 terminal cell gives. The object stage is the one
    /// buildings and masonry land in.
    #[test]
    #[ignore]
    fn village_frame_cost() {
        let world = World::new(0xDEAD_BEEF);
        let (w, h) = (1184, 752);
        // The spawn, the market square (the busiest view in the game:
        // a square of paving, two rows of stalls and the crowd they
        // bring), the two shops, and a run of curtain wall.
        let mut spots = vec![(0, 2), (0, -19), (0, -27), (0, -8), (-27, -4)];
        if let Some(v) = crate::world::villages_in_rect(-600, -1200, 600, -60, world.seed)
            .into_iter()
            .find(|v| matches!(v.kind, crate::world::VillageKind::Town))
        {
            spots.push((v.ax + 6, v.ay + 10));
        }
        // Every weather, because rain is the one effect that covers the
        // whole frame and the only honest way to report what it costs
        // is beside the dry frame it is compared with.
        let airs: [(&str, Air); 5] = [
            ("dry", Air::wind(0.35)),
            (
                "rain",
                Air {
                    wind: 0.45,
                    rain: 0.60,
                    snow: 0.0,
                    haze: 0.0,
                    wet: 0.60,
                    ..Air::default()
                },
            ),
            (
                "storm",
                Air {
                    wind: 1.0,
                    rain: 1.0,
                    snow: 0.0,
                    haze: 0.0,
                    wet: 1.0,
                    ..Air::default()
                },
            ),
            (
                "blizzard",
                Air {
                    wind: 1.0,
                    rain: 0.0,
                    snow: 1.0,
                    haze: 0.45,
                    wet: 0.0,
                    ..Air::default()
                },
            ),
            (
                "fog",
                Air {
                    wind: 0.05,
                    rain: 0.0,
                    snow: 0.0,
                    haze: 0.80,
                    wet: 0.0,
                    ..Air::default()
                },
            ),
        ];
        for p in spots {
            for (tag, air) in airs {
                let _ = render(
                    &world,
                    p,
                    w,
                    h,
                    (1.0, 1.0, 1.0),
                    13.0,
                    40.0,
                    air,
                    Marks::default(),
                );
                let start = std::time::Instant::now();
                const N: u32 = 40;
                for i in 0..N {
                    let _ = render(
                        &world,
                        p,
                        w,
                        h,
                        (1.0, 1.0, 1.0),
                        13.0,
                        40.0 + i as f64,
                        air,
                        Marks::default(),
                    );
                }
                println!(
                    "{p:?} {tag}: {:.2} ms/frame",
                    start.elapsed().as_secs_f64() * 1000.0 / N as f64
                );
            }
        }
    }

    /// One frame per wall tier, on real terrain, so the three can be
    /// put side by side. A tier that only looks right in isolation has
    /// not done its job: the whole point is that you can tell a hamlet
    /// from a town at a glance across the map.
    #[test]
    #[ignore]
    fn dump_walls() {
        use crate::world::{VillageKind, WallPart, WallTier};
        use std::io::Write;
        let world = World::new(0xDEAD_BEEF);
        let (w, h) = (1332, 940);
        let shot = |name: &str, p: (i32, i32)| {
            let c = render(
                &world,
                p,
                w,
                h,
                (1.0, 1.0, 1.0),
                13.0,
                40.0,
                Air::wind(0.35),
                Marks::default(),
            );
            let mut f = std::fs::File::create(format!("/tmp/fishcli-wall-{name}.ppm")).unwrap();
            write!(f, "P6\n{w} {h}\n255\n").unwrap();
            let rgb: Vec<u8> =
                c.px.chunks_exact(4)
                    .flat_map(|p| [p[0], p[1], p[2]])
                    .collect();
            f.write_all(&rgb).unwrap();
        };
        // The home village's hand-placed rampart, which is the castle
        // tier and the one the player sees first.
        shot("home", (-10, -56));
        shot("home-corner", (-28, 10));
        // One procedural settlement per tier. The tier is read off the
        // wall itself rather than off the size bucket, so this keeps
        // working if the buckets move.
        let mut want: Vec<(WallTier, VillageKind)> = vec![
            (WallTier::Palisade, VillageKind::Hamlet),
            (WallTier::Palisade, VillageKind::Town),
            (WallTier::Stone, VillageKind::Town),
            (WallTier::Castle, VillageKind::Town),
        ];
        for v in crate::world::villages_in_rect(-1600, -1600, 1600, 1600, world.seed) {
            // The south-west corner of the ring, which is the one the
            // camera looks at square on, and far enough along the run
            // to show several bays of it.
            let probe = (-60..60)
                .flat_map(|a| (-60..60).map(move |b| (a, b)))
                .filter_map(|(a, b)| {
                    crate::world::village_wall_at(v.ax + a, v.ay + b, world.seed)
                        .map(|c| (c, (v.ax + a, v.ay + b)))
                })
                .find(|(c, _)| c.part != WallPart::Tower);
            let Some((cell, _)) = probe else { continue };
            let Some(i) = want.iter().position(|&(t, k)| t == cell.tier && k == v.kind) else {
                continue;
            };
            let name = match (cell.tier, v.kind) {
                (WallTier::Palisade, VillageKind::Hamlet) => "hamlet",
                (WallTier::Palisade, _) => "palisade-town",
                (WallTier::Stone, _) => "stone-town",
                _ => "castle-town",
            };
            println!("{name} at {:?}", (v.ax, v.ay));
            shot(name, (v.ax + 8, v.ay + 14));
            // A palisade's fighting platform hangs on the inside of
            // the stakes, so from outside the ring it is correctly
            // invisible and the south-west view says nothing about
            // whether it came out right.
            if cell.tier == WallTier::Palisade {
                shot(&format!("{name}-inside"), (v.ax + 8, v.ay - 14));
            }
            want.remove(i);
            if want.is_empty() {
                break;
            }
        }
        for (t, k) in want {
            println!("{t:?} {k:?}: NOT FOUND");
        }
    }

    /// The street network: a crossroads, a length of the spine, and
    /// the lane behind the high street, which are the three kinds of
    /// road the village has.
    #[test]
    #[ignore]
    fn dump_roads() {
        use std::io::Write;
        let world = World::new(0xDEAD_BEEF);
        let (w, h) = (1332, 940);
        for (name, p) in [
            // The crossroads where the spine meets the high street.
            ("cross", (0, 6)),
            // A length of the spine between the two squares.
            ("spine", (0, -10)),
            // The north lane, a three-wide street with open ground on
            // one side of it: the clearest view of a kerb there is.
            ("lane", (-6, -46)),
            // Down the market square's west flank, where a street runs
            // inside a square and has to be told from it.
            ("flank", (-18, -22)),
        ] {
            let c = render(
                &world,
                p,
                w,
                h,
                (1.0, 1.0, 1.0),
                13.0,
                40.0,
                Air::wind(0.35),
                Marks::default(),
            );
            let mut f = std::fs::File::create(format!("/tmp/fishcli-road-{name}.ppm")).unwrap();
            write!(f, "P6\n{w} {h}\n255\n").unwrap();
            let rgb: Vec<u8> =
                c.px.chunks_exact(4)
                    .flat_map(|p| [p[0], p[1], p[2]])
                    .collect();
            f.write_all(&rgb).unwrap();
        }
    }

    /// Things that move, over a sequence of phases.
    ///
    /// One still cannot show a patrol or a trade. The only thing that
    /// says a guard is walking the circuit rather than standing on a
    /// plinth, or that a smith is working rather than posed, is that
    /// the thing is somewhere else in the next frame, and the only way
    /// to judge that is a strip of frames an equal time apart.
    ///
    /// The watch gets four seconds between frames, which at `PACE` is
    /// about a cell and a half; the trades get half a second, because
    /// a hammer blow is over in less than that.
    #[test]
    #[ignore]
    fn dump_watch() {
        use std::io::Write;
        let world = World::new(0xDEAD_BEEF);
        let (w, h) = (1332, 940);
        for (name, p, step) in [
            ("north", (-10, -57), 80),
            ("west", (-29, -30), 80),
            // The smith, between his smelter and his forge on the high
            // street. Ten ticks apart, so the hammer is caught at
            // different points of the same swing.
            ("smith", (-17, 2), 10),
            // The market, for the mongers behind the stalls.
            ("market", (0, -19), 10),
        ] {
            for k in 0..6 {
                // `wave` is `phase * 0.06` and a tick is 50 ms.
                let c = render(
                    &world,
                    p,
                    w,
                    h,
                    (1.0, 1.0, 1.0),
                    13.0,
                    (k * step) as f64,
                    Air::wind(0.35),
                    Marks::default(),
                );
                let mut f =
                    std::fs::File::create(format!("/tmp/fishcli-watch-{name}-{k}.ppm")).unwrap();
                write!(f, "P6\n{w} {h}\n255\n").unwrap();
                let rgb: Vec<u8> =
                    c.px.chunks_exact(4)
                        .flat_map(|p| [p[0], p[1], p[2]])
                        .collect();
                f.write_all(&rgb).unwrap();
            }
        }
    }

    /// Views of the home village: the perimeter rampart, a terrace of
    /// houses, and a procedural town. Buildings and long wall runs are
    /// the two things the game cannot show you at spawn, and both are
    /// where the joints between tiles have to disappear.
    #[test]
    #[ignore]
    fn dump_village() {
        use std::io::Write;
        let world = World::new(0xDEAD_BEEF);
        let (w, h) = (1332, 940);
        let mut shots: Vec<(String, (i32, i32))> = vec![
            // Looking north out of the quay yard at the rod shop and
            // the school, which stand either side of the spine.
            ("wall".into(), (0, -4)),
            // The west side of the high street and the west curtain,
            // with two turrets on it, in one frame.
            ("terrace".into(), (-27, -4)),
            // Along the north curtain, so a long run of wall and three
            // turrets fill the view.
            ("rampart".into(), (-10, -56)),
            // The market hall, from the square's south-east corner.
            // It is the one building standing on its own with sky
            // behind it, so it is the only frame that shows whether
            // the arcade is open under the roof.
            ("market".into(), (7, -20)),
        ];
        // Nearest procedural town, which is where the generated
        // footprints (up to 8x5) actually live.
        if let Some(v) = crate::world::villages_in_rect(-600, -1200, 600, -60, world.seed)
            .into_iter()
            .find(|v| matches!(v.kind, crate::world::VillageKind::Town))
        {
            shots.push(("town".into(), (v.ax + 6, v.ay + 10)));
            // The same town after dark. A window is the one part of a
            // house that is meant to look different at night, and a
            // noon sheet cannot say whether the lamp behind the pane
            // ever reaches the screen.
            let secs = (21.0f32 * 360.0) as u64;
            let ((r, g, b), _amount, gain) = crate::gametime::sun_light(secs);
            let c = render(
                &world,
                (v.ax + 6, v.ay + 10),
                w,
                h,
                (
                    r as f32 / 255.0 * gain,
                    g as f32 / 255.0 * gain,
                    b as f32 / 255.0 * gain,
                ),
                21.0,
                40.0,
                Air::wind(0.35),
                Marks::default(),
            );
            let mut f =
                std::fs::File::create("/tmp/fishcli-houses-village-town-night.ppm").unwrap();
            write!(f, "P6\n{w} {h}\n255\n").unwrap();
            let rgb: Vec<u8> =
                c.px.chunks_exact(4)
                    .flat_map(|p| [p[0], p[1], p[2]])
                    .collect();
            f.write_all(&rgb).unwrap();
        }
        // Nearest floating village, where the huts stand over water and
        // have to be built on posts.
        if let Some(v) = crate::world::villages_in_rect(-900, -1600, 900, -60, world.seed)
            .into_iter()
            .find(|v| matches!(v.kind, crate::world::VillageKind::Floating))
        {
            shots.push(("lake".into(), (v.ax - 18, v.ay - 2)));
        }
        // The Atlantis citadel, which is landmark masonry rather than
        // village masonry and has to look like it.
        {
            let mut sea = World::new(0xDEAD_BEEF);
            sea.dim = crate::world::Dimension::Atlantis;
            let c = render(
                &sea,
                (6, 10),
                w,
                h,
                (1.0, 1.0, 1.0),
                13.0,
                40.0,
                Air::wind(0.35),
                Marks::default(),
            );
            let mut f =
                std::fs::File::create("/tmp/fishcli-houses-village-landmark.ppm").unwrap();
            write!(f, "P6\n{w} {h}\n255\n").unwrap();
            let rgb: Vec<u8> =
                c.px.chunks_exact(4)
                    .flat_map(|p| [p[0], p[1], p[2]])
                    .collect();
            f.write_all(&rgb).unwrap();
        }
        for (name, p) in shots {
            println!("{name} at {p:?}");
            let c = render(
                &world,
                p,
                w,
                h,
                (1.0, 1.0, 1.0),
                13.0,
                40.0,
                Air::wind(0.35),
                Marks::default(),
            );
            let mut f =
                std::fs::File::create(format!("/tmp/fishcli-houses-village-{name}.ppm")).unwrap();
            write!(f, "P6\n{w} {h}\n255\n").unwrap();
            let rgb: Vec<u8> =
                c.px.chunks_exact(4)
                    .flat_map(|p| [p[0], p[1], p[2]])
                    .collect();
            f.write_all(&rgb).unwrap();
        }
    }

    /// The inhabited village: the people in it and the fittings they
    /// use. One shot per fitting, framed from the south so the camera
    /// looks at the face of the thing rather than at its back.
    ///
    /// Positions are the static home village's, which is hand placed
    /// and therefore the only layout that is the same in every seed.
    #[test]
    #[ignore]
    fn dump_folk() {
        use std::io::Write;
        let world = World::new(0xDEAD_BEEF);
        let (w, h) = (1332, 940);
        // The hour is per shot and load bearing. Midday puts the
        // smithy in the shadow of the smithy, which is honest but
        // useless for judging a model, and the lamps only have a job
        // after dark.
        let shots: Vec<(&str, (i32, i32), f32)> = vec![
            // The quay yard: the well at (0, -1), benches at x = +-4,
            // and the thick of the tutorial NPCs.
            ("plaza", (0, 1), 13.0),
            ("plaza-dusk", (0, 1), 20.5),
            // The smithy: smelter at (-17, 0), forge at (-17, 2), with
            // the smith himself between them, on the high street in
            // front of the smithy's own door.
            ("smithy", (-17, 4), 9.0),
            // Camera on the fitting itself, so it lands dead centre of
            // the frame and there is no doubt about which pixels are
            // being judged.
            ("on-forge", (-17, 2), 9.0),
            ("on-well", (0, -1), 13.0),
            ("smithy-noon", (-17, 4), 13.0),
            // The chef's pot, now a hot-food stall on the market
            // square, and the bait bench in the quay yard.
            ("kitchen", (-10, -24), 13.0),
            ("bench", (-4, 2), 13.0),
            // The market: the hall, both stall rows and the crowd.
            ("market", (0, -19), 13.0),
            ("market-dusk", (0, -19), 20.5),
            // The jetty crowd: four fishers and the shipwright.
            ("quay", (0, 14), 13.0),
        ];
        // The home village's fittings, by hand-placed coordinate. Printed
        // rather than asserted: this is a dump test, and what it is for
        // is telling you which cell to go and look at when one of them
        // does not appear in the frames below.
        for (x, y) in [
            (0, -1),
            (-4, 0),
            (-8, 2),
            (8, 2),
            (-17, 0),
            (-17, 2),
            (-10, -28),
            (-4, -2),
            (-8, -21),
            (-6, -23),
        ] {
            println!("tile at ({x}, {y}) = {:?}", world.get_cached(x, y).id_str());
        }
        // Underground, where the tile table used to hand the floor the
        // same green it gives a meadow and the ore seams were holes in
        // the wall. No biomes down here, so the hour only moves the
        // lamp a little.
        for (name, dim) in [
            ("mines", crate::world::Dimension::Mines),
            ("inferno", crate::world::Dimension::Inferno),
        ] {
            let mut deep = World::new(0xDEAD_BEEF);
            deep.dim = dim;
            let c = render(
                &deep,
                (0, 0),
                w,
                h,
                (1.0, 1.0, 1.0),
                13.0,
                40.0,
                Air::wind(0.35),
                Marks::default(),
            );
            let mut f = std::fs::File::create(format!("/tmp/fishcli-folk-{name}.ppm")).unwrap();
            write!(f, "P6\n{w} {h}\n255\n").unwrap();
            let rgb: Vec<u8> =
                c.px.chunks_exact(4)
                    .flat_map(|p| [p[0], p[1], p[2]])
                    .collect();
            f.write_all(&rgb).unwrap();
        }
        for (name, p, hour) in shots {
            println!("{name} at {p:?} at {hour}h");
            // The day cycle's tint is a global the game clock drives,
            // which a test has no business setting, so the two cases
            // that matter are spelled out: full daylight, and the blue
            // wash of late dusk that the lamps have to beat.
            let sun = if (6.0..19.0).contains(&hour) {
                (1.0, 1.0, 1.0)
            } else {
                (0.34, 0.36, 0.52)
            };
            let c = render(
                &world,
                p,
                w,
                h,
                sun,
                hour,
                40.0,
                Air::wind(0.35),
                Marks::default(),
            );
            let mut f = std::fs::File::create(format!("/tmp/fishcli-folk-{name}.ppm")).unwrap();
            write!(f, "P6\n{w} {h}\n255\n").unwrap();
            let rgb: Vec<u8> =
                c.px.chunks_exact(4)
                    .flat_map(|p| [p[0], p[1], p[2]])
                    .collect();
            f.write_all(&rgb).unwrap();
        }
    }

    /// One walk cycle, eight frames apart in phase, in a view with a
    /// crowd in it.
    ///
    /// A still cannot show a gait, and the gait is most of what makes
    /// a four-pixel figure read as a person: every claim about it has
    /// to be checked against a strip, not a frame. Phase is the game
    /// tick, the amble carries a figure through one two-pace cycle in
    /// about forty of them, so the frames below are a cycle divided
    /// into eight.
    #[test]
    #[ignore]
    fn dump_folk_walk() {
        use std::io::Write;
        let world = World::new(0xDEAD_BEEF);
        let (w, h) = (1332, 940);
        for i in 0..8 {
            let c = render(
                &world,
                (0, -19),
                w,
                h,
                (1.0, 1.0, 1.0),
                13.0,
                40.0 + i as f64 * 5.4,
                Air::wind(0.35),
                Marks::default(),
            );
            let mut f =
                std::fs::File::create(format!("/tmp/fishcli-folk-walk-{i}.ppm")).unwrap();
            write!(f, "P6\n{w} {h}\n255\n").unwrap();
            let rgb: Vec<u8> =
                c.px.chunks_exact(4)
                    .flat_map(|p| [p[0], p[1], p[2]])
                    .collect();
            f.write_all(&rgb).unwrap();
        }
    }

    /// One frame per building kind, each centred on a real instance of
    /// it found in a real town.
    ///
    /// Deliberately not a synthetic harness. A model only ever seen on
    /// a flat test plot is not verified: the kinds have to stand on the
    /// ground the generator actually gives them, next to the neighbours
    /// it actually gives them, at the sizes the plan actually rolls.
    /// Two of them (the lighthouse, the boathouse) only appear beside
    /// water, and a harness would never have shown that.
    #[test]
    #[ignore]
    fn dump_kinds() {
        use std::io::Write;
        use crate::world::BuildKind::*;
        let world = World::new(0xDEAD_BEEF);
        let (w, h) = (1332, 940);
        let kinds = [
            ("cottage", Cottage),
            ("lhouse", LHouse),
            ("twostorey", TwoStorey),
            ("dirthut", DirtHut),
            ("roman", Roman),
            ("blacksmith", Blacksmith),
            ("fishershut", FishersHut),
            ("church", Church),
            ("prison", Prison),
            ("lighthouse", Lighthouse),
            ("warehouse", Warehouse),
            ("markethall", MarketHall),
            ("watchtower", Watchtower),
            ("mill", Mill),
            ("boathouse", Boathouse),
            ("tavern", Tavern),
            ("shrine", Shrine),
            ("rodshop", RodShop),
            ("fishingschool", FishingSchool),
        ];
        // One sweep of the map, collecting the first instance of each
        // kind and counting how many kinds each town holds, so the mix
        // shot is taken where there is most to see.
        let mut found: Vec<Option<(i32, i32)>> = vec![None; kinds.len()];
        let mut best = ((0, 0), 0usize);
        for v in crate::world::villages_in_rect(-1400, -1400, 1400, 1400, world.seed) {
            if matches!(v.kind, crate::world::VillageKind::Floating) {
                continue;
            }
            let plan = crate::world::settlement_plan(&v, world.seed);
            let mut here = std::collections::HashSet::new();
            for b in plan.builds() {
                here.insert(format!("{:?}", b.kind));
                for (i, (_, k)) in kinds.iter().enumerate() {
                    if b.kind == *k && found[i].is_none() {
                        found[i] = Some(((b.x0 + b.x1) / 2, (b.y0 + b.y1) / 2));
                    }
                }
            }
            if here.len() > best.1 {
                best = ((v.ax, v.ay), here.len());
            }
        }
        // The lake village is the only place a fisherman's hut stands,
        // and it is not in the slot grid.
        if found[6].is_none() {
            if let Some(v) = crate::world::villages_in_rect(-1400, -1400, 1400, 1400, world.seed)
                .into_iter()
                .find(|v| matches!(v.kind, crate::world::VillageKind::Floating))
            {
                found[6] = Some((v.ax, v.ay));
            }
        }
        let shot = |name: &str, p: (i32, i32)| {
            let c = render(
                &world,
                p,
                w,
                h,
                (1.0, 1.0, 1.0),
                13.0,
                40.0,
                Air::wind(0.35),
                Marks::default(),
            );
            let mut f =
                std::fs::File::create(format!("/tmp/fishcli-kind-{name}.ppm")).unwrap();
            write!(f, "P6\n{w} {h}\n255\n").unwrap();
            let rgb: Vec<u8> =
                c.px.chunks_exact(4)
                    .flat_map(|p| [p[0], p[1], p[2]])
                    .collect();
            f.write_all(&rgb).unwrap();
        };
        for (i, (name, _)) in kinds.iter().enumerate() {
            match found[i] {
                // A few tiles south-east, because that is where the
                // camera looks from: standing on the building itself
                // puts the player inside the model.
                Some((x, y)) => {
                    println!("{name} at {:?}", (x, y));
                    shot(name, (x + 7, y + 9));
                }
                None => println!("{name}: NOT FOUND"),
            }
        }
        println!("mix at {:?} with {} kinds", best.0, best.1);
        shot("mix", (best.0 .0 + 6, best.0 .1 + 10));
    }

    /// One house of each kind, footprint and roof roll the generator
    /// actually places, from the home village and the towns near it,
    /// cropped round the roof: `FISHCLI_DUMP/roof-<kind>-<w>x<h>-<roof>.ppm`.
    /// The roll is read off the same keys `bmass`'s caller uses, so a
    /// roof style that never shows up in the default views is still
    /// seen. `FISHCLI_ROOFS=dome,hip` limits the rolls.
    #[test]
    #[ignore]
    fn dump_roofs() {
        use crate::world::BuildKind::*;
        let world = World::new(0xDEAD_BEEF);
        let dir = std::env::var("FISHCLI_DUMP").unwrap_or_else(|_| "/tmp".into());
        let only = std::env::var("FISHCLI_ROOFS").ok().filter(|s| !s.is_empty());
        let mut builds = Vec::new();
        for y in -62..=5 {
            for x in -33..=33 {
                if let Some(b) = crate::world::build_at(x, y, world.seed) {
                    builds.push(b);
                }
            }
        }
        for v in crate::world::villages_in_rect(-600, -600, 600, 600, world.seed) {
            if !matches!(v.kind, crate::world::VillageKind::Floating) {
                builds.extend(crate::world::settlement_plan(&v, world.seed).builds().copied());
            }
        }
        // The roll in the renderer, for a house on dry ground.
        let roll = |b: &crate::world::Build| -> Option<&'static str> {
            let st = match b.kind {
                Cottage | LHouse => 1,
                TwoStorey | Tavern => 2,
                _ => return None,
            };
            let (kx, kz) = (b.x0, b.y0);
            let sel = r01(kx, kz, 0x9150);
            let flatp = match st {
                1 if sel >= 0.70 => 0.42,
                2 if sel >= 0.78 => 1.0,
                _ => 0.0,
            };
            let flat = r01(kx, kz, 0x9152) < flatp;
            let hipped = !flat && r01(kx, kz, 0x9153) < 0.26;
            let domed = !flat && !hipped && st >= 2 && r01(kx, kz, 0x9156) < 0.30
                || !flat && !hipped && st == 1 && r01(kx, kz, 0x9156) < 0.12;
            let turned = r01(kx, kz, 0x9157) < 0.40;
            Some(if flat {
                "flat"
            } else if hipped {
                "hip"
            } else if domed {
                "dome"
            } else if turned {
                "turned"
            } else {
                "pitch"
            })
        };
        let (w, h) = (1500, 1000);
        let mut seen = std::collections::HashSet::new();
        for b in &builds {
            let Some(r) = roll(b) else { continue };
            if only.as_ref().is_some_and(|o| !o.split(',').any(|s| s == r)) {
                continue;
            }
            let name = format!("roof-{:?}-{}x{}-{r}", b.kind, b.w(), b.h()).to_lowercase();
            if !seen.insert(name.clone()) {
                continue;
            }
            println!("{name} at {:?}", (b.x0, b.y0));
            // From the south-east, which is where the camera looks
            // from, so the building is above the centre of the frame.
            let c = render(
                &world,
                (b.x1 + 3, b.y1 + 3),
                w,
                h,
                (1.0, 1.0, 1.0),
                13.0,
                40.0,
                Air::wind(0.3),
                Marks::default(),
            );
            let (cx, cy, cw, ch) = (450, 120, 600, 460);
            let mut out = format!("P6\n{cw} {ch}\n255\n").into_bytes();
            for y in cy..cy + ch {
                for x in cx..cx + cw {
                    let i = ((y * w + x) * 4) as usize;
                    out.extend_from_slice(&c.px[i..i + 3]);
                }
            }
            std::fs::write(format!("{dir}/{name}.ppm"), out).unwrap();
        }
    }

    /// The mill, swept over consecutive ticks at a still wind and at a
    /// storm.
    ///
    /// A still cannot show a rotation, so the only way to judge this is
    /// a strip: the sails have to have moved between every pair of
    /// frames, the storm strip has to have turned further than the calm
    /// one over the same ticks, and nothing else in frame may have
    /// moved with them.
    #[test]
    #[ignore]
    fn dump_mill() {
        let world = World::new(0xDEAD_BEEF);
        let (w, h) = (1332, 940);
        let mut at = None;
        'o: for v in crate::world::villages_in_rect(-1400, -1400, 1400, 1400, world.seed) {
            for b in crate::world::settlement_plan(&v, world.seed).builds() {
                if b.kind == crate::world::BuildKind::Mill {
                    at = Some(((b.x0 + b.x1) / 2 + 7, (b.y0 + b.y1) / 2 + 9));
                    break 'o;
                }
            }
        }
        let Some(p) = at else {
            println!("mill: NOT FOUND");
            return;
        };
        println!("mill at {p:?}");
        for (tag, wind) in [("calm", 0.05f32), ("storm", 1.0)] {
            for n in 0..6 {
                let c = render(
                    &world,
                    p,
                    w,
                    h,
                    (1.0, 1.0, 1.0),
                    13.0,
                    40.0 + n as f64 * 2.0,
                    Air::wind(wind),
                    Marks::default(),
                );
                ppm(&format!("mill-{tag}-{n}"), &c, w, h);
            }
        }
    }

    /// A click anywhere on a jetty has to select jetty.
    ///
    /// `pick` inverts the camera, so it has to invert the surface that
    /// was actually drawn. Planks stand `DECK_RISE` above the water
    /// they are driven into, and resolving against the water instead
    /// selected whichever tile happened to lie under the cursor at sea
    /// level. The error is only a few pixels, so one plank beside the
    /// player proves nothing: this walks every plank in reach, because
    /// the ones that cross a tile boundary are the ones that broke.
    #[test]
    fn a_click_on_a_pier_picks_the_pier() {
        let _turn = HEAVY.lock().unwrap_or_else(|e| e.into_inner());
        let world = World::new(0xDEAD_BEEF);
        let player = (0, 2);
        let (w, h) = (1184, 752);
        let lw = (w / RES_DIV).max(1) as f32;
        let lh = (h / RES_DIV).max(1) as f32;
        let s = TILE_PX / RES_DIV as f32 / std::f32::consts::SQRT_2;
        let (sy, cyw) = YAW.sin_cos();
        let (sp, cp) = PITCH.sin_cos();
        let surf = |x: i32, y: i32| walk_h(&world, x, y);
        let h0 = surf(player.0, player.1);
        let mut planks = 0;
        let mut wrong = Vec::new();
        for dz in -24..=24i32 {
            for dx in -24..=24i32 {
                let c = (player.0 + dx, player.1 + dz);
                if !matches!(world.get_cached(c.0, c.1), Tile::Dock) {
                    continue;
                }
                planks += 1;
                // Forward-project the middle of the plank, which is
                // where the eye and the cursor both are.
                let (fx, fz) = (dx as f32 + 0.5, dz as f32 + 0.5);
                let (diff, sum) = (fx - fz, fx + fz - 1.0);
                let vert = cp * (surf(c.0, c.1) - h0) - sum * sy * sp;
                let px = (diff * s * cyw + lw * 0.5) * RES_DIV as f32;
                let py = (lh * 0.5 - vert * s) * RES_DIV as f32;
                let got = pick(&world, player, w, h, (0.0, 0.0), px, py);
                if !matches!(world.get_cached(got.0, got.1), Tile::Dock) {
                    wrong.push((c, got));
                }
            }
        }
        assert!(planks > 0, "no jetty within reach of spawn");
        assert!(
            wrong.is_empty(),
            "{} of {planks} planks picked something else: {:?}",
            wrong.len(),
            &wrong[..wrong.len().min(5)]
        );
    }

    /// Render wherever props are packed densest, which is the only view
    /// that shows several tree species and boulder shapes side by side.
    #[test]
    #[ignore]
    fn dump_props() {
        use std::io::Write;
        let world = World::new(0xDEAD_BEEF);
        let mut best = ((0, 2), -1i32);
        for cy in (-240..240).step_by(6) {
            for cx in (-240..240).step_by(6) {
                let (mut n, mut rocks, mut sand) = (0, 0, 0);
                for dy in -7..=7 {
                    for dx in -7..=7 {
                        let t = world.get_cached(cx + dx, cy + dy);
                        if is_tree(t) {
                            n += 1;
                        }
                        if is_boulder(t) {
                            rocks += 1;
                            n += 3;
                        }
                        if matches!(t, Tile::Sand) {
                            sand += 1;
                        }
                    }
                }
                // Sand in frame means the beach species show up too.
                if rocks > 0 && sand > 6 && n > best.1 {
                    best = ((cx, cy), n);
                }
            }
        }
        println!("props at {:?} score {}", best.0, best.1);
        let (w, h) = (1332, 940);
        let c = render(
            &world,
            best.0,
            w,
            h,
            (1.0, 1.0, 1.0),
            13.0,
            40.0,
            Air::wind(0.35),
            Marks::default(),
        );
        let mut f = std::fs::File::create("/tmp/fishcli-props-sheet.ppm").unwrap();
        write!(f, "P6\n{w} {h}\n255\n").unwrap();
        let rgb: Vec<u8> =
            c.px.chunks_exact(4)
                .flat_map(|p| [p[0], p[1], p[2]])
                .collect();
        f.write_all(&rgb).unwrap();
    }

    /// The same scene at six times of day, which is the only way to see
    /// whether the shadows really follow the sun: a single still cannot
    /// tell a cast shadow from a painted-on smudge, and the thing that
    /// gives the technique away is a shadow pointing the same way at
    /// breakfast and at sunset. Lit with the real day curve as well, so
    /// the night frames show the shadows faded out rather than merely
    /// recoloured.
    #[test]
    #[ignore]
    fn dump_shadows() {
        use std::io::Write;
        let world = World::new(0xDEAD_BEEF);
        // Somewhere with trees, stone and masonry in one frame, so one
        // sheet covers every caster.
        let mut best = ((0, 2), -1i32);
        for cy in (-240..240).step_by(5) {
            for cx in (-240..240).step_by(5) {
                let mut n = 0;
                for dy in -8..=8 {
                    for dx in -8..=8 {
                        let t = world.get_cached(cx + dx, cy + dy);
                        if is_tree(t) {
                            n += 2;
                        }
                        if is_boulder(t) {
                            n += 2;
                        }
                        if matches!(t, Tile::Roof | Tile::Wall) {
                            n += 6;
                        }
                        if matches!(t, Tile::Dock) {
                            n += 5;
                        }
                    }
                }
                if n > best.1 {
                    best = ((cx, cy), n);
                }
            }
        }
        println!("shadow sheet at {:?} score {}", best.0, best.1);
        let (w, h) = (1332, 940);
        for hour in [6.5f32, 9.0, 12.0, 15.0, 17.5, 21.0] {
            // Real day curve, so the frames differ in colour and in
            // shadow length exactly as the game's own clock makes them.
            // Six real seconds to the game minute, so an hour of game
            // clock is 360 seconds of play.
            let secs = (hour * 360.0) as u64;
            let ((r, g, b), _amount, gain) = crate::gametime::sun_light(secs);
            let sun = (
                r as f32 / 255.0 * gain,
                g as f32 / 255.0 * gain,
                b as f32 / 255.0 * gain,
            );
            let c = render(
                &world,
                best.0,
                w,
                h,
                sun,
                hour,
                40.0,
                Air::wind(0.35),
                Marks::default(),
            );
            let name = format!("/tmp/fishcli-shadows-{:03}.ppm", (hour * 10.0) as u32);
            let mut f = std::fs::File::create(&name).unwrap();
            write!(f, "P6\n{w} {h}\n255\n").unwrap();
            let rgb: Vec<u8> =
                c.px.chunks_exact(4)
                    .flat_map(|p| [p[0], p[1], p[2]])
                    .collect();
            f.write_all(&rgb).unwrap();
        }
    }

    /// Flood-fill the ground the player can actually reach on foot, and
    /// report what it is made of. `Tile::walkable` includes the Atlantis
    /// sea floor (DeepWater, Seabed, Kelp), so a naive fill escapes
    /// straight out to sea and reports a continent where there is an
    /// islet.
    #[test]
    #[ignore]
    fn spawn_landmass() {
        use std::collections::{HashMap, VecDeque};
        for seed in [0xDEAD_BEEFu32, 1, 7, 42, 1234, 99991, 0x5EED, 0xABCDEF] {
            let world = World::new(seed);
            let start = (0, 2);
            let mut seen: HashMap<(i32, i32), Tile> = HashMap::new();
            let mut q = VecDeque::new();
            let dry =
                |t: Tile| t.walkable() && !matches!(t, Tile::DeepWater | Tile::Seabed | Tile::Kelp);
            q.push_back(start);
            seen.insert(start, world.get(start.0, start.1));
            let (mut x0, mut x1, mut y0, mut y1) = (0, 0, 0, 0);
            while let Some((x, y)) = q.pop_front() {
                x0 = x0.min(x);
                x1 = x1.max(x);
                y0 = y0.min(y);
                y1 = y1.max(y);
                if seen.len() > 40_000 {
                    break;
                }
                for (dx, dy) in [(0, 1), (0, -1), (1, 0), (-1, 0)] {
                    let n = (x + dx, y + dy);
                    if seen.contains_key(&n) {
                        continue;
                    }
                    let t = world.get(n.0, n.1);
                    if !dry(t) {
                        continue;
                    }
                    seen.insert(n, t);
                    q.push_back(n);
                }
            }
            let mut hist: HashMap<&str, usize> = HashMap::new();
            for t in seen.values() {
                *hist.entry(t.id_str()).or_default() += 1;
            }
            let mut h: Vec<_> = hist.into_iter().collect();
            h.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
            h.truncate(5);
            println!(
                "seed {seed:#x}: {} tiles, x {}..{} y {}..{}  {:?}",
                seen.len(),
                x0,
                x1,
                y0,
                y1,
                h
            );
        }
    }

    /// Render the same place from two camera positions and check the
    /// overlapping region matches.
    ///
    /// Terrain detail is procedural, so every noise lookup must be keyed
    /// on world coordinates. Key one on camera-local coordinates by
    /// mistake and it silently re-rolls as the player walks: the ground
    /// crawls, the coastline slides along with you, and nothing in a
    /// single screenshot looks wrong.
    #[test]
    #[ignore]
    fn world_does_not_move_with_the_camera() {
        use std::io::Write;
        let world = World::new(0xDEAD_BEEF);
        let (w, h) = (1332, 940);
        for (name, px) in [("a", 0), ("b", 4)] {
            let c = render(
                &world,
                (px, 2),
                w,
                h,
                (1.0, 1.0, 1.0),
                13.0,
                40.0,
                Air::wind(0.35),
                Marks::default(),
            );
            let mut f = std::fs::File::create(format!("/tmp/anchor-{name}.ppm")).unwrap();
            write!(f, "P6\n{w} {h}\n255\n").unwrap();
            let rgb: Vec<u8> =
                c.px.chunks_exact(4)
                    .flat_map(|p| [p[0], p[1], p[2]])
                    .collect();
            f.write_all(&rgb).unwrap();
        }
    }

    /// Moving the camera by (+1, -1) tiles is an exact 44 output pixel
    /// horizontal translation and nothing else, so two frames a step
    /// apart must agree pixel for pixel once one is slid over. Anything
    /// that does not is keyed on the camera rather than on the world,
    /// which is what crawls and flickers while the player walks.
    #[test]
    #[ignore]
    fn dump_stability() {
        let world = World::new(0xDEAD_BEEF);
        let (w, h) = (1184, 752);
        // Dry and then in a downpour. Rain covers the whole frame and is
        // the thinnest thing in it, so it is the likeliest effect in the
        // renderer to have been keyed on the camera by accident; the
        // rainy pair is what proves it was not.
        for (tag, air) in [
            ("", Air::wind(0.35)),
            (
                "rain-",
                Air {
                    wind: 0.45,
                    rain: 0.60,
                    snow: 0.0,
                    haze: 0.0,
                    wet: 0.60,
                    ..Air::default()
                },
            ),
        ] {
            for (name, p) in [("a", (0, 2)), ("b", (1, 1))] {
                let c =
                    render(&world, p, w, h, (1.0, 1.0, 1.0), 13.0, 40.0, air, Marks::default());
                ppm(&format!("fxp-stab-{tag}{name}"), &c, w, h);
            }
        }
    }

    /// The rain belongs to the world, not to the camera.
    ///
    /// Asserted rather than looked at, and exactly rather than nearly,
    /// because there is a way to put the camera in the same world place
    /// twice by two different routes. The walk animation slides the
    /// camera a fraction of a tile off the tile the player logically
    /// occupies, so standing on tile (0, 2) slid a whole tile toward +x
    /// puts the eye exactly where standing on tile (1, 2) does. Every
    /// pixel of those two frames has to agree, and anything keyed on
    /// `player` rather than on where a thing is in the world differs by
    /// a whole tile step, so there is no tolerance to argue about.
    ///
    /// The walking figure itself is the one thing that legitimately
    /// differs between the two: it is mid-stride in one and standing in
    /// the other, which is what the slide is for. So the same pair is
    /// rendered dry first and those pixels are excluded; everywhere
    /// else the rainy pair must agree to the byte.
    ///
    /// This is the cheap half of `dump_stability`: that one answers
    /// what a walking frame looks like, this one answers whether the
    /// weather is nailed down, and it answers it in a tenth of a second
    /// without anyone having to look at a picture.
    /// A camera that moves a fraction of a rendered pixel must move the
    /// picture by whole pixels and change nothing else.
    ///
    /// The scene is rasterised at a third of the output resolution, so a
    /// camera sliding smoothly puts every edge at a new sub-pixel phase
    /// each frame: an outline that covers a pixel centre on one frame
    /// misses it on the next, and the whole view shimmers while the
    /// player walks. Snapped to the world's pixel grid instead, two
    /// frames a fraction of a pixel apart are the same picture moved by
    /// an integer number of pixels. Compared in the middle of the view
    /// (the vignette is a smooth screen-space ramp, so the frame edges
    /// legitimately change a level or two) and away from the walking
    /// figure, which is mid-stride in one frame and not the other.
    #[test]
    fn a_sliding_camera_moves_whole_pixels() {
        let _turn = HEAVY.lock().unwrap_or_else(|e| e.into_inner());
        let world = World::new(0xDEAD_BEEF);
        let (w, h) = (420, 300);
        let (lw, lh) = ((w / RES_DIV) as usize, (h / RES_DIV) as usize);
        let low = |slide: (f32, f32)| -> Vec<[u8; 3]> {
            let c = render(
                &world,
                (0, 2),
                w,
                h,
                (1.0, 1.0, 1.0),
                13.0,
                40.0,
                Air::wind(0.35),
                Marks {
                    slide,
                    ..Marks::default()
                },
            );
            let mut v = Vec::with_capacity(lw * lh);
            for y in 0..lh {
                for x in 0..lw {
                    let i = ((y * RES_DIV as usize) * w as usize + x * RES_DIV as usize) * 4;
                    v.push([c.px[i], c.px[i + 1], c.px[i + 2]]);
                }
            }
            v
        };
        let a = low((0.0, 0.0));
        for slide in [(0.1f32, 0.0f32), (0.0, 0.23), (0.37, -0.12)] {
            let b = low(slide);
            let (cx, cy) = (lw as i32 / 2, lh as i32 / 2);
            let mut best = (usize::MAX, 0usize, (0, 0));
            for sy in -4..=4i32 {
                for sx in -4..=4i32 {
                    let (mut bad, mut n) = (0, 0);
                    for y in lh as i32 / 4..lh as i32 * 3 / 4 {
                        for x in lw as i32 / 4..lw as i32 * 3 / 4 {
                            if (x - cx).abs() < 14 && (cy - 18..cy + 8).contains(&y) {
                                continue;
                            }
                            let (bx, by) = (x + sx, y + sy);
                            let pa = a[y as usize * lw + x as usize];
                            let pb = b[by as usize * lw + bx as usize];
                            n += 1;
                            if (0..3).any(|k| pa[k].abs_diff(pb[k]) > 4) {
                                bad += 1;
                            }
                        }
                    }
                    if bad < best.0 {
                        best = (bad, n, (sx, sy));
                    }
                }
            }
            let (bad, n, shift) = best;
            assert!(
                bad * 200 < n,
                "slide {slide:?}: best whole-pixel shift {shift:?} still differs on {bad} of {n} pixels"
            );
        }
    }

    #[test]
    fn rain_does_not_swim_with_the_camera() {
        let _turn = HEAVY.lock().unwrap_or_else(|e| e.into_inner());
        let world = World::new(0xDEAD_BEEF);
        let (w, h) = (420, 300);
        let wet = Air {
            wind: 0.45,
            rain: 0.60,
            snow: 0.0,
            haze: 0.0,
            wet: 0.60,
            ..Air::default()
        };
        let shot = |p: (i32, i32), slide: (f32, f32), air: Air| {
            render(
                &world,
                p,
                w,
                h,
                (1.0, 1.0, 1.0),
                13.0,
                40.0,
                air,
                Marks {
                    slide,
                    ..Marks::default()
                },
            )
        };
        // The same eye, reached two ways: a whole tile of slide off one
        // tile, and no slide off the next one along.
        let here = ((0, 2), (1.0f32, 0.0f32));
        let there = ((1, 2), (0.0f32, 0.0f32));
        let da = shot(here.0, here.1, Air::wind(0.45));
        let db = shot(there.0, there.1, Air::wind(0.45));
        let ra = shot(here.0, here.1, wet);
        let rb = shot(there.0, there.1, wet);
        let mut moved = 0;
        let mut figure = 0;
        for i in 0..ra.px.len() {
            if da.px[i].abs_diff(db.px[i]) > 1 {
                figure += 1;
            } else if ra.px[i].abs_diff(rb.px[i]) > 1 {
                moved += 1;
            }
        }
        // Not exactly zero, and the slack is one rendered pixel's
        // worth rather than a judgement call. A facet's world position
        // is its local position plus the player's tile, and the two
        // routes add those two numbers in a different order, so a
        // facet sitting exactly on the threshold of a puddle can round
        // to either side of it. That is a pixel or two, at a delta of
        // four. Anything keyed on the camera instead of on the world
        // moves by a whole tile step and shows up in the thousands.
        let slack = ra.px.len() / 10_000;
        assert!(
            moved <= slack,
            "{moved} of {} channels moved with the eye, over the {slack} \
             a rounding can account for ({figure} were the walking figure)",
            ra.px.len()
        );
    }

    /// Every weather the sky can do, from one spot, plus rain swept over
    /// consecutive frames.
    ///
    /// Waiting for rain is not a loop anyone can work in - the weather
    /// turns over once a game day - so this forces each state directly
    /// rather than going through the daily roll. `FISHCLI_WEATHER` does
    /// the same thing for the running game.
    ///
    /// The sweep is the part that matters. Rain is motion: a still can
    /// only say whether the streaks are the right length and the right
    /// weight, and the questions that actually decide whether it reads
    /// as rain - does it fall, does it fall the same way everywhere,
    /// does it hold still in the world while it does - need frames in
    /// sequence. The steps are thirds of a tick, because the picture is
    /// redrawn about three times a tick at 60Hz and that is the step
    /// size any crawl would show up at.
    #[test]
    #[ignore]
    fn dump_weather() {
        let world = World::new(0xDEAD_BEEF);
        let (w, h) = (1184, 752);
        let sp = crate::player::Player::spawn();
        let p = (sp.x, sp.y);
        let states: [(&str, Air); 7] = [
            ("clear", Air::wind(0.15)),
            (
                "rain",
                Air {
                    wind: 0.45,
                    rain: 0.60,
                    snow: 0.0,
                    haze: 0.0,
                    wet: 0.60,
                    ..Air::default()
                },
            ),
            (
                "storm",
                Air {
                    wind: 1.0,
                    rain: 1.0,
                    snow: 0.0,
                    haze: 0.0,
                    wet: 1.0,
                    ..Air::default()
                },
            ),
            (
                "snow",
                Air {
                    wind: 0.35,
                    rain: 0.0,
                    snow: 0.55,
                    haze: 0.0,
                    wet: 0.0,
                    ..Air::default()
                },
            ),
            (
                "blizzard",
                Air {
                    wind: 1.0,
                    rain: 0.0,
                    snow: 1.0,
                    haze: 0.45,
                    wet: 0.0,
                    ..Air::default()
                },
            ),
            (
                "fog",
                Air {
                    wind: 0.05,
                    rain: 0.0,
                    snow: 0.0,
                    haze: 0.80,
                    wet: 0.0,
                    ..Air::default()
                },
            ),
            // Drizzle, which is the state a weak effect disappears in.
            (
                "drizzle",
                Air {
                    wind: 0.2,
                    rain: 0.22,
                    snow: 0.0,
                    haze: 0.0,
                    wet: 0.22,
                    ..Air::default()
                },
            ),
        ];
        for (tag, air) in states {
            for (hname, hour, sun) in [
                ("noon", 13.0f32, (1.0f32, 1.0, 1.0)),
                ("dusk", 20.5, (0.34, 0.36, 0.52)),
            ] {
                let c = render(&world, p, w, h, sun, hour, 40.0, air, Marks::default());
                ppm(&format!("wx-{tag}-{hname}"), &c, w, h);
            }
        }
        let air = Air {
            wind: 0.45,
            rain: 0.60,
            snow: 0.0,
            haze: 0.0,
            wet: 0.60,
            ..Air::default()
        };
        for n in 0..9 {
            let c = render(
                &world,
                p,
                w,
                h,
                (1.0, 1.0, 1.0),
                13.0,
                40.0 + n as f64 / 3.0,
                air,
                Marks::default(),
            );
            ppm(&format!("wx-sweep-{n}"), &c, w, h);
        }
        // The same step taken on a biome border, which is where the
        // ground palette is a blend of two and so the one place the
        // blend's own anchor can be seen moving.
        //
        // Eyeballed, not differenced. Two frames a step apart cannot
        // be compared pixel for pixel here however the brief reads: a
        // tile step is 44 output pixels and a rendered pixel is three
        // of them, so a single step is 14 and two thirds of a pixel
        // and the whole frame resamples; and the vignette is a
        // function of where a pixel sits in the window, so it moves
        // with the camera on purpose and lays a smooth ten-in-255 ramp
        // across any such difference. Even a three tile step, which is
        // an exact 132 pixel slide, disagrees on nine pixels in ten
        // for that reason alone. What can be asked exactly is asked of
        // the lattice instead: see
        // `the_biome_blend_is_anchored_to_the_world`.
        let e = biome_edge(&world).expect("no biome border on dry land");
        println!("biome border at {e:?}");
        for (name, p) in [("fxp-edge-a", e), ("fxp-edge-b", (e.0 + 1, e.1 - 1))] {
            let c = render(
                &world,
                p,
                w,
                h,
                (1.0, 1.0, 1.0),
                13.0,
                40.0,
                Air::wind(0.35),
                Marks::default(),
            );
            ppm(name, &c, w, h);
        }
    }

    /// Dry open country with two biomes meeting across it.
    ///
    /// Searched for rather than written down, for the reason
    /// `find_biome` is: a hardcoded pair of coordinates stops being a
    /// border the first time anyone touches the biome noise, and a
    /// stability test quietly run on the inside of a meadow proves
    /// nothing, because one biome blended with itself is flat.
    #[cfg(test)]
    fn biome_edge(world: &World) -> Option<(i32, i32)> {
        for cz in (-900..900).step_by(9) {
            for cx in (-900..900).step_by(9) {
                let mut kinds: Vec<Biome> = Vec::new();
                let mut plain = true;
                for dz in (-12..=12).step_by(3) {
                    for dx in (-12..=12).step_by(3) {
                        let (x, z) = (cx + dx, cz + dz);
                        // Ground that actually takes the recolour. Sea,
                        // sand and masonry do not, so a border found
                        // under them would be a border nothing shows.
                        if !takes_biome(tile_look(world.get_cached(x, z)).2) {
                            plain = false;
                            break;
                        }
                        let b = crate::world::cached_biome_at(x, z, world.seed);
                        if !kinds.contains(&b) {
                            kinds.push(b);
                        }
                    }
                    if !plain {
                        break;
                    }
                }
                if plain && kinds.len() >= 2 {
                    return Some((cx, cz));
                }
            }
        }
        None
    }

    /// The ground is a blend of two biome palettes at a border, and
    /// the blend is read off a lattice. Anchor that lattice on the
    /// player and every step re-rolls it: the border crawls and the
    /// colour of a patch of ground changes under the player's feet,
    /// which is the one thing a procedural ground must never do.
    ///
    /// Asked of the lattice rather than of two frames on purpose. A
    /// tile step is 44 output pixels and a rendered pixel is three of
    /// them, so a single step is not a whole number of pixels and two
    /// frames a step apart resample differently no matter what: the
    /// frame-level question drowns this one in sub-pixel noise. What
    /// has to hold is that the tint at a world point does not depend
    /// on where the player is standing, and that is exact.
    #[test]
    fn the_biome_blend_is_anchored_to_the_world() {
        let seed = 0xDEAD_BEEF;
        let world = World::new(seed);
        let e = biome_edge(&world).expect("no biome border on dry land");
        let home = BiomeLattice::new(e, 46, seed, true);
        let mut moved = 0usize;
        let mut total = 0usize;
        // Every offset within a lattice cell and a few beyond it: the
        // bug was a function of the player's position modulo
        // `BIOME_CELL`, so a step that happened to be a whole cell hid
        // it completely.
        for (dx, dz) in [(1, -1), (2, -2), (1, 0), (0, 1), (-1, 1), (5, -7), (13, 4)] {
            let there = BiomeLattice::new((e.0 + dx, e.1 + dz), 46, seed, true);
            for wz in -14..14 {
                for wx in -14..14 {
                    let (fx, fz) = (e.0 as f32 + wx as f32 + 0.5, e.1 as f32 + wz as f32 + 0.5);
                    let (p, q) = (home.at(fx, fz).ground, there.at(fx, fz).ground);
                    total += 1;
                    if (0..3).any(|k| (p[k] - q[k]).abs() > 1e-6) {
                        moved += 1;
                    }
                }
            }
        }
        assert_eq!(
            moved, 0,
            "{moved} of {total} ground tints at the border {e:?} changed with the player"
        );
    }

    /// The home village from the places the player actually stands in
    /// it. At 1184x752, which is the window the frame cost is measured
    /// at, and never zoomed: the question these answer is what the
    /// player sees, and a zoomed crop has flattered this renderer
    /// before.
    #[test]
    #[ignore]
    fn dump_home() {
        use std::io::Write;
        let world = World::new(0xDEAD_BEEF);
        let (w, h) = (1184, 752);
        let sp = crate::player::Player::spawn();
        let shots: Vec<(&str, (i32, i32), f32)> = vec![
            // The spawn, which is the first thing anyone sees of this
            // game and the only view that is the same in every run.
            ("spawn", (sp.x, sp.y), 13.0),
            ("spawn-dusk", (sp.x, sp.y), 20.5),
            // Walking north up the spine: the rod shop and the school
            // either side of it.
            ("shops", (0, -4), 13.0),
            // On the rod shop's doorstep and the school's, so the sign
            // and the rod on the ridge are judged close to.
            ("rodshop", (-8, -5), 13.0),
            ("school", (8, -5), 13.0),
            // Into the market square from its south entrance, which is
            // where the hall and both stall rows are in one frame.
            ("market", (0, -19), 13.0),
            ("market-dusk", (0, -19), 20.5),
            // Beside the hall, down an aisle.
            ("aisle", (-10, -24), 13.0),
            // The square's north side, looking back down it.
            ("square-north", (0, -43), 13.0),
            // The north end of the town, and a corner of the curtain
            // with two turrets on it.
            ("north", (0, -52), 13.0),
            ("corner", (-27, -4), 13.0),
        ];
        for (name, p, hour) in shots {
            println!("{name} at {p:?} at {hour}h");
            let sun = if (6.0..19.0).contains(&hour) {
                (1.0, 1.0, 1.0)
            } else {
                (0.34, 0.36, 0.52)
            };
            let c = render(&world, p, w, h, sun, hour, 40.0, Air::wind(0.35), Marks::default());
            let mut f = std::fs::File::create(format!("/tmp/fishcli-home-{name}.ppm")).unwrap();
            write!(f, "P6\n{w} {h}\n255\n").unwrap();
            let rgb: Vec<u8> =
                c.px.chunks_exact(4)
                    .flat_map(|p| [p[0], p[1], p[2]])
                    .collect();
            f.write_all(&rgb).unwrap();
        }
    }

    /// The cast, frame by frame: the wind-up, the bobber in the air, the
    /// splash and the bite. A still cannot tell you whether a throw
    /// reads as a throw, so this sweeps the whole thing.
    #[test]
    #[ignore]
    fn dump_cast() {
        let world = World::new(0xDEAD_BEEF);
        let (w, h) = (1184, 752);
        // Somewhere the cast is not immediately shunted sideways: dry
        // land with a clear run of open water straight ahead, which is
        // what the throw has to be judged on.
        let mut stand = (0, 2);
        'f: for r in 2..40 {
            for dx in -r..=r {
                for dz in -r..=r {
                    let (x, z) = (dx, 2 + dz);
                    if tile_h(world.get_cached(x, z), x, z) < 0.2 {
                        continue;
                    }
                    if (1..=6).all(|d| {
                        matches!(world.get_cached(x, z + d), Tile::Water | Tile::DeepWater)
                    }) && !matches!(
                        world.get_cached(x, z),
                        Tile::Wall | Tile::Roof | Tile::Dock | Tile::Bench
                    ) {
                        stand = (x, z);
                        break 'f;
                    }
                }
            }
        }
        println!("cast from {stand:?}");
        let flew = 100.0f64;
        // Wind-up at three charges, then every tick of the flight and
        // the splash, then the bite well after it starts.
        let mut shots: Vec<(String, f64, Option<f32>, bool)> = vec![
            ("wind0".into(), flew - 20.0, Some(0.15), false),
            ("wind1".into(), flew - 10.0, Some(0.60), false),
            ("wind2".into(), flew - 1.0, Some(0.98), false),
        ];
        for k in 0..12 {
            let t = k as f64 * 1.25;
            shots.push((format!("fly{k:02}"), flew + t, None, false));
        }
        for k in 0..8 {
            shots.push((format!("bite{k:02}"), flew + 40.0 + k as f64 * 1.5, None, true));
        }
        for (name, ph, charge, biting) in shots {
            let c = render(
                &world,
                stand,
                w,
                h,
                (1.0, 1.0, 1.0),
                13.0,
                ph,
                Air::wind(0.35),
                Marks {
                    hover: None,
                    focus: None,
                    hover_obj: None,
                    target: None,
                    cast: Some(CastView {
                        bobber: (stand.0, stand.1 + 4),
                        facing: (0, 1),
                        charge,
                        biting,
                        flew_at: flew,
                        bit_at: flew + 40.0,
                    }),
                    slide: (0.0, 0.0),
                },
            );
            ppm(&format!("fxp-cast-{name}"), &c, w, h);
        }
    }


    /// Find a real instance of every dimension entrance in the world and
    /// render each one.
    ///
    /// These are the rarest structures in the game: an arched portal is
    /// one cell in forty-five thousand *before* its biome filter, and the
    /// mountain cave entrances live five hundred cells west of spawn.
    /// A model nobody has seen on real terrain is a model that has not
    /// been verified, so the sites are searched for rather than written
    /// down, and the search reports what it could not find instead of
    /// quietly rendering fewer sheets.
    #[test]
    #[ignore]
    fn dump_gates() {
        let world = World::new(0xDEAD_BEEF);
        let mut found: Vec<(String, (i32, i32))> = Vec::new();
        let want = |name: &str, at: (i32, i32), found: &mut Vec<(String, (i32, i32))>| {
            if !found.iter().any(|(n, _)| n == name) {
                found.push((name.to_string(), at));
            }
        };
        // Bespoke coordinates first: these two are fixed and would take
        // a very wide sweep to stumble over.
        for (x, y) in [
            crate::world::SEWER_PORTAL_XY,
            crate::world::WRECKAGE_PORTAL_XY,
        ] {
            if let Some(Gate::Dim(d)) = gate_at(world.get_cached(x, y), x, y, world.seed) {
                want(&format!("{d:?}"), (x, y), &mut found);
            }
        }
        // A lakebed A-frame needs a lake island big enough to hold its
        // whole frame, which is rare enough that it wants a sweep of its
        // own: the hash gate rejects in a few instructions, so a region
        // this size costs less than one `get_cached` pass over a
        // hundredth of it.
        let lake: Vec<(i32, i32)> = (-6000..4i32)
            .into_par_iter()
            .flat_map_iter(|y| {
                (-6000..6000i32)
                    .filter(move |&x| {
                        crate::world::is_lakebed_entrance_anchor(x, y, 0xDEAD_BEEF)
                    })
                    .map(move |x| (x, y))
            })
            .collect();
        if let Some(&(x, y)) = lake.first() {
            want("Lakebed", (x, y), &mut found);
        }
        let hits: Vec<(String, (i32, i32))> = (-2000..4i32)
            .into_par_iter()
            .flat_map_iter(|y| {
                let world = World::new(0xDEAD_BEEF);
                (-2000..2000i32).filter_map(move |x| {
                    let g = gate_at(world.get_cached(x, y), x, y, world.seed)?;
                    Some((
                        match g {
                            Gate::Adit => "Mines".to_string(),
                            Gate::Shaft => "Lakebed".to_string(),
                            Gate::Grotto => "MountainCave".to_string(),
                            Gate::Dim(d) => format!("{d:?}"),
                            Gate::Pyr(..) => return None,
                        },
                        (x, y),
                    ))
                })
            })
            .collect();
        for (name, at) in hits {
            want(&name, at, &mut found);
        }
        found.sort();
        let (w, h) = (1184, 752);
        for (name, (x, y)) in &found {
            println!("{name} at ({x}, {y})");
            // Standing a tile south of the anchor, which is where the
            // player has to be to use it, and at mid-morning so the
            // structures throw a shadow worth looking at.
            let c = render(
                &world,
                (*x, y + 2),
                w,
                h,
                (1.0, 1.0, 1.0),
                9.5,
                40.0,
                Air::wind(0.35),
                Marks {
                    hover: Some((*x, *y)),
                    ..Marks::default()
                },
            );
            ppm(&format!("gate-{}", name.to_lowercase()), &c, w, h);
        }
        // Lakebed is deliberately not on this list. `surface_get`
        // returns Grass for any island cell before it ever reaches
        // `mine_entrance_tile_at`, and a lakebed anchor is required to
        // be on an island, so the tile can never actually exist. The
        // model is built and dispatched; the world cannot place it yet.
        for d in [
            "Mines",
            "MountainCave",
            "Pyramid",
            "HotSpring",
            "Iceshelf",
            "SwampCave",
            "BogCathedral",
            "MirrorLake",
            "Crater",
            "Colosseum",
            "Sewer",
            "Wreckage",
        ] {
            assert!(
                found.iter().any(|(n, _)| n == d),
                "no {d} entrance in the searched region"
            );
        }
    }

    /// Tundra with and without snow falling.
    #[test]
    #[ignore]
    fn dump_tundra() {
        let world = World::new(0xDEAD_BEEF);
        let at = find_biome(&world, Biome::Tundra).expect("a tundra");
        for (name, snow) in [("clear", 0.0f32), ("snow", 0.7)] {
            let c = render(
                &world,
                at,
                1332,
                940,
                (1.0, 1.0, 1.0),
                10.0,
                40.0,
                Air { snow, ..Air::wind(0.3) },
                Marks::default(),
            );
            ppm(&format!("tundra-{name}"), &c, 1332, 940);
        }
    }

    /// A mine entrance in a forest, to see the clearing round it.
    #[test]
    #[ignore]
    fn dump_clearing() {
        let world = World::new(0xDEAD_BEEF);
        let mut n = 0;
        for cy in -16..0 {
            for cx in -60..60 {
                for &(x, y) in crate::world::entrance_anchors_pub(cx, cy, world.seed).iter() {
                    if n < 3 && matches!(crate::world::biome_at_pub(x, y, world.seed), crate::world::Biome::Forest | crate::world::Biome::Meadow) {
                        let c = render(&world, (x, y + 3), 1332, 940, (1.0, 1.0, 1.0), 10.0, 40.0, Air::wind(0.35), Marks::default());
                        ppm(&format!("clearing-{n}"), &c, 1332, 940);
                        n += 1;
                    }
                }
            }
        }
        println!("clearings rendered: {n}");
    }

    /// A river-source mountain from the south and from the side.
    #[test]
    #[ignore]
    fn dump_mountain() {
        let world = World::new(0xDEAD_BEEF);
        let mut at = None;
        'o: for y in -1500..1500 {
            for x in -800..-500 {
                if matches!(crate::world::mountain_at(x, y, world.seed), Some(Tile::MountainEntrance)) {
                    at = Some((x, y));
                    break 'o;
                }
            }
        }
        let (x, y) = at.expect("a mountain");
        println!("mountain entrance at ({x}, {y})");
        for (name, p) in [("south", (x, y + 8)), ("mid", (x, y - 10)), ("east", (x + 20, y - 8))] {
            let c = render(&world, p, 1332, 940, (1.0, 1.0, 1.0), 10.0, 40.0, Air::wind(0.35), Marks::default());
            ppm(&format!("mountain-{name}"), &c, 1332, 940);
        }
    }

    /// The pyramid is raised cell by cell, so the apex shows with the
    /// anchor 14 cells off the south edge of the view.
    #[test]
    fn the_pyramid_apex_shows_without_its_anchor() {
        let world = World::new(0xDEAD_BEEF);
        let (ax, ay) = (713, -2072);
        let count = |at: (i32, i32)| {
            let c = render(
                &world,
                at,
                400,
                300,
                (1.0, 1.0, 1.0),
                10.0,
                40.0,
                Air::wind(0.35),
                Marks::default(),
            );
            // Pale, uniform sand: the masonry's top faces.
            c.px.chunks_exact(4)
                .filter(|p| p[0] > 215 && p[1] > 180 && p[2] < 150)
                .count()
        };
        let (on, off) = (count((ax, ay - 20)), count((ax + 60, ay + 40)));
        assert!(on > off * 3 + 500, "on {on} off {off}");
    }

    /// The pyramid in full, from the south, and with its anchor scrolled
    /// out of frame (the body is built cell by cell).
    #[test]
    #[ignore]
    fn dump_pyramid() {
        let world = World::new(0xDEAD_BEEF);
        let (ax, ay) = (713, -2072);
        assert_eq!(
            crate::world::dim_portal_for(ax, ay, world.seed),
            Some(Dimension::Pyramid)
        );
        for (name, at) in [("south", (ax, ay + 6)), ("north", (ax, ay - 14))] {
            let c = render(
                &world,
                at,
                1332,
                940,
                (1.0, 1.0, 1.0),
                10.0,
                40.0,
                Air::wind(0.35),
                Marks::default(),
            );
            ppm(&format!("pyramid-{name}"), &c, 1332, 940);
        }
    }

    /// Write a canvas out as a PPM. Shared by the dumps below.
    fn ppm(name: &str, c: &Canvas, w: i32, h: i32) {
        use std::io::Write;
        let mut f = std::fs::File::create(format!("/tmp/fishcli-{name}.ppm")).unwrap();
        write!(f, "P6\n{w} {h}\n255\n").unwrap();
        let rgb: Vec<u8> =
            c.px.chunks_exact(4)
                .flat_map(|p| [p[0], p[1], p[2]])
                .collect();
        f.write_all(&rgb).unwrap();
    }

    /// Every kind of water at once, three ticks apart each so you can see
    /// whether the swell travels.
    ///
    /// One scene tells you nothing here, because every parameter that
    /// makes the open sea look better makes a pond look worse. A pond and
    /// a river have to be mirror-flat inside a cut bank; a lake has to be
    /// nearly so; a beach has to keep its sand and its breakers; and the
    /// open sea has to be rough and irregular. The scenes are searched for
    /// rather than written down so they stay real places if the world
    /// generator ever moves them.
    #[test]
    #[ignore]
    fn dump_water() {
        let world = World::new(0xDEAD_BEEF);
        let (w, h) = (1184, 752);
        // The lake shore: the nearest place inside the big inland body at
        // (140, -110) where water meets dry land, which is what the bank
        // has to be judged on.
        let wet = |t: Tile| tile_look(t).2 == Surf::Water;
        let mut bank = (140, -110);
        'f: for r in 0..30 {
            for dz in -r..=r {
                for dx in -r..=r {
                    let (x, z) = (140 + dx, -110 + dz);
                    if wet(world.get_cached(x, z))
                        && [(1, 0), (-1, 0), (0, 1), (0, -1)]
                            .iter()
                            .any(|(a, b)| !wet(world.get_cached(x + a, z + b)))
                    {
                        bank = (x, z);
                        break 'f;
                    }
                }
            }
        }
        // And a pond: water whose whole neighbourhood is narrow, which is
        // the case the swell has to vanish on entirely.
        let room = |x: i32, z: i32| {
            let mut r = 0;
            'g: for rr in 1..12 {
                for d in -rr..=rr {
                    for (px, pz) in [
                        (x + d, z - rr),
                        (x + d, z + rr),
                        (x - rr, z + d),
                        (x + rr, z + d),
                    ] {
                        if !wet(world.get_cached(px, pz)) {
                            break 'g;
                        }
                    }
                }
                r = rr;
            }
            r
        };
        let mut pond = None;
        'p: for cz in (-200..0).step_by(3) {
            for cx in (-200..200).step_by(3) {
                if room(cx, cz) < 2 {
                    continue;
                }
                let mut big = false;
                for dz in (-24..=24).step_by(4) {
                    for dx in (-24..=24).step_by(4) {
                        if room(cx + dx, cz + dz) > 4 {
                            big = true;
                        }
                    }
                }
                if !big {
                    pond = Some((cx, cz));
                    break 'p;
                }
            }
        }
        let pond = pond.expect("no pond");
        // An open-coast beach, away from the home village's masonry
        // seawall: sand against the sea is where the exposed bank profile
        // has to go on looking like a beach.
        let mut beach = (0, 7);
        'b: for x in 20..400 {
            for z in 3..10 {
                if matches!(world.get_cached(x, z), Tile::Sand)
                    && wet(world.get_cached(x, z + 2))
                    && (-2..=2).all(|d| !matches!(world.get_cached(x + d, z), Tile::Wall))
                {
                    beach = (x, z + 3);
                    break 'b;
                }
            }
        }
        println!("bank {bank:?}  pond {pond:?}  beach {beach:?}");
        for (name, p) in [
            ("lake", (140, -110)),
            ("bank", bank),
            ("pond", pond),
            ("beach", beach),
            ("ocean", (0, 13)),
        ] {
            for (n, tick) in [(0u32, 0.0f64), (1, 17.0), (2, 34.0)] {
                let c = render(
                    &world,
                    p,
                    w,
                    h,
                    (1.0, 1.0, 1.0),
                    13.0,
                    tick,
                    Air::wind(0.35),
                    Marks::default(),
                );
                ppm(&format!("water-{name}-{n}"), &c, w, h);
            }
        }
    }

    /// Find the middle of the nearest patch of a biome: the candidate
    /// whose whole neighbourhood is that biome, scored so a deep interior
    /// beats a sliver on a boundary.
    ///
    /// Searched for rather than written down, for the same reason the
    /// water scenes are: a hardcoded pair of coordinates stops being a
    /// desert the first time anyone touches the biome noise, and a dump
    /// test that silently frames a meadow is worse than no dump test.
    #[cfg(test)]
    fn find_biome(world: &World, want: Biome) -> Option<(i32, i32)> {
        let mut best: Option<((i32, i32), (i32, i32))> = None;
        // Wide, because the biome noise puts a wavelength at roughly 45
        // tiles and warps it, so a given biome can be a thousand tiles
        // away in a particular seed. A narrow search quietly framed a
        // meadow and called it a forest.
        for cz in (-1200..1200).step_by(11) {
            for cx in (-1200..1200).step_by(11) {
                // Dry land only. The biome field is defined everywhere,
                // including a thousand tiles out to sea, so scoring on
                // the biome alone framed three of the seven biomes on
                // open ocean - where the ground palette is exactly the
                // thing you cannot see.
                let mut n = 0;
                for dz in (-10..=10).step_by(2) {
                    for dx in (-10..=10).step_by(2) {
                        let (x, z) = (cx + dx, cz + dz);
                        if crate::world::cached_biome_at(x, z, world.seed) == want
                            && tile_look(world.get_cached(x, z)).2 != Surf::Water
                        {
                            n += 1;
                        }
                    }
                }
                // Ties on depth broken by distance from the origin, so
                // the frames come from somewhere a player could walk to
                // rather than from whichever corner the scan started in.
                let d = -(cx * cx + cz * cz) / 4096;
                if best.is_none_or(|b| (n, d) > b.1) {
                    best = Some(((cx, cz), (n, d)));
                }
            }
        }
        best.map(|b| b.0)
    }

    /// One frame per biome, so the ground palette can be compared side by
    /// side instead of one scene at a time. A biome that reads as a
    /// meadow is the exact bug this is here to catch, and it is only
    /// visible against the others.
    #[test]
    #[ignore]
    fn dump_biomes() {
        let world = World::new(0xDEAD_BEEF);
        let (w, h) = (1184, 752);
        for b in [
            Biome::Meadow,
            Biome::Forest,
            Biome::Rocky,
            Biome::Scrub,
            Biome::Desert,
            Biome::Tundra,
            Biome::Swamp,
        ] {
            let Some(p) = find_biome(&world, b) else {
                println!("{} not found", b.label());
                continue;
            };
            println!("{} at {p:?}", b.label());
            let c = render(
                &world,
                p,
                w,
                h,
                (1.0, 1.0, 1.0),
                13.0,
                40.0,
                Air::wind(0.35),
                Marks::default(),
            );
            ppm(
                &format!("biome-{}", b.label().to_lowercase().replace(' ', "-")),
                &c,
                w,
                h,
            );
        }
    }

    /// The desert, swept over consecutive ticks from one fixed viewpoint.
    ///
    /// A still cannot tell a tumbleweed from a dead bush, so the only way
    /// to judge the one piece of this that moves is a strip of frames
    /// from the same place: the weeds have to march downwind across it
    /// and hop while they do, and everything else in frame has to stay
    /// exactly where it was.
    #[test]
    #[ignore]
    fn dump_desert() {
        let world = World::new(0xDEAD_BEEF);
        let (w, h) = (1184, 752);
        let p = find_biome(&world, Biome::Desert).expect("no desert");
        println!("desert at {p:?}");
        for n in 0..8 {
            let c = render(
                &world,
                p,
                w,
                h,
                (1.0, 1.0, 1.0),
                13.0,
                40.0 + n as f64 * 3.0,
                Air::wind(0.35),
                Marks::default(),
            );
            ppm(&format!("desert-{n}"), &c, w, h);
        }
    }

    /// Per-stage cost at the size a real terminal gives: 8x16 cells in a
    /// 150x50 viewport. Run with FISHCLI_ISO_PROF=1 and take the median,
    /// discarding the first frame at each position - that one pays for
    /// every cold cache in the world and is not what a frame costs.
    #[test]
    #[ignore]
    fn stage_cost() {
        let world = World::new(0xDEAD_BEEF);
        for p in [(0, 13), (140, -110)] {
            for i in 0..12 {
                let _ = render(
                    &world,
                    p,
                    1184,
                    752,
                    (1.0, 1.0, 1.0),
                    13.0,
                    i as f64,
                    Air::wind(0.35),
                    Marks::default(),
                );
            }
        }
    }

    /// A walker's legs have to turn over at the rate the walker is
    /// actually travelling, and a stander's must not turn over at all.
    ///
    /// This is the one property of the gait a still cannot show and
    /// the eye catches instantly. The figure-of-eight runs fast down
    /// its middle and nearly stops at each end, so a stride paced off
    /// the clock paces out the slow parts at full speed, which is a
    /// moonwalk. Checked as a ratio rather than a rate: how far the
    /// phase advanced over how far the figure moved, which has to
    /// hold across the whole loop including the reversals.
    #[test]
    fn a_stride_is_paced_off_the_ground_covered() {
        let _turn = HEAVY.lock().unwrap_or_else(|e| e.into_inner());
        // Windowed, not sample by sample. The ruler here is a sum of
        // chords standing in for an arc, and at the tight reversals
        // of the eight one chord is a fraction of the arc it
        // replaces: that is a defect of the ruler. Over a hundred
        // samples the one bad chord is lost in ninety-nine good ones,
        // and a window is still short enough that a slow stretch and
        // a fast one land in different windows, which is the whole
        // point of the test. The sweep is finely sampled for the same
        // reason: the chord's error against the arc goes as the
        // square of the step, and at the cusps it is the only error
        // that matters.
        const WIN: usize = 400;
        let mut walkers = 0;
        let mut standers = 0;
        for cell in [(3, 7), (-11, 4), (0, -19), (21, -3), (-6, -22), (8, 8)] {
            let mut prev: Option<(f32, (f32, f32))> = None;
            let (mut ad, mut as_) = (0.0f32, 0.0f32);
            let (mut lo, mut hi) = (f32::MAX, 0.0f32);
            let mut moved = 0.0f32;
            for i in 0..10000 {
                let f = folk_at(cell.0, cell.1, i as f32 * 0.0008, [0.5, 0.5, 0.5], None);
                if let Some((ps, po)) = prev {
                    let d = ((f.off.0 - po.0).powi(2) + (f.off.1 - po.1).powi(2)).sqrt();
                    // The phase only ever runs forwards; a backwards
                    // jump is the seam between two turns of the
                    // integral, not a pace taken in reverse.
                    let ds = f.step - ps;
                    ad += d;
                    as_ += if (0.0..0.5).contains(&ds) { ds } else { d * 0.0 };
                    moved += d;
                }
                prev = Some((f.step, f.off));
                if i % WIN == WIN - 1 && ad > 1e-4 && as_ > 0.0 {
                    let r = as_ / ad;
                    lo = lo.min(r);
                    hi = hi.max(r);
                    ad = 0.0;
                    as_ = 0.0;
                }
            }
            if moved < 0.5 {
                // A stander, who must not be pacing on the spot.
                standers += 1;
                let f = folk_at(cell.0, cell.1, 7.3, [0.5, 0.5, 0.5], None);
                assert_eq!(f.step, 0.0, "a stander at {cell:?} is walking on the spot");
                assert_eq!(f.gait, 0.0, "a stander at {cell:?} has a stride");
                continue;
            }
            walkers += 1;
            assert!(
                hi < lo * 1.05,
                "stride at {cell:?} runs {lo} to {hi} radians a tile covered"
            );
            // And the rate is the one the stride length asks for.
            let want = std::f32::consts::TAU
                / (0.46 * folk_at(cell.0, cell.1, 1.0, [0.5; 3], None).tall);
            assert!(
                (lo - want).abs() < want * 0.06,
                "stride at {cell:?} is {lo} radians a tile, wanted {want}"
            );
        }
        assert!(walkers >= 2 && standers >= 1, "need both kinds in the sample");
    }

    /// Nobody, however tall the jitter makes them and whatever they
    /// have on their head, is taller than the hole they walk through.
    ///
    /// `FOLK_H` is set against this and nothing else, so the moment
    /// somebody raises the figure or the crown of a hat without doing
    /// the sum, this is the thing that says so.
    #[test]
    fn a_villager_clears_their_own_front_door() {
        let _turn = HEAVY.lock().unwrap_or_else(|e| e.into_inner());
        // From the wall model: the opening runs to 0.78 of the way
        // from the floor to the eave, and the eave is `wall_h`.
        // From the house model: a cottage's eave is 1.48 above its
        // floor and the opening is cut to 0.78 of the way up. The
        // crude `DirtHut` is lower than this and has been since
        // before there were people to stand in it; it is a hovel, and
        // not the thing to size the whole population against.
        let door = 1.48 * 0.78;
        let mut tallest = 0.0f32;
        for x in 0..64 {
            for y in 0..64 {
                let f = folk_at(x * 7, y * 11, 3.0, [0.5, 0.5, 0.5], None);
                // 1.026 is the top of the hat crown in `person`, in
                // units of the standing height.
                let top = f.tall * if f.hat.is_some() { 1.026 } else { 1.0 };
                tallest = tallest.max(top);
            }
        }
        assert!(
            tallest < door,
            "tallest villager is {tallest} against a door head of {door}"
        );
    }

    /// The march has to run *up* the sun vector. Run down it and every
    /// shadow in the world lands on the lit side of the thing that cast
    /// it, which with a fixed sun merely looks odd and with a moving one
    /// looks like the shadows are sliding the wrong way round the day.
    #[test]
    fn a_shadow_falls_away_from_the_sun() {
        let _turn = HEAVY.lock().unwrap_or_else(|e| e.into_inner());
        let radius = 5;
        let span = (radius * 2 + 1) as usize;
        let at = |dx: i32, dy: i32| -> usize {
            ((dy.clamp(-radius, radius) + radius) as usize) * span
                + (dx.clamp(-radius, radius) + radius) as usize
        };
        let mut hgt = vec![0.0f32; span * span];
        hgt[at(0, 0)] = 2.0;
        // Sun low in the east, so the shadow runs west.
        let sun = V3::new(0.94, 0.34, 0.0).norm();
        let west = shadowed(&hgt, &at, radius, -2, 0, 0.0, sun, 0.0);
        let east = shadowed(&hgt, &at, radius, 2, 0, 0.0, sun, 0.0);
        assert!(west > 0.5, "west of the blocker is shaded, got {west}");
        assert!(east == 0.0, "east of it faces the sun, got {east}");
        // And the other way round when the sun crosses over.
        let sun = V3::new(-0.94, 0.34, 0.0).norm();
        assert!(shadowed(&hgt, &at, radius, -2, 0, 0.0, sun, 0.0) == 0.0);
        assert!(shadowed(&hgt, &at, radius, 2, 0, 0.0, sun, 0.0) > 0.5);
    }

    #[test]
    fn a_soft_shadow_edge_does_not_grow_the_prim() {
        assert_eq!(std::mem::size_of::<Prim>(), 60);
    }

    /// The sun has to cross the sky, stay above the horizon while it is
    /// up, and be switched off rather than turned upside down at night.
    #[test]
    fn the_sun_crosses_the_sky() {
        // Full daylight at noon, nothing at midnight, and the fade in
        // between rather than a step.
        assert!(sun_arc(12.0).1 > 0.99);
        assert_eq!(sun_arc(0.0).1, 0.0);
        assert_eq!(sun_arc(3.0).1, 0.0);
        // Shadows outlast the sunset and go during the dusk after it.
        assert!(sun_arc(18.2).1 > 0.99);
        let dusk = sun_arc(19.9).1;
        assert!(dusk > 0.0 && dusk < 1.0, "dusk should be mid-fade: {dusk}");
        assert_eq!(sun_arc(21.5).1, 0.0);
        // Morning and evening are on opposite sides of the sky, so the
        // shadows they throw point opposite ways.
        let (dawn, _) = sun_arc(7.0);
        let (eve, _) = sun_arc(17.0);
        assert!(dawn.x > 0.0 && eve.x < 0.0, "sun must cross over");
        // Highest at noon, so shadows are shortest then and rake out at
        // either end of the day.
        let (noon, _) = sun_arc(12.0);
        assert!(noon.y > dawn.y && noon.y > eve.y);
        assert!(Throw::new(dawn).reach > Throw::new(noon).reach * 1.3);
        // Never below the horizon at any hour: a sun underground
        // inverts every shadow in the frame.
        for i in 0..2400 {
            let (d, _) = sun_arc(i as f32 * 0.01);
            assert!(
                d.y > 0.01,
                "sun below the horizon at hour {}",
                i as f32 * 0.01
            );
        }
    }

    #[test]
    fn frame_fits_in_the_tick_budget() {
        let _turn = HEAVY.lock().unwrap_or_else(|e| e.into_inner());
        let world = World::new(0xDEAD_BEEF);
        // Warm the tile caches the way real play would.
        let _ = render(
            &world,
            (0, 2),
            1500,
            1000,
            (1.0, 1.0, 1.0),
            13.0,
            0.0,
            Air::wind(0.35),
            Marks::default(),
        );
        // The fastest of N, not the mean: the suite renders on every core
        // at once, and a mean measured the neighbours as much as this.
        // Up to three rounds a second apart: the app tests generate
        // whole worlds on every core, and a burst of that is not this
        // renderer being slow. A real regression is slow in all three.
        const N: u32 = 5;
        let mut per = f64::MAX;
        for i in 0..N * 3 {
            if i > 0 && i % N == 0 {
                if per < 45.0 {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
            let start = std::time::Instant::now();
            let _ = render(
                &world,
                (0, 2),
                1500,
                1000,
                (1.0, 1.0, 1.0),
                13.0,
                i as f64,
                Air::wind(0.35),
                Marks {
                    hover: Some((3, 2)),
                    focus: None,
                    hover_obj: None,
                    target: Some((-4, 5)),
                    cast: Some(CastView {
                        bobber: (-2, 3),
                        facing: (-1, 0),
                        charge: None,
                        biting: true,
                        flew_at: 0.0,
                        bit_at: 0.0,
                    }),
                    slide: (0.0, 0.0),
                },
            );
            per = per.min(start.elapsed().as_secs_f64() * 1000.0);
        }
        println!("iso frame: {per:.1} ms");
        assert!(per < 45.0, "frame too slow: {per:.1} ms");
    }

    /// Frame cost against canvas size, for answering "does this hold 60
    /// at the size the window actually is".
    ///
    /// The viewport is capped at 150x50 cells, so the canvas size is set
    /// by the terminal's cell size: 8x16 gives 1184x752, a large font or
    /// a HiDPI display several times that.

    /// One frame of anywhere, for looking at. `FISHCLI_VIEW=x,y,hour,phase`
    /// picks it and `FISHCLI_DUMP` the directory `view.ppm` goes to.
    #[test]
    #[ignore]
    fn dump_view() {
        let seed = std::env::var("FISHCLI_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(0xDEAD_BEEF);
        let world = World::new(seed);
        let spec = std::env::var("FISHCLI_VIEW").unwrap_or_else(|_| "0,2,13,7.25".into());
        let v: Vec<f64> = spec.split(',').map(|t| t.trim().parse().unwrap()).collect();
        let (w, h) = (1500, 1000);
        let marks = Marks { hover: None, focus: None, hover_obj: None, target: None, cast: None, slide: (0.0, 0.0) };
        // FISHCLI_WET=0..1 soaks the ground and rains to match.
        let wet: f32 = std::env::var("FISHCLI_WET").ok().and_then(|s| s.parse().ok()).unwrap_or(0.0);
        let air = Air { wet, rain: wet * 0.6, ..Air::wind(0.3) };
        let c = render(&world, (v[0] as i32, v[1] as i32), w, h, (1.0, 0.97, 0.92), v[2] as f32, v[3], air, marks);
        let dir = std::env::var("FISHCLI_DUMP").unwrap_or_else(|_| "/tmp".into());
        let name = std::env::var("FISHCLI_NAME").unwrap_or_else(|_| "view".into());
        let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
        out.extend(c.px.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]));
        std::fs::write(format!("{dir}/{name}.ppm"), out).unwrap();
    }

    /// Every discovery prop on open grass, bare earth, sand and snow, at
    /// noon and at night, cropped round the prop:
    /// `FISHCLI_DUMP/find-<ground>-<hour>-<key>.ppm`, and on grass at each
    /// quarter turn, `find-turn<n>-<key>.ppm`. `FISHCLI_PROPS=log,cairn`
    /// limits the kinds, `FISHCLI_SPENT=1` draws them dealt with.
    #[test]
    #[ignore]
    fn dump_finds() {
        use crate::discoveries::{FORCE, Prop};
        let world = World::new(0xDEAD_BEEF);
        let dir = std::env::var("FISHCLI_DUMP").unwrap_or_else(|_| "/tmp".into());
        let only = std::env::var("FISHCLI_PROPS").ok().filter(|s| !s.is_empty());
        let (w, h) = (1500, 1000);
        let (cw, ch) = (180i32, 130i32);
        let snowy = Air { snow: 0.7, ..Air::wind(0.3) };
        // Open cells: a 5x5 of one ground tile with no spot in it.
        let wr = &world;
        let open = |at: (i32, i32), want: Tile| {
            (0..80i32)
                .flat_map(move |r| (-r..=r).flat_map(move |i| [(at.0 + i, at.1 - r), (at.0 + i, at.1 + r), (at.0 - r, at.1 + i), (at.0 + r, at.1 + i)]))
                .filter(move |&(x, y)| {
                    (-2..=2).all(|dy| (-2..=2).all(|dx| wr.get(x + dx, y + dy) == want && crate::discoveries::spot_at(wr, x + dx, y + dy).is_none()))
                })
        };
        let grounds: [(&str, (i32, i32), Tile, Air, fn([f32; 3]) -> bool); 4] = [
            ("grass", find_biome(&world, Biome::Meadow).unwrap(), Tile::Grass, Air::wind(0.3), |c| c[1] > c[0] + 10.0),
            ("earth", find_biome(&world, Biome::Meadow).unwrap(), Tile::Grass, Air::wind(0.3), |c| c[0] > c[1] + 6.0),
            ("sand", find_biome(&world, Biome::Desert).unwrap(), Tile::Grass, Air::wind(0.3), |c| c[0] > c[2] + 30.0),
            ("snow", find_biome(&world, Biome::Tundra).unwrap(), Tile::Grass, snowy, |_| true),
        ];
        let bbox = |a: &[u8], b: &[u8]| {
            let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
            for (i, (p, q)) in a.chunks_exact(4).zip(b.chunks_exact(4)).enumerate() {
                if p != q {
                    let (x, y) = (i as i32 % w, i as i32 / w);
                    (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
                }
            }
            (x0, y0, x1, y1)
        };
        for (gname, at, tile, air, want) in grounds {
            // Where the prop lands on screen, and what the ground there
            // looks like at noon in clear air.
            let mut pick = None;
            for c in open(at, tile).take(40) {
                let me = (c.0 - 2, c.1);
                let frame = || render(&world, me, w, h, (1.0, 0.97, 0.92), 13.0, 7.25, Air::wind(0.3), Marks::default()).px;
                *FORCE.write().unwrap() = None;
                let base = frame();
                *FORCE.write().unwrap() = Some((c.0, c.1, Prop::Crate));
                let (x0, y0, x1, y1) = bbox(&frame(), &base);
                let (mx, my) = ((x0 + x1) / 2, (y0 + y1) / 2);
                let mut sum = [0.0f32; 3];
                for y in my - 12..my + 12 {
                    for x in mx - 30..mx + 30 {
                        let i = ((y * w + x) * 4) as usize;
                        (0..3).for_each(|k| sum[k] += base[i + k] as f32 / 1440.0);
                    }
                }
                if want(sum) {
                    eprintln!("{gname}: {c:?} ground {sum:?}");
                    pick = Some((c, mx, my));
                    break;
                }
            }
            let Some((c, mx, my)) = pick else {
                eprintln!("{gname}: no open cell near {at:?}");
                continue;
            };
            let (ox, oy) = ((mx - cw / 2).clamp(0, w - cw), (my - ch / 2).clamp(0, h - ch));
            let mut shots = vec![(c, 13.0f32, (1.0, 0.97, 0.92), format!("{gname}-13")), (c, 23.0, (0.34, 0.36, 0.52), format!("{gname}-23"))];
            // On grass, every quarter turn a prop can be given, at noon.
            if gname == "grass" {
                let turn = |q: (i32, i32)| h2(q.0, q.1, 0xF1D0) % 4;
                let mut seen = vec![turn(c)];
                for q in open(at, tile).take(400) {
                    if !seen.contains(&turn(q)) {
                        seen.push(turn(q));
                        shots.push((q, 13.0, (1.0, 0.97, 0.92), format!("turn{}", turn(q))));
                    }
                }
                shots.push((c, 13.0, (1.0, 0.97, 0.92), format!("turn{}", turn(c))));
            }
            for (c, hour, sun, name) in shots {
                let me = (c.0 - 2, c.1);
                for p in Prop::ALL {
                    if only.as_ref().is_some_and(|o| !o.split(',').any(|k| k == p.key())) {
                        continue;
                    }
                    *FORCE.write().unwrap() = Some((c.0, c.1, p));
                    let px = render(&world, me, w, h, sun, hour, 7.25, air, Marks::default()).px;
                    let mut out = format!("P6\n{cw} {ch}\n255\n").into_bytes();
                    for y in oy..oy + ch {
                        for x in ox..ox + cw {
                            let i = ((y * w + x) * 4) as usize;
                            out.extend_from_slice(&px[i..i + 3]);
                        }
                    }
                    std::fs::write(format!("{dir}/find-{name}-{}.ppm", p.key()), out).unwrap();
                }
            }
        }
        *FORCE.write().unwrap() = None;
    }

    /// Hashes of a handful of fixed frames, for checking that a
    /// performance change leaves the picture bit for bit the same.
    #[test]
    #[ignore]
    fn print_frame_hashes() {
        let world = World::new(0xDEAD_BEEF);
        let marks = Marks {
            hover: Some((3, 2)),
            focus: None,
            hover_obj: None,
            target: Some((-4, 5)),
            cast: None,
            slide: (0.3, 0.0),
        };
        let scenes: [((i32, i32), Air, f32); 4] = [
            ((0, 2), Air::wind(0.35), 13.0),
            ((0, -19), Air { rain: 0.8, wet: 0.8, ..Air::wind(0.5) }, 9.5),
            ((-27, -4), Air { snow: 0.7, ..Air::wind(0.2) }, 17.2),
            ((40, 60), Air { haze: 0.6, ..Air::wind(0.1) }, 6.0),
        ];
        let hash = |p, air, hour| {
            let c = render(&world, p, 1500, 1000, (1.0, 0.97, 0.92), hour, 7.25, air, marks);
            let mut hsh: u64 = 0xcbf29ce484222325;
            for b in &c.px {
                hsh = (hsh ^ *b as u64).wrapping_mul(0x100000001b3);
            }
            hsh
        };
        for (k, (p, air, hour)) in scenes.into_iter().enumerate() {
            // FISHCLI_DUMP=<dir> also writes each frame out as raw RGBA,
            // for measuring what a change that moves the hashes moved.
            if let Some(dir) = std::env::var_os("FISHCLI_DUMP") {
                let c = render(&world, p, 1500, 1000, (1.0, 0.97, 0.92), hour, 7.25, air, marks);
                std::fs::write(std::path::Path::new(&dir).join(format!("{k}.rgba")), &c.px).unwrap();
            }
            // Twice: the second frame is built from whatever the first
            // left cached, and has to come out the same.
            let (a, b) = (hash(p, air, hour), hash(p, air, hour));
            assert_eq!(a, b, "scene {k}: a frame from cached state differs");
            println!("FRAMEHASH {k} {a:016x}");
        }
    }

    /// Stage breakdown of a full-screen frame, for perf work. Run with
    /// `FISHCLI_ISO_PROF=1 cargo test --release -- --ignored
    /// --nocapture bench_full_screen 2>&1 | awk ...`; prints the mean of
    /// each stage over the frames.
    #[test]
    #[ignore]
    fn bench_full_screen() {
        let world = World::new(0xDEAD_BEEF);
        let (w, h) = (2560, 1600);
        let air = |k: usize| if k == 1 { Air { rain: 0.8, wet: 0.8, ..Air::wind(0.5) } } else { Air::wind(0.35) };
        // 0: standing, dry. 1: standing, rain. 2: walking east, dry, a
        // tile every four frames, which is the worst case for anything
        // kept between frames.
        // One output buffer for every frame, as the game's shared-memory
        // slots are, so the total does not count page faults the game
        // never takes.
        let mut px = vec![0u8; (w * h * 4) as usize];
        // FISHCLI_HOUR=<h> times another hour, e.g. a dusk one.
        let hour = std::env::var("FISHCLI_HOUR").ok().and_then(|s| s.parse().ok()).unwrap_or(13.0);
        for k in 0..3 {
            for i in 0..40 {
                let (p, slide) = if k == 2 {
                    ((i / 4, 2), (-((i % 4) as f32) / 4.0 + 1.0, 0.0))
                } else {
                    ((0, 2), (0.0, 0.0))
                };
                let marks = Marks { slide, ..Marks::default() };
                let start = std::time::Instant::now();
                render_into(&mut px, &world, p, w, h, (1.0, 1.0, 1.0), hour, i as f64 * 0.37, air(k), marks);
                if i >= 10 {
                    eprintln!("  TOTAL{k}: {:.2} ms", start.elapsed().as_secs_f64() * 1000.0);
                }
            }
        }
    }

    #[test]
    #[ignore]
    fn frame_cost_by_resolution() {
        let world = World::new(0xDEAD_BEEF);
        let marks = Marks {
            hover: Some((3, 2)),
            focus: None,
            hover_obj: None,
            target: Some((-4, 5)),
            cast: Some(CastView {
                bobber: (-2, 3),
                facing: (-1, 0),
                charge: None,
                biting: true,
                flew_at: 0.0,
                bit_at: 0.0,
            }),
            slide: (0.0, 0.0),
        };
        for (w, h) in [(1184, 752), (1500, 1000), (1960, 1248), (2560, 1600)] {
            let _ = render(
                &world,
                (0, 2),
                w,
                h,
                (1.0, 1.0, 1.0),
                13.0,
                0.0,
                Air::wind(0.35),
                marks,
            );
            let start = std::time::Instant::now();
            const N: u32 = 20;
            for i in 0..N {
                let _ = render(
                    &world,
                    (0, 2),
                    w,
                    h,
                    (1.0, 1.0, 1.0),
                    13.0,
                    i as f64,
                    Air::wind(0.35),
                    marks,
                );
            }
            let per = start.elapsed().as_secs_f64() * 1000.0 / N as f64;
            println!(
                "{w}x{h} ({:.2} Mpx): {per:.2} ms/frame, {:.0} fps ceiling",
                (w * h) as f64 / 1e6,
                1000.0 / per
            );
        }
    }

    /// A shadow stays nearly as dark at its tip as at its foot.
    #[test]
    fn shadows_are_sharp_to_the_tip() {
        for st in [0.3f32, 0.6, 1.0] {
            let tip = shadow_alpha(st, 1.0);
            assert!(shadow_alpha(st, 0.0) == st);
            assert!(tip >= st * 0.89 && tip < st, "tip {tip} of {st}");
        }
    }

    fn fauna_frame(world: &World, p: (i32, i32), phase: f64) -> Canvas {
        render(world, p, 1500, 1000, (1.0, 0.97, 0.92), 13.0, phase, Air::wind(0.3), Marks::default())
    }

    /// Wildlife is placed from the world, not from the window: a pad seen
    /// from one tile is in the same place seen from the next.
    #[test]
    fn lily_pads_stay_put_as_the_window_moves() {
        let world = World::new(0xDEAD_BEEF);
        let near = |p: (f32, f32), c: (i32, i32)| (p.0 - c.0 as f32).abs() < 30.0 && (p.1 - c.1 as f32).abs() < 30.0;
        // The nearest lake shore inland, wherever this seed put it.
        let seed = 0xDEAD_BEEF;
        let a = (1..80i32)
            .flat_map(|r| (-r..=r).flat_map(move |i: i32| [(i * 8, -40 - r * 8), (-r * 8, -40 - i.abs() * 8), (r * 8, -40 - i.abs() * 8)]))
            .find(|&(x, y)| {
                crate::world::lake_at(x, y, seed) && !crate::world::lake_at(x + 3, y, seed) && world.get(x, y) == Tile::Water
            })
            .expect("no lake shore within reach");
        let b = (a.0 + 3, a.1 + 2);
        fauna_frame(&world, a, 7.0);
        let mut pa: Vec<_> = fauna::pads_now().into_iter().filter(|&p| near(p, a) && near(p, b)).collect();
        fauna_frame(&world, b, 7.0);
        let mut pb: Vec<_> = fauna::pads_now().into_iter().filter(|&p| near(p, a) && near(p, b)).collect();
        let key = |p: &(f32, f32)| ((p.0 * 100.0) as i64, (p.1 * 100.0) as i64);
        pa.sort_by_key(key);
        pb.sort_by_key(key);
        assert!(!pa.is_empty(), "no pads at the lake to compare");
        assert_eq!(pa, pb);
    }

    /// Walking up to a flock scares it off; it comes back once the
    /// player has gone and some time has passed.
    #[test]
    fn a_flock_flies_off_and_comes_back() {
        let world = World::new(0xDEAD_BEEF);
        let home = (-72, -373);
        fauna_frame(&world, home, 0.0);
        let flocks = fauna::flocks_now();
        let &(wx, wy, _, scared) = flocks
            .iter()
            .find(|f| (f.0 - home.0).abs().max((f.1 - home.1).abs()) > 8 && (f.0 - home.0).abs().max((f.1 - home.1).abs()) < 14)
            .expect("a flock near the river");
        assert!(!scared);
        let state = |p| fauna::flocks_now().into_iter().find(|f| f.0 == wx && f.1 == wy).map(|f| f.3).unwrap_or_else(|| panic!("flock lost from {p:?}"));
        fauna_frame(&world, (wx, wy), 10.0);
        assert!(state((wx, wy)), "standing on it did not scare it");
        fauna_frame(&world, home, 400.0);
        assert!(state(home), "back far too soon");
        // Long enough for any flock to start back, then to land.
        fauna_frame(&world, home, 2000.0);
        fauna_frame(&world, home, 2200.0);
        assert!(!state(home), "never came back");
    }

    /// The same view with the player far from a flock and then beside
    /// it, at a few moments of the flight, for looking at.
    /// `FISHCLI_VIEW=x,y,hour,phase` is where to look from; the player
    /// then walks up to the nearest flock of `FISHCLI_BIRD` (Song by
    /// default) and stands a tile off it.
    #[test]
    #[ignore]
    fn dump_fauna_flush() {
        let world = World::new(0xDEAD_BEEF);
        let spec = std::env::var("FISHCLI_VIEW").unwrap_or_else(|_| "-72,-373,13,7".into());
        let v: Vec<f64> = spec.split(',').map(|t| t.trim().parse().unwrap()).collect();
        let bird = std::env::var("FISHCLI_BIRD").unwrap_or_else(|_| "Song".into());
        let dir = std::env::var("FISHCLI_DUMP").unwrap_or_else(|_| "/tmp".into());
        let (w, h) = (1500, 1000);
        let shot = |p: (i32, i32), ph: f64, name: &str| {
            let c = render(&world, p, w, h, (1.0, 0.97, 0.92), v[2] as f32, ph, Air::wind(0.3), Marks::default());
            let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
            out.extend(c.px.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]));
            std::fs::write(format!("{dir}/{name}.ppm"), out).unwrap();
        };
        let far = (v[0] as i32, v[1] as i32);
        shot(far, v[3], "flush_far");
        let fl = fauna::flocks_now();
        let &(wx, wy, _, _) = fl
            .iter()
            .filter(|f| format!("{:?}", f.2) == bird && (f.0 - far.0).abs().max((f.1 - far.1).abs()) > 4)
            .min_by_key(|f| (f.0 - far.0).abs() + (f.1 - far.1).abs())
            .expect("no such flock in view");
        eprintln!("flock at {wx},{wy}");
        let near = (wx + 1, wy + 1);
        shot(near, v[3], "flush_near0");
        for (k, dt) in [4.0, 15.0, 40.0, 90.0].into_iter().enumerate() {
            shot(near, v[3] + dt, &format!("flush_near{}", k + 1));
        }
    }
}
