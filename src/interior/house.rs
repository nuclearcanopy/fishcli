//! Designers for the houses people live in: a cottage, an L-shaped
//! house, a two-storey house, a mud hut and a fisher's hut on posts.
//!
//! A cottage is laid out the way a two-room cottage was: the door opens
//! into the hall, where the household cooks, eats and sits round the
//! fire under the chimney; a partition on the side away from the fire
//! closes off the bedroom; a deep cottage has a pantry behind the hall.

use super::*;

/// The chimney breast: a 2 x 2 block of cells round the exterior stack,
/// its top-left cell, if the house has a chimney. Kept inside the
/// walls; `Draft::hearth` finds the fireplace a wall under its line.
fn breast(d: &Draft) -> Option<(i32, i32)> {
    let (x, z) = d.inp.chimney?;
    let (x0, y0, x1, y1) = d.inner();
    let c = ((x * SUB as f32 - 1.0).round() as i32, (z * SUB as f32 - 1.0).round() as i32);
    Some((c.0.clamp(x0, x1 - 1), c.1.clamp(y0, y1 - 1)))
}

/// Floor of the room people cook in: flags in a stone house, boards in
/// one on posts.
fn hall_floor(d: &mut Draft) -> FloorMat {
    if d.inp.stilt {
        FloorMat::Boards
    } else if d.roll() < 0.7 {
        FloorMat::Flags
    } else {
        FloorMat::Brick
    }
}

pub fn cottage(d: &mut Draft) {
    let (x0, y0, x1, y1) = d.inner();
    let (iw, ih) = (x1 - x0 + 1, y1 - y0 + 1);
    let door = d.front();
    let hearth = breast(d);
    let hf = hall_floor(d);
    let w = wealth(d);
    // Four ways to divide a cottage: a bedroom beside the hall (the
    // usual), a bedroom across the back, one open hall with the bed in a
    // corner, or a store room beside the hall and the bed by the fire.
    let v = (d.roll() * 4.0) as u32;
    if v == 1 && ih >= 13 && iw >= 7 {
        let py = y0 + ((ih * 2) / 5).clamp(5, 7);
        let gx = if door.0 - x0 < x1 - door.0 { x1 - 2 } else { x0 + 1 };
        if (door.1 - py).abs() >= 3 {
            d.wall_y(py, x0, x1, gx, 2);
            let h = d.room((x0, py + 1, x1, y1), Purpose::Kitchen, hf);
            let b = d.room((x0, y0, x1, py - 1), Purpose::Bedroom, FloorMat::Boards);
            let in_bed = hearth.filter(|c| d.room_at(*c) == Some(b));
            if let Some(c) = in_bed {
                d.hearth(b, c);
            }
            furnish_hall(d, h, hearth.filter(|_| in_bed.is_none()), false, w);
            furnish_bedroom(d, b, w);
            dress(d, h, w);
            dress(d, b, w);
            spots(d);
            return;
        }
    }
    if v == 2 {
        let h = d.room((x0, y0, x1, y1), Purpose::Hall, hf);
        furnish_hall(d, h, hearth, true, w);
        // One big room: a rug and a bench in the open middle of it.
        d.place(Furn::Rug, h, Want::Middle);
        d.place(Furn::Bench, h, Want::Middle);
        dress(d, h, w);
        spots(d);
        return;
    }
    let store = v == 3;
    // The bedroom goes on the side away from the fire, so the hall keeps
    // the hearth and the bedroom keeps its quiet.
    let mut hall = (x0, y0, x1, y1);
    let mut bed = None;
    if iw >= 12 && ih >= 9 {
        let mid = (x0 + x1) / 2;
        let east = match hearth {
            Some(b) => b.0 + 1 <= mid,
            None => d.roll() < 0.5,
        };
        let most = ((iw * 2) / 5).clamp(5, 7);
        for bw in (5..=most).rev() {
            let px = if east { x1 - bw } else { x0 + bw };
            let door_ok = (door.0 - px).abs() >= 3;
            let fire_ok = hearth.is_none_or(|b| px < b.0 - 1 || px > b.0 + 2);
            if !(door_ok && fire_ok) {
                continue;
            }
            // Through near the front, so the bed is at the quiet back.
            d.wall_x(px, y0, y1, y1 - 3, 2);
            if east {
                hall = (x0, y0, px - 1, y1);
                bed = Some((px + 1, y0, x1, y1));
            } else {
                hall = (px + 1, y0, x1, y1);
                bed = Some((x0, y0, px - 1, y1));
            }
            break;
        }
    }
    // A deep house keeps a pantry behind the hall.
    let mut pantry = None;
    if hall.3 - hall.1 + 1 >= 15 && hearth.is_none_or(|b| b.1 >= hall.1 + 6) && hall.2 - hall.0 + 1 >= 7 {
        let py = hall.1 + 4;
        let gx = if d.roll() < 0.5 { hall.0 + 1 } else { hall.2 - 2 };
        d.wall_y(py, hall.0, hall.2, gx, 2);
        pantry = Some((hall.0, hall.1, hall.2, py - 1));
        hall.1 = py + 1;
    }
    if store && bed.is_some() {
        // The side room kept for stores and the man's work, the bed in
        // the hall by the fire.
        let h = d.room(hall, Purpose::Hall, hf);
        let s = bed.map(|r| d.room(r, Purpose::Pantry, hf)).unwrap_or(h);
        let p = pantry.map(|r| d.room(r, Purpose::Pantry, hf));
        furnish_hall(d, h, hearth, true, w);
        furnish_store(d, s);
        if let Some(p) = p {
            furnish_pantry(d, p);
        }
        dress(d, h, w);
        spots(d);
        return;
    }
    let h = d.room(hall, if bed.is_some() { Purpose::Kitchen } else { Purpose::Hall }, hf);
    let b = bed.map(|r| d.room(r, Purpose::Bedroom, FloorMat::Boards));
    let p = pantry.map(|r| d.room(r, Purpose::Pantry, hf));
    furnish_hall(d, h, hearth, b.is_none(), w);
    if let Some(b) = b {
        furnish_bedroom(d, b, w);
    }
    if let Some(p) = p {
        furnish_pantry(d, p);
    }
    dress(d, h, w);
    if let Some(b) = b {
        dress(d, b, w);
    }
    spots(d);
}

