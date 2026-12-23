//! Designers for the trade buildings: the smithy, the tavern and the
//! mill. See `docs/context/interiors.md` and `trade-interiors.md`.
//!
//! Nobody lives in these, so they have no household; the people in them
//! are the trade's own (`staff`), at their work in working hours: the
//! smith at the anvil, the keeper behind the bar, patrons at the tables
//! in the evening, the miller at the stones.

use super::*;

/// Who someone in a trade building is, which dresses and poses them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Trade {
    /// At the anvil, hammer going.
    Smith,
    /// The apprentice, working the bellows.
    Striker,
    /// Behind the bar.
    Keeper,
    /// At the tavern's kitchen fire.
    Cook,
    /// On the dais with the fiddle.
    Musician,
    /// A drinker at a table.
    Patron,
    /// At the stones or the desk.
    Miller,
    // ---- fishing trade ----
    /// Behind the rod shop's counter.
    Shopkeeper,
    /// At the fishing school's desk.
    Teacher,
    /// On a school bench.
    Pupil,
}

impl Trade {
    /// One line for Inspect.
    pub fn words(self) -> &'static str {
        match self {
            Trade::Smith => "The smith, hammering. Sparks jump off the iron at every blow.",
            Trade::Striker => "The smith's apprentice, working the bellows.",
            Trade::Keeper => "The landlord, wiping a mug that was clean already.",
            Trade::Cook => "The cook, red in the face from the fire.",
            Trade::Musician => "A fiddler, sawing out a reel.",
            Trade::Patron => "A regular, nursing a mug.",
            Trade::Miller => "The miller, white to the eyebrows.",
            Trade::Shopkeeper => "The rod seller, threading a new ring onto a tip.",
            Trade::Teacher => "The casting master, chalk on his sleeves.",
            Trade::Pupil => "A pupil, practising a knot under the bench.",
        }
    }
    /// What they say when spoken to.
    pub fn greeting(self, var: u64) -> &'static str {
        let pick = |v: &'static [&'static str]| v[(var % v.len() as u64) as usize];
        match self {
            Trade::Smith => pick(&["The smith does not look up. \"Mind the sparks. Shoes Thursday.\"", "\"Iron won't wait for talk.\" The hammer comes down again."]),
            Trade::Striker => "\"He'll have my hide if the fire drops.\" The bellows wheeze.",
            Trade::Keeper => pick(&["\"What'll it be? The cider's good this year.\"", "\"Find a seat. The stew's on.\""]),
            Trade::Cook => "\"Out of my kitchen, unless you're carrying onions.\"",
            Trade::Musician => "The fiddler grins and does not miss a beat.",
            Trade::Patron => pick(&["\"Caught anything? Neither have I.\"", "\"Sit down, you're in my light.\"", "They raise their mug to you."]),
            Trade::Miller => pick(&["\"Grist for the mill. Mind the stones.\"", "\"Wind's good today. Can't stop to talk.\""]),
            Trade::Shopkeeper => pick(&["\"Looking for a rod? Every one tested on the river.\"", "\"Feel the balance on that. Go on.\""]),
            Trade::Teacher => pick(&["\"Ready for a lesson? Wrist, not arm.\"", "\"A good knot is half the catch. Sit down.\""]),
            Trade::Pupil => pick(&["\"I've nearly got the clinch knot.\"", "\"Shh, he's drawing the cast.\""]),
        }
    }
    /// At their place at this hour.
    fn on_at(self, hour: f32) -> bool {
        let h = hour.rem_euclid(24.0);
        match self {
            Trade::Smith => (7.0..12.0).contains(&h) || (13.0..19.0).contains(&h),
            Trade::Striker => (8.0..18.0).contains(&h),
            Trade::Keeper => h >= 10.0 || h < 1.0,
            Trade::Cook => (11.0..21.5).contains(&h),
            Trade::Musician => (19.0..23.5).contains(&h),
            Trade::Patron => (11.0..23.5).contains(&h),
            Trade::Miller => (6.0..18.0).contains(&h),
            Trade::Shopkeeper => (8.0..20.0).contains(&h),
            Trade::Teacher => (7.0..20.0).contains(&h),
            Trade::Pupil => (9.0..16.0).contains(&h),
        }
    }
}

/// Who is at work in a trade building at an hour, and where: each with
/// the spot they are drawn at and a stable id. Empty for a house.
pub fn staff(plan: &Plan, hour: f32) -> Vec<(Trade, Spot, u64)> {
    let h = hour.rem_euclid(24.0);
    // How many drinkers at this hour: a couple at noon, a few after
    // work, the house full in the evening.
    let drinkers = match h {
        h if (11.5..14.0).contains(&h) => 2,
        h if (14.0..17.0).contains(&h) => 1,
        h if (17.0..19.0).contains(&h) => 3,
        h if (19.0..23.5).contains(&h) => 6,
        _ => 0,
    };
    let mut out = Vec::new();
    let mut patrons = 0;
    let mut miller = false;
    // ---- fishing trade ---- a class of a few, spread over the benches.
    let class = 2 + plan.key % 3;
    let mut pupils = 0;
    for (k, s) in plan.spots.iter().enumerate() {
        let Some(t) = role_at(plan, s) else { continue };
        if !t.on_at(h) {
            continue;
        }
        if t == Trade::Patron {
            // Spread over the room rather than filling the first table.
            let pick = (k as u32).wrapping_mul(0x9E37_79B9) ^ plan.key;
            if patrons >= drinkers || (pick >> 7) % 3 == 0 && patrons + 1 < drinkers {
                continue;
            }
            patrons += 1;
        }
        if t == Trade::Pupil {
            let pick = (k as u32).wrapping_mul(0x9E37_79B9) ^ plan.key;
            if pupils >= class || (pick >> 9) % 2 == 0 {
                continue;
            }
            pupils += 1;
        }
        if t == Trade::Miller {
            // One miller: at the desk over the noon hour and at dusk,
            // at the stones the rest of the day.
            let desk = s.act == Act::Sit;
            let at_desk = (12.0..13.0).contains(&h) || h >= 17.0;
            if miller || desk != at_desk {
                continue;
            }
            miller = true;
        }
        let who = (0x7A1D_0000_0000_0000u64 | (plan.origin.0 as u32 as u64) << 20 ^ (plan.origin.1 as u32 as u64) << 2 ^ k as u64) | 1;
        out.push((t, *s, who));
    }
    out
}

