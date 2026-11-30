//! Isometric diorama renderer for the overworld surface.
//!
//! This is a small software 3D rasteriser, not a sprite blitter. Every
//! model is generated in code: the terrain is an extruded height field of
//! per-tile boxes, props are assembled from boxes and prisms, and nothing
//! is loaded from disk. The output is an RGBA framebuffer that `kitty`
//! displays in the rectangle `WorldView` would otherwise have filled.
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

use crate::world::{Tile, World};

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
        Self { rx, ry, rz, cx: w * 0.5, cy: h * 0.5, origin }
            .scaled(scale)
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
            self.cx + d.dot(self.rx) / self.rx.dot(self.rx).sqrt() * 0.0 + d.x * self.rx.x
                + d.y * self.rx.y
                + d.z * self.rx.z,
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
}

impl Target {
    fn new(w: i32, h: i32, sky: [f32; 3]) -> Self {
        Self {
            w,
            h,
            col: vec![sky; (w * h) as usize],
            depth: vec![f32::INFINITY; (w * h) as usize],
        }
    }

    /// Flat-shaded, z-buffered triangle. Half-space edge walk over the
    /// bounding box; at these triangle counts it beats anything fancier
    /// and keeps the rules for fill and depth in one place.
    fn tri(&mut self, a: (f32, f32, f32), b: (f32, f32, f32), c: (f32, f32, f32), rgb: [f32; 3]) {
        let min_x = a.0.min(b.0).min(c.0).floor().max(0.0) as i32;
        let max_x = (a.0.max(b.0).max(c.0).ceil() as i32).min(self.w - 1);
        let min_y = a.1.min(b.1).min(c.1).floor().max(0.0) as i32;
        let max_y = (a.1.max(b.1).max(c.1).ceil() as i32).min(self.h - 1);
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
            for x in min_x..=max_x {
                let px = x as f32 + 0.5;
                let w0 = ((b.0 - a.0) * (py - a.1) - (b.1 - a.1) * (px - a.0)) * inv;
                let w1 = ((c.0 - b.0) * (py - b.1) - (c.1 - b.1) * (px - b.0)) * inv;
                let w2 = ((a.0 - c.0) * (py - c.1) - (a.1 - c.1) * (px - c.0)) * inv;
                if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                    continue;
                }
                // Barycentric depth. w1 belongs to a, w2 to b, w0 to c.
                let d = a.2 * w1 + b.2 * w2 + c.2 * w0;
                let i = (y * self.w + x) as usize;
                if d < self.depth[i] {
                    self.depth[i] = d;
                    self.col[i] = rgb;
                }
            }
        }
    }

    fn quad(
        &mut self,
        p: [(f32, f32, f32); 4],
        rgb: [f32; 3],
    ) {
        self.tri(p[0], p[1], p[2], rgb);
        self.tri(p[0], p[2], p[3], rgb);
    }
}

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

// ---- world sampling ---------------------------------------------------

/// Height in world units, base colour and surface kind for a tile.
fn tile_look(t: Tile) -> (f32, [f32; 3], Surf) {
    use Tile::*;
    match t {
        Water | DeepWater => (0.08, [0.13, 0.23, 0.38], Surf::Water),
        MineralWater => (0.08, [0.15, 0.31, 0.38], Surf::Water),
        Lava => (0.10, [0.55, 0.18, 0.08], Surf::Water),
        Sand | Seabed => (0.52, [0.60, 0.52, 0.35], Surf::Sand),
        // Decks are objects on the water, not ground: giving them a
        // terrain height turned a pier into a heap of brown gravel.
        Dock | Bench => (0.08, [0.13, 0.23, 0.38], Surf::Water),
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
        Cactus => (0.78, [0.26, 0.38, 0.22], Surf::Grass),
        Kelp | CoralTrunk | CoralCanopy | Anemone => (0.28, [0.20, 0.31, 0.31], Surf::Water),
        _ => (0.58, [0.26, 0.31, 0.22], Surf::Grass),
    }
}

/// True if the tile should be drawn as a prop standing on the ground
/// rather than as a solid column of terrain.
fn is_tree(t: Tile) -> bool {
    matches!(t, Tile::TreeTrunk | Tile::TreeCanopy)
}

// ---- the frame --------------------------------------------------------

/// How many final pixels one rendered pixel becomes. The scene is
/// rasterised small and point-upscaled; that is what makes the pixels
/// chunky and readable rather than merely small, and it buys back the
/// fill cost of all the detail geometry.
const RES_DIV: i32 = 3;

