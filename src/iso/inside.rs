//! A building seen from inside: the cutaway the player walks in.
//!
//! While the player is inside, the building pass hands the building to
//! `draw` instead of raising it: the roof and the two walls facing the
//! camera come off (the near walls are left as a stub a quarter of a
//! tile high, which is what says "cut" rather than "missing"), the far
//! walls stand to their full height with their windows, partitions stand
//! or drop depending on which side of them the player is, and the floor,
//! the furniture and the household are drawn in plan coordinates off the
//! plan (`interior::Plan`). After the frame is rasterised, `defocus`
//! blurs and dims everything that is not the building.

use super::furnish::Look;
use super::*;
use crate::interior::{Act, Cell, FloorMat, Plan, Side, SUB};
use crate::wayfarer::Walker;

/// Camera zoom at full focus.
pub const ZOOM: f32 = 2.5;
/// Height a cut wall is left at.
pub const STUB: f32 = 0.28;
/// People drawn in one building at most: a full taproom.
pub const FOLK_MAX: usize = 10;

/// Someone at home, as the app places them.
#[derive(Clone, Copy)]
pub struct Indoor {
    pub w: Walker,
    pub act: Act,
    /// World tiles.
    pub at: (f32, f32),
    pub face: (f32, f32),
    /// Someone at work in a trade building rather than a householder.
    pub trade: Option<crate::interior::Trade>,
}

/// What the renderer needs to draw a building from inside, and the
/// state of the transition into or out of it.
#[derive(Clone, Copy)]
pub struct InsideView {
    pub build: crate::world::Build,
    /// The player is inside: the cutaway is on. False while the view
    /// eases back out after leaving.
    pub cut: bool,
    /// 0 outside, 1 fully inside: zoom and blur ride this.
    pub focus: f32,
    /// The player's pose: facing, stride phase in radians (see
    /// `WalkClock`), walking 0..1.
    pub face: (f32, f32),
    pub step: f32,
    pub gait: f32,
    pub folk: [Option<Indoor>; FOLK_MAX],
}

impl InsideView {
    pub fn zoom(&self) -> f32 {
        let f = self.focus.clamp(0.0, 1.0);
        1.0 + (ZOOM - 1.0) * f * f * (3.0 - 2.0 * f)
    }
    pub fn same(&self, b: &crate::world::Build) -> bool {
        (b.x0, b.y0, b.key) == (self.build.x0, self.build.y0, self.build.key)
    }
}

/// Height the far walls stand to: the wall head, or for a house with an
/// upper floor, the underside of that floor plus its joists.
pub(crate) fn wall_top(plan: &Plan, sh: &Shell) -> f32 {
    match sh.band {
        Some(b) => b + 0.10,
        None => plan.eave,
    }
}

const CREAM: [f32; 3] = [0.86, 0.81, 0.70];

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

fn sc(c: [f32; 3], s: f32) -> [f32; 3] {
    [c[0] * s, c[1] * s, c[2] * s]
}

/// Everything inside one building. `s` is centred on the building's
/// north-west corner at its floor, unturned, so model coordinates are
/// plan-local tiles. `me` is where the player stands, plan-local, and
/// `nudge` the offset his figure is drawn at: see `iso::nudge`.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw<SH, G>(s: &Site<'_, SH, G>, t: &mut Mesh, plan: &Plan, sh: &Shell, iv: &InsideView, me: (f32, f32), nudge: (f32, f32), night: f32, wave: f32)
where
    SH: Fn(V3, [f32; 3], f32) -> [f32; 3],
    G: Fn(f32, f32) -> f32,
{
    // Indoor light: out of the sun, warmer, and a little fill so a room
    // by day is not a cave.
    let shade = s.shade;
    // Half of it flat: light in a room comes off every wall at once,
    // so faces turned from the sun are not as dark as they are outside.
    let fill = 0.40 * (1.0 - 0.85 * night);
    let ishade = move |n: V3, c: [f32; 3], _o: f32| -> [f32; 3] {
        let l = shade(n, c, 0.62);
        [l[0] * 0.70 + c[0] * fill * 1.06, l[1] * 0.68 + c[1] * fill, l[2] * 0.60 + c[2] * fill * 0.86]
    };
    let floor_y = s.gy;
    let flat = move |_: f32, _: f32| floor_y;
    let base = site(s.cam, &ishade, &flat, s.cx, s.cz, s.gy, (s.wx, s.wy), s.wave, s.throw, SOUTH);
    let top = wall_top(plan, sh);
    let lk = Look::new(plan.key, plan.origin.0, plan.origin.1, sh.brick, sh.wall, top, night, wave);
    let mec = ((me.0 * SUB as f32).floor() as i32, (me.1 * SUB as f32).floor() as i32);

    floors(&base, t, plan, sh);
    // ---- sacred ----
    if plan.kind == crate::world::BuildKind::Church {
        churchyard(&base, t, plan);
    }
    walls(&base, t, plan, sh, top, mec, night);
    // ---- civic and roman ----
    if plan.kind == crate::world::BuildKind::Roman {
        roman_bath(&base, t, plan);
    }

    // Furniture, each on a site of its own, centred and turned.
    for it in &plan.items {
        // Hung on a wall, or on a sill: not where the wall is cut away.
        if it.lift < 0.0 || it.kind.height() == crate::interior::Height::Wall {
            let (bx, by) = it.face.back().step();
            let back = (it.x + bx.max(0) * (it.w - 1) + bx, it.y + by.max(0) * (it.h - 1) + by);
            if plan.at(back) == Cell::Wall && !stands(plan, back, mec) {
                continue;
            }
        }
        let (cx, cz) = it.centre();
        let (lift, push) = if it.lift < 0.0 {
            // On a window sill: up at the sill and back into the reveal.
            (sill(plan) + 0.01, 0.03)
        } else {
            (it.lift, 0.0)
        };
        let (fx, fz) = it.face.dir();
        let ps = Site {
            cx: s.cx + cx - fx * push,
            cz: s.cz + cz - fz * push,
            gy: floor_y + lift,
            wx: plan.origin.0 * SUB + it.x,
            wy: plan.origin.1 * SUB + it.y,
            turn: (fx, fz),
            ..base
        };
        let mut it2 = *it;
        if it.lift != 0.0 {
            it2.solid = false;
        }
        ps.furnish(t, &it2, &lk);
    }

    // The household.
    for f in iv.folk.iter().flatten() {
        let (lx, lz) = (f.at.0 - plan.origin.0 as f32, f.at.1 - plan.origin.1 as f32);
        let mut w = f.w;
        w.pos = (0.5, 0.5);
        w.face = f.face;
        w.moving = false;
        let mut fo = if f.w.fig == CLERIC_FIG { cleric(&w) } else { walker_folk(&w, 0, 0) };
        fo.hat = Hat::None;
        fo.back = Back::None;
        fo.face = f.face;
        // ---- trade ----
        if let Some(tr) = f.trade {
            trade::dress(&mut fo, tr, f.w.who, wave);
        }
        // ---- end trade ----
        let drop = match f.act {
            Act::Sit => 0.25 * fo.tall / FOLK_H,
            _ => 0.0,
        };
        if f.act == Act::Sleep {
            sleeper(&base, t, (lx, lz), f.face, fo.hair, fo.skin, &lk, f.w.who);
            continue;
        }
        let low = move |_: f32, _: f32| floor_y - drop;
        let ps = site(s.cam, &ishade, &low, s.cx + lx, s.cz + lz, floor_y, (f.w.who as i32, (f.w.who >> 32) as i32), s.wave, s.throw, SOUTH);
        ps.person(t, &mut Mesh::default(), &fo);
        // ---- trade ----
        if f.trade == Some(crate::interior::Trade::Musician) {
            trade::fiddle(&ps, t, &fo, wave);
        }
        // ---- end trade ----
    }

    // The player, dressed as the overworld dresses him (see the player
    // in the object pass): the same figure in every room he walks into.
    if iv.cut {
        let w = Walker {
            who: 0,
            fig: 0,
            kind: crate::wayfarer::Kind::Resident,
            tile: (0, 0),
            pos: (0.5, 0.5),
            face: iv.face,
            walked: 0.0,
            moving: false,
            home: None,
            chore: 0,
        };
        let mut f = walker_folk(&w, 0, 0);
        f.off = (0.0, 0.0);
        f.face = iv.face;
        f.step = iv.step;
        f.gait = iv.gait;
        f.tall = FOLK_H;
        f.build = 1.0;
        f.tunic = [0.72, 0.29, 0.25];
        f.trouser = [0.26, 0.23, 0.22];
        f.skin = [0.84, 0.72, 0.56];
        f.hair = [0.24, 0.15, 0.09];
        f.cut = Cut::Crop;
        f.beard = 0;
        f.hat = Hat::Bucket;
        f.hat_rgb = [0.24, 0.54, 0.56];
        f.scarf = Some([0.86, 0.66, 0.22]);
        f.apron = None;
        f.glasses = false;
        f.skirt = 0;
        f.back = Back::Pack([0.33, 0.25, 0.17], [0.52, 0.44, 0.32]);
        f.kit = Kit::None;
        f.work = 0.0;
        let ps = Site { cx: s.cx + me.0 + nudge.0, cz: s.cz + me.1 + nudge.1, ..base };
        ps.person(t, &mut Mesh::default(), &f);
    }
}

/// A site over other closures: the object pass's own sites are built
/// over its live ground and sun, and indoors wants neither.
#[allow(clippy::too_many_arguments)]
fn site<'a, SH, G>(cam: &'a Cam, shade: &'a SH, ground: &'a G, cx: f32, cz: f32, gy: f32, w: (i32, i32), wave: f32, throw: Throw, turn: (f32, f32)) -> Site<'a, SH, G> {
    Site { cam, shade, ground, cx, cz, gy, wx: w.0, wy: w.1, occ: 0.0, wave, detail: true, throw, shadow: 0.0, turn }
}

/// Sill height of the windows, over the floor.
fn sill(plan: &Plan) -> f32 {
    plan.eave * 0.34
}

