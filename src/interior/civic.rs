//! Designers for the working and civic buildings nobody lives in: a
//! warehouse, a boathouse, a prison, a watchtower and a lighthouse.
//!
//! The two towers do not fill their footprint: a watchtower stands in
//! from the edge of its three tiles and a lighthouse is round, so
//! `in_tower` cuts their plans down to the tower's own wall. A round
//! wall on a grid of half-metre cells comes out as a stepped octagon.

use super::*;

/// Whether cell `c` of a tower's plan is inside the tower. Every other
/// kind stands on its whole footprint.
pub fn in_tower(b: &Build, c: (i32, i32)) -> bool {
    let (w, h) = (b.w() * SUB, b.h() * SUB);
    match b.kind {
        BuildKind::Lighthouse => {
            // The cells whose middles fall inside the shaft. A touch wider
            // than the shaft outside, or the room is a cupboard.
            let r = w.min(h) as f32 * 0.5;
            let (dx, dy) = (c.0 as f32 + 0.5 - w as f32 * 0.5, c.1 as f32 + 0.5 - h as f32 * 0.5);
            dx * dx + dy * dy <= r * r
        }
        // Stood in from the sides and the back as the exterior stands it,
        // less a cell for room to turn round in; the front wall stays on
        // the plot's front row, where the door is.
        BuildKind::Watchtower => {
            let inset = ((b.w().min(b.h()) as f32 * 0.5 - 0.85).max(0.1) * SUB as f32).round() as i32 - 1;
            let i = inset.max(0);
            c.0 >= i && c.0 <= w - 1 - i && c.1 >= i
        }
        // ---- trade ----
        BuildKind::Mill => super::trade::mill_foot(b, c),
        // ---- end trade ----
        _ => true,
    }
}

/// The end a boathouse opens on to the water at, settled exactly as the
/// exterior settles it: the end with the most water off it, the two the
/// camera sees winning ties.
pub fn open_end(world: &World, b: &Build) -> Option<Side> {
    if b.kind != BuildKind::Boathouse {
        return None;
    }
    let (ax, ay) = (b.x0, b.y0);
    let wet = |fx: i32, fz: i32| {
        (1..5).filter(|k| matches!(world.get_cached(ax + fx * k, ay + fz * k), Tile::Water | Tile::DeepWater | Tile::MineralWater | Tile::Seabed)).count() as i32
    };
    let ends = [(Side::W, wet(-1, 0)), (Side::E, wet(1, 0) + 1), (Side::N, wet(0, -1)), (Side::S, wet(0, 1) + 1)];
    let mut pick = ends[if b.var & 1 == 0 { 1 } else { 3 }];
    for e in ends {
        if e.1 > pick.1 {
            pick = e;
        }
    }
    Some(pick.0)
}

impl Draft<'_> {
    /// `kind` exactly at `(x, y)` facing `face`, if it fits there.
    pub(super) fn put_at(&mut self, kind: Furn, room: usize, x: i32, y: i32, face: Side) -> Option<usize> {
        let it = self.item(kind, x, y, face);
        self.put(it, Some(room)).then(|| self.items.len() - 1)
    }

    /// Wall-hung pieces along the far walls of a room, every `gap` cells.
    pub(super) fn hang_along(&mut self, kind: Furn, room: usize, gap: i32, most: usize) {
        let r = self.rooms[room].rect;
        let (a, _) = kind.size();
        let mut n = 0;
        let mut x = r.0 + (self.roll() * 2.0) as i32;
        while x + a - 1 <= r.2 && n < most {
            if self.put_at(kind, room, x, r.1, Side::S).is_some() {
                n += 1;
                x += a + gap;
            } else {
                x += 1;
            }
        }
        let mut y = r.1 + 1 + (self.roll() * 2.0) as i32;
        while y + a - 1 <= r.3 && n < most {
            if self.put_at(kind, room, r.0, y, Side::E).is_some() {
                n += 1;
                y += a + gap;
            } else {
                y += 1;
            }
        }
    }

    /// Loopholes in the far outer walls of a room, every few cells.
    fn slits(&mut self, room: usize, every: i32) {
        let r = self.rooms[room].rect;
        let mut x = r.0 + 1;
        while x <= r.2 - 1 {
            if self.at((x, r.1 - 1)) == Cell::Wall && self.at((x, r.1 - 2)) == Cell::Out {
                self.put_at(Furn::Slit, room, x, r.1, Side::S);
            }
            x += every;
        }
        let mut y = r.1 + 1;
        while y <= r.3 - 1 {
            if self.at((r.0 - 1, y)) == Cell::Wall && self.at((r.0 - 2, y)) == Cell::Out {
                self.put_at(Furn::Slit, room, r.0, y, Side::E);
            }
            y += every;
        }
    }
}

