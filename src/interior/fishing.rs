//! Designers for the fishing trade: the rod shop and the fishing
//! school. See `docs/context/fishing-interiors.md`.
//!
//! Both are walked into; their menus open from the people and the
//! pieces that serve (`serves`): the shopkeeper or the counter, the
//! teacher or the desk.

use super::*;

/// The rod shop counter's top, a little over a table's.
pub const COUNTER_TOP: f32 = 0.52;

/// Which menu a building's interior opens.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shop {
    Rods,
    School,
}

/// The menu a building sells from, if it is the rod shop or the school
/// proper (not a cottage or a hut whose door opens the same menu).
pub fn shop(b: &Build) -> Option<Shop> {
    match (b.kind, b.door_tile) {
        (BuildKind::RodShop, Tile::DoorRod) => Some(Shop::Rods),
        (BuildKind::FishingSchool, Tile::DoorSchool) => Some(Shop::School),
        _ => None,
    }
}

/// Whether using this piece opens the shop's menu.
pub fn serves(shop: Shop, k: Furn) -> bool {
    match shop {
        Shop::Rods => matches!(k, Furn::ShopCounter | Furn::RodRack | Furn::TackleShelf | Furn::LureCase),
        Shop::School => matches!(k, Furn::TeachDesk | Furn::Chalkboard | Furn::KnotBoard),
    }
}

/// A spot in cells (float), facing a direction.
fn spot_cells(d: &mut Draft, act: Act, at: (f32, f32), face: (f32, f32)) {
    let s = SUB as f32;
    d.spot(act, (at.0 / s, at.1 / s), face);
}

// ---- the rod shop -------------------------------------------------------

/// A rod shop: the counter across the back with the shopkeeper behind
/// it and the tackle shelved to the ceiling at his back; rods racked
/// up the west wall, a glass case of lures on the floor, the trophy,
/// a bench to wait on. A deep shop keeps a stockroom behind.
pub fn rod_shop(d: &mut Draft) {
    let (x0, y0, x1, y1) = d.inner();
    let (iw, ih) = (x1 - x0 + 1, y1 - y0 + 1);
    let door = d.front();
    let mut floor = (x0, y0, x1, y1);
    let mut store = None;
    if ih >= 18 && iw >= 9 {
        let py = y0 + 4;
        let gx = if door.0 - x0 > x1 - door.0 { x0 + 1 } else { x1 - 2 };
        d.wall_y(py, x0, x1, gx, 2);
        store = Some((x0, y0, x1, py - 1));
        floor = (x0, py + 1, x1, y1);
    }
    let s = d.room(floor, Purpose::Shop, FloorMat::Boards);
    let st = store.map(|r| d.room(r, Purpose::Store, FloorMat::Boards));
    furnish_shop(d, s, st.is_some());
    if let Some(st) = st {
        d.place_any(Furn::Crates, st, &[Want::Wall(Side::N), Want::AnyWall]);
        d.place(Furn::Rack, st, Want::FarWall);
        d.place(Furn::RodRack, st, Want::FarWall);
        d.place(Furn::Nets, st, Want::AnyWall);
        d.place(Furn::Chest, st, Want::AnyWall);
        d.place(Furn::Lantern, st, Want::FarWall);
    }
}

fn furnish_shop(d: &mut Draft, s: usize, stockroom: bool) {
    let r = d.rooms[s].rect;
    let door = d.front();
    let rw = r.2 - r.0 + 1;
    // The counter two cells off the back wall, an aisle behind it for
    // the shopkeeper, open at both ends; clear of the west wall's racks.
    let cy = r.1 + 2;
    let n = if rw >= 13 { 2 } else { 1 };
    let mid = (r.0 + 1 + r.2) / 2;
    let start = (mid - 3 * n / 2).max(r.0 + 2);
    let mut placed = Vec::new();
    for k in 0..n {
        let it = d.item(Furn::ShopCounter, start + 3 * k, cy, Side::S);
        if d.put(it, Some(s)) {
            placed.push(d.items.len() - 1);
        }
    }
    if placed.is_empty() {
        if let Some(i) = d.place_any(Furn::ShopCounter, s, &[Want::Near(mid as f32, cy as f32 + 0.5, Side::S), Want::Middle]) {
            placed.push(i);
        }
    }
    if let (Some(&a), Some(&b)) = (placed.first(), placed.last()) {
        let (ca, cb) = (d.items[a], d.items[b]);
        let (bx0, bx1) = (ca.x, cb.x + cb.w - 1);
        // The shopkeeper behind the middle of it, facing out.
        if ca.face == Side::S {
            spot_cells(d, Act::Work, ((bx0 + bx1 + 1) as f32 * 0.5, ca.y as f32 - 0.35), (0.0, 1.0));
        } else {
            let (cx, cy) = (ca.x as f32 + ca.w as f32 * 0.5, ca.y as f32 - 0.35);
            spot_cells(d, Act::Work, (cx, cy), (0.0, 1.0));
        }
        // Tackle shelved behind him, the length of the counter.
        let mut x = bx0;
        while x + 1 <= bx1 {
            let sh = d.item(Furn::TackleShelf, x, r.1, Side::S);
            d.put(sh, Some(s));
            x += 2;
        }
        d.on(Furn::Candle, a, (ca.x, ca.y));
    }
    // Rods up the west wall, and any of the back wall left over.
    for _ in 0..3 {
        d.place(Furn::RodRack, s, Want::Wall(Side::W));
    }
    if !stockroom {
        d.place(Furn::RodRack, s, Want::Wall(Side::N));
    }
    // A case of lures on the floor in front of the counter.
    let (dx, dy) = (door.0 as f32, door.1 as f32);
    let fy = (cy as f32 + 4.0).min(dy - 3.0);
    let side = if dx < (r.0 + r.2) as f32 * 0.5 { 1.0 } else { -1.0 };
    d.place_any(Furn::LureCase, s, &[Want::Near(dx + 3.0 * side, fy, Side::S), Want::Near(dx - 3.0 * side, fy, Side::S), Want::Middle]);
    d.place_any(Furn::Trophy, s, &[Want::Wall(Side::N), Want::FarWall]);
    d.place(Furn::Nets, s, Want::Wall(Side::E));
    d.place(Furn::Bench, s, Want::WallNear(dx + 4.0 * side, dy - 1.0));
    d.place(Furn::Barrel, s, Want::WallNear(dx - 3.0 * side, dy - 1.0));
    d.place_any(Furn::Rug, s, &[Want::At(door.0 - 1, door.1 - 3, Side::S)]);
    for _ in 0..2 {
        d.place(Furn::Lantern, s, Want::FarWall);
    }
    d.place(Furn::Plant, s, Want::WallNear(dx + 2.0 * side, dy - 1.0));
}

