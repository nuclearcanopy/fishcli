use super::*;
use crate::world::World;

/// Enterable buildings near the origin of the default world, every kind
/// with a designer represented, nearest first.
// ---- farm ----

#[test]
fn farm_huts_are_furnished_walkable_and_slept_in_at_night() {
    let mut world = World::new(0xDEAD_BEEF);
    let farms = crate::farms::farms_in(-900, -900, 300, 0, world.seed);
    assert!(farms.len() >= 4);
    for f in farms.iter().take(8) {
        let b = f.hut;
        assert!(enterable(&b), "farm hut at {:?}", b.door);
        let inp = input_for(&world, &b);
        assert_eq!(inp.household, f.farmers as u32);
        let p = plan(&inp).unwrap();
        let seen = reach(&p);
        let ok = |c: (i32, i32)| c.0 >= 0 && c.1 >= 0 && c.0 < p.w && c.1 < p.h && seen[(c.1 * p.w + c.0) as usize];
        for it in p.items.iter().filter(|it| it.solid && it.lift == 0.0) {
            assert!(it.cells().all(|c| matches!(p.at(c), Cell::Floor(_))), "{:?} off the floor at {:?}", it.kind, b.door);
            let by = it.cells().any(|c| [Side::N, Side::E, Side::S, Side::W].iter().any(|s| ok((c.0 + s.step().0, c.1 + s.step().1))));
            assert!(by, "{:?} at {:?} in the farm hut at {:?} cannot be reached", it.kind, (it.x, it.y), b.door);
        }
        let has = |k: Furn| p.items.iter().any(|i| i.kind == k);
        for k in [Furn::Bed, Furn::Table, Furn::CatBasket, Furn::FarmTools, Furn::Sacks] {
            assert!(has(k), "farm hut at {:?} has no {k:?}", b.door);
        }
        assert!(has(Furn::Hearth) || has(Furn::Stove), "farm hut at {:?} has no fire", b.door);
        let beds = p.spots.iter().filter(|s| s.act == Act::Sleep).count();
        assert!(beds >= f.farmers as usize, "farm hut at {:?}: {beds} beds for {}", b.door, f.farmers);
        // Two in the morning: every farmer is home and asleep.
        world.farm_clock = 10.0 * crate::farms::life::DAY + 120.0;
        let home = crate::farmers::at_home(&world, b.door);
        assert_eq!(home.len(), f.farmers as usize, "farm hut at {:?}", b.door);
        assert!(home.iter().all(|(w, asleep)| *asleep && w.kind == crate::wayfarer::Kind::Farmer));
    }
}

fn houses() -> (World, Vec<Build>) {
    let world = World::new(0xDEAD_BEEF);
    let mut out: Vec<Build> = Vec::new();
    let mut per: std::collections::HashMap<String, usize> = Default::default();
    'scan: for r in 0..260i32 {
        for i in -r..=r {
            for (x, y) in [(i, -r), (i, r), (-r, i), (r, i)] {
                if world.get_cached(x, y) != Tile::DoorHouse {
                    continue;
                }
                let Some(b) = crate::world::build_at(x, y, world.seed) else { continue };
                if b.door != (x, y) || !enterable(&b) || out.iter().any(|o| o.door == b.door) {
                    continue;
                }
                let n = per.entry(format!("{:?}", b.kind)).or_default();
                if *n >= 8 {
                    continue;
                }
                *n += 1;
                out.push(b);
                if out.len() >= 40 {
                    break 'scan;
                }
            }
        }
    }
    (world, out)
}

fn plans() -> Vec<(Build, Plan)> {
    let (world, bs) = houses();
    assert!(bs.len() >= 10, "too few houses to test: {}", bs.len());
    for k in [BuildKind::Cottage, BuildKind::LHouse, BuildKind::TwoStorey] {
        assert!(bs.iter().any(|b| b.kind == k), "no {k:?} near the origin");
    }
    bs.iter().map(|b| (*b, plan(&input_for(&world, b)).unwrap())).collect()
}