/// Where the people who work here are drawn: the house's own spots, and
/// the working pieces those do not know.
pub(super) fn staff_spots(d: &mut Draft) {
    super::house::spots(d);
    let items = d.items.clone();
    let s = 1.0 / SUB as f32;
    for it in items {
        let (cx, cy) = it.centre();
        let (fx, fy) = it.face.dir();
        match it.kind {
            Furn::TallyDesk | Furn::Workbench | Furn::LampBench | Furn::Quern => d.spot(Act::Work, (cx + fx * 1.1 * s, cy + fy * 1.1 * s), (-fx, -fy)),
            Furn::Focus => d.spot(Act::Cook, (cx + fx * 1.3 * s, cy + fy * 1.3 * s), (-fx, -fy)),
            Furn::Brazier => d.spot(Act::Stand, (cx + 1.1 * s, cy + 0.6 * s), (-0.9, -0.45)),
            Furn::WeaponRack | Furn::TrapLadder => d.spot(Act::Stand, (cx + fx * 1.2 * s, cy + fy * 1.2 * s), (-fx, -fy)),
            _ => {}
        }
    }
    // A spot is only any use where a person can stand.
    let ok: Vec<bool> = d.spots.iter().map(|sp| sp.act == Act::Sleep || sp.act == Act::Sit || d.free(sp.cell)).collect();
    let mut k = 0;
    d.spots.retain(|_| {
        k += 1;
        ok[k - 1]
    });
}

impl Draft<'_> {
    /// A floor cell nothing solid stands on.
    fn free(&self, c: (i32, i32)) -> bool {
        matches!(self.at(c), Cell::Floor(_)) && !self.items.iter().any(|i| i.solid && i.covers(c))
    }

    /// Widen the front door to a cart door: the cells either side of it
    /// in the same wall open too.
    fn cart_door(&mut self) {
        let f = self.front();
        for x in [f.0 - 1, f.0 + 1] {
            let c = (x, f.1);
            if self.at(c) == Cell::Wall && matches!(self.at((x, f.1 - 1)), Cell::Floor(_)) && self.at((x, f.1 + 1)) == Cell::Out {
                self.set(c, Cell::Gap);
                self.doors.push(Opening { cell: c, along_x: true, front: false });
            }
        }
    }

    /// Open a whole wall but its corners, as a boathouse's water end is.
    fn open_gable(&mut self, side: Side) {
        let (ix, iy) = side.back().step();
        let (ox, oy) = side.step();
        for cy in 0..self.h {
            for cx in 0..self.w {
                let c = (cx, cy);
                if self.at(c) != Cell::Wall || self.at((cx + ox, cy + oy)) != Cell::Out {
                    continue;
                }
                if matches!(self.at((cx + ix, cy + iy)), Cell::Floor(_)) {
                    self.set(c, Cell::Gap);
                }
            }
        }
    }
}

// ---- warehouse ----------------------------------------------------------

