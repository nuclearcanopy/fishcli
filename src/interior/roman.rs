//! The Roman courtyard house. The court is open ground outside the plan
//! (the world's own path and bath tiles); the plan is the ranges round
//! it. The back range, two tiles deep, holds the rooms: the triclinium
//! in the middle, which the door from the court opens straight into,
//! a kitchen at one end and a bedroom at the other. The side and front
//! ranges are a tile wide, which leaves a passage a cell wide inside
//! their walls: the household's stores, reached from the room at the
//! end of the back range.

use super::*;

pub fn design(d: &mut Draft) {
    let b = d.inp.build;
    let door = d.front();
    // The back range's floor: rows 1..=4 under a range two tiles deep.
    let (ry0, ry1) = (1, 2 * SUB - 2);
    let (x0, x1) = (1, b.w() * SUB - 2);
    // The street gap's tile, which splits the front range in two.
    let gap_tx = b.door.0 - b.x0;
    let fy = (b.h() - 1) * SUB + 1;
    // Triclinium on the door, the side rooms either side of it.
    let (tw0, tw1) = (door.0 - 5, door.0 + 3);
    d.wall_x(tw0, ry0, ry1, ry1, 1);
    d.wall_x(tw1, ry0, ry1, ry1, 1);
    // A doorway from each end room into its passage.
    d.wall_y(ry1 + 1, x0, x0, x0, 1);
    d.wall_y(ry1 + 1, x1, x1, x1, 1);
    let kitchen_west = d.roll() < 0.5;
    let west = (x0, ry0, tw0 - 1, ry1);
    let east = (tw1 + 1, ry0, x1, ry1);
    let (kr, br) = if kitchen_west { (west, east) } else { (east, west) };
    let t = d.room((tw0 + 1, ry0, tw1 - 1, ry1), Purpose::Triclinium, FloorMat::Mosaic);
    let k = d.room(kr, Purpose::Kitchen, FloorMat::Brick);
    let c = d.room(br, Purpose::Cubiculum, FloorMat::Mosaic);
    // The passages, each an L down a side range and along the front.
    let pw = d.room((x0, ry1 + 2, x0, fy - 1), Purpose::Store, FloorMat::Flags);
    let pwf = d.room((x0, fy, gap_tx * SUB - 2, fy), Purpose::Store, FloorMat::Flags);
    let pe = d.room((x1, ry1 + 2, x1, fy - 1), Purpose::Store, FloorMat::Flags);
    let pef = d.room(((gap_tx + 1) * SUB + 1, fy, x1, fy), Purpose::Store, FloorMat::Flags);
    triclinium(d, t);
    kitchen(d, k);
    cubiculum(d, c);
    // The kitchen's side holds food and fuel, the bedroom's the
    // household's goods and its wine.
    let (kp, bp) = if kitchen_west { ((pw, pwf), (pe, pef)) } else { ((pe, pef), (pw, pwf)) };
    store(d, kp, &[Furn::Amphora, Furn::Amphora, Furn::Sacks, Furn::Woodpile, Furn::Amphora, Furn::Basket]);
    store(d, bp, &[Furn::Amphora, Furn::Chest, Furn::Amphora, Furn::Amphora, Furn::Basket]);
    spots(d);
}

/// Three couches round a little table, the U open to the court, the
/// walls painted.
fn triclinium(d: &mut Draft, t: usize) {
    let r = d.rooms[t].rect;
    let mid = (r.0 + r.2) / 2;
    let n = d.put_at(Furn::Couch, t, mid - 1, r.1, Side::S);
    d.put_at(Furn::Couch, t, r.0, r.1, Side::E);
    d.put_at(Furn::Couch, t, r.2 - 1, r.1, Side::W);
    if let Some(m) = d.put_at(Furn::Mensa, t, mid, r.1 + 2, Side::S) {
        d.on(Furn::Candle, m, (mid, r.1 + 2));
    }
    let _ = n;
    d.hang_along(Furn::Fresco, t, 0, 3);
    d.place_any(Furn::Brazier, t, &[Want::Near(r.0 as f32 + 2.5, r.3 as f32 + 0.5, Side::S), Want::Near(r.2 as f32 - 1.5, r.3 as f32 + 0.5, Side::S)]);
    d.place(Furn::Plant, t, Want::Near(r.2 as f32 + 0.5, r.3 as f32 + 0.5, Side::S));
}