/// Cells a person can stand on, reached from the front door.
fn reach(p: &Plan) -> Vec<bool> {
    let mut seen = vec![false; (p.w * p.h) as usize];
    let f = p.front();
    let mut q = std::collections::VecDeque::from([f]);
    seen[(f.1 * p.w + f.0) as usize] = true;
    while let Some(c) = q.pop_front() {
        for s in [Side::N, Side::E, Side::S, Side::W] {
            let (dx, dy) = s.step();
            let n = (c.0 + dx, c.1 + dy);
            if p.at(n) != Cell::Out && p.walkable(n) && !seen[(n.1 * p.w + n.0) as usize] {
                seen[(n.1 * p.w + n.0) as usize] = true;
                q.push_back(n);
            }
        }
    }
    seen
}

#[test]
fn furniture_sits_in_its_room_and_off_doorways() {
    for (b, p) in plans() {
        // Each doorway, and the cell either side of it it is walked
        // through from.
        let mut clear = Vec::new();
        for o in &p.doors {
            let (dx, dy) = if o.along_x { (0, 1) } else { (1, 0) };
            clear.extend([o.cell, (o.cell.0 + dx, o.cell.1 + dy), (o.cell.0 - dx, o.cell.1 - dy)]);
        }
        for it in &p.items {
            let rooms: Vec<_> = it.cells().map(|c| p.at(c)).collect();
            assert!(rooms.iter().all(|c| matches!(c, Cell::Floor(_))), "{:?} {:?} off the floor in {:?} at {:?}: {rooms:?}", it.kind, (it.x, it.y), b.kind, b.door);
            assert!(rooms.windows(2).all(|w| w[0] == w[1]), "{:?} across two rooms in {:?} at {:?}", it.kind, b.kind, b.door);
            if it.solid && it.lift == 0.0 {
                for c in it.cells() {
                    assert!(!clear.contains(&c), "{:?} blocks a doorway at {c:?} in {:?} at {:?}", it.kind, b.kind, b.door);
                }
            }
        }
    }
}

#[test]
fn every_room_and_piece_is_reachable_from_the_front_door() {
    for (b, p) in plans() {
        let seen = reach(&p);
        let ok = |c: (i32, i32)| c.0 >= 0 && c.1 >= 0 && c.0 < p.w && c.1 < p.h && seen[(c.1 * p.w + c.0) as usize];
        for (i, r) in p.rooms.iter().enumerate() {
            let (x0, y0, x1, y1) = r.rect;
            let any = (y0..=y1).any(|y| (x0..=x1).any(|x| p.at((x, y)) == Cell::Floor(i as u8) && ok((x, y))));
            assert!(any, "room {i} {:?} of {:?} at {:?} cannot be reached", r.purpose, b.kind, b.door);
        }
        // Somewhere to stand beside every solid piece, to use it.
        for it in p.items.iter().filter(|it| it.solid && it.lift == 0.0) {
            let by = it.cells().any(|c| [Side::N, Side::E, Side::S, Side::W].iter().any(|s| {
                let (dx, dy) = s.step();
                ok((c.0 + dx, c.1 + dy))
            }));
            assert!(by, "{:?} at {:?} in {:?} at {:?} cannot be reached", it.kind, (it.x, it.y), b.kind, b.door);
        }
    }
}

#[test]
fn the_plan_is_deterministic() {
    let (world, bs) = houses();
    for b in bs.iter().take(12) {
        let a = format!("{:?}", plan(&input_for(&world, b)));
        let c = format!("{:?}", plan(&input_for(&World::new(world.seed), b)));
        assert_eq!(a, c, "{:?} at {:?} planned two ways", b.kind, b.door);
    }
}

#[test]
fn the_plan_fills_the_exterior_footprint() {
    for (b, p) in plans() {
        assert_eq!(p.origin, (b.x0, b.y0));
        assert_eq!((p.w, p.h), (b.w() * SUB, b.h() * SUB), "{:?} at {:?}", b.kind, b.door);
        for ty in 0..b.h() {
            for tx in 0..b.w() {
                for k in 0..SUB * SUB {
                    let c = (tx * SUB + k % SUB, ty * SUB + k / SUB);
                    // Off the footprint: an L's notch, a Roman court, the
                    // ground round a tower, a churchyard.
                    let cut = open_ground(&b, c);
                    assert_eq!(p.at(c) == Cell::Out, cut, "{:?} at {:?}: cell {c:?} of tile {:?}", b.kind, b.door, (tx, ty));
                }
            }
        }
        // The front door is in the door tile's front row, opening out.
        let f = p.front();
        assert_eq!(p.tile_of(f), b.door);
        assert_eq!(p.at((f.0, f.1 + 1)), Cell::Out);
        assert_eq!(p.doorstep(), (b.door.0, b.door.1 + 1));
        // Every window is in an outer wall the exterior has one in.
        for w in &p.windows {
            assert_eq!(p.at(w.cell), Cell::Wall);
            let (dx, dy) = w.side.step();
            assert_eq!(p.at((w.cell.0 + dx, w.cell.1 + dy)), Cell::Out, "window {w:?} of {:?} at {:?} not in an outer wall", b.kind, b.door);
        }
    }
}