/// One long store: racking up the far walls, a hoist, rows of crates,
/// casks and sacks with aisles between, and inside the cart door the
/// tallyman's desk and a handcart half unloaded.
pub fn warehouse(d: &mut Draft) {
    let (x0, y0, x1, y1) = d.inner();
    d.cart_door();
    let s = d.room((x0, y0, x1, y1), Purpose::Store, FloorMat::Flags);
    let door = d.front();
    let iw = x1 - x0 + 1;
    // The hoist on the back wall, a third of the way along, so the bale
    // on its hook hangs over the aisle.
    let hx = if d.roll() < 0.5 { x0 + iw / 3 - 1 } else { x1 - iw / 3 };
    d.put_at(Furn::Hoist, s, hx, y0, Side::S);
    // Racking along the back wall either side of it, and down the west.
    let mut x = x0;
    while x + 2 <= x1 {
        if d.put_at(Furn::Rack, s, x, y0, Side::S).is_some() {
            x += 3;
        } else {
            x += 1;
        }
    }
    let mut y = y0 + 1;
    while y + 2 <= y1 - 4 {
        if d.put_at(Furn::Rack, s, x0, y, Side::E).is_some() {
            y += 3;
        } else {
            y += 1;
        }
    }
    // Rows of goods running back from the front, two cells wide with
    // aisles of two between. The front four rows stay clear for the
    // cart and the desk.
    let (ya, yb) = (y0 + 3, y1 - 4);
    let mut cx = x0 + 3;
    while cx + 1 <= x1 - 1 {
        let mut y = ya;
        while y <= yb {
            let r = d.roll();
            let room_left = yb - y + 1;
            let placed = if r < 0.45 && room_left >= 2 {
                d.put_at(Furn::Crates, s, cx, y, Side::S).map(|_| 2)
            } else if r < 0.72 && room_left >= 3 {
                let a = d.put_at(Furn::Casks, s, cx, y, Side::E);
                let b = d.put_at(Furn::Casks, s, cx + 1, y, Side::W);
                (a.is_some() || b.is_some()).then_some(3)
            } else if room_left >= 2 {
                let a = d.put_at(Furn::Sacks, s, cx, y, Side::S);
                let b = d.put_at(Furn::Sacks, s, cx, y + 1, Side::S);
                (a.is_some() || b.is_some()).then_some(2)
            } else {
                None
            };
            y += placed.unwrap_or(1);
        }
        cx += 4;
    }
    // Inside the door: the cart, pushed in and left, and the desk the
    // tally is kept at.
    let side = if d.roll() < 0.5 { 1.0 } else { -1.0 };
    let (dx, dy) = (door.0 as f32, door.1 as f32);
    d.place_any(Furn::Cart, s, &[Want::Near(dx + 3.5 * side, dy - 2.5, Side::N), Want::Near(dx - 3.5 * side, dy - 2.5, Side::N), Want::Near(dx, dy - 6.0, Side::N)]);
    if let Some(k) = d.place_any(Furn::TallyDesk, s, &[Want::Near(dx - 4.0 * side, dy - 1.5, Side::S), Want::Near(dx + 4.0 * side, dy - 1.5, Side::S), Want::AnyWall]) {
        let it = d.items[k];
        let st = d.item(Furn::Stool, it.x + 1, it.y - 1, Side::S);
        if !d.put(st, Some(s)) {
            let st = d.item(Furn::Stool, it.x, it.y - 1, Side::S);
            d.put(st, Some(s));
        }
        d.on(Furn::Candle, k, (it.x, it.y));
    }
    for _ in 0..2 {
        d.place(Furn::Barrel, s, Want::Near(dx + 2.0 * side, dy - 1.0, Side::S));
    }
    d.place(Furn::Sacks, s, Want::Near(dx - 2.0 * side, dy - 3.0, Side::S));
    d.place(Furn::Broom, s, Want::WallNear(dx + 3.0, dy));
    for _ in 0..3 {
        d.place(Furn::Lantern, s, Want::AnyWall);
    }
    d.place(Furn::Rope, s, Want::AnyWall);
    staff_spots(d);
}

// ---- boathouse ----------------------------------------------------------