/// The cooking bench under the household shrine, a quern, the stores in
/// use, pots on the wall.
fn kitchen(d: &mut Draft, k: usize) {
    let r = d.rooms[k].rect;
    if let Some(f) = d.place_any(Furn::Focus, k, &[Want::Wall(Side::N)]) {
        let it = d.items[f];
        let l = d.item(Furn::Lararium, it.x, it.y, Side::S);
        if !d.put(l, Some(k)) {
            d.place(Furn::Lararium, k, Want::FarWall);
        }
    }
    d.place_any(Furn::Shelf, k, &[Want::Wall(Side::N), Want::FarWall]);
    d.place(Furn::Herbs, k, Want::FarWall);
    d.place_any(Furn::Counter, k, &[Want::Wall(Side::W), Want::Wall(Side::E), Want::AnyWall]);
    d.place(Furn::Quern, k, Want::Near((r.0 + r.2) as f32 * 0.5 + 0.5, r.3 as f32 - 0.5, Side::N));
    for _ in 0..2 {
        d.place(Furn::Amphora, k, Want::AnyWall);
    }
    d.place(Furn::Basket, k, Want::AnyWall);
    d.place(Furn::Stool, k, Want::Middle);
}

/// A couch made up as a bed, the strongbox, a washstand, a lamp, and a
/// painted wall; a second bed for a big household.
fn cubiculum(d: &mut Draft, c: usize) {
    let hh = d.inp.household;
    d.place_any(Furn::Couch, c, &[Want::Wall(Side::N), Want::FarWall]);
    if hh >= 3 {
        d.place_any(Furn::Cot, c, &[Want::Wall(Side::N), Want::AnyWall]);
    }
    d.place(Furn::Chest, c, Want::AnyWall);
    d.place(Furn::Washstand, c, Want::AnyWall);
    d.place(Furn::Brazier, c, Want::Middle);
    d.place(Furn::Stool, c, Want::AnyWall);
    d.hang_along(Furn::Fresco, c, 1, 2);
}

/// Fill a passage from its dead end back toward the house, leaving the
/// first few cells free to walk in.
fn store(d: &mut Draft, (side, front): (usize, usize), what: &[Furn]) {
    let f = d.rooms[front].rect;
    let s = d.rooms[side].rect;
    // The dead end of the front run, which is the far end from the side
    // passage it turns out of.
    let west = f.0 == s.0;
    let mut cells: Vec<((i32, i32), Side)> = Vec::new();
    let run: Vec<i32> = if west { (f.0 + 1..=f.2).rev().collect() } else { (f.0..f.2).collect() };
    for x in run {
        cells.push(((x, f.1), Side::N));
    }
    for y in (s.1 + 2..=s.3).rev() {
        cells.push(((s.0, y), if west { Side::E } else { Side::W }));
    }
    let keep = cells.len() * 3 / 4;
    let mut n = 0;
    let mut i = 0;
    while i < keep {
        let (c, face) = cells[i];
        let kind = what[n % what.len()];
        n += 1;
        let room = if c.1 == f.1 { front } else { side };
        // Two-cell pieces lie along the passage.
        let (a, _) = kind.size();
        let (x, y) = if a > 1 && c.1 == f.1 && west {
            (c.0 - 1, c.1)
        } else if a > 1 && c.1 != f.1 {
            (c.0, c.1 - 1)
        } else {
            c
        };
        let it = d.item(kind, x, y, face);
        let it = if a > 1 && c.1 == f.1 { Item { w: a, h: 1, ..it } } else if a > 1 { Item { w: 1, h: a, ..it } } else { it };
        if d.put(it, Some(room)) {
            i += a as usize;
        } else if d.put_at(Furn::Amphora, room, c.0, c.1, face).is_some() {
            i += 1;
        } else {
            i += 1;
        }
    }
    d.place(Furn::Lantern, side, Want::AnyWall);
}

/// The household: at table on the couches, asleep in the bedroom, at
/// the cooking bench and the quern.
fn spots(d: &mut Draft) {
    super::civic::staff_spots(d);
    let items = d.items.clone();
    let s = 1.0 / SUB as f32;
    for it in items {
        if it.kind != Furn::Couch {
            continue;
        }
        let (cx, cy) = it.centre();
        let (fx, fy) = it.face.dir();
        let room = d.room_at((it.x, it.y)).map(|r| d.rooms[r].purpose);
        if room == Some(Purpose::Cubiculum) {
            // Lying along the couch, head to the bolster at its left end,
            // two abreast across its depth.
            let along = (-fy, fx);
            for k in [-0.45f32, 0.45] {
                d.spot(Act::Sleep, (cx - along.0 * 0.36 + fx * k * s, cy - along.1 * 0.36 + fy * k * s), along);
            }
        } else {
            d.spot(Act::Sit, (cx - fx * 0.1 * s, cy - fy * 0.1 * s), (fx, fy));
        }
    }
}