/// The floor of every room, in its material, and the thresholds.
fn floors<SH, G>(s: &Site<'_, SH, G>, t: &mut Mesh, plan: &Plan, sh: &Shell)
where
    SH: Fn(V3, [f32; 3], f32) -> [f32; 3],
    G: Fn(f32, f32) -> f32,
{
    let k = 1.0 / SUB as f32;
    let up = V3::new(0.0, 1.0, 0.0);
    let y = 0.004;
    let quad = |t: &mut Mesh, x0: f32, z0: f32, x1: f32, z1: f32, y: f32, c: [f32; 3]| {
        s.face(t, [[x0, y, z0], [x1, y, z0], [x1, y, z1], [x0, y, z1]], up, c, false);
    };
    let seed = plan.key;
    // ---- civic and roman ----
    if plan.kind == crate::world::BuildKind::Lighthouse {
        round_floor(s, t, plan, sh);
        return;
    }
    // ---- trade ---- the mill's floor goes down with its round wall.
    if plan.kind == crate::world::BuildKind::Mill {
        return;
    }
    for (ri, room) in plan.rooms.iter().enumerate() {
        let (cx0, cz0, cx1, cz1) = room.rect;
        let (x0, z0, x1, z1) = (cx0 as f32 * k, cz0 as f32 * k, (cx1 + 1) as f32 * k, (cz1 + 1) as f32 * k);
        let rs = seed ^ (ri as u32).wrapping_mul(0x9E37);
        let mat = if plan.stilt { FloorMat::Boards } else { room.floor };
        match mat {
            // ---- calm floors ----
            // Indoors a rendered pixel is about 0.055 of a tile along a
            // floor axis (`PX_WALL` at the 2.5x zoom). Joints thinner
            // than that break up into dots, so every seam here is a
            // whole pixel, and the tone steps between pieces are small.
            FloorMat::Boards => {
                let wood = jit([0.50, 0.37, 0.24], plan.origin.0 + ri as i32, plan.origin.1, rs ^ 0x11, 0.05);
                // The seams between boards: the base, a little darker.
                quad(t, x0, z0, x1, z1, y * 0.5, sc(wood, 0.84));
                let bw = 0.22;
                let seam = 0.056;
                let rows = ((z1 - z0) / bw).ceil() as i32;
                for j in 0..rows {
                    let za = z0 + j as f32 * bw;
                    let zb = (za + bw).min(z1);
                    // Butt joints staggered row to row.
                    let mut x = x0 - (0.3 + 0.5 * r01(j, ri as i32, rs ^ 0x12));
                    let mut n = 0;
                    while x < x1 {
                        let len = 1.0 + 0.7 * r01(j, n, rs ^ 0x13);
                        let (a, b) = (x.max(x0), (x + len).min(x1));
                        if b - a > 0.02 {
                            let c = jit(wood, j * 31 + n, ri as i32, rs ^ 0x14, 0.06);
                            quad(t, a, za + seam, b, zb, y, c);
                        }
                        x += len;
                        n += 1;
                    }
                }
            }
            FloorMat::Flags => {
                let stone = mix(sh.wall, [0.54, 0.52, 0.48], 0.5);
                // Mortar, close to the stone so the joints read as lines,
                // not holes.
                quad(t, x0, z0, x1, z1, y * 0.5, sc(stone, 0.80));
                let joint = 0.028;
                let mut z = z0;
                let mut j = 0;
                while z < z1 - 0.01 {
                    // Coursed: each row one depth, stones of varied length.
                    let h = 0.30 + 0.14 * r01(j, 0, rs ^ 0x21);
                    let zb = if z1 - (z + h) < 0.18 { z1 } else { z + h };
                    let mut x = x0 - r01(j, 1, rs ^ 0x22) * 0.3;
                    let mut n = 0;
                    while x < x1 - 0.01 {
                        let w = 0.34 + 0.30 * r01(j, n, rs ^ 0x23);
                        let w = if x1 - (x + w) < 0.16 { x1 - x } else { w };
                        let (a, b) = (x.max(x0), (x + w).min(x1));
                        if b - a > 0.05 {
                            let c = jit(stone, j * 17 + n, ri as i32, rs ^ 0x24, 0.06);
                            quad(t, a + joint, z + joint, b - joint, zb - joint, y, c);
                        }
                        x += w;
                        n += 1;
                    }
                    z = zb;
                    j += 1;
                }
            }
            FloorMat::Brick => {
                let brick = jit([0.58, 0.34, 0.25], plan.origin.0, plan.origin.1, rs ^ 0x31, 0.05);
                // Lime mortar, lighter than the brick.
                quad(t, x0, z0, x1, z1, y * 0.5, mix(brick, [0.70, 0.62, 0.52], 0.45));
                // Running bond: long bricks along x, each course offset
                // by half a brick.
                let (bl, bd, joint) = (0.34, 0.17, 0.028);
                let rows = ((z1 - z0) / bd).ceil() as i32;
                for j in 0..rows {
                    let za = z0 + j as f32 * bd;
                    let zb = (za + bd).min(z1);
                    let mut x = x0 - if j % 2 == 0 { 0.0 } else { bl * 0.5 };
                    let mut n = 0;
                    while x < x1 {
                        let (a, b) = (x.max(x0), (x + bl).min(x1));
                        if b - a > 0.03 {
                            let c = jit(brick, n, j, rs ^ 0x32, 0.06);
                            quad(t, a + joint, za + joint, b - joint, zb - joint, y, c);
                        }
                        x += bl;
                        n += 1;
                    }
                }
            }
            // ---- trade ----
            FloorMat::Cinder => trade::cinder(s, t, (x0, z0, x1, z1), plan, rs),
            // ---- end trade ----
            FloorMat::Earth => {
                let earth = jit([0.42, 0.33, 0.23], plan.origin.0, plan.origin.1, rs ^ 0x41, 0.05);
                quad(t, x0, z0, x1, z1, y, earth);
                // Broad trodden patches, soft: a few large ovals of a
                // close tone, each over a slightly larger, closer one.
                for i in 0..((x1 - x0) * (z1 - z0) * 1.2).max(2.0) as i32 {
                    let (px, pz) = (x0 + (x1 - x0) * r01(i, 0, rs ^ 0x42), z0 + (z1 - z0) * r01(i, 1, rs ^ 0x42));
                    let r = 0.28 + 0.30 * r01(i, 2, rs ^ 0x42);
                    let d = if r01(i, 3, rs ^ 0x43) < 0.5 { 0.94 } else { 1.06 };
                    let c = sc(earth, d);
                    let (ax, az, bx, bz) = ((px - r).max(x0), (pz - r * 0.7).max(z0), (px + r).min(x1), (pz + r * 0.7).min(z1));
                    quad(t, ax, az, bx, bz, y + 0.001, mix(earth, c, 0.5));
                    let (ax, az, bx, bz) = ((px - r * 0.7).max(x0), (pz - r * 0.5).max(z0), (px + r * 0.7).min(x1), (pz + r * 0.5).min(z1));
                    quad(t, ax, az, bx, bz, y + 0.0015, c);
                }
                // A few rushes, long enough to read as straws.
                for i in 0..((x1 - x0) * (z1 - z0) * 1.5) as i32 {
                    let (px, pz) = (x0 + (x1 - x0) * r01(i, 4, rs ^ 0x44), z0 + (z1 - z0) * r01(i, 5, rs ^ 0x44));
                    let a = r01(i, 6, rs ^ 0x44) * TAU;
                    let (dx, dz) = (a.cos() * 0.16, a.sin() * 0.16);
                    s.limb(t, [px, y + 0.002, pz], [px + dx, y + 0.002, pz + dz], 0.5, [0.56, 0.50, 0.32]);
                }
            }
            // ---- civic and roman ----
            FloorMat::Mosaic => mosaic(s, t, (x0, z0, x1, z1), rs),
        }
    }
    // Thresholds in the doorways.
    for o in &plan.doors {
        let (cx, cz) = o.cell;
        let (x0, z0) = (cx as f32 * k, cz as f32 * k);
        let c = if o.front { mix(sh.wall, [0.5, 0.5, 0.5], 0.3) } else { [0.42, 0.30, 0.19] };
        quad(t, x0, z0, x0 + k, z0 + k, y + 0.002, c);
    }
}

// ---- civic and roman ----

/// A Roman floor: a dark border band and a red one inside it, then a
/// field of tesserae in one of three patterns round a square emblem.
fn mosaic<SH, G>(s: &Site<'_, SH, G>, t: &mut Mesh, r: (f32, f32, f32, f32), rs: u32)
where
    SH: Fn(V3, [f32; 3], f32) -> [f32; 3],
    G: Fn(f32, f32) -> f32,
{
    let (x0, z0, x1, z1) = r;
    let up = V3::new(0.0, 1.0, 0.0);
    let quad = |t: &mut Mesh, a: f32, b: f32, c: f32, d: f32, y: f32, col: [f32; 3]| {
        s.face(t, [[a, y, b], [c, y, b], [c, y, d], [a, y, d]], up, col, false);
    };
    let white = [0.88, 0.85, 0.77];
    let black = [0.16, 0.15, 0.15];
    let red = [0.62, 0.24, 0.17];
    let ochre = [0.78, 0.58, 0.28];
    quad(t, x0, z0, x1, z1, 0.002, white);
    // Border bands.
    let (b0, b1) = (0.05, 0.09);
    for (inset, w, c) in [(b0, 0.035, black), (b1, 0.025, red)] {
        let (a, b, cc, d) = (x0 + inset, z0 + inset, x1 - inset, z1 - inset);
        quad(t, a, b, cc, b + w, 0.004, c);
        quad(t, a, d - w, cc, d, 0.004, c);
        quad(t, a, b, a + w, d, 0.004, c);
        quad(t, cc - w, b, cc, d, 0.004, c);
    }
    let (fx0, fz0, fx1, fz1) = (x0 + 0.14, z0 + 0.14, x1 - 0.14, z1 - 0.14);
    let q = 0.10;
    let nx = ((fx1 - fx0) / q).floor().max(1.0) as i32;
    let nz = ((fz1 - fz0) / q).floor().max(1.0) as i32;
    let (ox, oz) = (fx0 + ((fx1 - fx0) - nx as f32 * q) * 0.5, fz0 + ((fz1 - fz0) - nz as f32 * q) * 0.5);
    let pat = rs % 3;
    for j in 0..nz {
        for i in 0..nx {
            let (a, b) = (ox + i as f32 * q, oz + j as f32 * q);
            let c = jit(black, i, j, rs ^ 0x51, 0.10);
            match pat {
                // Chequer.
                0 if (i + j) % 2 == 0 => quad(t, a + 0.008, b + 0.008, a + q - 0.008, b + q - 0.008, 0.004, c),
                // Crosslets on white.
                1 if i % 2 == 0 && j % 2 == 0 => {
                    let m = q * 0.5;
                    quad(t, a + m - 0.012, b + 0.015, a + m + 0.012, b + q - 0.015, 0.004, c);
                    quad(t, a + 0.015, b + m - 0.012, a + q - 0.015, b + m + 0.012, 0.004, c);
                }
                // Lozenges: diagonal bands.
                2 if (i + j) % 4 == 0 || (i - j).rem_euclid(4) == 0 => quad(t, a + 0.02, b + 0.02, a + q - 0.02, b + q - 0.02, 0.004, jit(red, i, j, rs ^ 0x52, 0.08)),
                _ => {}
            }
        }
    }
    // The emblem: a square of colour in the middle with a rosette.
    let (mx, mz) = ((x0 + x1) * 0.5, (z0 + z1) * 0.5);
    let e = ((x1 - x0).min(z1 - z0) * 0.22).min(0.26);
    quad(t, mx - e - 0.03, mz - e - 0.03, mx + e + 0.03, mz + e + 0.03, 0.005, black);
    quad(t, mx - e, mz - e, mx + e, mz + e, 0.006, white);
    quad(t, mx - e * 0.7, mz - e * 0.7, mx + e * 0.7, mz + e * 0.7, 0.007, ochre);
    for k in 0..8 {
        let a = k as f32 * TAU / 8.0;
        let (px, pz) = (mx + a.cos() * e * 0.42, mz + a.sin() * e * 0.42);
        quad(t, px - 0.022, pz - 0.022, px + 0.022, pz + 0.022, 0.008, red);
    }
    quad(t, mx - 0.03, mz - 0.03, mx + 0.03, mz + 0.03, 0.008, black);
}

/// The kerb round a Roman house's bath, which the building pass draws
/// with the rest of the house and so has to be drawn here too. Same
/// tiles as the exterior: the two west of the court, from its back row
/// to its front.
fn roman_bath<SH, G>(s: &Site<'_, SH, G>, t: &mut Mesh, plan: &Plan)
where
    SH: Fn(V3, [f32; 3], f32) -> [f32; 3],
    G: Fn(f32, f32) -> f32,
{
    let h = plan.h / SUB;
    let (rx0, rz0, rx1, rz1) = (1.0f32, 2.0f32, 3.0f32, (h - 1) as f32);
    let kerb = [0.72, 0.70, 0.65];
    let k = 0.11;
    s.bx(t, [rx0 - k, -0.05, rz0 - k], [rx1 + k, 0.30, rz0 + k], kerb);
    s.bx(t, [rx0 - k, -0.05, rz1 - k], [rx1 + k, 0.30, rz1 + k], kerb);
    s.bx(t, [rx0 - k, -0.05, rz0 + k], [rx0 + k, 0.30, rz1 - k], kerb);
    s.bx(t, [rx1 - k, -0.05, rz0 + k], [rx1 + k, 0.30, rz1 - k], kerb);
}

/// A Roman house's side and front ranges are lower than its back range,
/// as outside, and the walls of theirs that face the court from the
/// camera's side come down like a near wall, or they hide the court.
fn roman_wall(plan: &Plan, c: (i32, i32), tall: bool, top: f32) -> (bool, f32) {
    if plan.kind != crate::world::BuildKind::Roman || c.1 < 2 * SUB {
        return (tall, top);
    }
    let court = |d: (i32, i32)| plan.at(d) == Cell::Out && d.0 > 0 && d.1 > 0 && d.0 < plan.w - 1 && d.1 < plan.h - 1;
    let cut = court((c.0 - 1, c.1)) || court((c.0, c.1 - 1)) || court((c.0 - 1, c.1 - 1));
    (tall && !cut, top.min(1.0))
}

/// Middle and radii of a lighthouse's round room, plan-local tiles: the
/// floor's edge and the wall's outer face.
fn round_room(plan: &Plan) -> ((f32, f32), f32, f32) {
    let k = 1.0 / SUB as f32;
    let (cx, cz) = (plan.w as f32 * k * 0.5, plan.h as f32 * k * 0.5);
    let mut r: f32 = 0.0;
    for cy in 0..plan.h {
        for cxx in 0..plan.w {
            if matches!(plan.at((cxx, cy)), Cell::Floor(_)) {
                for (dx, dz) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
                    let (x, z) = ((cxx as f32 + dx) * k - cx, (cy as f32 + dz) * k - cz);
                    r = r.max((x * x + z * z).sqrt());
                }
            }
        }
    }
    ((cx, cz), r, r + 0.30)
}

/// A round room's floor: flags laid in rings round the middle.
fn round_floor<SH, G>(s: &Site<'_, SH, G>, t: &mut Mesh, plan: &Plan, sh: &Shell)
where
    SH: Fn(V3, [f32; 3], f32) -> [f32; 3],
    G: Fn(f32, f32) -> f32,
{
    let ((cx, cz), rf, _) = round_room(plan);
    let up = V3::new(0.0, 1.0, 0.0);
    let stone = mix(sh.wall, [0.52, 0.50, 0.46], 0.6);
    let p = |a: f32, r: f32, y: f32| [cx + a.cos() * r, y, cz + a.sin() * r];
    let n = 24;
    for i in 0..n {
        let (a0, a1) = (i as f32 * TAU / n as f32, (i + 1) as f32 * TAU / n as f32);
        s.face(t, [p(a0, 0.0, 0.002), p(a0, rf + 0.02, 0.002), p(a1, rf + 0.02, 0.002), p(a1, 0.0, 0.002)], up, sc(stone, 0.55), false);
    }
    let rings = 3;
    for j in 0..rings {
        let (r0, r1) = (rf * j as f32 / rings as f32, rf * (j + 1) as f32 / rings as f32);
        let m = 5 + 6 * j;
        let off = r01(j, 0, plan.key ^ 0x7301) * TAU;
        for i in 0..m {
            let (a0, a1) = (off + i as f32 * TAU / m as f32, off + (i + 1) as f32 * TAU / m as f32);
            let c = jit(stone, i, j, plan.key ^ 0x7302, 0.12);
            let (e, g) = (0.012 / r1.max(0.1), 0.012);
            s.face(t, [p(a0 + e, r0 + g, 0.004), p(a0 + e, r1 - g, 0.004), p(a1 - e, r1 - g, 0.004), p(a1 - e, r0 + g, 0.004)], up, c, false);
        }
    }
    // The threshold.
    for o in &plan.doors {
        let k = 1.0 / SUB as f32;
        let (x0, z0) = (o.cell.0 as f32 * k, o.cell.1 as f32 * k);
        s.face(t, [[x0, 0.006, z0], [x0 + k, 0.006, z0], [x0 + k, 0.006, z0 + k], [x0, 0.006, z0 + k]], up, mix(sh.wall, [0.5, 0.5, 0.5], 0.3), false);
    }
}

/// A lighthouse's wall, round rather than stepped round the cells: the
/// far half standing with two small windows in it, the near half cut to
/// a stub, a gap at the door.
fn round_wall<SH, G>(s: &Site<'_, SH, G>, t: &mut Mesh, plan: &Plan, sh: &Shell, top: f32, night: f32)
where
    SH: Fn(V3, [f32; 3], f32) -> [f32; 3],
    G: Fn(f32, f32) -> f32,
{
    let ((cx, cz), ri, ro) = round_room(plan);
    let finish = mix(sh.wall, CREAM, 0.5);
    let section = mix(sc(sh.wall, 0.42), [0.16, 0.12, 0.10], 0.3);
    let p = |a: f32, r: f32, y: f32| [cx + a.cos() * r, y, cz + a.sin() * r];
    let up = V3::new(0.0, 1.0, 0.0);
    // The door's angle, from the middle to the front door cell.
    let k = 1.0 / SUB as f32;
    let f = plan.front();
    let da = ((f.1 as f32 + 0.5) * k - cz).atan2((f.0 as f32 + 0.5) * k - cx);
    let half_door = (0.5 * k / ri).asin() * 1.15;
    let n = 40;
    let day = 1.0 - night;
    let glass = mix([0.06, 0.08, 0.16], [0.56, 0.71, 0.88], day);
    for i in 0..n {
        let (a0, a1) = (i as f32 * TAU / n as f32, (i + 1) as f32 * TAU / n as f32);
        let am = (a0 + a1) * 0.5;
        let dd = (am - da + std::f32::consts::PI).rem_euclid(TAU) - std::f32::consts::PI;
        if dd.abs() < half_door {
            continue;
        }
        let (nx, nz) = (am.cos(), am.sin());
        let far = nx * TOCAM.x + nz * TOCAM.z < 0.0;
        let h = if far { top } else { STUB };
        // Footing, inner face, the cut top, and the outer face of a stub.
        s.face(t, [p(a0, ri, h), p(a1, ri, h), p(a1, ri, 0.0), p(a0, ri, 0.0)], V3::new(-nx, 0.0, -nz), finish, false);
        s.face(t, [p(a0, ri, h), p(a0, ro, h), p(a1, ro, h), p(a1, ri, h)], up, jit(section, i, 1, 0x7303, 0.06), false);
        if !far {
            s.face(t, [p(a0, ro, h), p(a1, ro, h), p(a1, ro, -0.4), p(a0, ro, -0.4)], V3::new(nx, 0.0, nz), sh.wall, true);
        } else {
            // Skirting along the foot, the joists of the floor above
            // showing along the head.
            s.face(t, [p(a0, ri - 0.002, 0.10), p(a1, ri - 0.002, 0.10), p(a1, ri - 0.002, 0.0), p(a0, ri - 0.002, 0.0)], V3::new(-nx, 0.0, -nz), sc(finish, 0.78), false);
            s.face(t, [p(a0, ri - 0.002, h), p(a1, ri - 0.002, h), p(a1, ri - 0.002, h - 0.10), p(a0, ri - 0.002, h - 0.10)], V3::new(-nx, 0.0, -nz), [0.30, 0.20, 0.13], false);
        }
    }
    // Two small deep-set windows in the far wall, either side of the
    // back.
    let back = (-TOCAM.z).atan2(-TOCAM.x);
    for off in [-0.75f32, 0.75] {
        let a = back + off;
        let w = 0.07 / ri;
        let (y0, y1) = (top * 0.42, top * 0.78);
        let q = [p(a - w, ri - 0.004, y1), p(a + w, ri - 0.004, y1), p(a + w, ri - 0.004, y0), p(a - w, ri - 0.004, y0)];
        s.face(t, q, V3::new(-a.cos(), 0.0, -a.sin()), sc(finish, 0.62), false);
        let w2 = w * 0.55;
        let q = [p(a - w2, ri - 0.006, y1 - 0.03), p(a + w2, ri - 0.006, y1 - 0.03), p(a + w2, ri - 0.006, y0 + 0.03), p(a - w2, ri - 0.006, y0 + 0.03)];
        t.quad(q.map(|v| s.p(v[0], v[1], v[2])), glass);
        if day > 0.2 {
            let (sa, sb) = (p(a, ri - 0.05, 0.006), p(a, ri - 0.55, 0.006));
            let side = [-a.sin() * 0.08, a.cos() * 0.08];
            t.quad_blend(
                [s.p(sa[0] - side[0], 0.006, sa[2] - side[1]), s.p(sa[0] + side[0], 0.006, sa[2] + side[1]), s.p(sb[0] + side[0], 0.006, sb[2] + side[1]), s.p(sb[0] - side[0], 0.006, sb[2] - side[1])],
                [1.0, 0.94, 0.80],
                0.10 * day,
            );
        }
    }
}

/// Every wall cell: far walls whole with their windows, near walls as a
/// stub, partitions whole or stubbed by which side of them `me` is on.
#[allow(clippy::too_many_arguments)]
fn walls<SH, G>(s: &Site<'_, SH, G>, t: &mut Mesh, plan: &Plan, sh: &Shell, top: f32, me: (i32, i32), night: f32)
where
    SH: Fn(V3, [f32; 3], f32) -> [f32; 3],
    G: Fn(f32, f32) -> f32,
{
    // ---- civic and roman ----
    if plan.kind == crate::world::BuildKind::Lighthouse {
        round_wall(s, t, plan, sh, top, night);
        return;
    }
    // ---- trade ----
    if plan.kind == crate::world::BuildKind::Mill {
        trade::round(s, t, plan, sh, top, night);
        return;
    }
    // ---- end trade ----
    let k = 1.0 / SUB as f32;
    let open = |c: (i32, i32)| matches!(plan.at(c), Cell::Floor(_) | Cell::Gap);
    let out = |c: (i32, i32)| plan.at(c) == Cell::Out;
    // Inner finish: limewash over stone, the boards themselves in a
    // timber house, daub left bare.
    let finish = if sh.timber { sh.wall } else { mix(sh.wall, CREAM, 0.55) };
    // ---- trade ----
    let finish = trade::finish(plan, finish, sh);
    // ---- end trade ----
    // The cut face of the masonry, dark as a drawn section is, so a
    // wall cut down to a stub reads against the floor.
    let section = mix(sc(sh.wall, 0.42), [0.16, 0.12, 0.10], 0.3);
    if plan.kind == crate::world::BuildKind::Shrine {
        return pavilion(s, t, plan, sh);
    }
    let windows: std::collections::HashMap<(i32, i32), Side> = plan.windows.iter().map(|w| (w.cell, w.side)).collect();
    let (wsill, whead) = (sill(plan), plan.eave * 0.72);
    for cy in 0..plan.h {
        for cx in 0..plan.w {
            let c = (cx, cy);
            if plan.at(c) != Cell::Wall {
                continue;
            }
            let outer = (-1..=1).any(|dy| (-1..=1).any(|dx| out((cx + dx, cy + dy))));
            let (x0, z0) = (cx as f32 * k, cy as f32 * k);
            let (mut bx0, mut bz0, mut bx1, mut bz1) = (x0, z0, x0 + k, z0 + k);
            let south_open = open((cx, cy + 1));
            let east_open = open((cx + 1, cy));
            let tall = stands(plan, c, me);
            // ---- civic and roman ----
            let (tall, top) = roman_wall(plan, c, tall, top);
            if !outer {
                // A partition is thinner than the cell it blocks.
                let th = 0.085;
                if open((cx, cy - 1)) || south_open {
                    bz0 = z0 + k * 0.5 - th;
                    bz1 = z0 + k * 0.5 + th;
                }
                if open((cx - 1, cy)) || east_open {
                    bx0 = x0 + k * 0.5 - th;
                    bx1 = x0 + k * 0.5 + th;
                }
            }
            let h = if tall { top } else { STUB };
            // The footing, down into the ground: the floor is laid level
            // over the highest of the ground under the house.
            if outer {
                s.bx(t, [x0, -0.5, z0], [x0 + k, 0.0, z0 + k], sc(sh.wall, 0.9));
            }
            let face_in_z = south_open;
            let face_in_x = east_open;
            let fz = if face_in_z { finish } else { sh.wall };
            let fx = if face_in_x { finish } else { sh.wall };
            if let (true, Some(side)) = (tall, windows.get(&c)) {
                if plan.kind == crate::world::BuildKind::Church {
                    lancet(s, t, (bx0, bz0, bx1, bz1), *side, (plan.eave * 0.22, plan.eave * 0.84, h), fz, fx, section, night, cx * 7 + cy);
                    continue;
                }
                window(s, t, (bx0, bz0, bx1, bz1), *side, (wsill, whead.min(h - 0.06), h), fz, fx, section, night);
                continue;
            }
            wall_box(s, t, (bx0, bz0, bx1, bz1), h, section, fx, fz, tall && outer, cx + cy * 7 + plan.key as i32);
            // Upper floor showing in section along the top of a tall
            // wall in a house that has one.
            if tall && sh.band.is_some() {
                if face_in_z {
                    s.face(t, [[bx0, h, bz1 + 0.002], [bx1, h, bz1 + 0.002], [bx1, h - 0.10, bz1 + 0.002], [bx0, h - 0.10, bz1 + 0.002]], V3::new(0.0, 0.0, 1.0), [0.30, 0.20, 0.13], false);
                }
                if face_in_x {
                    s.face(t, [[bx1 + 0.002, h, bz0], [bx1 + 0.002, h, bz1], [bx1 + 0.002, h - 0.10, bz1], [bx1 + 0.002, h - 0.10, bz0]], V3::new(1.0, 0.0, 0.0), [0.26, 0.17, 0.11], false);
                }
            }
        }
    }
    // Lintels over the doorways of standing partitions.
    for o in plan.doors.iter().filter(|o| !o.front) {
        let (cx, cy) = o.cell;
        let stands = if o.along_x { me.1 > cy } else { me.0 > cx };
        if !stands {
            continue;
        }
        let (x0, z0) = (cx as f32 * k, cy as f32 * k);
        let th = 0.085;
        let (a, b) = if o.along_x {
            ([x0, 0.92, z0 + k * 0.5 - th], [x0 + k, top, z0 + k * 0.5 + th])
        } else {
            ([x0 + k * 0.5 - th, 0.92, z0], [x0 + k * 0.5 + th, top, z0 + k])
        };
        s.bx(t, a, b, mix(finish, [0.30, 0.20, 0.13], 0.15));
        // The frame: a dark post either side.
        s.bx(t, [a[0], 0.90, a[2]], [b[0], 0.95, b[2]], [0.30, 0.20, 0.13]);
    }
}

/// Whether a wall cell stands to its full height with the player at
/// cell `me`: an outer wall if it has the room in front of it (it is a
/// back wall), a partition if the player is on its camera side.
fn stands(plan: &Plan, c: (i32, i32), me: (i32, i32)) -> bool {
    // Floor only: the wall beside a doorway is not facing into it.
    let open = |c: (i32, i32)| matches!(plan.at(c), Cell::Floor(_));
    let (cx, cy) = c;
    let outer = (-1..=1).any(|dy| (-1..=1).any(|dx| plan.at((cx + dx, cy + dy)) == Cell::Out));
    let (s, e) = (open((cx, cy + 1)), open((cx + 1, cy)));
    if outer {
        return s || e || open((cx + 1, cy + 1));
    }
    let horiz = open((cx, cy - 1)) || s;
    let vert = open((cx - 1, cy)) || e;
    (horiz && me.1 > cy) || (vert && me.0 > cx) || (!horiz && !vert)
}

/// One cell of wall: the cut top, and its two camera-facing sides.
#[allow(clippy::too_many_arguments)]
fn wall_box<SH, G>(s: &Site<'_, SH, G>, t: &mut Mesh, r: (f32, f32, f32, f32), h: f32, top: [f32; 3], fx: [f32; 3], fz: [f32; 3], plaster: bool, salt: i32)
where
    SH: Fn(V3, [f32; 3], f32) -> [f32; 3],
    G: Fn(f32, f32) -> f32,
{
    let (x0, z0, x1, z1) = r;
    let up = V3::new(0.0, 1.0, 0.0);
    s.face(t, [[x0, h, z0], [x1, h, z0], [x1, h, z1], [x0, h, z1]], up, jit(top, salt, 1, 0x7101, 0.06), false);
    let side = |t: &mut Mesh, xz: bool, col: [f32; 3]| {
        let (n, q) = if xz {
            (V3::new(0.0, 0.0, 1.0), [[x0, h, z1], [x1, h, z1], [x1, 0.0, z1], [x0, 0.0, z1]])
        } else {
            (V3::new(1.0, 0.0, 0.0), [[x1, h, z0], [x1, h, z1], [x1, 0.0, z1], [x1, 0.0, z0]])
        };
        s.face(t, q, n, col, false);
    };
    side(t, true, fz);
    side(t, false, fx);
    if plaster && h > 0.5 {
        // Skirting of damp and wear along the foot of a plastered wall,
        // and the wall plate along its head.
        let dark = |c: [f32; 3]| sc(c, 0.78);
        s.face(t, [[x0, 0.10, z1 + 0.002], [x1, 0.10, z1 + 0.002], [x1, 0.0, z1 + 0.002], [x0, 0.0, z1 + 0.002]], V3::new(0.0, 0.0, 1.0), dark(fz), false);
        s.face(t, [[x1 + 0.002, 0.10, z0], [x1 + 0.002, 0.10, z1], [x1 + 0.002, 0.0, z1], [x1 + 0.002, 0.0, z0]], V3::new(1.0, 0.0, 0.0), dark(fx), false);
        // Here and there the limewash has gone and the stone shows.
        if r01(salt, 2, 0x7102) < 0.22 {
            let y = 0.3 + 0.6 * r01(salt, 3, 0x7102);
            let c = jit(top, salt, 4, 0x7103, 0.1);
            s.face(t, [[x0 + 0.06, y + 0.08, z1 + 0.003], [x1 - 0.05, y + 0.06, z1 + 0.003], [x1 - 0.07, y, z1 + 0.003], [x0 + 0.08, y - 0.01, z1 + 0.003]], V3::new(0.0, 0.0, 1.0), c, false);
        }
    }
}

/// A wall cell with a window through it.
#[allow(clippy::too_many_arguments)]
fn window<SH, G>(s: &Site<'_, SH, G>, t: &mut Mesh, r: (f32, f32, f32, f32), side: Side, (sill, head, h): (f32, f32, f32), fz: [f32; 3], fx: [f32; 3], top: [f32; 3], night: f32)
where
    SH: Fn(V3, [f32; 3], f32) -> [f32; 3],
    G: Fn(f32, f32) -> f32,
{
    let (x0, z0, x1, z1) = r;
    let along_x = matches!(side, Side::N | Side::S);
    // Below the sill and above the head, the wall carries on.
    wall_box(s, t, r, sill, top, fx, fz, false, 0);
    let (j, wood) = (0.035, [0.36, 0.25, 0.16]);
    if head < h - 0.01 {
        let up = V3::new(0.0, 1.0, 0.0);
        s.face(t, [[x0, h, z0], [x1, h, z0], [x1, h, z1], [x0, h, z1]], up, top, false);
        if along_x {
            s.face(t, [[x0, h, z1], [x1, h, z1], [x1, head, z1], [x0, head, z1]], V3::new(0.0, 0.0, 1.0), fz, false);
        } else {
            s.face(t, [[x1, h, z0], [x1, h, z1], [x1, head, z1], [x1, head, z0]], V3::new(1.0, 0.0, 0.0), fx, false);
        }
    }
    // Jambs: a sliver of wall either side of the opening, whose inner
    // face is the reveal.
    if along_x {
        s.bx(t, [x0, sill, z0], [x0 + j, head, z1], fz);
        s.bx(t, [x1 - j, sill, z0], [x1, head, z1], fz);
    } else {
        s.bx(t, [x0, sill, z0], [x1, head, z0 + j], fx);
        s.bx(t, [x0, sill, z1 - j], [x1, head, z1], fx);
    }
    // The glass at the outer face, with its cross of glazing bars, lit
    // by the day outside.
    let day = 1.0 - night;
    let glass = mix([0.06, 0.08, 0.16], [0.56, 0.71, 0.88], day);
    let (gx0, gx1, gz0, gz1) = (x0 + j, x1 - j, z0 + j, z1 - j);
    let back = match side {
        Side::N => z0 + 0.04,
        Side::W => x0 + 0.04,
        Side::S => z1 - 0.04,
        Side::E => x1 - 0.04,
    };
    let quad = |t: &mut Mesh, a: f32, b: f32, y0: f32, y1: f32, off: f32, c: [f32; 3]| {
        let q = if along_x {
            [(a, y1, back + off), (b, y1, back + off), (b, y0, back + off), (a, y0, back + off)]
        } else {
            [(back + off, y1, a), (back + off, y1, b), (back + off, y0, b), (back + off, y0, a)]
        };
        t.quad(q.map(|(x, y, z)| s.p(x, y, z)), c);
    };
    let (a, b) = if along_x { (gx0, gx1) } else { (gz0, gz1) };
    let fr = (s.shade)(V3::new(0.0, 0.0, 1.0), wood, 0.0);
    quad(t, a, b, sill, head, 0.0, fr);
    quad(t, a + 0.022, b - 0.022, sill + 0.022, head - 0.022, 0.001, glass);
    // The sky in the top pane is brighter than the street in the bottom.
    quad(t, a + 0.022, b - 0.022, (sill + head) * 0.5, head - 0.022, 0.0015, sc(glass, 1.0 + 0.12 * day));
    let mid = (a + b) * 0.5;
    let ym = (sill + head) * 0.5;
    quad(t, mid - 0.008, mid + 0.008, sill, head, 0.002, (s.shade)(V3::new(0.0, 0.0, 1.0), wood, 0.0));
    quad(t, a, b, ym - 0.008, ym + 0.008, 0.002, (s.shade)(V3::new(0.0, 0.0, 1.0), wood, 0.0));
    // Sill board, proud of the wall inside.
    let st = [0.58, 0.46, 0.32];
    if along_x {
        s.bx(t, [x0, sill - 0.02, z0], [x1, sill + 0.005, z1 + 0.04], st);
    } else {
        s.bx(t, [x0, sill - 0.02, z0], [x1 + 0.04, sill + 0.005, z1], st);
    }
    // Daylight falling through it on to the floor in front.
    if day > 0.2 {
        let (fa, fb) = (0.02, 0.62);
        let q = if along_x {
            [s.p(a, 0.006, z1 + fa), s.p(b, 0.006, z1 + fa), s.p(b + 0.10, 0.006, z1 + fb), s.p(a + 0.10, 0.006, z1 + fb)]
        } else {
            [s.p(x1 + fa, 0.006, a), s.p(x1 + fa, 0.006, b), s.p(x1 + fb, 0.006, b + 0.10), s.p(x1 + fb, 0.006, a + 0.10)]
        };
        t.quad_blend(q, [1.0, 0.94, 0.80], 0.10 * day);
    }
}

/// Someone asleep: a head on the pillow and the hump of them under the
/// quilt, which reads better than a figure laid flat at this size.
#[allow(clippy::too_many_arguments)]
fn sleeper<SH, G>(s: &Site<'_, SH, G>, t: &mut Mesh, at: (f32, f32), face: (f32, f32), hair: [f32; 3], skin: [f32; 3], lk: &Look, who: u64)
where
    SH: Fn(V3, [f32; 3], f32) -> [f32; 3],
    G: Fn(f32, f32) -> f32,
{
    let ps = Site { cx: s.cx + at.0, cz: s.cz + at.1, turn: face, wx: who as i32, ..*s };
    let y = crate::interior::BED_TOP;
    // Head on the pillow, at the back.
    ps.bx(t, [-0.065, y + 0.02, -0.06], [0.065, y + 0.12, 0.06], skin);
    ps.bx(t, [-0.07, y + 0.08, -0.08], [0.07, y + 0.135, 0.02], hair);
    // Body under the covers.
    let q = sc(lk.quilt[0], 1.05);
    ps.bx(t, [-0.12, y, 0.10], [0.12, y + 0.07, 0.62], q);
    ps.bx(t, [-0.09, y + 0.07, 0.14], [0.09, y + 0.10, 0.40], sc(q, 1.08));
}

/// Blur and dim everything in the frame that is not the building, so
/// the outside reads as out of focus. `bound` is the building's box in
/// local world coordinates: x0, z0, x1, z1, floor and wall head. Returns
/// the mask (1 outside) for the dither the resolve lays over it.
pub(super) fn defocus(col: &mut [[f32; 3]], depth: &[f32], lw: i32, lh: i32, cam: &Cam, bound: (f32, f32, f32, f32, f32, f32), focus: f32) -> Vec<f32> {
    let _sp = crate::spike::scope("inside defocus", 1.0);
    let (w, h) = (lw as usize, lh as usize);
    // Screen and depth back to the world: the camera is affine, so one
    // inverse of its basis does every pixel.
    let m = [[cam.rx.x, cam.rx.y, cam.rx.z], [cam.ry.x, cam.ry.y, cam.ry.z], [cam.rz.x, cam.rz.y, cam.rz.z]];
    let det = m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0]) + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
    let id = 1.0 / det;
    let inv = [
        [(m[1][1] * m[2][2] - m[1][2] * m[2][1]) * id, (m[0][2] * m[2][1] - m[0][1] * m[2][2]) * id, (m[0][1] * m[1][2] - m[0][2] * m[1][1]) * id],
        [(m[1][2] * m[2][0] - m[1][0] * m[2][2]) * id, (m[0][0] * m[2][2] - m[0][2] * m[2][0]) * id, (m[0][2] * m[1][0] - m[0][0] * m[1][2]) * id],
        [(m[1][0] * m[2][1] - m[1][1] * m[2][0]) * id, (m[0][1] * m[2][0] - m[0][0] * m[2][1]) * id, (m[0][0] * m[1][1] - m[0][1] * m[1][0]) * id],
    ];
    let (bx0, bz0, bx1, bz1, by0, by1) = bound;
    let e = 0.04;
    let mut mask = vec![0.0f32; w * h];
    mask.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        for (x, mk) in row.iter_mut().enumerate() {
            let d = depth[y * w + x];
            if !d.is_finite() {
                *mk = 1.0;
                continue;
            }
            let v = [x as f32 + 0.5 - cam.cx, cam.cy - (y as f32 + 0.5), d];
            let px = cam.origin.x + inv[0][0] * v[0] + inv[0][1] * v[1] + inv[0][2] * v[2];
            let py = cam.origin.y + inv[1][0] * v[0] + inv[1][1] * v[1] + inv[1][2] * v[2];
            let pz = cam.origin.z + inv[2][0] * v[0] + inv[2][1] * v[1] + inv[2][2] * v[2];
            let inside = px > bx0 - e && px < bx1 + e && pz > bz0 - e && pz < bz1 + e && py > by0 - 0.5 && py < by1 + 0.3;
            *mk = if inside { 0.0 } else { 1.0 };
        }
    });
    // Two passes of a box blur each way: near enough a gaussian, and the
    // outside at a few metres' remove reads as soft shapes.
    let r = 4usize;
    let mut tmp = col.to_vec();
    for _ in 0..2 {
        tmp.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
            let src = &col[y * w..][..w];
            let mut acc = [0.0f32; 3];
            for c in src.iter().take(r + 1) {
                for k in 0..3 {
                    acc[k] += c[k];
                }
            }
            for k in 0..3 {
                acc[k] += src[0][k] * r as f32;
            }
            let n = (2 * r + 1) as f32;
            for x in 0..w {
                for k in 0..3 {
                    row[x][k] = acc[k] / n;
                }
                let add = src[(x + r + 1).min(w - 1)];
                let sub = src[x.saturating_sub(r)];
                for k in 0..3 {
                    acc[k] += add[k] - sub[k];
                }
            }
        });
        let src = &tmp;
        let out: Vec<[f32; 3]> = (0..h)
            .into_par_iter()
            .flat_map_iter(|y| {
                (0..w).map(move |x| {
                    let mut a = [0.0f32; 3];
                    for dy in 0..=2 * r {
                        let yy = (y + dy).saturating_sub(r).min(h - 1);
                        let c = src[yy * w + x];
                        for k in 0..3 {
                            a[k] += c[k];
                        }
                    }
                    let n = (2 * r + 1) as f32;
                    [a[0] / n, a[1] / n, a[2] / n]
                })
            })
            .collect();
        // Only the outside takes the blur; the building stays sharp.
        col.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
            for x in 0..w {
                let mk = mask[y * w + x] * focus;
                if mk > 0.0 {
                    for k in 0..3 {
                        row[x][k] += (out[y * w + x][k] - row[x][k]) * mk;
                    }
                }
            }
        });
    }
    mask
}