/// Whether this tavern sells rods over its bar: the ones whose door
/// used to open the rod shop menu.
pub fn sells_rods(b: &crate::world::Build) -> bool {
    b.kind == BuildKind::Tavern && b.door_tile == crate::world::Tile::DoorRod
}

/// The trade of whoever is drawn at a spot, read off what they are
/// standing at.
fn role_at(plan: &Plan, s: &Spot) -> Option<Trade> {
    let by = |k: Furn| {
        plan.items.iter().any(|it| {
            it.kind == k
                && it.lift == 0.0
                && (it.x - 1..=it.x + it.w).contains(&s.cell.0)
                && (it.y - 1..=it.y + it.h).contains(&s.cell.1)
        })
    };
    let on = |k: Furn| plan.items.iter().any(|it| it.kind == k && it.covers(s.cell));
    match plan.kind {
        BuildKind::Blacksmith => match s.act {
            Act::Work if by(Furn::Anvil) => Some(Trade::Smith),
            Act::Stand if by(Furn::Bellows) => Some(Trade::Striker),
            _ => None,
        },
        BuildKind::Tavern => match s.act {
            Act::Work if by(Furn::Bar) => Some(Trade::Keeper),
            Act::Cook => Some(Trade::Cook),
            Act::Sit if on(Furn::Music) => Some(Trade::Musician),
            Act::Sit => Some(Trade::Patron),
            _ => None,
        },
        BuildKind::Mill => match s.act {
            Act::Work if by(Furn::Millstones) => Some(Trade::Miller),
            Act::Sit if by(Furn::MillDesk) => Some(Trade::Miller),
            _ => None,
        },
        // ---- fishing trade ----
        BuildKind::RodShop => match s.act {
            Act::Work if by(Furn::ShopCounter) => Some(Trade::Shopkeeper),
            _ => None,
        },
        BuildKind::FishingSchool => match s.act {
            Act::Work => Some(Trade::Teacher),
            Act::Sit if on(Furn::Bench) => Some(Trade::Pupil),
            _ => None,
        },
        _ => None,
    }
}

// ---- shared -------------------------------------------------------------

/// The cell under the exterior stack, kept inside the walls.
fn stack_cell(d: &Draft) -> Option<(i32, i32)> {
    let (x, z) = d.inp.chimney?;
    let (x0, y0, x1, y1) = d.inner();
    let c = ((x * SUB as f32).floor() as i32, (z * SUB as f32).floor() as i32);
    Some((c.0.clamp(x0, x1), c.1.clamp(y0, y1)))
}

/// A fire piece under a stack over cell `c`: backed onto the room's
/// north wall on the stack's line, else its west wall, the flue carried
/// over in the roof space; nearest the line first.
fn under_stack(d: &mut Draft, kind: Furn, room: usize, c: (i32, i32)) -> Option<usize> {
    let r = d.rooms[room].rect;
    let (a, _) = kind.size();
    let along = [0, -1, 1, -2, 2, -3, 3, -4, 4];
    let tries: Vec<(i32, i32, Side)> = along
        .iter()
        .map(|k| (c.0 - a / 2 + k, r.1, Side::S))
        .chain(along.iter().map(|k| (r.0, (c.1 - a / 2).clamp(r.1, r.3 - a + 1) + k, Side::E)))
        .collect();
    tries.into_iter().find_map(|(x, y, f)| d.place(kind, room, Want::At(x, y, f)))
}

/// The cell in front of a piece's middle, `n` cells out, and the way
/// back to it.
fn before(it: &Item, n: f32) -> (f32, f32) {
    let (fx, fy) = it.face.dir();
    let (cx, cy) = (it.x as f32 + it.w as f32 * 0.5, it.y as f32 + it.h as f32 * 0.5);
    let (hw, hh) = (it.w as f32 * 0.5, it.h as f32 * 0.5);
    (cx + fx * (hw + n), cy + fy * (hh + n))
}

/// A spot in cells (float), facing a direction.
fn spot_cells(d: &mut Draft, act: Act, at: (f32, f32), face: (f32, f32)) {
    let s = SUB as f32;
    d.spot(act, (at.0 / s, at.1 / s), face);
}