/// An L: the foot across the front is the hall, the arm beside the
/// notch is the bedroom, and the partition between them carries on the
/// line of the notch's own wall.
pub fn lhouse(d: &mut Draft) {
    let b = d.inp.build;
    let Some((nx0, _, nx1, ny1)) = crate::world::l_notch(&b) else {
        return cottage(d);
    };
    let (x0, y0, x1, y1) = d.inner();
    let line = (ny1 + 1) * SUB;
    // The arm's floor columns beside the notch.
    let (ax0, ax1) = if nx0 == 0 { ((nx1 + 1) * SUB + 1, x1) } else { (x0, nx0 * SUB - 2) };
    let hearth = breast(d);
    let hf = hall_floor(d);
    let w = wealth(d);
    // The arm is a bedroom (the usual), a parlour with the bed in the
    // hall, a bedroom with a pantry cut off its front, or left open as
    // one L-shaped room.
    let v = (d.roll() * 4.0) as u32;
    let mut hall = (x0, line + 1, x1, y1);
    let mut bed = None;
    let mut pantry = None;
    if v != 3 && line - y0 >= 4 && ax1 - ax0 + 1 >= 5 {
        let gx = if nx0 == 0 { ax0 + 1 } else { ax1 - 2 };
        d.wall_y(line, ax0, ax1, gx, 2);
        let mut arm = (ax0, y0, ax1, line - 1);
        if v == 2 && line - y0 >= 10 && hearth.is_none_or(|c| c.1 < line - 5) {
            let py = line - 4;
            let px = if nx0 == 0 { ax1 - 2 } else { ax0 + 1 };
            d.wall_y(py, ax0, ax1, px, 2);
            pantry = Some((ax0, py + 1, ax1, line - 1));
            arm.3 = py - 1;
        }
        bed = Some(arm);
    } else {
        hall = (x0, y0, x1, y1);
    }
    let parlour = v == 1;
    let h = d.room(hall, if bed.is_some() && !parlour { Purpose::Kitchen } else { Purpose::Hall }, hf);
    let br = bed.map(|r| d.room(r, if parlour { Purpose::Parlour } else { Purpose::Bedroom }, FloorMat::Boards));
    let pr = pantry.map(|r| d.room(r, Purpose::Pantry, hf));
    // The stack can stand over either part of the arm; a bedroom with
    // the chimney in it gets the fireplace and the hall an iron range.
    let in_hall = hearth.filter(|c| br.is_none_or(|b| d.room_at(*c) != Some(b)) && pr.is_none_or(|p| d.room_at(*c) != Some(p)));
    furnish_hall(d, h, in_hall, br.is_none() || parlour, w);
    if let Some(br) = br {
        if let Some(c) = hearth.filter(|c| d.room_at(*c) == Some(br)) {
            d.hearth(br, c);
        }
        if parlour {
            furnish_parlour(d, br, w);
        } else {
            furnish_bedroom(d, br, w);
        }
        dress(d, br, w);
    }
    if let Some(p) = pr {
        furnish_pantry(d, p);
    }
    if br.is_none() {
        // One open L: a rug and a bench out in the floor of it.
        d.place(Furn::Rug, h, Want::Middle);
        d.place(Furn::Bench, h, Want::Middle);
    }
    dress(d, h, w);
    spots(d);
}

