//! Picking a thing rather than the ground under it.
//!
//! `pick` inverts the camera against the ground, so a pixel on a tree's
//! crown or a portal's arch lands on whatever tile lies behind it. Here
//! the cursor's ray is tested against a box round every object near its
//! track instead, front-most wins. Main thread, on mouse events only: the
//! renderer is not asked anything.

use super::{build_anchor, is_building, is_tree, solid_h, walk_h, View};
use crate::world::{BuildKind, Dimension, Tile, World};

/// What a pick can hit: the tile that stands for the object, and the
/// boxes it fills in world tiles, x and z in plan, y up.
struct Hull {
    tile: (i32, i32),
    boxes: Vec<([f32; 3], [f32; 3])>,
}

/// Highest anything is modelled, in tiles: the ray is followed up to here.
const TOP: f32 = 7.5;

/// The tile a mark on `t` draws its outline from: a building is raised
/// from one anchor cell, so its door outlines through that.
pub(super) fn model_tile(world: &World, t: (i32, i32)) -> (i32, i32) {
    if world.dim == Dimension::Surface && is_building(world.get_cached(t.0, t.1)) {
        if let Some(b) = crate::world::build_at(t.0, t.1, world.seed) {
            return build_anchor(&b);
        }
    }
    t
}

/// A plan rectangle from `y0` up to `y1`.
fn cuboid(r: (f32, f32, f32, f32), y0: f32, y1: f32) -> ([f32; 3], [f32; 3]) {
    ([r.0, y0, r.1], [r.2, y1, r.3])
}

/// Roughly what a settlement building fills: its walls and roof, and
/// any tower, spire or sails standing over them. Follows the models in
/// the object pass closely enough to pick by, not to draw by.
fn build_boxes(world: &World, b: &crate::world::Build) -> Vec<([f32; 3], [f32; 3])> {
    let (x0, z0, x1, z1) = (b.x0 as f32, b.y0 as f32, (b.x1 + 1) as f32, (b.y1 + 1) as f32);
    let floor = [(b.x0, b.y0), (b.x1, b.y0), (b.x0, b.y1), (b.x1, b.y1)]
        .iter()
        .map(|&(x, y)| walk_h(world, x, y))
        .fold(f32::MIN, f32::max);
    let lo = floor - 0.3;
    let (cx, cz) = ((x0 + x1) * 0.5, (z0 + z1) * 0.5);
    let short = (x1 - x0).min(z1 - z0);
    let pitched = floor + 1.6 + (0.35 * short).min(1.6);
    let all = (x0, z0, x1, z1);
    let column = |r: f32, top: f32| cuboid((cx - r, cz - r, cx + r, cz + r), lo, top);
    match b.kind {
        BuildKind::Church => {
            let door = (b.door.0 as f32 + 0.5, b.door.1 as f32 + 0.5);
            let cp = super::church_plan(all, floor, b.var, door);
            let mut v = vec![cuboid(cp.nave, lo, cp.nave_ridge), cuboid(cp.tower, lo, cp.spire)];
            v.extend(cp.chancel.map(|r| cuboid(r, lo, cp.nave_ridge - 0.5)));
            v.extend(cp.porch.map(|r| cuboid(r, lo, cp.nave_eave + 0.4)));
            v
        }
        BuildKind::Mill => {
            let r0 = (short * 0.5 - 0.05).max(1.0);
            let top = floor + 4.7;
            // Sails turn in the plane facing the camera, round a hub on
            // the camera side of the cap.
            let (hx, hz, hy) = (cx + 0.5, cz + 0.5, top + 0.45);
            vec![column(r0, top + 1.55), ([hx - 1.95, hy - 2.7, hz - 1.95], [hx + 1.95, hy + 2.7, hz + 1.95])]
        }
        BuildKind::Lighthouse => vec![column((short * 0.5 - 0.2).max(0.7), floor + 6.6)],
        BuildKind::Watchtower => vec![column((short * 0.5 - 0.85).max(0.6), floor + 4.6), cuboid(all, lo, floor + 2.2)],
        BuildKind::TwoStorey | BuildKind::Tavern | BuildKind::Prison => vec![cuboid(all, lo, pitched + 1.0)],
        BuildKind::DirtHut | BuildKind::Shrine => vec![cuboid(all, lo, pitched - 0.4)],
        _ => vec![cuboid(all, lo, pitched)],
    }
}

/// A box from the ground at (x0, z0)-(x1, z1) up to `top` over it.
fn boxed(world: &World, tile: (i32, i32), x0: f32, z0: f32, x1: f32, z1: f32, top: f32) -> Hull {
    let g = walk_h(world, tile.0, tile.1);
    Hull { tile, boxes: vec![([x0, g - 0.2, z0], [x1, g + top, z1])] }
}