/// Seats round a placed table, north side first so a sitter there faces
/// the camera, and a spot on each.
fn seat_table(d: &mut Draft, room: usize, t: usize, bench: bool) {
    let it = d.items[t];
    if bench && it.face == Side::S {
        for (y, f) in [(it.y - 1, Side::S), (it.y + it.h, Side::N)] {
            let b = d.item(Furn::Bench, it.x, y, f);
            if d.put(b, Some(room)) {
                let (cx, cy) = (it.x as f32 + 1.5, y as f32 + 0.5);
                for k in [-0.8f32, 0.8] {
                    spot_cells(d, Act::Sit, (cx + k, cy), f.dir());
                }
            }
        }
        return;
    }
    let seats = [
        (it.x + 1, it.y - 1, Side::S),
        (it.x + 1, it.y + it.h, Side::N),
        (it.x - 1, it.y, Side::E),
        (it.x + it.w, it.y + it.h - 1, Side::W),
    ];
    for (x, y, f) in seats {
        let c = d.item(Furn::Stool, x, y, f);
        if d.put(c, Some(room)) {
            spot_cells(d, Act::Sit, (x as f32 + 0.5, y as f32 + 0.5), f.dir());
        }
    }
}

// ---- the smithy ---------------------------------------------------------

/// A smithy: the forge on the far wall under the stack with the bellows
/// beside it and the anvil a step in front, the quench at hand, the
/// tools on the wall over the coal; a bench and vise, the grindstone and
/// the bar stock round the walls. A wide smithy keeps a strip on the
/// east side for the shop at the front, where customers come to the
/// counter, and a lock-up behind it with the apprentice's cot.
pub fn smithy(d: &mut Draft) {
    let (x0, y0, x1, y1) = d.inner();
    let (iw, ih) = (x1 - x0 + 1, y1 - y0 + 1);
    let door = d.front();
    let stack = stack_cell(d).unwrap_or((x0 + iw / 3, y0 + 1));
    // The forge goes on the back wall on the stack's line, and nobody
    // puts a window behind a forge: those bays are blind inside.
    let fx = (stack.0 - 1).clamp(x0, x1 - 2);
    d.windows.retain(|w| !(w.side == Side::N && (fx - 1..=fx + 3).contains(&w.cell.0)));
    let bellows_west = fx - x0 >= 2;
    let busy = if bellows_west { fx + 2 } else { fx + 4 };
    // A lock-up in the back corner away from the fire, where the
    // apprentice sleeps and the stock is kept.
    let mut work = vec![(x0, y0, x1, y1)];
    let mut store = None;
    if iw >= 13 && ih >= 10 {
        let sw = (iw / 3).clamp(5, 6);
        let px = x1 - sw;
        let py = y0 + (ih / 3).clamp(5, 7);
        if px > busy + 1 && (door.0 - px).abs() >= 2 {
            d.wall_x(px, y0, py, -99, 0);
            d.wall_y(py, px + 1, x1, x1 - 2, 2);
            store = Some((px + 1, y0, x1, py - 1));
            work = vec![(x0, y0, px - 1, y1), (px, py + 1, x1, y1)];
        }
    }
    let w: Vec<usize> = work.into_iter().map(|r| d.room(r, Purpose::Smithy, FloorMat::Cinder)).collect();
    let st = store.map(|r| d.room(r, Purpose::Store, FloorMat::Boards));
    furnish_smithy(d, &w, (fx, stack.1));
    if let Some(st) = st {
        furnish_store(d, st);
    }
}

