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
        let notch = crate::world::l_notch(&b);
        for ty in 0..b.h() {
            for tx in 0..b.w() {
                let cut = notch.is_some_and(|(x0, y0, x1, y1)| (x0..=x1).contains(&tx) && (y0..=y1).contains(&ty));
                for k in 0..SUB * SUB {
                    let c = (tx * SUB + k % SUB, ty * SUB + k / SUB);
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