/// A shed open at the water end: the boat on its cradle with its bow to
/// the water, oars and a sail on the far walls, the bench the gear is
/// mended at, the tar pot, rope and nets.
pub fn boathouse(d: &mut Draft) {
    let (x0, y0, x1, y1) = d.inner();
    let end = d.inp.open_end.unwrap_or(Side::E);
    d.open_gable(end);
    let r = d.room((x0, y0, x1, y1), Purpose::Boatshed, FloorMat::Flags);
    let (iw, ih) = (x1 - x0 + 1, y1 - y0 + 1);
    let (mx, my) = ((x0 + x1) / 2, (y0 + y1) / 2);
    // The boat on the middle line, bow out of the mouth; off the middle
    // if the door is in the way, and turned along the shed if the shed
    // is too short the other way.
    let mut tries: Vec<(i32, i32, Side)> = Vec::new();
    for k in [0, 1, -1, 2, -2, 3, -3, 4, -4] {
        match end {
            Side::E => tries.extend([(x1 - 7, my - 1 + k, Side::E), (x1 - 8, my - 1 + k, Side::E)]),
            Side::W => tries.extend([(x0, my - 1 + k, Side::W), (x0 + 1, my - 1 + k, Side::W)]),
            Side::N => tries.extend([(mx - 1 + k, y0, Side::N), (mx - 1 + k, y0 + 1, Side::N)]),
            Side::S => tries.extend([(mx - 1 + k, y1 - 7, Side::S), (mx - 1 + k, y1 - 8, Side::S)]),
        }
    }
    if ih < 9 || iw < 9 {
        let along = if iw >= ih { [Side::E, Side::W] } else { [Side::S, Side::N] };
        for k in [0, 1, -1, 2] {
            for f in along {
                if matches!(f, Side::E | Side::W) {
                    tries.push((mx - 4 + k, my - 1, f));
                } else {
                    tries.push((mx - 1, my - 4 + k, f));
                }
            }
        }
    }
    let boat = tries.into_iter().find_map(|(x, y, f)| d.put_at(Furn::Boat, r, x, y, f));
    // On the far walls: oars, the sail, nets.
    for k in [Furn::Oars, Furn::Sail, Furn::Oars] {
        d.place(k, r, Want::FarWall);
    }
    d.place_any(Furn::Nets, r, &[Want::FarWall, Want::AnyWall]);
    d.place_any(Furn::Workbench, r, &[Want::FarWall, Want::AnyWall]);
    // The tar pot near the boat, for the seams.
    let bp = boat.map(|i| {
        let it = d.items[i];
        (it.x as f32 + it.w as f32 * 0.5, it.y as f32 + it.h as f32 * 0.5)
    });
    let (bx, by) = bp.unwrap_or((mx as f32, my as f32));
    d.place_any(Furn::TarPot, r, &[Want::Near(bx + 2.5, by + 2.5, Side::S), Want::Near(bx - 2.5, by + 2.5, Side::S), Want::Middle]);
    for _ in 0..2 {
        d.place(Furn::Rope, r, Want::AnyWall);
    }
    d.place(Furn::Barrel, r, Want::AnyWall);
    d.place(Furn::Chest, r, Want::AnyWall);
    d.place(Furn::Basket, r, Want::AnyWall);
    d.place(Furn::Stool, r, Want::Near(bx, by + 3.0, Side::N));
    d.place_any(Furn::Woodpile, r, &[Want::FarWall, Want::AnyWall]);
    d.place(Furn::Pegs, r, Want::FarWall);
    d.place(Furn::Sacks, r, Want::AnyWall);
    for _ in 0..2 {
        d.place(Furn::Lantern, r, Want::FarWall);
    }
    staff_spots(d);
}

// ---- prison -------------------------------------------------------------