fn furnish_smithy(d: &mut Draft, rooms: &[usize], stack: (i32, i32)) {
    let w = rooms[0];
    let r = d.rooms[w].rect;
    let door = d.front();
    let forge = d
        .place(Furn::Forge, w, Want::At(stack.0, r.1, Side::S))
        .or_else(|| under_stack(d, Furn::Forge, w, (stack.0 + 1, stack.1)))
        .or_else(|| d.place_any(Furn::Forge, w, &[Want::Wall(Side::N), Want::FarWall]));
    let Some(fi) = forge else { return };
    let f = d.items[fi];
    // The bellows at the forge's side, toward the corner if there is
    // room, the other side if not.
    let bellows = if f.face == Side::S {
        let west = d.item(Furn::Bellows, f.x - 2, f.y, Side::S);
        let east = d.item(Furn::Bellows, f.x + f.w, f.y, Side::S);
        if f.x - 2 - r.0 <= r.2 - f.x - f.w - 1 { [west, east] } else { [east, west] }
    } else {
        [d.item(Furn::Bellows, f.x, f.y - 2, Side::E), d.item(Furn::Bellows, f.x, f.y + f.h, Side::E)]
    };
    let mut bi = None;
    for b in bellows {
        if d.put(b, Some(w)) {
            bi = Some(d.items.len() - 1);
            break;
        }
    }
    // The anvil a stride in front of the fire, the smith at its side
    // (east of it, or south for a forge on the west wall) so he turns
    // from fire to anvil in a step and nothing stands between him and
    // the camera.
    let (ax, ay, aface) = if f.face == Side::S { (f.x, f.y + f.h + 2, Side::S) } else { (f.x + f.w + 2, f.y, Side::E) };
    let anvil = d
        .place_any(
            Furn::Anvil,
            w,
            &[
                Want::At(ax, ay, aface),
                Want::At(ax + 1, ay, aface),
                Want::At(ax, ay + 1, aface),
                Want::At(ax + 1, ay + 1, aface),
                Want::Near(ax as f32 + 1.0, ay as f32 + 1.5, aface),
            ],
        );
    if let Some(ai) = anvil {
        let a = d.items[ai];
        let (cx, cy) = (a.x as f32 + a.w as f32 * 0.5, a.y as f32 + a.h as f32 * 0.5);
        let (px, py, half) = if f.face == Side::S { (1.0, 0.0, a.w as f32 * 0.5) } else { (0.0, 1.0, a.h as f32 * 0.5) };
        spot_cells(d, Act::Work, (cx + px * (half + 0.6), cy + py * (half + 0.6)), (-px, -py));
        // The swage block and the mandrel at the anvil's side.
        let sw = if f.face == Side::S { (a.x - 2, a.y) } else { (a.x, a.y - 2) };
        d.place_any(Furn::Swage, w, &[Want::At(sw.0, sw.1, aface), Want::At(sw.0 - 1, sw.1, aface), Want::Near(cx - 3.0, cy + 1.0, aface)]);
        // The quench beside the anvil, the side away from the bellows.
        let qa = if f.face == Side::S { (a.x + a.w + 2, a.y) } else { (a.x, a.y + a.h + 2) };
        d.place_any(Furn::Quench, w, &[Want::At(qa.0, qa.1, aface), Want::At(qa.0, qa.1 + 1, aface), Want::Near(cx + 3.0, cy, Side::S)]);
    }
    if let Some(bi) = bi {
        // Which side the nozzle meets the fire on, for both builders:
        // bit 0 set when the bellows are on the forge's model +x.
        let b = d.items[bi];
        let plus = if f.face == Side::S { b.x > f.x } else { b.y < f.y };
        d.items[fi].var = (d.items[fi].var & !1) | plus as u32;
        d.items[bi].var = (d.items[bi].var & !1) | plus as u32;
        // The striker at the lever end, away from the fire, clear of
        // the smith at the anvil.
        let (cx, cy) = before(&b, 0.55);
        let (fx, fy) = b.face.dir();
        let out = if plus { -1.4 } else { 1.4 };
        let (cx, cy) = if f.face == Side::S { (cx - out, cy) } else { (cx, cy + out) };
        let (cx, cy) = (cx.clamp(r.0 as f32 + 0.6, r.2 as f32 + 0.4), cy.clamp(r.1 as f32 + 0.6, r.3 as f32 + 0.4));
        spot_cells(d, Act::Stand, (cx, cy), (-fx, -fy));
    }
    // Coal on the other side of the fire from the bellows, the tool
    // rack over it, and the apron on its peg by the fire.
    let fcx = f.x as f32 + f.w as f32 * 0.5;
    let fcy = f.y as f32 + f.h as f32 * 0.5;
    let away = match bi {
        Some(bi) if d.items[bi].x < f.x => 1.0,
        Some(_) => -1.0,
        None => 1.0,
    };
    let coal = d.place_any(Furn::CoalBin, w, &[Want::At(if away > 0.0 { f.x + f.w } else { f.x - 2 }, f.y, Side::S), Want::WallNear(fcx + 3.0 * away, fcy)]);
    let tools = coal.map(|ci| d.items[ci]).map(|c| {
        let mut t = d.item(Furn::Tools, c.x, c.y, c.face);
        t.w = c.w;
        t.h = c.h;
        t
    });
    if !tools.is_some_and(|t| d.put(t, Some(w))) {
        d.place(Furn::Tools, w, Want::WallNear(fcx + 4.0 * away, fcy));
    }
    d.place(Furn::Apron, w, Want::WallNear(fcx + 5.0 * away, fcy));
    // The bench and vise on the west wall, in the light, with a lantern
    // over it; the grindstone and the bar stock along from it.
    let bench = d.place_any(Furn::Vise, w, &[Want::Wall(Side::W), Want::Wall(Side::N), Want::AnyWall]);
    if let Some(bi) = bench {
        let b = d.items[bi];
        let (cx, cy) = (b.x as f32 + b.w as f32 * 0.5, b.y as f32 + b.h as f32 * 0.5);
        d.place(Furn::Lantern, w, Want::WallNear(cx, cy));
        d.place_any(Furn::Grindstone, w, &[Want::WallNear(cx, cy + 3.0), Want::AnyWall]);
    } else {
        d.place_any(Furn::Grindstone, w, &[Want::Wall(Side::W), Want::AnyWall]);
    }
    for _ in 0..2 {
        d.place_any(Furn::BarStock, w, &[Want::WallNear(fcx + 6.0 * away, fcy), Want::Wall(Side::W), Want::AnyWall]);
    }
    // The counter a few steps in from the door, where a customer comes
    // to with a shoe or a pot to mend; the finished work on the wall
    // nearest it, a bench to wait on.
    let inside = (door.0, door.1 - 1);
    let front = rooms.iter().copied().find(|&r| d.room_at(inside) == Some(r)).unwrap_or(w);
    let (dx, dy) = (door.0 as f32, door.1 as f32);
    let side = if dx < (r.0 + r.2) as f32 * 0.5 { 1.0 } else { -1.0 };
    if let Some(ci) = d.place_any(Furn::Counter, front, &[Want::Near(dx + 3.0 * side, dy - 3.0, Side::S), Want::Near(dx + 3.0 * side, dy - 4.0, Side::S), Want::Near(dx, dy - 4.0, Side::S)]) {
        let c = d.items[ci];
        d.on(Furn::Candle, ci, (c.x, c.y));
    }
    for &rm in rooms.iter().rev() {
        d.place_any(Furn::Ironwork, rm, &[Want::Wall(Side::N), Want::Wall(Side::W)]);
    }
    for &rm in rooms.iter().rev() {
        if d.place(Furn::Bench, rm, Want::WallNear(dx + 5.0 * side, dy - 1.0)).is_some() {
            break;
        }
    }
    d.place(Furn::Barrel, w, Want::WallNear(fcx - 4.0 * away, fcy + 5.0));
    // Work waiting: a wheel for its tyre, and the scrap heap.
    d.place_any(Furn::Wheel, w, &[Want::Wall(Side::W), Want::FarWall]);
    let last = *rooms.last().unwrap_or(&w);
    d.place_any(Furn::Scrap, last, &[Want::WallNear(r.2 as f32, r.3 as f32 - 6.0), Want::AnyWall]);
    d.place(Furn::Lantern, front, Want::WallNear(dx, dy - 1.0));
    d.place(Furn::Lantern, w, Want::WallNear(fcx, fcy + 6.0));
    d.place(Furn::Broom, front, Want::WallNear(dx - 2.0, dy));
}