#[test]
fn routes_never_cross_a_wall() {
    for (b, p) in plans() {
        let seen = reach(&p);
        let open: Vec<(i32, i32)> = (0..p.h).flat_map(|y| (0..p.w).map(move |x| (x, y))).filter(|c| seen[(c.1 * p.w + c.0) as usize]).collect();
        for (i, &to) in open.iter().enumerate().step_by(7) {
            let from = open[(i * 13) % open.len()];
            let r = p.route(from, to).unwrap_or_else(|| panic!("no route {from:?} to {to:?} in {:?} at {:?}", b.kind, b.door));
            let mut at = from;
            for c in r {
                assert_eq!((c.0 - at.0).abs() + (c.1 - at.1).abs(), 1);
                assert!(p.walkable(c), "route through {c:?} ({:?}) in {:?}", p.at(c), b.kind);
                at = c;
            }
        }
    }
}

#[test]
fn the_hearth_stands_under_the_chimney_line() {
    for (b, p) in plans() {
        let (Some((cx, _)), Some(h)) = (p.chimney, p.items.iter().find(|i| i.kind == Furn::Hearth)) else { continue };
        // Along the stack's line, or the wall the line meets: within a
        // tile and a half of it across the house.
        let (hx, hy) = h.centre();
        let off = if h.face == Side::S { (hx - cx).abs() } else { 0.0 };
        assert!(off <= 1.5, "{:?} at {:?}: hearth at {:?} for a stack at x {cx}", b.kind, b.door, (hx, hy));
    }
}

// ---- sacred -------------------------------------------------------------

/// Churches and shrines nearest the origin: rarer than houses, so
/// searched for on their own.
fn sacred() -> (World, Vec<Build>) {
    let world = World::new(0xDEAD_BEEF);
    let mut out: Vec<Build> = Vec::new();
    let (mut ch, mut sh) = (0, 0);
    'scan: for r in 0..600i32 {
        for i in -r..=r {
            for (x, y) in [(i, -r), (i, r), (-r, i), (r, i)] {
                if world.get_cached(x, y) != Tile::DoorHouse {
                    continue;
                }
                let Some(b) = crate::world::build_at(x, y, world.seed) else { continue };
                if b.door != (x, y) || !enterable(&b) || out.iter().any(|o| o.door == b.door) {
                    continue;
                }
                match b.kind {
                    BuildKind::Church if ch < 4 => ch += 1,
                    BuildKind::Shrine if sh < 3 => sh += 1,
                    _ => continue,
                }
                out.push(b);
                if ch >= 4 && sh >= 3 {
                    break 'scan;
                }
            }
        }
    }
    (world, out)
}

