use super::*;
use crate::world::World;

/// Enterable buildings near the origin of the default world, every kind
/// with a designer represented, nearest first.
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