/// The lock-up: stock and the apprentice's cot.
fn furnish_store(d: &mut Draft, s: usize) {
    d.place_any(Furn::Cot, s, &[Want::Wall(Side::N), Want::FarWall, Want::AnyWall]);
    d.place(Furn::Chest, s, Want::AnyWall);
    d.place(Furn::Sacks, s, Want::AnyWall);
    d.place(Furn::BarStock, s, Want::AnyWall);
    d.place(Furn::Shelf, s, Want::FarWall);
    d.place(Furn::Barrel, s, Want::AnyWall);
    d.place(Furn::Candle, s, Want::AnyWall);
}

// ---- the tavern ---------------------------------------------------------

/// A tavern's ground floor: the taproom across the front with the bar
/// along its back, the casks and bottles behind the bar, the great
/// hearth under the chimney, tables and benches, the dartboard, the
/// fiddler's corner, the cellar hatch; the kitchen behind, and the stair
/// up to the rooms.
pub fn tavern(d: &mut Draft) {
    let (x0, y0, x1, y1) = d.inner();
    let (iw, ih) = (x1 - x0 + 1, y1 - y0 + 1);
    let stack = stack_cell(d);
    // The bar takes the longer run of the back wall beside the fire.
    let bar_east = stack.is_none_or(|c| x1 - c.0 >= c.0 - x0);
    // The kitchen across the back, deep enough for a stove and a table,
    // if the house is deep enough to spare it. Its doorway is behind the
    // bar's end, toward the side away from the hearth.
    let mut tap = (x0, y0, x1, y1);
    let mut kit = None;
    if ih >= 14 && iw >= 8 {
        let kd = (ih / 4).clamp(4, 6);
        let py = y0 + kd;
        let gx = if bar_east { x0 + 1 } else { x1 - 2 };
        d.wall_y(py, x0, x1, gx, 2);
        kit = Some((x0, y0, x1, py - 1));
        tap = (x0, py + 1, x1, y1);
    }
    let t = d.room(tap, Purpose::Taproom, FloorMat::Flags);
    let k = kit.map(|r| d.room(r, Purpose::Kitchen, FloorMat::Brick));
    furnish_taproom(d, t, stack, k.is_some(), bar_east);
    if let Some(k) = k {
        furnish_tavern_kitchen(d, k, stack);
    }
}