/// The ground floor of a two-storey house: kitchen and parlour, and the
/// stair up to the bedrooms, which are cut away with the upper floor.
pub fn two_storey(d: &mut Draft) {
    let (x0, y0, x1, y1) = d.inner();
    let iw = x1 - x0 + 1;
    let door = d.front();
    let hearth = breast(d);
    let hf = hall_floor(d);
    let w = wealth(d);
    // The side room is a parlour (the usual), a parlour across the
    // front with the kitchen behind, a ground-floor bedroom for the old
    // folk, or in a well-off house a study.
    let v = (d.roll() * 4.0) as u32;
    let ih = y1 - y0 + 1;
    if v == 1 && ih >= 13 && iw >= 8 {
        let py = y1 - ((ih * 2) / 5).clamp(5, 7);
        let gx = (door.0 + 2).clamp(x0 + 1, x1 - 2);
        let gx = if hearth.is_some_and(|c| (c.0 - gx).abs() <= 2 && c.1 < py) { (door.0 - 3).clamp(x0 + 1, x1 - 2) } else { gx };
        {
            d.wall_y(py, x0, x1, gx, 2);
            let k = d.room((x0, y0, x1, py - 1), Purpose::Kitchen, hf);
            let p = d.room((x0, py + 1, x1, y1), Purpose::Parlour, FloorMat::Boards);
            let in_p = hearth.filter(|c| d.room_at(*c) == Some(p));
            if let Some(c) = in_p {
                d.hearth(p, c);
            }
            for r in [p, k] {
                if d.place(Furn::Stairs, r, Want::Wall(Side::W)).is_some() {
                    break;
                }
            }
            furnish_hall(d, k, hearth.filter(|_| in_p.is_none()), false, w);
            furnish_parlour(d, p, w);
            dress(d, k, w);
            dress(d, p, w);
            spots(d);
            return;
        }
    }
    let study = v == 3 && w > 0.5;
    let side = if v == 2 { Purpose::Bedroom } else { Purpose::Parlour };
    let mut kitchen = (x0, y0, x1, y1);
    let mut parlour = None;
    if iw >= 10 {
        let mid = (x0 + x1) / 2;
        let east = hearth.is_none_or(|b| b.0 + 1 <= mid);
        for pw in (4..=((iw * 2) / 5).max(4)).rev() {
            let px = if east { x1 - pw } else { x0 + pw };
            if (door.0 - px).abs() < 2 || hearth.is_some_and(|b| px >= b.0 - 1 && px <= b.0 + 2) {
                continue;
            }
            d.wall_x(px, y0, y1, y1 - 3, 2);
            if east {
                kitchen = (x0, y0, px - 1, y1);
                parlour = Some((px + 1, y0, x1, y1));
            } else {
                kitchen = (px + 1, y0, x1, y1);
                parlour = Some((x0, y0, px - 1, y1));
            }
            break;
        }
    }
    // A deep house has an entrance hall across the front, with the
    // stair in it, and the kitchen behind.
    let mut hall = None;
    if kitchen.3 - kitchen.1 + 1 >= 16 && kitchen.2 - kitchen.0 + 1 >= 6 {
        let py = kitchen.3 - 8;
        let gx = (door.0 - 1).clamp(kitchen.0 + 1, kitchen.2 - 2);
        d.wall_y(py, kitchen.0, kitchen.2, gx, 2);
        hall = Some((kitchen.0, py + 1, kitchen.2, kitchen.3));
        kitchen.3 = py - 1;
    }
    let k = d.room(kitchen, Purpose::Kitchen, hf);
    let p = parlour.map(|r| d.room(r, side, FloorMat::Boards));
    let e = hall.map(|r| d.room(r, Purpose::Hall, FloorMat::Boards));
    // The stair goes up a far wall of whichever room has one free,
    // climbing away from the camera so its treads show.
    'stair: for r in e.into_iter().chain(p).chain([k]) {
        for w in [Want::Wall(Side::W), Want::Wall(Side::N)] {
            if d.place(Furn::Stairs, r, w).is_some() {
                break 'stair;
            }
        }
    }
    furnish_hall(d, k, hearth, false, w);
    if let Some(p) = p {
        if side == Purpose::Bedroom {
            furnish_bedroom(d, p, w);
        } else if study {
            furnish_study(d, p);
        } else {
            furnish_parlour(d, p, w);
        }
        dress(d, p, w);
    }
    if let Some(e) = e {
        furnish_entry(d, e);
        dress(d, e, w);
    }
    dress(d, k, w);
    spots(d);
}