#[test]
fn churches_and_shrines_are_laid_out_and_walkable() {
    let (world, bs) = sacred();
    assert!(bs.iter().any(|b| b.kind == BuildKind::Church), "no church near the origin");
    assert!(bs.iter().any(|b| b.kind == BuildKind::Shrine), "no shrine near the origin");
    for b in &bs {
        let inp = input_for(&world, b);
        let p = plan(&inp).unwrap();
        let again = plan(&input_for(&World::new(world.seed), b)).unwrap();
        assert_eq!(format!("{p:?}"), format!("{again:?}"), "{:?} at {:?} planned two ways", b.kind, b.door);
        // The footprint: inside the exterior's masses, nothing else.
        for cy in 0..p.h {
            for cx in 0..p.w {
                assert_eq!(p.at((cx, cy)) == Cell::Out, open_ground(b, (cx, cy)), "{:?} at {:?}: cell {:?}", b.kind, b.door, (cx, cy));
            }
        }
        assert_eq!(p.tile_of(p.front()), b.door);
        assert_eq!(p.at((p.front().0, p.front().1 + 1)), Cell::Out);
        let mut clear = Vec::new();
        for o in &p.doors {
            let (dx, dy) = if o.along_x { (0, 1) } else { (1, 0) };
            clear.extend([o.cell, (o.cell.0 + dx, o.cell.1 + dy), (o.cell.0 - dx, o.cell.1 - dy)]);
        }
        let seen = reach(&p);
        let ok = |c: (i32, i32)| c.0 >= 0 && c.1 >= 0 && c.0 < p.w && c.1 < p.h && seen[(c.1 * p.w + c.0) as usize];
        for it in &p.items {
            let rooms: Vec<_> = it.cells().map(|c| p.at(c)).collect();
            assert!(rooms.iter().all(|c| matches!(c, Cell::Floor(_))), "{:?} off the floor in {:?} at {:?}", it.kind, b.kind, b.door);
            assert!(rooms.windows(2).all(|w| w[0] == w[1]), "{:?} across two rooms in {:?}", it.kind, b.kind);
            if it.solid {
                assert!(it.cells().all(|c| !clear.contains(&c)), "{:?} in a doorway of {:?} at {:?}", it.kind, b.kind, b.door);
                let by = it.cells().any(|c| [Side::N, Side::E, Side::S, Side::W].iter().any(|s| ok((c.0 + s.step().0, c.1 + s.step().1))));
                assert!(by, "{:?} at {:?} in {:?} cannot be reached", it.kind, (it.x, it.y), b.kind);
            }
        }
        for (i, r) in p.rooms.iter().enumerate() {
            let (x0, y0, x1, y1) = r.rect;
            assert!((y0..=y1).any(|y| (x0..=x1).any(|x| p.at((x, y)) == Cell::Floor(i as u8) && ok((x, y)))), "{:?} of {:?} unreachable", r.purpose, b.kind);
        }
        for w in &p.windows {
            let (dx, dy) = w.side.step();
            assert_eq!(p.at(w.cell), Cell::Wall);
            assert_eq!(p.at((w.cell.0 + dx, w.cell.1 + dy)), Cell::Out, "window {w:?} of {:?} not in an outer wall", b.kind);
        }
        let has = |k: Furn| p.items.iter().any(|i| i.kind == k);
        if b.kind == BuildKind::Church {
            // A three-tile chapel has room for an altar and a bell; a
            // church for everything.
            let big: &[Furn] = if p.w >= 18 { &[Furn::Altar, Furn::Pew, Furn::Font, Furn::Pulpit, Furn::BellRope] } else { &[Furn::Altar, Furn::BellRope] };
            for &k in big {
                assert!(has(k), "church at {:?} has no {k:?}", b.door);
            }
            assert_eq!(has(Furn::Organ), inp.town >= ORGAN_TOWN, "church at {:?} in a town of {}", b.door, inp.town);
            assert!(p.spots.iter().any(|s| s.act == Act::Stand), "no place for the priest at {:?}", b.door);
            assert!(p.w < 18 || p.spots.iter().any(|s| s.act == Act::Sit), "no seat in the church at {:?}", b.door);
        } else {
            for k in [Furn::Idol, Furn::OfferingTable, Furn::Mat, Furn::ShrineBell] {
                assert!(has(k), "shrine at {:?} has no {k:?}", b.door);
            }
        }
    }
}