// ---- the fishing school -------------------------------------------------

/// The fishing school: one hall. The teacher's desk at the front under
/// the blackboard, benches in rows facing it, the practice tank to one
/// side for casting at rings, rods for the pupils racked on the west
/// wall, the knot board, books and the school's trophy.
pub fn school(d: &mut Draft) {
    let r = d.inner();
    let c = d.room(r, Purpose::Classroom, FloorMat::Boards);
    let door = d.front();
    let mid = (r.0 + 1 + r.2) / 2;
    // The bays behind the blackboard are blind inside, as behind a forge:
    // that wall faces away from the camera outside.
    d.windows.retain(|w| !(w.side == Side::N && (mid - 3..=mid + 3).contains(&w.cell.0)));
    // The teacher stands behind the desk, facing the class.
    let dy = r.1 + 2;
    spot_cells(d, Act::Work, (mid as f32 + 0.5, dy as f32 - 0.35), (0.0, 1.0));
    let desk = d.place_any(
        Furn::TeachDesk,
        c,
        &[Want::At(mid - 1, dy, Side::S), Want::At(mid - 2, dy, Side::S), Want::At(mid, dy, Side::S), Want::Near(mid as f32, dy as f32 + 0.5, Side::S)],
    );
    if let Some(di) = desk {
        let k = d.items[di];
        d.on(Furn::Candle, di, (k.x + k.w - 1, k.y));
    }
    // The blackboard on the wall behind him, or the nearest stretch.
    d.place_any(
        Furn::Chalkboard,
        c,
        &[Want::At(mid - 1, r.1, Side::S), Want::At(mid - 3, r.1, Side::S), Want::At(mid + 1, r.1, Side::S), Want::WallNear(mid as f32, r.1 as f32), Want::FarWall],
    );
    // A big hall keeps its east side for the practice tank; benches in
    // rows west of it, facing the board, clear of the door's columns.
    let wide = r.2 - r.0 + 1 >= 14;
    let tx = if wide { r.2 - 5 } else { r.2 + 1 };
    let mut y = dy + 3;
    while y <= r.3 - 1 {
        let mut x = r.0;
        while x + 3 <= tx {
            let near_door = (x..x + 3).contains(&door.0) && y >= door.1 - 3;
            if !near_door {
                let b = d.item(Furn::Bench, x, y, Side::N);
                if d.put(b, Some(c)) {
                    for k in [-0.8f32, 0.8] {
                        spot_cells(d, Act::Sit, (x as f32 + 1.5 + k, y as f32 + 0.5), (0.0, -1.0));
                    }
                }
            }
            x += 4;
        }
        y += 3;
    }
    if wide {
        let cy = (r.1 + r.3) as f32 * 0.5 + 1.0;
        d.place_any(Furn::CastTank, c, &[Want::Near(r.2 as f32 - 1.5, cy, Side::S), Want::Near(r.2 as f32 - 2.5, cy + 1.0, Side::S), Want::Near(r.2 as f32 - 2.0, cy - 2.0, Side::S)]);
    }
    for _ in 0..2 {
        d.place(Furn::RodRack, c, Want::Wall(Side::W));
    }
    d.place_any(Furn::KnotBoard, c, &[Want::Wall(Side::N), Want::Wall(Side::W), Want::AnyWall]);
    d.place(Furn::Bookshelf, c, Want::FarWall);
    d.place_any(Furn::Trophy, c, &[Want::Wall(Side::N), Want::FarWall]);
    d.place(Furn::Nets, c, Want::Wall(Side::E));
    for _ in 0..3 {
        d.place(Furn::Lantern, c, Want::FarWall);
    }
    let (dx, dyy) = (door.0 as f32, door.1 as f32);
    d.place(Furn::Barrel, c, Want::WallNear(dx + 3.0, dyy - 1.0));
    d.place(Furn::Broom, c, Want::WallNear(dx - 2.0, dyy));
}