/// A mud hut: one room on beaten earth round a fire on the floor.
pub fn hut(d: &mut Draft) {
    let r = d.inner();
    let h = d.room(r, Purpose::Hall, FloorMat::Earth);
    let (mx, my) = ((r.0 + r.2) as f32 * 0.5 - 0.5, (r.1 + r.3) as f32 * 0.5 - 1.0);
    d.place_any(Furn::FirePit, h, &[Want::Near(mx, my, Side::S), Want::Middle]);
    let n = d.inp.household.clamp(1, 3);
    for _ in 0..n {
        d.place_any(Furn::Pallet, h, &[Want::FarWall, Want::AnyWall]);
    }
    for _ in 0..n.min(2) {
        d.place(Furn::Stool, h, Want::Near(mx, my + 2.0, Side::N));
    }
    for k in [Furn::Basket, Furn::Sacks, Furn::Chest, Furn::Barrel] {
        d.place(k, h, Want::AnyWall);
    }
    d.place(Furn::Herbs, h, Want::FarWall);
    spots(d);
}

/// A fisher's hut on its posts: a bunk, a stove, and the gear.
pub fn fisher(d: &mut Draft) {
    let r = d.inner();
    let h = d.room(r, Purpose::Hall, FloorMat::Boards);
    d.place_any(Furn::Cot, h, &[Want::Wall(Side::N), Want::FarWall]);
    d.place_any(Furn::Stove, h, &[Want::FarWall, Want::AnyWall]);
    d.place_any(Furn::Nets, h, &[Want::Wall(Side::W), Want::FarWall]);
    d.place(Furn::Barrel, h, Want::AnyWall);
    d.place(Furn::Stool, h, Want::Middle);
    d.place(Furn::Chest, h, Want::AnyWall);
    d.place(Furn::Lantern, h, Want::WallNear(d.front().0 as f32, d.front().1 as f32));
    spots(d);
}

impl Draft<'_> {
    /// The fireplace for a stack over cell `c` of `room`: backed onto
    /// the room's north wall under the stack's line, or its west wall,
    /// with the flue drawn over in the roof space as builders did; only
    /// failing both, freestanding under the stack itself.
    pub fn hearth(&mut self, room: usize, c: (i32, i32)) -> Option<usize> {
        let r = self.rooms[room].rect;
        // Nearest the stack's line first, a window either side pushing it
        // along the wall.
        let along = [0, -1, 1, -2, 2, -3, 3];
        let tries = along
            .iter()
            .map(|k| (c.0 + k, r.1, Side::S))
            .chain(along.iter().map(|k| (r.0, c.1.clamp(r.1, r.3 - 1) + k, Side::E)))
            .chain([(c.0, c.1, Side::S)]);
        tries.into_iter().find_map(|(x, y, f)| self.place(Furn::Hearth, room, Want::At(x, y, f)))
    }

    /// The room a cell's floor belongs to.
    pub fn room_at(&self, c: (i32, i32)) -> Option<usize> {
        match self.at(c) {
            Cell::Floor(r) => Some(r as usize),
            _ => None,
        }
    }

    /// Plants on the inside sill of each window of a room.
    fn sills(&mut self, room: usize) {
        // A pot or two on the sills, not one in every window.
        let mut n = 0;
        for w in self.windows_of(room) {
            // The south and east walls are cut away: nothing to stand on.
            if !matches!(w.side, Side::N | Side::W) || n >= 2 || self.roll() < 0.6 {
                continue;
            }
            n += 1;
            let (dx, dy) = w.side.back().step();
            let c = (w.cell.0 + dx, w.cell.1 + dy);
            let mut it = self.item(Furn::Plant, c.0, c.1, w.side.back());
            it.solid = false;
            // On the sill: drawn pushed back into the window reveal.
            it.lift = -1.0;
            self.items.push(it);
        }
    }
}