fn furnish_taproom(d: &mut Draft, t: usize, stack: Option<(i32, i32)>, kitchen: bool, bar_east: bool) {
    let r = d.rooms[t].rect;
    let door = d.front();
    let (rw, _) = (r.2 - r.0 + 1, r.3 - r.1 + 1);
    // The great hearth under the stack, if the stack is over this room.
    // A village inn of three tiles square has no room for a spit
    // hearth and a bar both: the bar takes the back wall and a plain
    // hearth a side wall.
    let small = rw < 12;
    if small {
        // Blind bays behind the back bar and the side hearth, as behind a
        // forge: those walls face away from the camera outside.
        let by = r.1 + 2;
        d.windows.retain(|w| w.side != Side::N && !(w.side == Side::W && (by + 1..=by + 3).contains(&w.cell.1)));
    }
    let fire = stack
        .filter(|c| !small && (d.room_at(*c) == Some(t) || !kitchen))
        .and_then(|c| under_stack(d, Furn::Spit, t, c));
    // The bar runs along the back of the room, parallel to the back
    // wall, a two-cell aisle behind it for the keeper and the casks
    // against the wall. It starts from the end away from the hearth.
    let mut bar_cells = Vec::new();
    let aisle_y = r.1;
    let bar_y = r.1 + 2;
    // The run the bar has along the back wall: from the side wall to the
    // fire, or the whole wall, less a gap at the open end to get behind.
    let fire_x = fire.filter(|&i| d.items[i].y == r.1).map(|i| (d.items[i].x, d.items[i].x + d.items[i].w - 1));
    let (s0, s1, from_east) = if small { (r.0, r.2, false) } else { match fire_x {
        Some((_, b)) if bar_east => (b + 2, r.2, true),
        Some((a, _)) => (r.0, a - 2, false),
        None if bar_east => (r.0 + 3, r.2, true),
        None => (r.0, r.2 - 3, false),
    } };
    // A cell's gap at the open end is enough to get behind a short bar.
    let gap = if small { 1 } else { 2 };
    let len = ((s1 - s0 + 1 - gap) / 3).clamp(0, 4);
    for n in 0..len {
        let x = if from_east { s1 - 2 - n * 3 } else { s0 + n * 3 };
        let it = d.item(Furn::Bar, x, bar_y, Side::S);
        if d.put(it, Some(t)) {
            bar_cells.push(d.items.len() - 1);
        }
    }
    bar_cells.sort_by_key(|&i| d.items[i].x);
    // A flap at the end of the bar to get behind it: the end piece
    // turned to run back to the wall would close the aisle, so the
    // aisle stays open at the end nearest the room.
    if !bar_cells.is_empty() {
        let first = d.items[bar_cells[0]];
        let last = d.items[*bar_cells.last().unwrap()];
        let (bx0, bx1) = (first.x, last.x + last.w - 1);
        // The back bar: casks on their stillage, and between them
        // shelves of bottles over a barrel.
        let mut x = if from_east { bx1 } else { bx0 };
        let mut n = 0;
        loop {
            let casks = n % 2 == 0;
            let wdt = if casks { 3 } else { 2 };
            let xl = if from_east { x - wdt + 1 } else { x };
            if xl < bx0 || xl + wdt - 1 > bx1 {
                break;
            }
            if casks {
                let k = d.item(Furn::Taps, xl, aisle_y, Side::S);
                d.put(k, Some(t));
            } else {
                let sh = d.item(Furn::Bottles, xl, aisle_y, Side::S);
                d.put(sh, Some(t));
                let br = d.item(Furn::Barrel, if from_east { xl + 1 } else { xl }, aisle_y, Side::S);
                d.put(br, Some(t));
            }
            x = if from_east { xl - 1 } else { xl + wdt };
            n += 1;
        }
        // The keeper behind the middle of the bar, facing out.
        let mid = (bx0 + bx1 + 1) as f32 * 0.5;
        spot_cells(d, Act::Work, (mid, bar_y as f32 - 0.35), (0.0, 1.0));
        for &bi in &bar_cells {
            let b = d.items[bi];
            if d.roll() < 0.7 {
                d.on(Furn::Mugs, bi, (b.x + 1, b.y));
            }
        }
        // Stools along the bar's front.
        for &bi in &bar_cells {
            let b = d.items[bi];
            for sx in [b.x + 1] {
                if d.roll() < 0.6 {
                    let s = d.item(Furn::Stool, sx, b.y + 1, Side::N);
                    if d.put(s, Some(t)) {
                        spot_cells(d, Act::Sit, (sx as f32 + 0.5, b.y as f32 + 1.5), (0.0, -1.0));
                    }
                }
            }
        }
        // The cellar hatch at the open end of the aisle.
        let hx = if from_east { bx0 - 2 } else { bx1 + 1 };
        d.place_any(Furn::Hatch, t, &[Want::At(hx, aisle_y, Side::S), Want::Near(hx as f32, aisle_y as f32 + 1.0, Side::S)]);
    }
    // A short back run leaves the bar a stub: it turns the corner and
    // runs on down the west wall, facing the camera's side, its own
    // aisle open at the south end and barrels behind it.
    let mut leg = 0;
    if !from_east && bar_cells.len() < 3 && rw >= 14 && bar_cells.iter().any(|&i| d.items[i].x == r.0) {
        let lx = r.0 + 2;
        for n in 0..2 {
            let y = bar_y + 1 + n * 3;
            let it = d.item(Furn::Bar, lx, y, Side::E);
            if !d.put(it, Some(t)) {
                break;
            }
            let bi = d.items.len() - 1;
            leg += 1;
            if d.roll() < 0.7 {
                d.on(Furn::Mugs, bi, (lx, y + 1));
            }
            let br = d.item(Furn::Barrel, r.0, y + 1, Side::E);
            d.put(br, Some(t));
            if d.roll() < 0.6 {
                let s = d.item(Furn::Stool, lx + 1, y + 1, Side::W);
                if d.put(s, Some(t)) {
                    spot_cells(d, Act::Sit, (lx as f32 + 1.5, y as f32 + 1.5), (-1.0, 0.0));
                }
            }
        }
    }
    let fire = if small { d.place_any(Furn::Hearth, t, &[Want::At(r.0, r.1 + 3, Side::E), Want::At(r.0, r.1 + 4, Side::E), Want::Wall(Side::W), Want::AnyWall]) } else { fire };
    if small {
        if let Some(ti) = d.place_any(Furn::Table, t, &[Want::Near(r.0 as f32 + 4.5, r.3 as f32 - 1.0, Side::S), Want::Middle]) {
            seat_table(d, t, ti, false);
            let tb = d.items[ti];
            d.on(Furn::Mugs, ti, (tb.x + 1, tb.y));
            d.on(Furn::Candle, ti, (tb.x, tb.y + 1));
        }
    }
    if let Some(fi) = fire {
        let f = d.items[fi];
        d.place_any(Furn::Rug, t, &[Want::At(f.x, f.y + f.h, Side::S)]);
        // A settle by the fire.
        let (cx, cy) = before(&f, 2.0);
        if let Some(bi) = if small { None } else { d.place(Furn::Bench, t, Want::Near(cx, cy, Side::N)) } {
            let b = d.items[bi];
            for k in [-0.8f32, 0.8] {
                spot_cells(d, Act::Sit, (b.x as f32 + 1.5 + k, b.y as f32 + 0.5), (0.0, -1.0));
            }
        }
    }
    // Tables down the room, in the space in front of the bar, a bench
    // either side of the long ones.
    let ty0 = r.1 + 5;
    let mut ty = ty0;
    while ty + 4 <= r.3 - 1 {
        let mut tx = if leg > 0 && ty <= bar_y + 1 + leg * 3 { r.0 + 5 } else { r.0 + 1 };
        while tx + 3 <= r.2 {
            let near_door = (tx - door.0).abs() <= 3 && ty + 4 >= door.1 - 2;
            if !near_door {
                let tb = d.item(Furn::Table, tx, ty + 1, Side::S);
                if d.put(tb, Some(t)) {
                    let ti = d.items.len() - 1;
                    let bench = d.roll() < 0.6;
                    seat_table(d, t, ti, bench);
                    d.on(Furn::Mugs, ti, (tx + 2, ty + 1));
                    if d.roll() < 0.5 {
                        d.on(Furn::Candle, ti, (tx, ty + 2));
                    }
                }
            }
            tx += 5;
        }
        ty += 5;
    }
    // The fiddler's corner, away from the door, and the dartboard and
    // the trophy on the far walls.
    let music: &[Want] = if small { &[Want::At(r.2 - 1, r.3 - 1, Side::S)] } else { &[Want::WallNear(r.0 as f32, r.3 as f32), Want::AnyWall] };
    d.place_any(Furn::Music, t, music);
    if let Some(mi) = d.items.iter().rposition(|i| i.kind == Furn::Music) {
        let m = d.items[mi];
        let (fx, fy) = m.face.dir();
        let (cx, cy) = (m.x as f32 + m.w as f32 * 0.5, m.y as f32 + m.h as f32 * 0.5);
        spot_cells(d, Act::Sit, (cx - fx * 0.2, cy - fy * 0.2), (fx, fy));
    }
    d.place_any(Furn::Dartboard, t, &[Want::Wall(Side::W), Want::FarWall]);
    d.place_any(Furn::Trophy, t, &[Want::Wall(Side::N), Want::FarWall]);
    for _ in 0..3 {
        d.place(Furn::Lantern, t, Want::FarWall);
    }
    d.place(Furn::Lantern, t, Want::WallNear(door.0 as f32 - 2.0, door.1 as f32));
    d.place(Furn::Barrel, t, Want::WallNear(door.0 as f32 + 3.0, door.1 as f32));
    d.place(Furn::Herbs, t, Want::FarWall);
    if !d.items.iter().any(|i| i.kind == Furn::Stairs) {
        d.place_any(Furn::Stairs, t, &[Want::Wall(Side::W), Want::Wall(Side::N)]);
    }
}