/// Whether any of building `o` stands between the camera and the
/// inside of `b`.
pub(super) fn hides_build(b: &crate::world::Build, o: &crate::world::Build) -> bool {
    (o.y0..=o.y1).any(|y| (o.x0..=o.x1).any(|x| hides(b, x, y)))
}

/// Whether a cell's objects stand between the camera and the inside of
/// `b`: in front of it (south or east), across the part of the screen
/// the building covers, and near enough to reach up over it.
pub(super) fn hides(b: &crate::world::Build, wx: i32, wy: i32) -> bool {
    if (b.x0..=b.x1).contains(&wx) && (b.y0..=b.y1).contains(&wy) {
        return false;
    }
    if wx <= b.x1 && wy <= b.y1 {
        return false;
    }
    let (s, d) = (wx + wy, wx - wy);
    s > b.x0 + b.y0 && s <= b.x1 + b.y1 + 8 && d >= b.x0 - b.y1 - 2 && d <= b.x1 - b.y0 + 2
}

/// Floor height of the building last drawn from inside, for the pick:
/// the renderer knows it exactly (stilts, uneven ground) and the app
/// does not.
static FLOOR: std::sync::Mutex<Option<((i32, i32, u32), f32)>> = std::sync::Mutex::new(None);

pub(super) fn note_floor(b: &crate::world::Build, y: f32) {
    if let Ok(mut f) = FLOOR.lock() {
        *f = Some(((b.x0, b.y0, b.key), y));
    }
}