/// The room with the fire: hearth, table and chairs, dresser, the
/// kitchen work, and a bed in the corner if there is no bedroom.
fn furnish_hall(d: &mut Draft, h: usize, hearth: Option<(i32, i32)>, with_bed: bool, w: f32) {
    let r = d.rooms[h].rect;
    let door = d.front();
    // The fire first: everything else is arranged round it.
    let fire = match hearth.and_then(|c| d.hearth(h, c)) {
        Some(i) => Some(i),
        None => d.place_any(Furn::Stove, h, &[Want::Wall(Side::N), Want::FarWall, Want::AnyWall]),
    };
    // Where the cook stands, in cells.
    let fp = fire
        .map(|i| {
            let it = d.items[i];
            let (sx, sy) = it.face.step();
            (it.x as f32 + it.w as f32 * 0.5 + sx as f32 * 1.5, it.y as f32 + it.h as f32 * 0.5 + sy as f32 * 1.5)
        })
        .unwrap_or(((r.0 + r.2) as f32 * 0.5, (r.1 + r.3) as f32 * 0.5));
    // A rag rug on the hearthstone.
    if let Some(i) = fire {
        let it = d.items[i];
        if it.kind == Furn::Hearth {
            d.place_any(Furn::Rug, h, &[Want::At(it.x, it.y + 2, Side::S), Want::At(it.x - 1, it.y + 2, Side::S)]);
        }
    }
    // The table a couple of paces off the fire, toward the light.
    let table = d.place_any(
        Furn::Table,
        h,
        &[Want::Near(fp.0 + 0.5, fp.1 + 2.5, Side::S), Want::Near(fp.0 + 3.0, fp.1 + 1.0, Side::S), Want::Middle],
    );
    let hh = d.inp.household.clamp(1, 4) as usize;
    if let Some(t) = table {
        let it = d.items[t];
        // North side first: a sitter there faces the camera.
        let seats = [
            (it.x + 1, it.y - 1, Side::S),
            (it.x + 1, it.y + 2, Side::N),
            (it.x - 1, it.y, Side::E),
            (it.x + 3, it.y + 1, Side::W),
            (it.x, it.y - 1, Side::S),
            (it.x + 2, it.y + 2, Side::N),
        ];
        let want = (hh + 1).clamp(2, 4);
        let mut n = 0;
        if hh >= 3 && d.roll() < 0.5 {
            let b = d_item(d, Furn::Bench, it.x, it.y - 1, Side::S);
            if d.put(b, Some(h)) {
                n += 2;
            }
        }
        for (x, y, f) in seats {
            if n >= want {
                break;
            }
            let k = if d.roll() < 0.2 { Furn::Stool } else { Furn::Chair };
            let c = d_item(d, k, x, y, f);
            if d.put(c, Some(h)) {
                n += 1;
            }
        }
        d.on(Furn::Candle, t, (it.x + 1, it.y));
    }
    // Kitchen work along the wall nearest the fire, a shelf of crocks
    // over it.
    if let Some(c) = d.place(Furn::Counter, h, Want::WallNear(fp.0, fp.1)) {
        let it = d.items[c];
        let mut s = d_item(d, Furn::Shelf, it.x, it.y, it.face);
        if matches!(it.face, Side::E | Side::W) {
            s.w = 1;
            s.h = 2;
        } else {
            s.w = 2;
            s.h = 1;
        }
        d.put(s, Some(h));
    }
    // The dresser with the good plates is for a house that has some; a
    // poor one keeps its crocks on a shelf.
    if w > 0.3 {
        d.place(Furn::Dresser, h, Want::FarWall);
    } else {
        d.place(Furn::Shelf, h, Want::FarWall);
    }
    if with_bed {
        // In the corner furthest from the fire.
        let far = (if fp.0 < (r.0 + r.2) as f32 * 0.5 { r.2 as f32 } else { r.0 as f32 }, r.1 as f32);
        let k = if w < 0.2 { Furn::Pallet } else { Furn::Bed };
        d.place_any(k, h, &[Want::WallNear(far.0, far.1), Want::AnyWall]);
        d.place(Furn::Chest, h, Want::WallNear(far.0, far.1 + 4.0));
    }
    d.place(Furn::Barrel, h, Want::WallNear(fp.0 - 3.0, fp.1));
    d.place(Furn::Basket, h, Want::Near(fp.0 + 1.5, fp.1 - 0.5, Side::S));
    // Spinning by the best light.
    if d.roll() < 0.7 {
        let wins = d.windows_of(h);
        let at = wins.first().map(|w| (w.cell.0 as f32, w.cell.1 as f32 + 2.0)).unwrap_or(((r.0 + r.2) as f32 * 0.5, r.3 as f32 - 1.0));
        let k = if d.inp.household >= 3 && d.roll() < 0.4 { Furn::Loom } else { Furn::SpinningWheel };
        if k == Furn::Loom {
            d.place(k, h, Want::FarWall);
        } else {
            d.place(k, h, Want::Near(at.0, at.1, Side::S));
        }
    }
    d.place(Furn::Washtub, h, Want::AnyWall);
    if !with_bed {
        d.place(Furn::Chest, h, Want::AnyWall);
    }
    d.place(Furn::Broom, h, Want::WallNear(door.0 as f32 + 2.0, door.1 as f32));
    d.place(Furn::Lantern, h, Want::WallNear(door.0 as f32 - 2.0, door.1 as f32));
    d.place(Furn::Herbs, h, Want::Wall(Side::N));
    if w > 0.35 {
        d.place(Furn::Hanging, h, Want::FarWall);
    }
    d.sills(h);
}