// ---- trade ----
/// Every tavern opens now, the village inns behind a rod-shop door
/// included: each has a bar to buy at, a keeper's place behind it, and
/// every piece reachable.
#[test]
fn every_tavern_has_a_reachable_bar_and_keeper() {
    let world = World::new(0xDEAD_BEEF);
    let mut out: Vec<Build> = Vec::new();
    'scan: for r in 0..400i32 {
        for i in -r..=r {
            for (x, y) in [(i, -r), (i, r), (-r, i), (r, i)] {
                if !matches!(world.get_cached(x, y), Tile::DoorHouse | Tile::DoorRod) {
                    continue;
                }
                let Some(b) = crate::world::build_at(x, y, world.seed) else { continue };
                if b.kind != BuildKind::Tavern || b.door != (x, y) || out.iter().any(|o| o.door == b.door) {
                    continue;
                }
                assert!(enterable(&b), "tavern at {:?} ({:?}) cannot be entered", b.door, b.door_tile);
                out.push(b);
                if out.len() >= 5 {
                    break 'scan;
                }
            }
        }
    }
    assert!(out.iter().any(|b| b.door_tile == Tile::DoorRod), "no rod-shop tavern near the origin");
    for b in out {
        let p = plan(&input_for(&world, &b)).unwrap();
        assert!(p.items.iter().any(|i| i.kind == Furn::Bar), "tavern at {:?} has no bar", b.door);
        assert!(p.spots.iter().any(|s| s.act == Act::Work), "tavern at {:?} has no keeper's place", b.door);
        let seen = reach(&p);
        let ok = |c: (i32, i32)| c.0 >= 0 && c.1 >= 0 && c.0 < p.w && c.1 < p.h && seen[(c.1 * p.w + c.0) as usize];
        for it in p.items.iter().filter(|it| it.solid && it.lift == 0.0) {
            let by = it.cells().any(|c| [Side::N, Side::E, Side::S, Side::W].iter().any(|s| {
                let (dx, dy) = s.step();
                ok((c.0 + dx, c.1 + dy))
            }));
            assert!(by, "{:?} at {:?} in the tavern at {:?} cannot be reached", it.kind, (it.x, it.y), b.door);
        }
    }
}
// ---- end trade ----

// ---- placement sense ----

/// Plain houses from several worlds, enough to meet every layout.
fn many_houses() -> Vec<(Build, Plan)> {
    let mut out = Vec::new();
    for seed in [0xDEAD_BEEFu32, 1, 7, 42, 0x00C0_FFEE, 1_168_618_206] {
        let world = World::new(seed);
        let mut per: std::collections::HashMap<String, usize> = Default::default();
        let mut seen = Vec::new();
        'scan: for r in 0..220i32 {
            for i in -r..=r {
                for (x, y) in [(i, -r), (i, r), (-r, i), (r, i)] {
                    if world.get_cached(x, y) != Tile::DoorHouse {
                        continue;
                    }
                    let Some(b) = crate::world::build_at(x, y, world.seed) else { continue };
                    if b.door != (x, y) || seen.contains(&b.door) || !enterable(&b) || !matches!(b.kind, BuildKind::Cottage | BuildKind::LHouse | BuildKind::TwoStorey) {
                        continue;
                    }
                    seen.push(b.door);
                    let n = per.entry(format!("{:?}", b.kind)).or_default();
                    if *n >= 10 {
                        continue;
                    }
                    *n += 1;
                    out.push((b, plan(&input_for(&world, &b)).unwrap()));
                    if per.values().sum::<usize>() >= 30 {
                        break 'scan;
                    }
                }
            }
        }
    }
    out
}

#[test]
fn furniture_goes_where_it_makes_sense() {
    let hs = many_houses();
    let mut layouts: std::collections::HashMap<String, std::collections::HashSet<String>> = Default::default();
    for (b, p) in &hs {
        let (ix0, iy0, ix1, iy1) = (1, 1, p.w - 2, p.h - 2);
        // A layout: each room's purpose and which outer walls it meets.
        let mut sig: Vec<String> = p.rooms.iter().map(|r| format!("{:?}{}{}{}{}", r.purpose, r.rect.0 == ix0, r.rect.1 == iy0, r.rect.2 == ix1, r.rect.3 == iy1)).collect();
        sig.sort();
        layouts.entry(format!("{:?}", b.kind)).or_default().insert(sig.join(","));
        let purpose = |it: &Item| it.cells().find_map(|c| match p.at(c) {
            Cell::Floor(r) => Some(p.rooms[r as usize].purpose),
            _ => None,
        });
        let ground: Vec<&Item> = p.items.iter().filter(|i| i.lift == 0.0).collect();
        for it in &ground {
            let Some(pu) = purpose(it) else { continue };
            assert!(room_allows(it.kind, pu), "{:?} in a {pu:?} of {:?} at {:?}", it.kind, b.kind, b.door);
            if matches!(it.kind, Furn::Pegs | Furn::Boots) {
                assert!(!matches!(pu, Purpose::Bedroom), "{:?} in a bedroom of {:?} at {:?}", it.kind, b.kind, b.door);
            }
            if it.kind.height() != Height::Wall {
                continue;
            }
            for o in &ground {
                if std::ptr::eq(*it, *o) || !it.cells().any(|c| o.covers(c)) {
                    continue;
                }
                assert!(hangs_over(it.kind, o.kind), "{:?} hung over a {:?} in {:?} at {:?}", it.kind, o.kind, b.kind, b.door);
            }
            let (bx, by) = it.face.back().step();
            for c in it.cells() {
                let w = (c.0 + bx, c.1 + by);
                if !it.covers(w) {
                    assert_eq!(p.at(w), Cell::Wall, "{:?} hung off the wall in {:?} at {:?}", it.kind, b.kind, b.door);
                    assert!(!p.windows.iter().any(|x| x.cell == w), "{:?} hung on a window in {:?} at {:?}", it.kind, b.kind, b.door);
                }
            }
        }
    }
    for k in ["Cottage", "LHouse", "TwoStorey"] {
        let n = layouts.get(k).map_or(0, |s| s.len());
        assert!(n >= 3, "only {n} layouts of {k} in {} houses", hs.iter().filter(|h| format!("{:?}", h.0.kind) == k).count());
    }
}