/// The floor height `note_floor` last saw for `b`.
pub fn floor_of(b: &crate::world::Build) -> Option<f32> {
    let f = FLOOR.lock().ok()?;
    f.filter(|e| e.0 == (b.x0, b.y0, b.key)).map(|e| e.1)
}

/// Where the ray through output pixel (px, py) of a zoomed frame meets
/// the plane at world height `y`, in absolute world tiles.
#[allow(clippy::too_many_arguments)]
pub fn unproject(world: &World, player: (i32, i32), w: i32, h: i32, slide: (f32, f32), zoom: f32, px: f32, py: f32, y: f32) -> (f32, f32) {
    let view = View::zoomed(world, player, w, h, slide, zoom);
    let cam = view.cam;
    let (sx, sy) = view.to_low(px, py);
    let (a, b, c, d) = (cam.rx.x, cam.rx.z, cam.ry.x, cam.ry.z);
    let det = a * d - b * c;
    let u = sx - cam.cx;
    let v = cam.cy - sy - cam.ry.y * (y - cam.origin.y);
    let dx = (u * d - b * v) / det;
    let dz = (a * v - u * c) / det;
    (player.0 as f32 + cam.origin.x + dx, player.1 as f32 + cam.origin.z + dz)
}

/// The eye height of a frame's camera, a floor to pick against before
/// the first frame inside has been drawn.
pub fn eye_y(world: &World, player: (i32, i32), w: i32, h: i32, slide: (f32, f32), zoom: f32) -> f32 {
    View::zoomed(world, player, w, h, slide, zoom).cam.origin.y
}