/// Bed against the back wall, chest at its foot, a stand with a candle
/// at its head, a cupboard and a washstand.
fn furnish_bedroom(d: &mut Draft, b: usize, w: f32) {
    let hh = d.inp.household.max(1);
    let bed = d.place_any(Furn::Bed, b, &[Want::Wall(Side::N), Want::Wall(Side::W), Want::Wall(Side::E), Want::AnyWall]);
    if let Some(i) = bed {
        let it = d.items[i];
        let (head, foot, side): ((i32, i32), (i32, i32), [(i32, i32); 2]) = match it.face {
            Side::S => ((it.x, it.y), (it.x, it.y + it.h), [(it.x - 1, it.y), (it.x + it.w, it.y)]),
            Side::E => ((it.x, it.y), (it.x + it.w, it.y), [(it.x, it.y - 1), (it.x, it.y + it.h)]),
            Side::W => ((it.x + it.w - 1, it.y), (it.x - 2, it.y), [(it.x + it.w - 1, it.y - 1), (it.x + it.w - 1, it.y + it.h)]),
            Side::N => ((it.x, it.y + it.h - 1), (it.x, it.y - 1), [(it.x - 1, it.y + it.h - 1), (it.x + it.w, it.y + it.h - 1)]),
        };
        let _ = head;
        for (x, y) in side {
            let s = d_item(d, Furn::Nightstand, x, y, it.face);
            if d.put(s, Some(b)) {
                let n = d.items.len() - 1;
                d.on(Furn::Candle, n, (x, y));
                break;
            }
        }
        let ch = d_item(d, Furn::Chest, foot.0, foot.1, it.face);
        if !d.put(ch, Some(b)) {
            d.place(Furn::Chest, b, Want::AnyWall);
        }
        // A rug to step out of bed on to.
        let (rx, ry) = match it.face {
            Side::S | Side::N => (it.x + it.w, it.y + 1),
            _ => (it.x, it.y + it.h),
        };
        d.place_any(Furn::Rug, b, &[Want::At(rx, ry, Side::S), Want::Near(rx as f32, ry as f32, Side::S)]);
    }
    if w > 0.35 {
        d.place(Furn::Cupboard, b, Want::FarWall);
    }
    for _ in 2..hh.min(4) {
        let k = if w < 0.3 { Furn::Pallet } else { Furn::Cot };
        d.place_any(k, b, &[Want::AnyWall]);
    }
    d.place(Furn::Washstand, b, Want::AnyWall);
    if w > 0.45 {
        d.place(Furn::Hanging, b, Want::FarWall);
    }
    d.sills(b);
}

/// A sitting room: a settle by the window, a table, the good cupboard.
fn furnish_parlour(d: &mut Draft, p: usize, w: f32) {
    d.place(Furn::Cupboard, p, Want::FarWall);
    if w > 0.5 {
        d.place(Furn::Settle, p, Want::Wall(Side::N));
    }
    d.place(Furn::Bench, p, Want::AnyWall);
    if let Some(t) = d.place(Furn::Table, p, Want::Middle) {
        let it = d.items[t];
        for (x, y, f) in [(it.x + 1, it.y - 1, Side::S), (it.x + 1, it.y + 2, Side::N)] {
            let c = d_item(d, Furn::Chair, x, y, f);
            d.put(c, Some(p));
        }
        d.on(Furn::Candle, t, (it.x + 1, it.y));
    }
    d.place(Furn::Rug, p, Want::Middle);
    d.place(Furn::Chest, p, Want::AnyWall);
    d.place(Furn::Hanging, p, Want::FarWall);
    d.place(Furn::Plant, p, Want::AnyWall);
    d.sills(p);
}