/// Cells across the back behind bars, a passage in front of them, and
/// the guard room across the front behind a wall with one stout door.
pub fn prison(d: &mut Draft) {
    let (x0, y0, x1, y1) = d.inner();
    let (iw, ih) = (x1 - x0 + 1, y1 - y0 + 1);
    let door = d.front();
    let depth = ((ih - 3) * 2 / 5).clamp(4, 7);
    let bars = y0 + depth;
    let wall = bars + 3;
    let n = if iw >= 20 { 4 } else if iw >= 15 { 3 } else { 2 };
    // The gaoler's office in the front corner away from the door, if
    // the guard room is big enough to give one up.
    let east = door.0 < (x0 + x1) / 2;
    let office = (iw >= 16 && y1 - wall >= 6).then(|| if east { x1 - 6 } else { x0 + 6 });
    // The guard room door, off the line of the front door so the room
    // is crossed to reach it, and never into the office.
    let (ga, gb) = match office {
        Some(ox) if east => (x0 + 1, ox - 2),
        Some(ox) => (ox + 2, x1 - 1),
        None => (x0 + 1, x1 - 1),
    };
    let gx = if d.roll() < 0.5 { door.0 - 3 } else { door.0 + 3 }.clamp(ga, gb);
    d.wall_y(wall, x0, x1, gx, 1);
    // Cell walls, down to the bar line.
    let mut edges = vec![x0 - 1];
    for k in 1..n {
        let px = x0 + k * (iw + 1) / n - 1;
        d.wall_x(px, y0, bars, -99, 0);
        edges.push(px);
    }
    edges.push(x1 + 1);
    let mut cells = Vec::new();
    for k in 0..n as usize {
        cells.push(d.room((edges[k] + 1, y0, edges[k + 1] - 1, bars), Purpose::Cells, FloorMat::Flags));
    }
    let pass = d.room((x0, bars + 1, x1, bars + 2), Purpose::Cells, FloorMat::Flags);
    let (g, o) = match office {
        Some(ox) => {
            d.wall_x(ox, wall + 1, y1, wall + 2, 1);
            let (gr, or) = if east { ((x0, wall + 1, ox - 1, y1), (ox + 1, wall + 1, x1, y1)) } else { ((ox + 1, wall + 1, x1, y1), (x0, wall + 1, ox - 1, y1)) };
            (d.room(gr, Purpose::Guardroom, FloorMat::Flags), Some(d.room(or, Purpose::Guardroom, FloorMat::Boards)))
        }
        None => (d.room((x0, wall + 1, x1, y1), Purpose::Guardroom, FloorMat::Flags), None),
    };
    // Bars across the front of each cell, and its door standing open.
    for &c in &cells {
        let r = d.rooms[c].rect;
        let dx = r.0 + 1 + (d.roll() * (r.2 - r.0 - 1) as f32) as i32;
        for x in r.0..=r.2 {
            let k = if x == dx { Furn::CellDoor } else { Furn::Bars };
            d.put_at(k, c, x, bars, Side::S);
        }
    }
    // What is in a cell: a bed of straw or a plank cot, a bucket, chains.
    for &c in &cells {
        let r = d.rooms[c].rect;
        let rest = if d.roll() < 0.5 { Furn::Pallet } else { Furn::Cot };
        d.place_any(rest, c, &[Want::Wall(Side::N), Want::Wall(Side::W), Want::Wall(Side::E), Want::AnyWall]);
        let corner = if d.roll() < 0.5 { r.0 as f32 } else { r.2 as f32 };
        d.place_any(Furn::Bucket, c, &[Want::Near(corner, r.3 as f32 - 1.0, Side::S), Want::AnyWall]);
        if d.roll() < 0.7 {
            d.place(Furn::Shackles, c, Want::Wall(Side::N));
        }
        d.slits(c, 4);
    }
    d.place(Furn::Lantern, pass, Want::Wall(Side::W));
    d.place(Furn::Lantern, pass, Want::Wall(Side::E));
    d.place(Furn::Bucket, pass, Want::AnyWall);
    // The office: the desk the register is kept at, the keys, the arms,
    // the strongbox. Without one, all of it in the guard room.
    let off = o.unwrap_or(g);
    let or = d.rooms[off].rect;
    d.place_any(Furn::WeaponRack, off, &[Want::Wall(Side::W), Want::Wall(Side::N)]);
    d.place_any(Furn::Keys, off, &[Want::Wall(Side::N), Want::Wall(Side::W)]);
    if let Some(k) = d.place_any(Furn::TallyDesk, off, &[Want::Near((or.0 + or.2) as f32 * 0.5 + 0.5, or.3 as f32 - 2.0, Side::S), Want::Near((or.0 + or.2) as f32 * 0.5, or.1 as f32 + 3.0, Side::S), Want::FarWall, Want::AnyWall]) {
        let it = d.items[k];
        let seat = [(it.x, it.y - 1, Side::S), (it.x + 1, it.y - 1, Side::S), (it.x, it.y + it.h, Side::N), (it.x - 1, it.y, Side::E), (it.x + it.w, it.y, Side::W)];
        for (x, y, f) in seat {
            if d.put_at(Furn::Chair, off, x, y, f).is_some() {
                break;
            }
        }
        d.on(Furn::Candle, k, (it.x + it.w - 1, it.y + it.h - 1));
    }
    d.place(Furn::Chest, off, Want::AnyWall);
    if o.is_some() {
        d.place(Furn::Lantern, off, Want::FarWall);
        d.slits(off, 4);
    }
    // The guard room: a table the off watch dice at, a cot, a brazier,
    // a bench, water, cloaks on pegs.
    let gr = d.rooms[g].rect;
    if let Some(t) = d.place_any(Furn::Table, g, &[Want::Near((gr.0 + gr.2) as f32 * 0.5 + 1.0, gr.3 as f32 - 3.0, Side::S), Want::Middle]) {
        let it = d.items[t];
        for (x, y, f) in [(it.x + 1, it.y - 1, Side::S), (it.x, it.y + 2, Side::N), (it.x + 3, it.y, Side::W), (it.x - 1, it.y + 1, Side::E)] {
            d.put_at(Furn::Stool, g, x, y, f);
        }
        d.on(Furn::Clutter, t, (it.x, it.y));
        d.on(Furn::Candle, t, (it.x + it.w - 1, it.y + it.h - 1));
    }
    d.place_any(Furn::Brazier, g, &[Want::Near(door.0 as f32 - 2.5, door.1 as f32 - 3.0, Side::S), Want::Near(door.0 as f32 + 2.5, door.1 as f32 - 3.0, Side::S), Want::Middle]);
    d.place_any(Furn::Cot, g, &[Want::Wall(Side::N), Want::FarWall, Want::AnyWall]);
    d.place_any(Furn::Bench, g, &[Want::FarWall, Want::AnyWall]);
    d.place(Furn::Pegs, g, Want::FarWall);
    d.place(Furn::Barrel, g, Want::AnyWall);
    d.place(Furn::Shackles, g, Want::FarWall);
    d.place(Furn::Lantern, g, Want::WallNear(door.0 as f32, door.1 as f32));
    d.slits(g, 4);
    staff_spots(d);
}