// ---- fishing trade ----

/// Every rod shop and school near the origin: furnished with what it
/// sells from, all of it reachable, and someone behind the counter or
/// the desk in the morning.
#[test]
fn rod_shops_and_schools_have_a_reachable_counter_and_staff() {
    let world = World::new(0xDEAD_BEEF);
    let mut found: Vec<Build> = Vec::new();
    let (mut rods, mut schools) = (0, 0);
    'scan: for v in crate::world::villages_in_rect(-1200, -1200, 1200, 1200, world.seed).into_iter().filter(|v| v.kind != crate::world::VillageKind::Floating) {
        for &b in crate::world::settlement_plan(&v, world.seed).builds() {
            if fishing::shop(&b).is_none() || found.iter().any(|o| o.door == b.door) {
                continue;
            }
            match b.kind {
                BuildKind::RodShop if rods < 5 => rods += 1,
                BuildKind::FishingSchool if schools < 5 => schools += 1,
                _ => continue,
            }
            assert!(enterable(&b), "{:?} at {:?}", b.kind, b.door);
            found.push(b);
            if rods >= 5 && schools >= 5 {
                break 'scan;
            }
        }
    }
    assert!(rods >= 2 && schools >= 2, "{rods} rod shops, {schools} schools");
    for b in found {
        let p = plan(&input_for(&world, &b)).unwrap();
        let seen = reach(&p);
        let ok = |c: (i32, i32)| c.0 >= 0 && c.1 >= 0 && c.0 < p.w && c.1 < p.h && seen[(c.1 * p.w + c.0) as usize];
        for it in p.items.iter().filter(|it| it.solid && it.lift == 0.0) {
            let by = it.cells().any(|c| [Side::N, Side::E, Side::S, Side::W].iter().any(|s| ok((c.0 + s.step().0, c.1 + s.step().1))));
            assert!(by, "{:?} at {:?} in the {:?} at {:?} cannot be reached", it.kind, (it.x, it.y), b.kind, b.door);
        }
        let has = |k: Furn| p.items.iter().any(|i| i.kind == k);
        let (want, who): (&[Furn], Trade) = if b.kind == BuildKind::RodShop {
            (&[Furn::ShopCounter, Furn::TackleShelf, Furn::RodRack], Trade::Shopkeeper)
        } else {
            (&[Furn::TeachDesk, Furn::Chalkboard, Furn::Bench], Trade::Teacher)
        };
        for &k in want {
            assert!(has(k), "{:?} at {:?} has no {k:?}", b.kind, b.door);
        }
        let staff = trade::staff(&p, 11.0);
        let s = staff.iter().find(|s| s.0 == who).unwrap_or_else(|| panic!("{:?} at {:?}: no {who:?}", b.kind, b.door));
        assert!(ok(s.1.cell), "{:?} at {:?}: the {who:?} stands where nobody can get", b.kind, b.door);
        if b.kind == BuildKind::FishingSchool {
            assert!(trade::staff(&p, 10.0).iter().any(|s| s.0 == Trade::Pupil), "school at {:?}: no class at 10:00", b.door);
        }
    }
}