/// An entrance hall: somewhere to sit and take boots off, pegs for
/// coats, and a light by the door.
fn furnish_entry(d: &mut Draft, e: usize) {
    let door = d.front();
    d.place(Furn::Rug, e, Want::Near(door.0 as f32 + 0.5, door.1 as f32 - 2.0, Side::S));
    d.place_any(Furn::Bench, e, &[Want::Wall(Side::N), Want::FarWall]);
    d.place_any(Furn::Hanging, e, &[Want::Wall(Side::N), Want::FarWall]);
    d.place(Furn::Chest, e, Want::FarWall);
    d.place(Furn::Lantern, e, Want::WallNear(door.0 as f32, door.1 as f32));
    d.place(Furn::Plant, e, Want::AnyWall);
    d.place(Furn::Broom, e, Want::AnyWall);
    d.sills(e);
}

// ---- house polish ----

/// How well off the household is, 0 poor to 1 comfortable: the size of
/// the place, the kind of house, and luck.
fn wealth(d: &mut Draft) -> f32 {
    let town = (d.inp.town as f32 / 24.0).min(1.0);
    let kind = match d.inp.build.kind {
        BuildKind::TwoStorey => 0.25,
        BuildKind::LHouse => 0.12,
        _ => 0.0,
    };
    (town * 0.45 + kind + d.roll() * 0.4).min(1.0)
}

/// A side room kept for stores and work: tools at a bench, firewood,
/// a barrel and sacks.
fn furnish_store(d: &mut Draft, s: usize) {
    d.place_any(Furn::Workbench, s, &[Want::Wall(Side::N), Want::FarWall]);
    for k in [Furn::Woodpile, Furn::Barrel, Furn::Sacks, Furn::Shelf, Furn::Basket, Furn::Pegs, Furn::Rope] {
        d.place(k, s, Want::AnyWall);
    }
    d.place(Furn::Lantern, s, Want::FarWall);
}

/// A well-off house's study: books, a desk with the accounts on it, a
/// clock and a good chair.
fn furnish_study(d: &mut Draft, p: usize) {
    d.place_any(Furn::Bookshelf, p, &[Want::Wall(Side::N), Want::FarWall]);
    d.place(Furn::Bookshelf, p, Want::FarWall);
    if let Some(t) = d.place(Furn::TallyDesk, p, Want::AnyWall) {
        let it = d.items[t];
        let (x, y) = match it.face {
            Side::S => (it.x + it.w / 2, it.y + it.h),
            Side::N => (it.x + it.w / 2, it.y - 1),
            Side::E => (it.x + it.w, it.y + it.h / 2),
            Side::W => (it.x - 1, it.y + it.h / 2),
        };
        let c = d_item(d, Furn::Chair, x, y, it.face.back());
        d.put(c, Some(p));
        d.on(Furn::Logbook, t, (it.x, it.y));
        d.on(Furn::Candle, t, (it.x + it.w - 1, it.y + it.h - 1));
    }
    d.place(Furn::Clock, p, Want::FarWall);
    d.place(Furn::Rug, p, Want::Middle);
    d.place(Furn::Chest, p, Want::AnyWall);
    d.place(Furn::Picture, p, Want::FarWall);
    d.place(Furn::Plant, p, Want::AnyWall);
    d.sills(p);
}