fn furnish_tavern_kitchen(d: &mut Draft, k: usize, stack: Option<(i32, i32)>) {
    let r = d.rooms[k].rect;
    // The cooking fire: under the stack if it is in here, an iron range
    // otherwise.
    let fire = stack
        .filter(|c| d.room_at(*c) == Some(k))
        .and_then(|c| under_stack(d, Furn::Hearth, k, c))
        .or_else(|| d.place_any(Furn::Stove, k, &[Want::Wall(Side::N), Want::FarWall]));
    if let Some(fi) = fire {
        let f = d.items[fi];
        let (cx, cy) = before(&f, 0.45);
        let (fx, fy) = f.face.dir();
        spot_cells(d, Act::Cook, (cx, cy), (-fx, -fy));
    }
    // The stair up to the rooms against the west wall, climbing north.
    if !d.items.iter().any(|i| i.kind == Furn::Stairs) {
        d.place_any(Furn::Stairs, k, &[Want::Wall(Side::W), Want::Wall(Side::N)]);
    }
    let mid = ((r.0 + r.2) as f32 * 0.5, (r.1 + r.3) as f32 * 0.5);
    if let Some(ci) = d.place(Furn::Counter, k, Want::Near(mid.0, mid.1 + 0.5, Side::S)) {
        let _ = ci;
    }
    d.place(Furn::Counter, k, Want::Wall(Side::N));
    d.place(Furn::Shelf, k, Want::Wall(Side::N));
    d.place(Furn::Dresser, k, Want::FarWall);
    d.place(Furn::Herbs, k, Want::FarWall);
    for kind in [Furn::Barrel, Furn::Sacks, Furn::Barrel, Furn::Basket, Furn::Washtub] {
        d.place(kind, k, Want::AnyWall);
    }
    d.place(Furn::Lantern, k, Want::FarWall);
}

// ---- the mill -----------------------------------------------------------

/// Radius of the tower's outer face in cells, and its middle, as the
/// building pass raises it.
pub fn mill_round(w: i32, h: i32) -> ((f32, f32), f32) {
    let (bw, bd) = (w as f32, h as f32);
    let r0 = (bw.min(bd) * 0.5 - 0.05).max(1.0);
    let s = SUB as f32;
    ((bw * 0.5 * s, bd * 0.5 * s), r0 * s)
}

/// Whether plan cell `c` is under the tower: inside its outer face, or
/// in the door's passage through the wall. `civic::in_tower` asks this,
/// so the plan, the footprint tests and `open_ground` agree.
pub fn mill_foot(b: &Build, c: (i32, i32)) -> bool {
    let ((mx, my), rr) = mill_round(b.w(), b.h());
    let (dx, dy) = (c.0 as f32 + 0.5 - mx, c.1 as f32 + 0.5 - my);
    if dx * dx + dy * dy <= rr * rr {
        return true;
    }
    let dt = (b.door.0 - b.x0) * SUB;
    (dt..dt + SUB).contains(&c.0) && c.1 as f32 + 0.5 >= my
}