/// The object cell (x, y) is part of, if it is one this knows the shape of.
fn hull(world: &World, x: i32, y: i32) -> Option<Hull> {
    let t = world.get_cached(x, y);
    let (fx, fy) = (x as f32, y as f32);
    let surface = world.dim == Dimension::Surface;
    // Somebody walking is wherever the app last put them inside their
    // cell, so the box follows them rather than the cell's middle.
    if let Some(w) = world.person_on(x, y).filter(|_| surface) {
        let (px, pz) = w.pos;
        // Wide enough for a brim, which overhangs the chibi body.
        return Some(boxed(world, (x, y), px - 0.34, pz - 0.34, px + 0.34, pz + 0.34, 1.25));
    }
    if surface && is_building(t) {
        if let Some(b) = crate::world::build_at(x, y, world.seed) {
            // The door is what using a building means.
            return Some(Hull { tile: b.door, boxes: build_boxes(world, &b) });
        }
    }
    match t {
        Tile::DimPortal | Tile::PortalFrame if surface => {
            let (dest, a) = if t == Tile::DimPortal {
                (crate::world::dim_portal_for(x, y, world.seed)?, (x, y))
            } else {
                let (d, dx, dy) = crate::world::portal_frame_at(x, y, world.seed)?;
                (d, (x - dx, y - dy))
            };
            let (ax, ay) = (a.0 as f32, a.1 as f32);
            Some(if dest == Dimension::Pyramid {
                let (hw, d) = (crate::world::PYR_HW as f32, crate::world::PYR_DEPTH as f32);
                boxed(world, a, ax - hw, ay - d, ax + hw + 1.0, ay + 1.0, hw * 0.8)
            } else if world.get_cached(a.0 - 2, a.1) == Tile::PortalFrame {
                boxed(world, a, ax - 2.0, ay - 3.0, ax + 3.0, ay + 1.0, 3.4)
            } else {
                boxed(world, a, ax - 0.5, ay - 0.5, ax + 1.5, ay + 1.0, 2.6)
            })
        }
        Tile::MineEntrance | Tile::MineFrame => {
            let (ax, ay) = (-1..=1)
                .flat_map(|dx| (-1..=0).map(move |dy| (x - dx, y - dy)))
                .find(|&(ax, ay)| world.get_cached(ax, ay) == Tile::MineEntrance)?;
            let (fx, fy) = (ax as f32, ay as f32);
            Some(boxed(world, (ax, ay), fx - 1.0, fy - 1.0, fx + 2.0, fy + 1.0, 2.0))
        }
        _ if is_tree(t) => {
            let tall = if surface && crate::world::cached_biome_at(x, y, world.seed) == crate::world::Biome::Tundra {
                1.4
            } else {
                2.6
            };
            Some(boxed(world, (x, y), fx - 0.1, fy - 0.1, fx + 1.1, fy + 1.1, tall))
        }
        _ => None,
    }
}

/// How far along the ray the cursor's ray first meets `h`, as the height
/// at which it enters: higher is nearer the eye. `at(y)` is the ray's
/// plan position at height `y`, which is affine in `y`.
fn enter(h: &Hull, at: &dyn Fn(f32) -> (f32, f32), y_lo: f32) -> Option<f32> {
    let (a, b) = (at(0.0), at(1.0));
    let (dx, dz) = (b.0 - a.0, b.1 - a.1);
    let mut best = None::<f32>;
    'boxes: for (blo, bhi) in &h.boxes {
        let (mut lo, mut hi) = (blo[1].max(y_lo), bhi[1]);
        for (p0, dp, l, u) in [(a.0, dx, blo[0], bhi[0]), (a.1, dz, blo[2], bhi[2])] {
            if dp.abs() < 1e-6 {
                if p0 < l || p0 > u {
                    continue 'boxes;
                }
                continue;
            }
            let (t0, t1) = ((l - p0) / dp, (u - p0) / dp);
            lo = lo.max(t0.min(t1));
            hi = hi.min(t0.max(t1));
        }
        if lo <= hi && best.is_none_or(|b| hi > b) {
            best = Some(hi);
        }
    }
    best
}