// ---- watchtower ---------------------------------------------------------

/// The tower's ground floor: the ladder up to the platform, arms on the
/// wall, a brazier, a cot for the man off watch, the horn and the stores.
pub fn watchtower(d: &mut Draft) {
    let (x0, y0, x1, y1) = d.inner();
    let r = d.room((x0, y0, x1, y1), Purpose::Watchroom, FloorMat::Flags);
    d.place_any(Furn::TrapLadder, r, &[Want::Wall(Side::N), Want::Wall(Side::W)]);
    d.place_any(Furn::WeaponRack, r, &[Want::Wall(Side::W), Want::Wall(Side::N)]);
    d.place_any(Furn::Cot, r, &[Want::Wall(Side::E), Want::Wall(Side::N), Want::AnyWall]);
    d.place_any(Furn::Brazier, r, &[Want::Near((x0 + x1) as f32 * 0.5, (y0 + y1) as f32 * 0.5 + 0.5, Side::S), Want::Middle]);
    d.place(Furn::Arrows, r, Want::AnyWall);
    d.place(Furn::Barrel, r, Want::AnyWall);
    d.place(Furn::Sacks, r, Want::AnyWall);
    d.place(Furn::Chest, r, Want::AnyWall);
    d.place(Furn::Stool, r, Want::Near((x0 + x1) as f32 * 0.5 + 1.5, (y0 + y1) as f32 * 0.5 + 1.0, Side::W));
    d.place(Furn::Horn, r, Want::FarWall);
    d.place(Furn::Pegs, r, Want::FarWall);
    d.place(Furn::Lantern, r, Want::FarWall);
    d.slits(r, 3);
    staff_spots(d);
}

// ---- lighthouse ---------------------------------------------------------

/// The round room at the foot of the tower: the stair winding up to the
/// lamp, casks of oil, the keeper's table with the log open on it, his
/// bunk, and the bench the lamp's spare parts are kept on.
pub fn lighthouse(d: &mut Draft) {
    let (x0, y0, x1, y1) = d.inner();
    let r = d.room((x0, y0, x1, y1), Purpose::Watchroom, FloorMat::Flags);
    // The stair in the back corner, so it climbs where the camera sees
    // the steps.
    let west = d.roll() < 0.5;
    let sx = if west { x0 + 1 } else { x1 - 2 };
    if d.put_at(Furn::SpiralStair, r, sx, y0 + 1, Side::S).is_none() {
        d.place_any(Furn::SpiralStair, r, &[Want::FarWall, Want::Middle]);
    }
    d.place_any(Furn::LampBench, r, &[Want::Wall(Side::N), Want::FarWall]);
    for _ in 0..3 {
        d.place(Furn::OilCask, r, Want::AnyWall);
    }
    d.place_any(Furn::Cot, r, &[Want::Wall(Side::W), Want::Wall(Side::E), Want::AnyWall]);
    if let Some(t) = d.place_any(Furn::TallyDesk, r, &[Want::AnyWall]) {
        let it = d.items[t];
        d.on(Furn::Logbook, t, (it.x, it.y));
        d.on(Furn::Candle, t, (it.x + it.w - 1, it.y + it.h - 1));
        for (x, y, f) in [(it.x, it.y + it.h, Side::N), (it.x + it.w, it.y, Side::W), (it.x - 1, it.y, Side::E), (it.x, it.y - 1, Side::S)] {
            if d.put_at(Furn::Chair, r, x, y, f).is_some() {
                break;
            }
        }
    }
    // The wall is drawn round, so nothing is hung on it.
    d.place(Furn::Stove, r, Want::AnyWall);
    d.place(Furn::Basket, r, Want::AnyWall);
    d.place(Furn::Barrel, r, Want::AnyWall);
    staff_spots(d);
}