/// The meal floor of a tower mill: the round wall a cell thick inside
/// the tower's face; the main shaft up the middle with the great spur
/// wheel overhead driving the stones beside it; the sack trap and the
/// hoist rope, the ladder up, grain sacks waiting and flour sacks
/// filled, the scales by the door, the bolter, and the miller's desk.
pub fn mill(d: &mut Draft) {
    let b = d.inp.build;
    let ((mx, my), rr) = mill_round(b.w(), b.h());
    let door = d.front();
    // The round wall comes from the footprint (`mill_foot`, through
    // `open_ground`), so only the room is left to lay out.
    let r = d.inner();
    let m = d.room(r, Purpose::MealFloor, FloorMat::Boards);
    let (cx, cy) = (mx.floor() as i32, my.floor() as i32);
    // The shaft in the middle, the stones on its far side so the camera
    // sees the tun, the hopper and the spout.
    let shaft = d.place(Furn::Shaft, m, Want::At(cx, cy, Side::S));
    // Two pairs of stones in a big tower, one in a small, set so each
    // stone nut meets the spur wheel's rim.
    let big = rr >= 6.5;
    let reach = if rr >= 5.5 { 3 } else { 2 };
    let stones: Vec<(i32, i32)> = if big { vec![(-4, -1), (-1, -4)] } else { vec![(-reach - 1, -1), (-1, -reach - 1)] };
    let mut placed = Vec::new();
    for &(ox, oy) in &stones {
        if let Some(i) = d.place_any(Furn::Millstones, m, &[Want::At(cx + ox, cy + oy, Side::S), Want::At(cx + ox, cy + oy + 1, Side::S), Want::At(cx + ox - 1, cy + oy, Side::S)]) {
            placed.push(i);
            if !big {
                break;
            }
        }
    }
    if let Some(si) = shaft {
        let spur = (reach as f32 / SUB as f32 - 0.27).max(0.3);
        d.items[si].var = (d.items[si].var & 0xFF) | (((spur * 100.0) as u32) << 8);
    }
    for (n, &i) in placed.iter().enumerate() {
        let s = d.items[i];
        // Flour fallen round the spout, and a sack under it.
        d.place_any(Furn::Dust, m, &[Want::At(s.x, s.y + 2, Side::S), Want::At(s.x, s.y + 1, Side::S)]);
        if n == 0 {
            spot_cells(d, Act::Work, (s.x as f32 + 2.4, s.y as f32 + 3.4), (-0.45, -0.89));
        }
    }
    // Round the wall, by quarter: the desk by the door's west, the
    // bolter in the north-east, the scales by the door's east.
    let rr_in = rr - 1.6;
    let at = |deg: f32| -> (f32, f32) {
        let a = deg.to_radians();
        (mx + a.cos() * rr_in, my + a.sin() * rr_in)
    };
    let (qx, qy) = at(140.0);
    if let Some(di) = d.place_any(Furn::MillDesk, m, &[Want::Near(qx, qy, Side::E), Want::Near(qx + 1.0, qy - 1.0, Side::E), Want::Near(qx, qy, Side::N)]) {
        let k = d.items[di];
        let (sx, sy) = before(&k, 0.5);
        let sc = (sx.floor() as i32, sy.floor() as i32);
        let st = d.item(Furn::Stool, sc.0, sc.1, k.face.back());
        if d.put(st, Some(m)) {
            let (fx, fy) = k.face.back().dir();
            spot_cells(d, Act::Sit, (sc.0 as f32 + 0.5, sc.1 as f32 + 0.5), (fx, fy));
        }
        d.on(Furn::Candle, di, (k.x, k.y));
    }
    let (qx, qy) = at(-40.0);
    d.place_any(Furn::Sieve, m, &[Want::Near(qx, qy, Side::S), Want::Near(qx - 1.0, qy + 1.0, Side::S), Want::Near(qx, qy, Side::W)]);
    let (qx, qy) = at(55.0);
    d.place_any(Furn::Scales, m, &[Want::Near(qx, qy, Side::W), Want::Near(qx, qy, Side::N), Want::Near(qx - 1.0, qy, Side::W)]);
    // The sack trap toward the door side, where the sacks go out.
    d.place_any(Furn::SackHoist, m, &[Want::Near(cx as f32 + 3.0, cy as f32 + 1.0, Side::S), Want::Near(cx as f32 + 2.5, cy as f32 - 2.0, Side::S), Want::Middle]);
    d.place_any(Furn::MillLadder, m, &[Want::Wall(Side::W), Want::Wall(Side::N), Want::FarWall]);
    let (dx, dy) = (door.0 as f32, door.1 as f32);
    d.place_any(Furn::Flour, m, &[Want::WallNear(dx - 3.0, dy - 2.0), Want::AnyWall]);
    d.place_any(Furn::Flour, m, &[Want::WallNear(dx - 4.0, dy - 4.0), Want::AnyWall]);
    d.place_any(Furn::Sacks, m, &[Want::WallNear(cx as f32 + 4.0, cy as f32 - 3.0), Want::AnyWall]);
    d.place_any(Furn::Sacks, m, &[Want::WallNear(cx as f32 + 5.0, cy as f32), Want::AnyWall]);
    for _ in 0..2 {
        d.place(Furn::Lantern, m, Want::FarWall);
    }
    d.place(Furn::Broom, m, Want::WallNear(dx + 2.0, dy - 1.0));
    d.place(Furn::Dust, m, Want::Near(cx as f32 + 0.5, cy as f32 + 2.5, Side::S));
}