/// The object under output pixel (px, py), through the frame's camera:
/// the front-most of the things `is_obj` accepts whose box the cursor's
/// ray passes through before it reaches the ground. `None` when it meets
/// only ground, which is `pick`'s to answer.
#[allow(clippy::too_many_arguments)]
pub fn pick_object(
    world: &World,
    player: (i32, i32),
    w: i32,
    h: i32,
    slide: (f32, f32),
    px: f32,
    py: f32,
    is_obj: impl Fn(i32, i32) -> bool,
) -> Option<(i32, i32)> {
    let view = View::new(world, player, w, h, slide);
    let cam = view.cam;
    let (sx, sy) = view.to_low(px, py);
    let (a, b, c, d) = (cam.rx.x, cam.rx.z, cam.ry.x, cam.ry.z);
    let det = a * d - b * c;
    // World plan point on the ray at height `y`, as `pick` solves it.
    let at = |y: f32| {
        let u = sx - cam.cx;
        let v = cam.cy - sy - cam.ry.y * (y - cam.origin.y);
        let lx = (u * d - b * v) / det + cam.origin.x;
        let lz = (a * v - u * c) / det + cam.origin.z;
        (player.0 as f32 + lx, player.1 as f32 + lz)
    };
    let ground = super::pick(world, player, w, h, slide, px, py);
    let y_ground = walk_h(world, ground.0, ground.1);
    // Cells under the ray's track from the ground up to `TOP`, and their
    // neighbours for anything that overhangs its own cell.
    let (g0, g1) = (at(y_ground), at(TOP));
    let steps = (((g1.0 - g0.0).abs() + (g1.1 - g0.1).abs()) * 3.0).ceil() as i32 + 1;
    let mut cells: Vec<(i32, i32)> = Vec::with_capacity(steps as usize * 3);
    for i in 0..=steps {
        let f = i as f32 / steps as f32;
        let (x, z) = (g0.0 + (g1.0 - g0.0) * f, g0.1 + (g1.1 - g0.1) * f);
        for (ox, oz) in [(0, 0), (-1, 0), (1, 0), (0, -1), (0, 1)] {
            let cell = (x.floor() as i32 + ox, z.floor() as i32 + oz);
            if !cells.contains(&cell) {
                cells.push(cell);
            }
        }
    }
    let mut best: Option<(f32, (i32, i32))> = None;
    // `is_obj` is an entity scan; ask it once per object.
    let mut asked: Vec<((i32, i32), bool)> = Vec::new();
    let mut obj = |t: (i32, i32)| match asked.iter().find(|a| a.0 == t) {
        Some(a) => a.1,
        None => {
            let v = is_obj(t.0, t.1);
            asked.push((t, v));
            v
        }
    };
    for (x, y) in cells {
        let hl = match hull(world, x, y) {
            Some(hl) => hl,
            None if obj((x, y)) => {
                let t = world.get_cached(x, y);
                let top = (solid_h(t, x, y) - walk_h(world, x, y)).max(1.15);
                boxed(world, (x, y), x as f32 + 0.15, y as f32 + 0.15, x as f32 + 0.85, y as f32 + 0.85, top)
            }
            None => continue,
        };
        let Some(e) = enter(&hl, &at, y_ground - 0.05) else { continue };
        if best.is_some_and(|(be, _)| be >= e) || !obj(hl.tile) {
            continue;
        }
        best = Some((e, hl.tile));
    }
    best.map(|b| b.1)
}

/// Output pixel a world point is drawn at, through the frame's camera.
#[cfg(test)]
pub(crate) fn screen_of(world: &World, player: (i32, i32), w: i32, h: i32, slide: (f32, f32), p: (f32, f32, f32)) -> (f32, f32) {
    let view = View::new(world, player, w, h, slide);
    let (lx, ly, _) = view.cam.project(super::V3::new(p.0 - player.0 as f32, p.1, p.2 - player.1 as f32));
    view.to_out(lx, ly)
}

#[cfg(test)]
mod tests {
    use super::super::{has_model, render, Air, Marks};
    use super::*;

    /// A door hovered outlines the whole building, exactly as hovering
    /// the cell that raises it does, and a pick costs next to nothing.
    #[test]
    fn a_door_outlines_its_whole_building() {
        let world = World::new(0xDEAD_BEEF);
        let b = (-120..120)
            .flat_map(|y| (-120..120).map(move |x| (x, y)))
            .filter(|&(x, y)| world.get_cached(x, y) == Tile::DoorHouse)
            .filter_map(|(x, y)| crate::world::build_at(x, y, world.seed).filter(|b| b.door == (x, y)))
            .find(|b| build_anchor(b) != b.door)
            .expect("a house whose door is not its anchor");
        let at = (b.door.0, b.door.1 + 4);
        let (w, h) = (480, 320);
        let shot = |m: Option<(i32, i32)>| {
            let marks = Marks { hover_obj: m, ..Marks::default() };
            render(&world, at, w, h, (1.0, 1.0, 1.0), 10.0, 40.0, Air::wind(0.3), marks).px
        };
        let (bare, door, anchor) = (shot(None), shot(Some(b.door)), shot(Some(build_anchor(&b))));
        assert!(bare != door, "hovering the door outlined nothing");
        assert!(door == anchor, "the door's outline is not the building's");

        let t = std::time::Instant::now();
        let mut n = 0;
        for py in (0..h).step_by(16) {
            for px in (0..w).step_by(16) {
                let _ = pick_object(&world, at, w, h, (0.0, 0.0), px as f32, py as f32, |x, y| has_model(&world, x, y));
                n += 1;
            }
        }
        let each = t.elapsed().as_secs_f64() * 1e6 / n as f64;
        println!("pick_object: {each:.1} us each over {n}");
        assert!(each < 2000.0, "{each:.0} us a pick");
    }
}