/// Render the overworld into an RGBA canvas, centred on the player.
///
/// `sun` is the world light as a plain multiplier, so the existing day
/// cycle drives the diorama's lighting without a second source of truth.
pub fn render(
    world: &World,
    player: (i32, i32),
    w: i32,
    h: i32,
    sun: (f32, f32, f32),
    tick: u64,
) -> Canvas {
    let lw = (w / RES_DIV).max(1);
    let lh = (h / RES_DIV).max(1);

    let sky = [0.035, 0.042, 0.068];
    let mut t = Target::new(lw, lh, sky);

    // Pixels across one tile diamond, in low-res pixels.
    let tile_px = TILE_PX / RES_DIV as f32;
    let scale = tile_px / std::f32::consts::SQRT_2;

    // Tile window that can touch the view. Derived from the projection
    // rather than guessed: a step in x or z moves the screen by
    // cos45*scale horizontally and cos45*sin(pitch)*scale vertically.
    let sp = PITCH.sin();
    let hx = (lw as f32 / (2.0 * 0.7071 * scale)) as i32 + 3;
    let hy = (lh as f32 / (2.0 * 0.7071 * sp * scale)) as i32 + 7;
    let radius = hx.max(hy).min(26);

    let span = (radius * 2 + 1) as usize;
    let at = |dx: i32, dy: i32| -> usize {
        ((dy.clamp(-radius, radius) + radius) as usize) * span
            + (dx.clamp(-radius, radius) + radius) as usize
    };
    let mut hgt = vec![0.0f32; span * span];
    let mut col = vec![[0.0f32; 3]; span * span];
    let mut surf = vec![Surf::Plain; span * span];
    let mut tiles = vec![Tile::Grass; span * span];
    for dy in -radius..=radius {
        for dx in -radius..=radius {
            let wx = player.0 + dx;
            let wy = player.1 + dy;
            let tl = world.get_cached(wx, wy);
            let (th, c, sf) = tile_look(tl);
            let i = at(dx, dy);
            // Broad undulation so open ground is never a flat plane.
            let roll = (r01(wx / 3, wy / 3, 0x51ED) - 0.5) * 0.10;
            hgt[i] = th + if sf == Surf::Water { 0.0 } else { roll };
            col[i] = jit(c, wx, wy, 0xA11C, 0.09);
            surf[i] = sf;
            tiles[i] = tl;
        }
    }

    // Sun. Low in the sky so shadows are long and raking, which is what
    // makes the relief read.
    let ang = 2.35f32;
    let sun_dir = V3::new(ang.cos() * 0.94, 0.34, ang.sin() * 0.94).norm();
    let sun_col = [sun.0 * 1.70, sun.1 * 1.42, sun.2 * 1.00];
    let amb = [0.09 * sun.0 + 0.05, 0.12 * sun.1 + 0.07, 0.23 * sun.2 + 0.14];

    let cam = Cam::new(lw as f32, lh as f32, scale, V3::new(0.5, hgt[at(0, 0)], 0.5));
    // Camera right in world space, for billboarded blades.
    let wr = V3::new(YAW.cos(), 0.0, -YAW.sin());

    /// Shadow test: march the tile height field toward the sun and ask
    /// whether anything rises above the ray. Exact for a height field,
    /// and a fraction of the cost of a shadow map at this scale. The ray
    /// climbs by the sun's real slope, so a wall's shadow is as long as
    /// the sun is low - which is where almost all of the relief in the
    /// picture comes from.
    fn shadowed(
        hgt: &[f32],
        at: &dyn Fn(i32, i32) -> usize,
        radius: i32,
        dx0: i32,
        dy0: i32,
        top: f32,
        sun_dir: V3,
    ) -> f32 {
        let horiz = (sun_dir.x * sun_dir.x + sun_dir.z * sun_dir.z).sqrt().max(1e-3);
        let slope = sun_dir.y / horiz;
        let sx_step = -sun_dir.x / horiz;
        let sz_step = -sun_dir.z / horiz;
        let mut occ = 0.0f32;
        for s in 1..=16 {
            let d = s as f32 * 0.8;
            let sx = (dx0 as f32 + sx_step * d).round() as i32;
            let sz = (dy0 as f32 + sz_step * d).round() as i32;
            if sx < -radius || sx > radius || sz < -radius || sz > radius {
                break;
            }
            let ray = top + slope * d;
            let blocker = hgt[at(sx, sz)];
            if blocker > ray {
                // Softer with distance: a far blocker gives a diffuse
                // penumbra, a near one a hard edge.
                let hardness = 1.0 - (d / 14.0).min(0.75);
                occ = occ.max(hardness * ((blocker - ray) * 3.0).min(1.0));
            }
        }
        occ
    }

    let shade = move |n: V3, base: [f32; 3], occ: f32| -> [f32; 3] {
        let ndl = n.dot(sun_dir).max(0.0);
        let lit = ndl * (1.0 - occ * 0.86);
        [
            base[0] * (amb[0] + sun_col[0] * lit),
            base[1] * (amb[1] + sun_col[1] * lit),
            base[2] * (amb[2] + sun_col[2] * lit),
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

    // Bilinear sample of the tile field at an arbitrary world point.
    // Tile (i,j) is centred at (i+0.5, j+0.5).
    let sample = |fx: f32, fz: f32| -> (f32, [f32; 3], f32, f32) {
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
                if matches!(sf, Surf::Cobble | Surf::Stone) { 1.0 } else { 0.0 },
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
            let wxf = fx;
            let wzf = fz;
            let edge = wet + (fbm(wxf * 0.85, wzf * 0.85, 0x9A1, 3) - 0.5) * 0.70
                + (fbm(wxf * 2.7, wzf * 2.7, 0x9A2, 2) - 0.5) * 0.26;
            let k = smoothab(0.62, 0.34, edge);
            let land_h = h00.max(h10).max(h01).max(h11);
            let sea_h = h00.min(h10).min(h01).min(h11);
            // Bank height wanders along the shore, so the coast is not a
            // uniform wall: some stretches are low shelves, others cliff.
            let bank = 0.55 + 0.75 * fbm(fx * 0.17, fz * 0.17, 0x9A3, 2);
            sea_h + terrace((land_h - sea_h) * k * bank, 0.22)
        } else {
            hh
        };
        (
            hh,
            c,
            bl(a00, a10, a01, a11),
            bl(s00, s10, s01, s11),
        )
    };

    // Terrain mesh. Vertices are shared by construction, so the surface
    // is watertight: no hairline cracks, no black lattice.
    const SUB: i32 = 2;
    let gstep = 1.0 / SUB as f32;
    let gr = radius - 1;
    let vspan = (gr * 2 * SUB + 1) as usize;
    let vidx = |i: i32, j: i32| -> usize {
        ((j + gr * SUB) as usize) * vspan + (i + gr * SUB) as usize
    };
    let mut vpos: Vec<(f32, f32, f32)> = vec![(0.0, 0.0, 0.0); vspan * vspan];
    let mut vcol: Vec<[f32; 3]> = vec![[0.0; 3]; vspan * vspan];
    let mut vgrass: Vec<f32> = vec![0.0; vspan * vspan];
    for j in -gr * SUB..=gr * SUB {
        for i in -gr * SUB..=gr * SUB {
            // Displace every interior vertex sideways. A perfectly
            // regular lattice is the single biggest tell that a world is
            // made of tiles; jittering it costs nothing and the mesh
            // stays watertight because neighbours share the moved vertex.
            let jx = (hf(i, j, 0x5E1) - 0.5) * gstep * 0.55;
            let jz = (hf(i, j, 0x5E2) - 0.5) * gstep * 0.55;
            let fx = i as f32 * gstep + jx;
            let fz = j as f32 * gstep + jz;
            let (mut hh, c, gra, _st) = sample(fx + 0.5, fz + 0.5);
            // Fine relief, continuous across the whole field.
            let wxf = player.0 as f32 + fx;
            let wzf = player.1 as f32 + fz;
            // Three octaves: broad swells, local lumps, then a fine
            // break-up so no facet is ever perfectly flat.
            hh += ((wxf * 0.37).sin() * (wzf * 0.31).cos()) * 0.26;
            hh += ((wxf * 1.10).sin() * (wzf * 0.90).cos()) * 0.075;
            hh += (r01((wxf * 4.0) as i32, (wzf * 4.0) as i32, 0x7731) - 0.5) * 0.05;
            let k = vidx(i, j);
            vpos[k] = (fx, hh, fz);
            vcol[k] = c;
            vgrass[k] = gra;
        }
    }

    // Draw back to front so the z-buffer mostly short-circuits.
    let mut order: Vec<(i32, i32)> = Vec::with_capacity(span * span);
    for dy in -radius..=radius {
        for dx in -radius..=radius {
            order.push((dx, dy));
        }
    }
    order.sort_by_key(|(dx, dy)| -(dx + dy));

    let up = V3::new(0.0, 1.0, 0.0);
    let wave = tick as f32 * 0.06;

    // Ground mesh, far to near.
    let mut cells: Vec<(i32, i32)> = Vec::with_capacity((gr * 2 * SUB) as usize * (gr * 2 * SUB) as usize);
    for j in -gr * SUB..gr * SUB {
        for i in -gr * SUB..gr * SUB {
            cells.push((i, j));
        }
    }
    cells.sort_by_key(|(i, j)| -(i + j));
    for (i, j) in cells {
        let a = vpos[vidx(i, j)];
        let b = vpos[vidx(i + 1, j)];
        let c = vpos[vidx(i + 1, j + 1)];
        let d = vpos[vidx(i, j + 1)];
        let (sxp, syp, _) = cam.project(V3::new(a.0, a.1, a.2));
        if sxp < -tile_px * 2.0
            || sxp > lw as f32 + tile_px * 2.0
            || syp < -tile_px * 4.0
            || syp > lh as f32 + tile_px * 3.0
        {
            continue;
        }
        // Flat shade from the facet's own corners; the mesh is smooth but
        // the shading is faceted, which is the low-poly read.
        let e1 = V3::new(b.0 - a.0, b.1 - a.1, b.2 - a.2);
        let e2 = V3::new(d.0 - a.0, d.1 - a.1, d.2 - a.2);
        let nrm = e2.cross(e1).norm();
        let mut cc = [0.0f32; 3];
        for k in 0..3 {
            cc[k] = (vcol[vidx(i, j)][k]
                + vcol[vidx(i + 1, j)][k]
                + vcol[vidx(i + 1, j + 1)][k]
                + vcol[vidx(i, j + 1)][k])
                * 0.25;
        }
        // Break the blended tile colour with two octaves of noise and a
        // per-facet hash, the way the reference does: one fbm chooses
        // between earth and grass, a hash varies brightness per facet.
        let mx = (a.0 + c.0) * 0.5 + player.0 as f32;
        let mz = (a.2 + c.2) * 0.5 + player.1 as f32;
        let n1 = fbm(mx * 0.30, mz * 0.30, 0x33, 2);
        let n2 = hf((mx * 2.0) as i32, (mz * 2.0) as i32, 0x34);
        // Only land mixes toward bare earth. Letting it touch water
        // turned the sea muddy grey.
        let dry = smoothab(0.18, 0.34, (a.1 + c.1) * 0.5);
        let earthy = smoothab(0.40, 0.62, n1);
        let earth = [0.30, 0.24, 0.16];
        for k in 0..3 {
            let land_c = cc[k] * earthy
                + earth[k] * (1.0 - earthy) * 0.9
                + cc[k] * (1.0 - earthy) * 0.45;
            cc[k] = (cc[k] + (land_c - cc[k]) * dry) * (0.88 + 0.24 * n2);
        }
        let cc = jit(cc, i, j, 0x4411, 0.05);
        let occ = shadowed(
            &hgt,
            &at,
            radius,
            (a.0).floor() as i32,
            (a.2).floor() as i32,
            a.1,
            sun_dir,
        );
        t.quad(
            [
                cam.project(V3::new(a.0, a.1, a.2)),
                cam.project(V3::new(b.0, b.1, b.2)),
                cam.project(V3::new(c.0, c.1, c.2)),
                cam.project(V3::new(d.0, d.1, d.2)),
            ],
            shade(nrm, cc, occ),
        );
    }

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
    let srad = (gr - 2).min(13);
    let mut spots: Vec<(i32, i32)> = Vec::new();
    for j in -srad * SCAT..srad * SCAT {
        for i in -srad * SCAT..srad * SCAT {
            spots.push((i, j));
        }
    }
    spots.sort_by_key(|(i, j)| -(i + j));
    for (i, j) in spots {
        let wxk = player.0 * SCAT + i;
        let wyk = player.1 * SCAT + j;
        let jx = (r01(wxk, wyk, 0x1A1) - 0.5) * sstep * 0.9;
        let jz = (r01(wxk, wyk, 0x1A2) - 0.5) * sstep * 0.9;
        let fx = i as f32 * sstep + jx;
        let fz = j as f32 * sstep + jz;
        let (hh, c, gra, st) = sample(fx + 0.5, fz + 0.5);
        let (sxp, syp, _) = cam.project(V3::new(fx, hh, fz));
        if sxp < -4.0 || sxp > lw as f32 + 4.0 || syp < -12.0 || syp > lh as f32 + 4.0 {
            continue;
        }
        let occ = shadowed(&hgt, &at, radius, fx.floor() as i32, fz.floor() as i32, hh, sun_dir);
        let roll = r01(wxk, wyk, 0x1A3);

        // Cobbles and gravel. Density tracks stoniness, so the path
        // frays into the grass at its edges instead of ending on a line.
        if st > 0.12 && roll < st * 0.85 {
            let big = r01(wxk, wyk, 0x1A4);
            let rad = sstep * (0.22 + big * 0.30);
            let grey = 0.55 + r01(wxk, wyk, 0x1A5) * 0.55;
            let sc = [c[0] * grey * 1.25, c[1] * grey * 1.22, c[2] * grey * 1.28];
            let lift = rad * 0.55;
            // A squat four-sided dome reads as a worn stone.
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
                    shade(V3::new(nx, 1.1, nz).norm(), sc, occ),
                );
            }
        } else if gra > 0.25 && roll < 0.14 + gra * 0.42 {
            // Tufts. Billboarded so a blade never vanishes at this
            // resolution, and leaning so a field has a direction.
            let rh = r01(wxk, wyk, 0x1A6);
            let hgt2 = 0.10 + rh * 0.20;
            let g = jit([0.27, 0.41, 0.18], wxk, wyk, 0x1A7, 0.26);
            let hwx = wr2.x * 0.045;
            let hwz = wr2.z * 0.045;
            t.tri(
                cam.project(V3::new(fx - hwx, hh, fz - hwz)),
                cam.project(V3::new(fx + hwx, hh, fz + hwz)),
                cam.project(V3::new(fx + 0.04, hh + hgt2, fz + 0.02)),
                shade(up, g, occ),
            );
            if rh > 0.90 {
                let pal = [
                    [0.90, 0.82, 0.32],
                    [0.82, 0.36, 0.44],
                    [0.72, 0.62, 0.88],
                    [0.94, 0.94, 0.90],
                ];
                let fc = pal[(h2(wxk, wyk, 0x1A8) % 4) as usize];
                t.tri(
                    cam.project(V3::new(fx - 0.035, hh + hgt2, fz - 0.035)),
                    cam.project(V3::new(fx + 0.035, hh + hgt2, fz + 0.035)),
                    cam.project(V3::new(fx, hh + hgt2 + 0.05, fz)),
                    shade(up, fc, occ * 0.5),
                );
            }
        }
    }

    // ---- objects on the ground ---------------------------------------
    for (dx, dy) in order {
        let i = at(dx, dy);
        let wx = player.0 + dx;
        let wy = player.1 + dy;
        let tl = tiles[i];
        let is_deck = matches!(tl, Tile::Dock | Tile::Bench);
        let is_roof = matches!(tl, Tile::Roof);
        let is_struct = matches!(
            tl,
            Tile::Wall
                | Tile::LandmarkWall
                | Tile::Roof
                | Tile::Rock
                | Tile::MediumRock
                | Tile::BigRock
                | Tile::Mountain
                | Tile::MountainSnow
                | Tile::CaveWall
                | Tile::DoorHouse
                | Tile::DoorRod
                | Tile::DoorSchool
                | Tile::LandmarkDoor
        );
        if !is_struct && !is_deck && !is_tree(tl) && !(dx == 0 && dy == 0) {
            continue;
        }
        let x0 = dx as f32;
        let z0 = dy as f32;
        let (gy, _, _, _) = sample(x0 + 0.5, z0 + 0.5);
        let p = |x: f32, y: f32, z: f32| cam.project(V3::new(x, y, z));
        let (cxp, cyp, _) = p(x0 + 0.5, gy, z0 + 0.5);
        if cxp < -tile_px * 3.0
            || cxp > lw as f32 + tile_px * 3.0
            || cyp < -tile_px * 9.0
            || cyp > lh as f32 + tile_px * 5.0
        {
            continue;
        }
        let occ = shadowed(&hgt, &at, radius, dx, dy, gy, sun_dir);
        let detail = dx * dx + dy * dy < 15 * 15;
        let (th, base, sf) = tile_look(tl);
        let base = jit(base, wx, wy, 0xA11C, 0.07);

        if is_struct && !is_roof {
            // Rugged masonry. The previous version was a perfect grid of
            // identical bricks, which read as a conveyor belt. Three
            // things break that up, all borrowed from Cinderwatch's
            // strata walls: course heights wobble instead of dividing
            // evenly, each course is inset by its own amount so the face
            // is not a plane, and stones come from a small palette with
            // per-stone jitter. The top course is eroded so the wall has
            // a ruined lip rather than a machined edge.
            let hvar = 0.88 + 0.26 * fbm(wx as f32 * 0.17, wy as f32 * 0.17, 0x8801, 2);
            let top = gy + th * hvar;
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
            let i0 = 0.035;
            let ix0 = x0 + if solid(-1, 0) { 0.0 } else { i0 };
            let ix1 = x0 + 1.0 - if solid(1, 0) { 0.0 } else { i0 };
            let iz0 = z0 + if solid(0, -1) { 0.0 } else { i0 };
            let iz1 = z0 + 1.0 - if solid(0, 1) { 0.0 } else { i0 };

            // Course boundaries, thinner near the top like settled stone.
            let mut lv: Vec<f32> = vec![top];
            {
                let mut y = top;
                let mut k = 0;
                while y > gy && lv.len() < 10 {
                    let thick = 0.16 + 0.17 * hf(wx * 7 + k, wy * 7, 0x8802);
                    y -= thick;
                    lv.push(y.max(gy));
                    k += 1;
                }
                if *lv.last().unwrap() > gy {
                    lv.push(gy);
                }
            }

            let palette = [
                [0.56, 0.51, 0.43],
                [0.49, 0.45, 0.39],
                [0.60, 0.54, 0.45],
                [0.44, 0.42, 0.40],
            ];
            let mortar = [base[0] * 0.34, base[1] * 0.34, base[2] * 0.38];

            // Cap.
            t.quad(
                [p(ix0, top, iz0), p(ix1, top, iz0), p(ix1, top, iz1), p(ix0, top, iz1)],
                shade(up, [base[0] * 1.10, base[1] * 1.10, base[2] * 1.10], occ),
            );

            for (fe, dim) in [(true, 0.86f32), (false, 0.62f32)] {
                let normal = if fe { V3::new(1.0, 0.0, 0.0) } else { V3::new(0.0, 0.0, 1.0) };
                let q = |a: f32, b: f32, y0: f32, y1: f32, out: f32| -> [(f32, f32, f32); 4] {
                    if fe {
                        let xx = ix1 + out;
                        [p(xx, y1, iz0 + a * (iz1 - iz0)), p(xx, y1, iz0 + b * (iz1 - iz0)),
                         p(xx, y0, iz0 + b * (iz1 - iz0)), p(xx, y0, iz0 + a * (iz1 - iz0))]
                    } else {
                        let zz = iz1 + out;
                        [p(ix0 + a * (ix1 - ix0), y1, zz), p(ix0 + b * (ix1 - ix0), y1, zz),
                         p(ix0 + b * (ix1 - ix0), y0, zz), p(ix0 + a * (ix1 - ix0), y0, zz)]
                    }
                };
                // Recessed mortar behind everything.
                t.quad(q(0.0, 1.0, gy, top, 0.0), shade(normal, mortar, occ * 0.5));

                let side = if fe { 11 } else { 0 };
                for r in 0..lv.len().saturating_sub(1) {
                    let y1 = lv[r];
                    let y0 = lv[r + 1];
                    if y1 - y0 < 0.015 {
                        continue;
                    }
                    // Whole-course inset wobble: the face is not a plane.
                    let course_out = 0.006 + 0.020 * hf(wx * 13 + r as i32, wy * 13 + side, 0x8803);
                    let cols = 2 + (h2(wx * 5 + r as i32, wy * 5 + side, 0x8804) % 2) as i32;
                    let offs = 0.5 / cols as f32 * (r % 2) as f32;
                    for cix in -1..=cols {
                        let a = (cix as f32 / cols as f32 + offs).clamp(0.0, 1.0);
                        let b = ((cix + 1) as f32 / cols as f32 + offs).clamp(0.0, 1.0);
                        if b - a < 0.05 {
                            continue;
                        }
                        let key = (wx * 29 + cix + side, wy * 29 + r as i32);
                        let roll = hf(key.0, key.1, 0x3C19);
                        // Erode the top course and chip a few elsewhere.
                        let eroded = r == 0 && roll < 0.45;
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
                        let drop = if eroded { (y1 - y0) * (0.25 + 0.5 * roll) } else { 0.0 };
                        let m = 0.016;
                        t.quad(
                            q(a + m, b - m, y0 + m * 0.5, y1 - drop - m * 0.5, out),
                            shade(normal, [c[0] * dim, c[1] * dim, c[2] * dim], occ * 0.6),
                        );
                        // Lit top lip of each stone, which is what makes
                        // a coursed wall read as stacked rather than
                        // printed on a flat surface.
                        if !eroded {
                            t.quad(
                                q(a + m, b - m, y1 - m * 0.5, y1 - m * 0.5, out),
                                shade(up, [c[0] * 1.25, c[1] * 1.25, c[2] * 1.22], occ * 0.6),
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
        if is_deck {
            let deck = gy + 0.62;
            // Shadow must be sampled at the deck's own height. Testing
            // it at the water line put the whole pier in the bank's
            // shadow and rendered it almost black.
            let occ = shadowed(&hgt, &at, radius, dx, dy, deck, sun_dir);
            let board = jit([0.46, 0.32, 0.19], wx, wy, 0x7001, 0.14);
            const NB: i32 = 4;
            let bw = 1.0 / NB as f32;
            // Boards run along whichever axis the pier is longer on, so
            // a walkway reads as planks laid end to end.
            let along_x = matches!(tiles[at(dx + 1, dy)], Tile::Dock | Tile::Bench)
                || matches!(tiles[at(dx - 1, dy)], Tile::Dock | Tile::Bench);
            for b in 0..NB {
                let c = jit(board, wx * 31 + b, wy * 31, 0x7002, 0.16);
                let a0 = b as f32 * bw + 0.012;
                let a1 = (b + 1) as f32 * bw - 0.012;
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
            // Edge fascia, so the deck has thickness.
            let fa = [board[0] * 0.62, board[1] * 0.62, board[2] * 0.62];
            t.quad(
                [
                    p(x0, deck, z0 + 1.0),
                    p(x0 + 1.0, deck, z0 + 1.0),
                    p(x0 + 1.0, deck - 0.10, z0 + 1.0),
                    p(x0, deck - 0.10, z0 + 1.0),
                ],
                shade(V3::new(0.0, 0.0, 1.0), fa, occ * 0.6),
            );
            t.quad(
                [
                    p(x0 + 1.0, deck, z0),
                    p(x0 + 1.0, deck, z0 + 1.0),
                    p(x0 + 1.0, deck - 0.10, z0 + 1.0),
                    p(x0 + 1.0, deck - 0.10, z0),
                ],
                shade(V3::new(1.0, 0.0, 0.0), fa, occ * 0.6),
            );
            // Posts on a sparse lattice.
            if (wx + wy) % 2 == 0 {
                let px0 = x0 + 0.5;
                let pz0 = z0 + 0.5;
                let post = [board[0] * 0.5, board[1] * 0.5, board[2] * 0.5];
                for (ax, az, bx2, bz2, nx, nz) in [
                    (-0.07f32, -0.07f32, 0.07f32, -0.07f32, 0.0f32, -1.0f32),
                    (0.07, -0.07, 0.07, 0.07, 1.0, 0.0),
                ] {
                    t.quad(
                        [
                            p(px0 + ax, deck - 0.10, pz0 + az),
                            p(px0 + bx2, deck - 0.10, pz0 + bz2),
                            p(px0 + bx2, gy - 0.1, pz0 + bz2),
                            p(px0 + ax, gy - 0.1, pz0 + az),
                        ],
                        shade(V3::new(nx, 0.0, nz).norm(), post, occ * 0.5),
                    );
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
                let d = depth(cx - 1, cz - 1) + depth(cx, cz - 1) + depth(cx - 1, cz) + depth(cx, cz);
                gy + 1.30 + d * 0.5 * 0.34
            };
            let occ = shadowed(&hgt, &at, radius, dx, dy, gy + 1.6, sun_dir);
            let tile_c = jit([0.42, 0.22, 0.18], wx, wy, 0x7101, 0.13);
            let y00 = corner(0, 0);
            let y10 = corner(1, 0);
            let y11 = corner(1, 1);
            let y01 = corner(0, 1);
            // Shingle courses across the slope.
            const NS: i32 = 3;
            let st2 = 1.0 / NS as f32;
            for sj in 0..NS {
                for si in 0..NS {
                    let u0 = si as f32 * st2;
                    let u1 = u0 + st2;
                    let v0 = sj as f32 * st2;
                    let v1 = v0 + st2;
                    let hv = |uu: f32, vv: f32| {
                        (y00 * (1.0 - uu) + y10 * uu) * (1.0 - vv)
                            + (y01 * (1.0 - uu) + y11 * uu) * vv
                    };
                    let c = jit(tile_c, wx * 17 + si, wy * 17 + sj, 0x7102, 0.17);
                    let a = (x0 + u0, hv(u0, v0), z0 + v0);
                    let b = (x0 + u1, hv(u1, v0), z0 + v0);
                    let cc2 = (x0 + u1, hv(u1, v1), z0 + v1);
                    let d = (x0 + u0, hv(u0, v1), z0 + v1);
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
            // Gable walls under any open eave, so the roof sits on the
            // house instead of floating.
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

        if is_tree(tl) {
            let cx = x0 + 0.5 + (r01(wx, wy, 0x6001) - 0.5) * 0.3;
            let cz = z0 + 0.5 + (r01(wx, wy, 0x6002) - 0.5) * 0.3;
            let th2 = 0.8 + r01(wx, wy, 0x6003) * 0.6;
            let bark = jit([0.25, 0.17, 0.12], wx, wy, 0x6004, 0.2);
            for (ax, az, bx2, bz2, nx, nz) in [
                (-0.07f32, -0.07f32, 0.07f32, -0.07f32, 0.0f32, -1.0f32),
                (0.07, -0.07, 0.07, 0.07, 1.0, 0.0),
                (0.07, 0.07, -0.07, 0.07, 0.0, 1.0),
                (-0.07, 0.07, -0.07, -0.07, -1.0, 0.0),
            ] {
                t.quad(
                    [
                        p(cx + ax * 0.6, gy + th2, cz + az * 0.6),
                        p(cx + bx2 * 0.6, gy + th2, cz + bz2 * 0.6),
                        p(cx + bx2, gy, cz + bz2),
                        p(cx + ax, gy, cz + az),
                    ],
                    shade(V3::new(nx, 0.2, nz).norm(), bark, occ),
                );
            }
            for k in 0..3 {
                let ox = (r01(wx * 3 + k, wy * 3, 0x6100) - 0.5) * 0.36;
                let oz = (r01(wx * 3, wy * 3 + k, 0x6101) - 0.5) * 0.36;
                let rad = 0.30 + r01(wx + k, wy, 0x6102) * 0.18;
                let yb = gy + th2 * (0.52 + 0.24 * k as f32);
                let ytp = yb + rad * 1.8;
                let leaf = jit([0.18, 0.32, 0.15], wx * 3 + k, wy * 3, 0x6103, 0.22);
                for (ax, az, bx2, bz2, nx, nz) in [
                    (-rad, -rad, rad, -rad, 0.0, -1.0),
                    (rad, -rad, rad, rad, 1.0, 0.0),
                    (rad, rad, -rad, rad, 0.0, 1.0),
                    (-rad, rad, -rad, -rad, -1.0, 0.0),
                ] {
                    t.tri(
                        p(cx + ox + ax, yb, cz + oz + az),
                        p(cx + ox + bx2, yb, cz + oz + bz2),
                        p(cx + ox, ytp, cz + oz),
                        shade(V3::new(nx, 0.6, nz).norm(), leaf, occ),
                    );
                }
            }
        }

        if dx == 0 && dy == 0 {
            let cx = x0 + 0.5;
            let cz = z0 + 0.5;
            for (y0f, y1f, rad, c) in [
                (0.0f32, 0.40f32, 0.14f32, [0.72, 0.29, 0.25]),
                (0.40, 0.58, 0.11, [0.93, 0.81, 0.63]),
            ] {
                for (ax, az, bx2, bz2, nx, nz) in [
                    (-rad, -rad, rad, -rad, 0.0f32, -1.0f32),
                    (rad, -rad, rad, rad, 1.0, 0.0),
                    (rad, rad, -rad, rad, 0.0, 1.0),
                    (-rad, rad, -rad, -rad, -1.0, 0.0),
                ] {
                    t.quad(
                        [
                            p(cx + ax, gy + y1f, cz + az),
                            p(cx + bx2, gy + y1f, cz + bz2),
                            p(cx + bx2, gy + y0f, cz + bz2),
                            p(cx + ax, gy + y0f, cz + az),
                        ],
                        shade(V3::new(nx, 0.25, nz).norm(), c, occ * 0.4),
                    );
                }
            }
            t.quad(
                [
                    p(cx - 0.11, gy + 0.58, cz - 0.11),
                    p(cx + 0.11, gy + 0.58, cz - 0.11),
                    p(cx + 0.11, gy + 0.58, cz + 0.11),
                    p(cx - 0.11, gy + 0.58, cz + 0.11),
                ],
                shade(up, [0.93, 0.81, 0.63], occ * 0.4),
            );
        }
    }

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

    let mut small = vec![0u8; (lw * lh * 3) as usize];
    let lcx = lw as f32 * 0.5;
    let lcy = lh as f32 * 0.5;
    let lmax = (lcx * lcx + lcy * lcy).sqrt();
    for y in 0..lh {
        let ddy = y as f32 - lcy;
        for x in 0..lw {
            let ddx = x as f32 - lcx;
            let r = (ddx * ddx + ddy * ddy).sqrt() / lmax;
            let vig = 1.0 - 0.52 * (r * r);
            let b = BAYER[(y & 3) as usize][(x & 3) as usize] * (1.0 / 16.0) - 0.5;
            let c = t.col[(y * lw + x) as usize];
            let o = ((y * lw + x) * 3) as usize;
            for k in 0..3 {
                let v = (c[k] * vig + b * 0.022).clamp(0.0, 1.0);
                small[o + k] = gamma[(v * 1023.0) as usize];
            }
        }
    }

    // Point upscale.
    let mut out = Canvas { w, h, px: vec![255; (w * h * 4) as usize] };
    for y in 0..h {
        let sy = (y / RES_DIV).min(lh - 1);
        let srow = (sy * lw * 3) as usize;
        let drow = (y * w * 4) as usize;
        for x in 0..w {
            let sx = (x / RES_DIV).min(lw - 1);
            let si = srow + (sx * 3) as usize;
            let di = drow + (x * 4) as usize;
            out.px[di] = small[si];
            out.px[di + 1] = small[si + 1];
            out.px[di + 2] = small[si + 2];
        }
    }
    out
}

#[cfg(test)]
mod tests {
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
        let c = render(&world, (0, 2), w, h, (1.0, 1.0, 1.0), 40);
        let mut f = std::fs::File::create("/tmp/fishcli-frame.ppm").unwrap();
        write!(f, "P6\n{w} {h}\n255\n").unwrap();
        let rgb: Vec<u8> = c.px.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
        f.write_all(&rgb).unwrap();
    }

    #[test]
    fn frame_fits_in_the_tick_budget() {
        let world = World::new(0xDEAD_BEEF);
        // Warm the tile caches the way real play would.
        let _ = render(&world, (0, 2), 1332, 940, (1.0, 1.0, 1.0), 0);
        let start = std::time::Instant::now();
        const N: u32 = 5;
        for i in 0..N {
            let _ = render(&world, (0, 2), 1332, 940, (1.0, 1.0, 1.0), i as u64);
        }
        let per = start.elapsed().as_secs_f64() * 1000.0 / N as f64;
        println!("iso frame: {per:.1} ms");
        assert!(per < 45.0, "frame too slow: {per:.1} ms");
    }
}
