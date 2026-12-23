use super::*;
use crate::world::{Dimension, World};
use std::collections::{HashSet, VecDeque};

const SEEDS: [u32; 4] = [0xDEAD_BEEF, 1, 0x5EED_0042, 987_654_321];

fn mines(seed: u32) -> World {
    let mut w = World::new(seed);
    w.dim = Dimension::Mines;
    w
}

/// Walkable cells reached from `from` inside the box, through the real
/// `World::get` (crypt, exits and curios included).
fn flood(w: &World, from: (i32, i32), (x0, y0, x1, y1): (i32, i32, i32, i32)) -> HashSet<(i32, i32)> {
    let mut seen = HashSet::new();
    let mut q = VecDeque::from([from]);
    seen.insert(from);
    while let Some((x, y)) = q.pop_front() {
        for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            let p = (x + dx, y + dy);
            if p.0 < x0 || p.0 > x1 || p.1 < y0 || p.1 > y1 || seen.contains(&p) {
                continue;
            }
            if w.get(p.0, p.1).walkable() {
                seen.insert(p);
                q.push_back(p);
            }
        }
    }
    seen
}

#[test]
fn hubs_exits_crypt_and_ore_are_all_reachable() {
    for seed in SEEDS {
        let w = mines(seed);
        let (r0, r1) = (-3, 3);
        let bx = (r0 * REGION, r0 * REGION, (r1 + 1) * REGION - 1, (r1 + 1) * REGION - 1);
        let h0 = hub(0, 0, seed);
        assert!(w.get(h0.x, h0.y).walkable(), "seed {seed}: hub centre blocked");
        let reach = flood(&w, (h0.x, h0.y), bx);
        // Every hub of an inner region.
        for ry in r0 + 1..r1 {
            for rx in r0 + 1..r1 {
                let hb = hub(rx, ry, seed);
                assert!(reach.contains(&(hb.x, hb.y)), "seed {seed}: hub {hb:?} cut off");
            }
        }
        // The crypt doors' thresholds.
        assert!(reach.contains(&(0, 4)) && reach.contains(&(22, 3)), "seed {seed}: crypt cut off");
        // Lanes are walkable and reached; ore can be worked from reached floor.
        let (mut ore, mut margin) = (0, 0);
        for y in (r0 + 1) * REGION..r1 * REGION {
            for x in (r0 + 1) * REGION..r1 * REGION {
                let t = w.get(x, y);
                if lane_at(x, y, seed) && t.walkable() {
                    assert!(reach.contains(&(x, y)), "seed {seed}: lane {x},{y} cut off");
                }
                assert!(!t.walkable() || reach.contains(&(x, y)), "seed {seed}: walkable {x},{y} {t:?} unreachable");
                let by = [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().any(|(dx, dy)| reach.contains(&(x + dx, y + dy)));
                if matches!(t, Tile::CaveWall | Tile::OreRock | Tile::Stalactite) && by {
                    margin += 1;
                }
                if t == Tile::OreRock {
                    ore += 1;
                    assert!(by, "seed {seed}: ore at {x},{y} unreachable");
                }
            }
        }
        let f = ore as f32 / margin as f32;
        assert!((0.06..0.40).contains(&f), "seed {seed}: ore {ore} of {margin} wall faces");
    }
}

#[test]
fn every_exit_lands_on_open_floor_tied_to_the_mine() {
    let mut n = 0;
    for seed in SEEDS {
        let w = mines(seed);
        for ry in -12..12 {
            for rx in -12..12 {
                for (ax, ay) in exits_in(rx, ry, seed) {
                    n += 1;
                    assert_eq!(w.get(ax, ay), Tile::MineExit);
                    let below = (ax, ay + 1);
                    assert!(w.get(below.0, below.1).walkable(), "seed {seed}: exit {ax},{ay} walled in");
                    let hb = hub(rx, ry, seed);
                    let pad = REGION;
                    let reach = flood(&w, below, (ax.min(hb.x) - pad, ay.min(hb.y) - pad, ax.max(hb.x) + pad, ay.max(hb.y) + pad));
                    assert!(reach.contains(&(hb.x, hb.y)), "seed {seed}: exit {ax},{ay} not tied to hub {hb:?}");
                }
            }
        }
    }
    assert!(n > 0, "no exits found to test");
}

#[test]
fn rails_join_up_and_every_feature_turns_up() {
    let seed = 0xDEAD_BEEF;
    let w = mines(seed);
    let mut kinds = HashSet::new();
    let (mut rails, mut timbers) = (0, 0);
    for y in -160..160 {
        for x in -160..160 {
            kinds.insert(feature_at(x, y, seed));
            timbers += timber_at(x, y, seed).is_some() as usize;
            if let Some(b) = rail_at(x, y, seed) {
                rails += 1;
                for (bit, dx, dy, back) in [(1u8, 0, -1, 4u8), (2, 1, 0, 8), (4, 0, 1, 1), (8, -1, 0, 2)] {
                    if b & bit != 0 {
                        let o = rail_at(x + dx, y + dy, seed).unwrap_or(0);
                        assert!(o & back != 0, "rail {x},{y} points at {},{} which does not point back", x + dx, y + dy);
                    }
                }
                let t = w.get(x, y);
                assert!(t.walkable() || t == Tile::MineExit, "rail on a blocked cell {x},{y}: {t:?}");
            }
        }
    }
    use Feature::*;
    for f in [Rock, Gallery, Drift, Crawl, Collapse, Cavern, Junction, Grotto, Camp, Pool, Stream, Shaft, Crypt] {
        assert!(kinds.contains(&f), "no {f:?} in 320x320");
    }
    assert!(rails > 200 && timbers > 50, "{rails} rails, {timbers} timber sets");
}

#[test]
fn the_plan_is_the_same_from_any_side() {
    // Built in a different order, region by region, the tiles agree.
    let seed = 77;
    let a: Vec<Tile> = (-40..40).flat_map(|y| (-40..40).map(move |x| tile_at(x, y, seed))).collect();
    CACHE.lock().unwrap().take();
    LAST.with(|l| l.borrow_mut().clear());
    let mut b = vec![Tile::Grass; a.len()];
    for y in (-40..40).rev() {
        for x in (-40..40).rev() {
            b[((y + 40) * 80 + x + 40) as usize] = tile_at(x, y, seed);
        }
    }
    assert!(a == b);
}