// ---- trade ----
mod trade;
pub use trade::staff_folk;
// ---- end trade ----

#[cfg(test)]
mod tests;

// ---- sacred -----------------------------------------------------------

/// `Walker::fig` of the priest drawn in a church or at a shrine: dressed
/// as a cleric rather than as a villager.
pub const CLERIC_FIG: u8 = 9;

/// The priest: cassock and stole.
fn cleric(w: &Walker) -> Folk {
    let key = w.who as i32;
    let kk = |s: u32| r01(key, (w.who >> 32) as i32, s);
    let mut f = dress(&kk, Role::Cleric, [0.13, 0.12, 0.15]);
    f.scarf = Some(if w.who & 2 == 0 { [0.92, 0.90, 0.84] } else { [0.62, 0.16, 0.14] });
    f.apron = None;
    f.glasses = w.who & 4 == 0;
    f.face = w.face;
    f.kit = Kit::None;
    f
}

/// Leaded panes of a lancet, by row and light.
const GLASS: [[f32; 3]; 5] = [[0.20, 0.32, 0.74], [0.74, 0.16, 0.16], [0.90, 0.70, 0.24], [0.22, 0.56, 0.32], [0.56, 0.28, 0.62]];

/// A church's window: tall and narrow under a pointed head, glazed in
/// coloured panes, and by day throwing their colours on the floor.
#[allow(clippy::too_many_arguments)]
fn lancet<SH, G>(s: &Site<'_, SH, G>, t: &mut Mesh, r: (f32, f32, f32, f32), side: Side, (sill, head, h): (f32, f32, f32), fz: [f32; 3], fx: [f32; 3], top: [f32; 3], night: f32, salt: i32)
where
    SH: Fn(V3, [f32; 3], f32) -> [f32; 3],
    G: Fn(f32, f32) -> f32,
{
    let (x0, z0, x1, z1) = r;
    let head = head.min(h - 0.08);
    let along_x = matches!(side, Side::N | Side::S);
    wall_box(s, t, r, sill, top, fx, fz, false, 0);
    let up = V3::new(0.0, 1.0, 0.0);
    s.face(t, [[x0, h, z0], [x1, h, z0], [x1, h, z1], [x0, h, z1]], up, top, false);
    if along_x {
        s.face(t, [[x0, h, z1], [x1, h, z1], [x1, head, z1], [x0, head, z1]], V3::new(0.0, 0.0, 1.0), fz, false);
    } else {
        s.face(t, [[x1, h, z0], [x1, h, z1], [x1, head, z1], [x1, head, z0]], V3::new(1.0, 0.0, 0.0), fx, false);
    }
    // Deep jambs: the light is a slot in a thick wall.
    let j = 0.075;
    let (a, b) = if along_x { (x0 + j, x1 - j) } else { (z0 + j, z1 - j) };
    if along_x {
        s.bx(t, [x0, sill, z0], [a, head, z1], fz);
        s.bx(t, [b, sill, z0], [x1, head, z1], fz);
    } else {
        s.bx(t, [x0, sill, z0], [x1, head, a], fx);
        s.bx(t, [x0, sill, b], [x1, head, z1], fx);
    }
    // Glazed near the inner face: set back in a slot this narrow, the
    // glass is hidden by its own reveal at the camera's pitch.
    let back = match side {
        Side::N => z1 - 0.07,
        Side::W => x1 - 0.07,
        Side::S => z0 + 0.07,
        Side::E => x0 + 0.07,
    };
    let quad = |t: &mut Mesh, a: f32, b: f32, y0: f32, y1: f32, off: f32, c: [f32; 3]| {
        let q = if along_x {
            [(a, y1, back + off), (b, y1, back + off), (b, y0, back + off), (a, y0, back + off)]
        } else {
            [(back + off, y1, a), (back + off, y1, b), (back + off, y0, b), (back + off, y0, a)]
        };
        t.quad(q.map(|(x, y, z)| s.p(x, y, z)), c);
    };
    let day = 1.0 - night;
    // The lead, then the panes in it: two lights wide, rows of colour.
    quad(t, a, b, sill, head, 0.0, [0.06, 0.06, 0.07]);
    let spring = sill + (head - sill) * 0.80;
    let mid = (a + b) * 0.5;
    let rows = ((head - sill) / 0.13).round().max(3.0) as i32;
    for rj in 0..rows {
        let y0 = sill + (head - sill) * rj as f32 / rows as f32 + 0.008;
        let y1 = sill + (head - sill) * (rj + 1) as f32 / rows as f32 - 0.008;
        for (ci, (pa, pb)) in [(a + 0.008, mid - 0.006), (mid + 0.006, b - 0.008)].iter().enumerate() {
            let c = GLASS[(rj as usize + ci * 2 + salt.unsigned_abs() as usize) % GLASS.len()];
            // Dark at night: nothing outside to light it.
            let lit = mix(sc(c, 0.16), sc(c, 1.15), day);
            quad(t, *pa, *pb, y0, y1, 0.001, lit);
        }
    }
    // The pointed head: the wall closes in over the springing in steps.
    let hw = (b - a) * 0.5;
    for k in 0..3 {
        let f0 = k as f32 / 3.0;
        let f1 = (k + 1) as f32 / 3.0;
        let w = hw * (1.0 - f1 * 0.9);
        let (y0, y1) = (spring + (head - spring) * f0, spring + (head - spring) * f1);
        if along_x {
            s.bx(t, [a, y0, z0], [mid - w, y1, z1], fz);
            s.bx(t, [mid + w, y0, z0], [b, y1, z1], fz);
        } else {
            s.bx(t, [x0, y0, a], [x1, y1, mid - w], fx);
            s.bx(t, [x0, y0, mid + w], [x1, y1, b], fx);
        }
    }
    // A stone sill, and the colours on the floor.
    let st = mix(top, [0.70, 0.68, 0.62], 0.5);
    if along_x {
        s.bx(t, [a - 0.01, sill - 0.03, z0], [b + 0.01, sill + 0.004, z1 + 0.03], st);
    } else {
        s.bx(t, [x0, sill - 0.03, a - 0.01], [x1 + 0.03, sill + 0.004, b + 0.01], st);
    }
    if day > 0.2 {
        let n = 4;
        for k in 0..n {
            let (f0, f1) = (0.04 + 0.30 * k as f32, 0.04 + 0.30 * (k + 1) as f32);
            let sh = 0.18 * k as f32;
            let c = GLASS[(k + salt as usize) % GLASS.len()];
            let q = if along_x {
                [s.p(a + sh, 0.006, z1 + f0), s.p(b + sh, 0.006, z1 + f0), s.p(b + sh + 0.18, 0.006, z1 + f1), s.p(a + sh + 0.18, 0.006, z1 + f1)]
            } else {
                [s.p(x1 + f0, 0.006, a + sh), s.p(x1 + f0, 0.006, b + sh), s.p(x1 + f1, 0.006, b + sh + 0.18), s.p(x1 + f1, 0.006, a + sh + 0.18)]
            };
            t.quad_blend(q, mix(c, [1.0, 0.96, 0.86], 0.35), 0.16 * day);
        }
    }
}

/// A shrine's ring is not walls but the plinth's kerb, with the four
/// posts of the canopy standing at the corners and its beams along the
/// two far sides.
fn pavilion<SH, G>(s: &Site<'_, SH, G>, t: &mut Mesh, plan: &Plan, sh: &Shell)
where
    SH: Fn(V3, [f32; 3], f32) -> [f32; 3],
    G: Fn(f32, f32) -> f32,
{
    let k = 1.0 / SUB as f32;
    let kerb = 0.12;
    for cy in 0..plan.h {
        for cx in 0..plan.w {
            if plan.at((cx, cy)) != Cell::Wall {
                continue;
            }
            let (x0, z0) = (cx as f32 * k, cy as f32 * k);
            let c = jit(sh.wall, cx, cy, 0x7B01, 0.06);
            s.bx(t, [x0, -0.5, z0], [x0 + k, 0.0, z0 + k], sc(c, 0.85));
            s.bx(t, [x0 + 0.004, 0.0, z0 + 0.004], [x0 + k - 0.004, kerb, z0 + k - 0.004], c);
        }
    }
    let (w, d) = (plan.w as f32 * k, plan.h as f32 * k);
    let py = plan.eave;
    let wood = [0.38, 0.26, 0.17];
    let r = 0.075;
    for (x, z) in [(r, r), (w - r, r), (r, d - r), (w - r, d - r)] {
        s.pole(t, [x, kerb, z], [x, py, z], r, r, wood);
        s.bx(t, [x - 0.11, 0.0, z - 0.11], [x + 0.11, kerb + 0.04, z + 0.11], sc(sh.wall, 1.08));
    }
    let beam = sc(wood, 0.86);
    s.bx(t, [0.0, py - 0.16, 0.0], [w, py, 0.15], beam);
    s.bx(t, [0.0, py - 0.16, 0.0], [0.15, py, d], beam);
    // Strings of prayer flags from the beams, as shrines on the coast
    // are hung.
    let flags = [[0.80, 0.24, 0.20], [0.92, 0.78, 0.30], [0.26, 0.42, 0.66], [0.90, 0.88, 0.82], [0.30, 0.56, 0.34]];
    let n = 9;
    for i in 0..n {
        let u = (i as f32 + 0.5) / n as f32;
        let sag = 0.14 * (1.0 - (2.0 * u - 1.0).powi(2));
        let x = u * w;
        let y = py - 0.18 - sag;
        let c = flags[i % flags.len()];
        s.face(t, [[x - 0.04, y, 0.10], [x + 0.04, y, 0.10], [x + 0.04, y - 0.10, 0.11], [x - 0.04, y - 0.10, 0.11]], V3::new(0.0, 0.0, 1.0), c, false);
        let z = u * d;
        s.face(t, [[0.10, y, z - 0.04], [0.10, y, z + 0.04], [0.11, y - 0.10, z + 0.04], [0.11, y - 0.10, z - 0.04]], V3::new(1.0, 0.0, 0.0), flags[(i + 2) % flags.len()], false);
    }
}

/// The ground a church's plot leaves round its walls: turf, and the
/// village's dead under their stones.
fn churchyard<SH, G>(s: &Site<'_, SH, G>, t: &mut Mesh, plan: &Plan)
where
    SH: Fn(V3, [f32; 3], f32) -> [f32; 3],
    G: Fn(f32, f32) -> f32,
{
    let k = 1.0 / SUB as f32;
    let up = V3::new(0.0, 1.0, 0.0);
    let seed = plan.key;
    let near_wall = |cx: i32, cy: i32| (-1..=1).any(|dy| (-1..=1).any(|dx| plan.at((cx + dx, cy + dy)) == Cell::Wall));
    for cy in 0..plan.h {
        for cx in 0..plan.w {
            if plan.at((cx, cy)) != Cell::Out {
                continue;
            }
            let (x0, z0) = (cx as f32 * k, cy as f32 * k);
            let g = jit([0.36, 0.48, 0.26], cx, cy, seed ^ 0x7C01, 0.10);
            s.face(t, [[x0, 0.003, z0], [x0 + k, 0.003, z0], [x0 + k, 0.003, z0 + k], [x0, 0.003, z0 + k]], up, g, false);
            for i in 0..3 {
                let (px, pz) = (x0 + k * r01(cx * 3 + i, cy, seed ^ 0x7C02), z0 + k * r01(cx, cy * 3 + i, seed ^ 0x7C03));
                let blade = (s.shade)(V3::new(0.0, 1.0, 0.0), sc(g, 1.2), 0.0);
                s.limb(t, [px, 0.004, pz], [px + 0.01, 0.05, pz], 0.5, blade);
            }
            // A headstone in one cell in six, kept off the wall foot and
            // in rows, as a churchyard is laid.
            if near_wall(cx, cy) || cx % 2 != 0 || r01(cx, cy, seed ^ 0x7C04) > 0.45 {
                continue;
            }
            let (mx, mz) = (x0 + k * 0.5, z0 + k * 0.4);
            let st = jit([0.62, 0.62, 0.60], cx, cy, seed ^ 0x7C05, 0.10);
            let hgt = 0.16 + 0.08 * r01(cx, cy, seed ^ 0x7C06);
            s.bx(t, [mx - 0.08, 0.0, mz - 0.025], [mx + 0.08, hgt, mz + 0.025], st);
            s.bx(t, [mx - 0.06, hgt, mz - 0.025], [mx + 0.06, hgt + 0.03, mz + 0.025], sc(st, 1.06));
            if r01(cx, cy, seed ^ 0x7C07) < 0.3 {
                // A cross rather than a slab.
                s.bx(t, [mx - 0.07, hgt - 0.06, mz - 0.02], [mx + 0.07, hgt - 0.03, mz + 0.02], st);
            }
            // The grave before it, the turf a shade greener.
            s.face(t, [[mx - 0.08, 0.005, mz + 0.03], [mx + 0.08, 0.005, mz + 0.03], [mx + 0.08, 0.005, mz + 0.30], [mx - 0.08, 0.005, mz + 0.30]], up, sc(g, 1.12), false);
        }
    }
}

// ---- indoor highlight -------------------------------------------------
//
// What the pointer is over, what `x` and `f` would act on, and where a
// click walks to. Drawn as a sprite over the frame (`kitty::paint_cursor`)
// rather than into it, so it follows the mouse without the house being
// rendered again. A piece is outlined round its whole silhouette, rebuilt
// the way `draw` builds it; a cell gets a ring on the floor.

/// Something indoors to light up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Highlight {
    Item(usize),
    /// Index into `InsideView::folk`.
    Person(usize),
    Cell((i32, i32)),
}

/// The overworld's hover outline grey, its focus yellow and its hover
/// ring's shadow, as sprite pixels.
pub const LIT_HOVER: [u8; 4] = [179, 184, 194, 255];
pub const LIT_FOCUS: [u8; 4] = [255, 214, 66, 255];
pub const LIT_RING: [u8; 4] = [5, 8, 13, 160];
/// The light ring inside a cell's dark one, and the dark rim round an
/// outline.
const LIT_INNER: [u8; 4] = [226, 230, 236, 210];
const LIT_RIM: [u8; 4] = [5, 8, 13, 120];

/// The opaque triangles of one lit piece or person, in rendered pixels.
fn lit_mesh(cam: &Cam, plan: &Plan, iv: &InsideView, floor: f32, o: (f32, f32), lit: Highlight) -> Option<Mesh> {
    let shade = |_: V3, c: [f32; 3], _: f32| c;
    let flat = move |_: f32, _: f32| floor;
    let throw = Throw { dx: 0.0, dz: 1.0, reach: 1.0, stretch: 1.0, soft: 0.0 };
    let base = site(cam, &shade, &flat, o.0, o.1, floor, (iv.build.x0, iv.build.y0), 0.0, throw, SOUTH);
    let sh = shell(&iv.build, plan.stilt);
    let lk = Look::new(plan.key, plan.origin.0, plan.origin.1, sh.brick, sh.wall, wall_top(plan, &sh), 0.0, 0.0);
    let mut t = Mesh::default();
    match lit {
        Highlight::Item(k) => {
            // As `draw` places it.
            let it = plan.items.get(k)?;
            let (cx, cz) = it.centre();
            let (lift, push) = if it.lift < 0.0 { (sill(plan) + 0.01, 0.03) } else { (it.lift, 0.0) };
            let (fx, fz) = it.face.dir();
            let ps = Site {
                cx: o.0 + cx - fx * push,
                cz: o.1 + cz - fz * push,
                gy: floor + lift,
                wx: plan.origin.0 * SUB + it.x,
                wy: plan.origin.1 * SUB + it.y,
                turn: (fx, fz),
                ..base
            };
            let mut it2 = *it;
            if it.lift != 0.0 {
                it2.solid = false;
            }
            ps.furnish(&mut t, &it2, &lk);
        }
        Highlight::Person(k) => {
            // As `draw` dresses them.
            let f = (*iv.folk.get(k)?)?;
            let (lx, lz) = (f.at.0 - plan.origin.0 as f32, f.at.1 - plan.origin.1 as f32);
            let mut w = f.w;
            w.pos = (0.5, 0.5);
            w.face = f.face;
            w.moving = false;
            let mut fo = if f.w.fig == CLERIC_FIG { cleric(&w) } else { walker_folk(&w, 0, 0) };
            fo.hat = Hat::None;
            fo.back = Back::None;
            fo.face = f.face;
            if f.act == Act::Sleep {
                sleeper(&base, &mut t, (lx, lz), f.face, fo.hair, fo.skin, &lk, f.w.who);
            } else {
                let drop = if f.act == Act::Sit { 0.25 * fo.tall / FOLK_H } else { 0.0 };
                let low = move |_: f32, _: f32| floor - drop;
                let ps = site(cam, &shade, &low, o.0 + lx, o.1 + lz, floor, (f.w.who as i32, (f.w.who >> 32) as i32), 0.0, throw, SOUTH);
                ps.person(&mut t, &mut Mesh::default(), &fo);
            }
        }
        Highlight::Cell(_) => return None,
    }
    Some(t)
}

/// The highlight as one sprite: each part painted over the ones before
/// it. None with nothing on screen to show.
#[allow(clippy::too_many_arguments)]
pub fn lit_sprite(world: &World, player: (i32, i32), w: i32, h: i32, slide: (f32, f32), zoom: f32, iv: &InsideView, parts: &[(Highlight, [u8; 4])]) -> Option<Sprite> {
    if parts.is_empty() {
        return None;
    }
    let _sp = crate::spike::scope("indoor highlight", 1.0);
    let plan = crate::interior::plan_for(world, &iv.build)?;
    let view = View::zoomed(world, player, w, h, slide, zoom);
    let cam = view.cam;
    let floor = floor_of(&iv.build).unwrap_or(cam.origin.y);
    let o = ((plan.origin.0 - player.0) as f32, (plan.origin.1 - player.1) as f32);
    // Rendered pixels whose output block lands inside the canvas.
    let (lo_x, lo_y) = view.to_low(0.0, 0.0);
    let (hi_x, hi_y) = view.to_low(w as f32, h as f32);
    let (lo_x, lo_y, hi_x, hi_y) = (lo_x.ceil() as i32, lo_y.ceil() as i32, hi_x.floor() as i32, hi_y.floor() as i32);
    // Each part as triangles in rendered pixels, and whether it is
    // outlined (a silhouette) or filled (a ring).
    let band = |c: (i32, i32), lo: f32, hi: f32| -> Vec<[(f32, f32); 3]> {
        let s = 1.0 / SUB as f32;
        let q = |i: f32| {
            [(i, i), (1.0 - i, i), (1.0 - i, 1.0 - i), (i, 1.0 - i)].map(|(u, v)| {
                let p = cam.project(V3::new(o.0 + (c.0 as f32 + u) * s, floor + 0.035, o.1 + (c.1 as f32 + v) * s));
                (p.0, p.1)
            })
        };
        let (a, b) = (q(lo), q(hi));
        (0..4).flat_map(|k| {
            let n = (k + 1) % 4;
            [[a[k], a[n], b[n]], [a[k], b[n], b[k]]]
        })
        .collect()
    };
    // A cell gets a dark ring with a light one inside it, so it reads on
    // pale boards and dark flags alike.
    let ring = |c: (i32, i32)| band(c, 0.0, 0.17);
    let inner = |c: (i32, i32)| band(c, 0.17, 0.30);
    let mut shapes: Vec<(Vec<[(f32, f32); 3]>, bool, [u8; 4])> = Vec::new();
    for &(lit, rgba) in parts {
        let tris: Vec<[(f32, f32); 3]> = match lit {
            Highlight::Cell(c) => {
                shapes.push((ring(c), false, rgba));
                inner(c)
            }
            _ => match lit_mesh(&cam, &plan, iv, floor, o, lit) {
                Some(m) => m.v.iter().filter(|p| p.alpha < 0.0).map(|p| [(p.a.0, p.a.1), (p.b.0, p.b.1), (p.c.0, p.c.1)]).collect(),
                None => Vec::new(),
            },
        };
        if tris.is_empty() {
            // A piece with nothing drawn (hung on a cut wall): ring the
            // cells it stands on instead.
            if let Highlight::Item(k) = lit {
                if let Some(it) = plan.items.get(k) {
                    shapes.push((it.cells().flat_map(&ring).collect(), false, rgba));
                }
            }
            continue;
        }
        let cell = matches!(lit, Highlight::Cell(_));
        shapes.push((tris, !cell, if cell { LIT_INNER } else { rgba }));
    }
    // Two rendered pixels of margin for the outline and its rim.
    let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    for (tris, _, _) in &shapes {
        for p in tris.iter().flatten() {
            x0 = x0.min(p.0.floor() as i32 - 2);
            y0 = y0.min(p.1.floor() as i32 - 2);
            x1 = x1.max(p.0.ceil() as i32 + 2);
            y1 = y1.max(p.1.ceil() as i32 + 2);
        }
    }
    let (x0, y0, x1, y1) = (x0.max(lo_x), y0.max(lo_y), x1.min(hi_x), y1.min(hi_y));
    if x0 >= x1 || y0 >= y1 {
        return None;
    }
    let (bw, bh) = (x1 - x0, y1 - y0);
    let mut low = vec![[0u8; 4]; (bw * bh) as usize];
    let mut mask = vec![false; (bw * bh) as usize];
    for (tris, outline, rgba) in &shapes {
        mask.fill(false);
        for t in tris {
            let [a, b, c] = *t;
            let area = (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
            if area.abs() < 1e-6 {
                continue;
            }
            let inv = 1.0 / area;
            let mnx = (a.0.min(b.0).min(c.0).floor() as i32).max(x0);
            let mxx = (a.0.max(b.0).max(c.0).ceil() as i32).min(x1 - 1);
            let mny = (a.1.min(b.1).min(c.1).floor() as i32).max(y0);
            let mxy = (a.1.max(b.1).max(c.1).ceil() as i32).min(y1 - 1);
            for y in mny..=mxy {
                let py = y as f32 + 0.5;
                for x in mnx..=mxx {
                    let px = x as f32 + 0.5;
                    let w0 = ((b.0 - a.0) * (py - a.1) - (b.1 - a.1) * (px - a.0)) * inv;
                    let w1 = ((c.0 - b.0) * (py - b.1) - (c.1 - b.1) * (px - b.0)) * inv;
                    let w2 = ((a.0 - c.0) * (py - c.1) - (a.1 - c.1) * (px - c.0)) * inv;
                    if w0 >= 0.0 && w1 >= 0.0 && w2 >= 0.0 {
                        mask[((y - y0) * bw + (x - x0)) as usize] = true;
                    }
                }
            }
        }
        if !*outline {
            for (i, &m) in mask.iter().enumerate() {
                if m {
                    low[i] = *rgba;
                }
            }
            continue;
        }
        // A line round the outside of the silhouette, and a dark rim
        // round that so a pale line still reads on pale boards.
        let near = |m: &[bool], x: i32, y: i32| {
            let i = (y * bw + x) as usize;
            (x > 0 && m[i - 1]) || (x + 1 < bw && m[i + 1]) || (y > 0 && m[i - bw as usize]) || (y + 1 < bh && m[i + bw as usize])
        };
        let mut line = vec![false; mask.len()];
        for y in 0..bh {
            for x in 0..bw {
                let i = (y * bw + x) as usize;
                line[i] = !mask[i] && near(&mask, x, y);
            }
        }
        for y in 0..bh {
            for x in 0..bw {
                let i = (y * bw + x) as usize;
                if line[i] {
                    low[i] = *rgba;
                } else if !mask[i] && low[i][3] == 0 && near(&line, x, y) {
                    low[i] = LIT_RIM;
                }
            }
        }
    }
    let (sw, sh) = (bw * RES_DIV, bh * RES_DIV);
    let mut px = vec![0u8; (sw * sh * 4) as usize];
    for y in 0..sh {
        for x in 0..sw {
            let c = low[((y / RES_DIV) * bw + x / RES_DIV) as usize];
            if c[3] != 0 {
                let i = ((y * sw + x) * 4) as usize;
                px[i..i + 4].copy_from_slice(&c);
            }
        }
    }
    let (ox, oy) = view.to_out(x0 as f32, y0 as f32);
    Some(Sprite { px, w: sw, h: sh, x: ox as i32, y: oy as i32 })
}

/// Output pixel of a frame drawn indoors that a world point (absolute
/// tiles, height over the floor) lands on.
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub fn lit_screen(world: &World, iv: &InsideView, player: (i32, i32), w: i32, h: i32, slide: (f32, f32), zoom: f32, p: (f32, f32, f32)) -> (f32, f32) {
    let view = View::zoomed(world, player, w, h, slide, zoom);
    let floor = floor_of(&iv.build).unwrap_or(view.cam.origin.y);
    let q = view.cam.project(V3::new(p.0 - player.0 as f32, floor + p.2, p.1 - player.1 as f32));
    // The centre of the rendered pixel the point lands in.
    view.to_out(q.0.floor() + 0.5, q.1.floor() + 0.5)
}
// ---- end indoor highlight ---------------------------------------------