/// The things a lived-in room collects, more of them the better off
/// the house: pegs and boots by the door, firewood by the fire,
/// something left on the table, pictures, a cradle and toys for a
/// young family, books and a clock in a comfortable one.
fn dress(d: &mut Draft, r: usize, w: f32) {
    let purpose = d.rooms[r].purpose;
    let door = d.front();
    let by_door = d.room_at((door.0, door.1 - 1)) == Some(r);
    let hh = d.inp.household;
    let young = hh >= 3 && ((d.inp.build.door.0 ^ (d.inp.build.door.1 * 7)) & 1) == 0;
    let mine = |d: &Draft, i: &Item| d.room_at((i.x, i.y)) == Some(r);
    if by_door {
        d.place(Furn::Pegs, r, Want::WallNear(door.0 as f32 - 2.0, door.1 as f32 - 2.0));
        if d.roll() < 0.7 {
            d.place(Furn::Boots, r, Want::Near(door.0 as f32 + 2.0, door.1 as f32 - 1.5, Side::S));
        }
    }
    let fire = d.items.iter().position(|i| matches!(i.kind, Furn::Hearth | Furn::Stove) && mine(d, i));
    if let Some(f) = fire {
        let it = d.items[f];
        if it.kind == Furn::Hearth || d.roll() < 0.5 {
            d.place_any(Furn::Woodpile, r, &[Want::WallNear(it.x as f32 - 2.0, it.y as f32), Want::WallNear(it.x as f32 + it.w as f32 + 2.0, it.y as f32)]);
        }
        // A settle drawn up to a good fire, its back to the door.
        if it.kind == Furn::Hearth && w > 0.45 && d.roll() < 0.6 {
            let (sx, sy) = it.face.step();
            let at = (it.x as f32 + it.w as f32 * 0.5 + sx as f32 * 4.0, it.y as f32 + it.h as f32 * 0.5 + sy as f32 * 4.0);
            d.place(Furn::Settle, r, Want::Near(at.0, at.1, it.face.back()));
        }
    }
    // Something left out on each table.
    let tables: Vec<usize> = (0..d.items.len()).filter(|&i| d.items[i].kind == Furn::Table && mine(d, &d.items[i])).collect();
    for t in tables {
        let it = d.items[t];
        let n = if w > 0.5 { 2 } else { 1 };
        for c in [(it.x, it.y + it.h - 1), (it.x + it.w - 1, it.y + it.h - 1)].into_iter().take(n) {
            if d.roll() < 0.8 {
                d.on(Furn::Clutter, t, c);
            }
        }
    }
    let lived = matches!(purpose, Purpose::Hall | Purpose::Kitchen | Purpose::Parlour | Purpose::Bedroom);
    if !lived {
        return;
    }
    // Pictures: a print or a sampler in a poor house, more in a richer.
    let pics = if w < 0.25 { (d.roll() < 0.4) as u32 } else { 1 + (w > 0.6) as u32 };
    for _ in 0..pics {
        d.place(Furn::Picture, r, Want::FarWall);
    }
    if young && matches!(purpose, Purpose::Bedroom | Purpose::Hall) {
        d.place(Furn::Cradle, r, Want::AnyWall);
        d.place(Furn::Toys, r, Want::Middle);
    } else if young && purpose == Purpose::Kitchen && d.roll() < 0.5 {
        d.place(Furn::Toys, r, Want::Middle);
    }
    if w > 0.62 && matches!(purpose, Purpose::Parlour | Purpose::Hall) {
        d.place(Furn::Bookshelf, r, Want::FarWall);
    }
    if w > 0.75 && matches!(purpose, Purpose::Parlour | Purpose::Hall | Purpose::Kitchen) {
        d.place(Furn::Clock, r, Want::FarWall);
    }
    if w > 0.5 && purpose != Purpose::Kitchen && d.roll() < 0.5 {
        d.place(Furn::Rug, r, Want::Middle);
    }
}

fn furnish_pantry(d: &mut Draft, p: usize) {
    for k in [Furn::Barrel, Furn::Sacks, Furn::Barrel, Furn::Shelf, Furn::Basket] {
        d.place(k, p, Want::AnyWall);
    }
}

fn d_item(d: &mut Draft, k: Furn, x: i32, y: i32, f: Side) -> Item {
    d.item(k, x, y, f)
}

/// Where the household is drawn, read off what was placed.
pub(super) fn spots(d: &mut Draft) {
    let items = d.items.clone();
    for it in items {
        let (cx, cy) = it.centre();
        let (fx, fy) = it.face.dir();
        let s = 1.0 / SUB as f32;
        match it.kind {
            Furn::Bed => {
                // Two sleepers in a wide bed, side by side at the head.
                let (hx, hy) = (cx - fx * (it.h.max(it.w) as f32 * 0.5 - 0.8) * s, cy - fy * (it.h.max(it.w) as f32 * 0.5 - 0.8) * s);
                let across = (-fy, fx);
                for k in [-0.5f32, 0.5] {
                    d.spot(Act::Sleep, (hx + across.0 * k * s, hy + across.1 * k * s), (fx, fy));
                }
            }
            Furn::Cot | Furn::Pallet => {
                let l = it.h.max(it.w) as f32 * 0.5 - 0.7;
                d.spot(Act::Sleep, (cx - fx * l * s, cy - fy * l * s), (fx, fy));
            }
            Furn::Chair | Furn::Stool => d.spot(Act::Sit, (cx, cy), (fx, fy)),
            Furn::Bench => {
                for k in [-0.8f32, 0.8] {
                    d.spot(Act::Sit, (cx + k * s, cy), (fx, fy));
                }
            }
            Furn::Hearth | Furn::Stove | Furn::FirePit => {
                let k = if it.kind == Furn::FirePit { 1.5 } else { 1.4 };
                d.spot(Act::Cook, (cx + fx * k * s, cy + fy * k * s), (-fx, -fy));
            }
            Furn::Counter | Furn::Washtub => d.spot(Act::Work, (cx + fx * 1.0 * s, cy + fy * 1.0 * s), (-fx, -fy)),
            Furn::SpinningWheel | Furn::Loom => d.spot(Act::Work, (cx + fx * 1.2 * s, cy + fy * 1.2 * s), (-fx, -fy)),
            _ => {}
        }
    }
}
