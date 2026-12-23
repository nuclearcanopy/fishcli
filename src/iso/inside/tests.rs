//! Stills of interiors, for looking at. See docs/context/interiors.md.

use super::*;
use crate::interior::Act;

fn sun_at(hour: f32) -> (f32, f32, f32) {
    let secs = (hour.rem_euclid(24.0) * 360.0) as u64;
    let (c, a, g) = crate::gametime::sun_light(secs);
    let ch = |c: u8| (255.0 + (c as f32 - 255.0) * a.clamp(0.0, 1.0)) / 255.0 * g.clamp(0.05, 2.0);
    (ch(c.0), ch(c.1), ch(c.2))
}

/// The `nth` nearest enterable building of `kind` (a `BuildKind` name)
/// to the origin.
pub(crate) fn find_kind(world: &World, kind: &str, nth: usize) -> Option<crate::world::Build> {
    let mut seen = Vec::new();
    for r in 0..600i32 {
        for i in -r..=r {
            for (x, y) in [(i, -r), (i, r), (-r, i), (r, i)] {
                // ---- trade ---- a tavern's DoorRod opens too.
                if !matches!(world.get_cached(x, y), Tile::DoorHouse | Tile::DoorRod) {
                    continue;
                }
                let Some(b) = crate::world::build_at(x, y, world.seed) else { continue };
                if b.door != (x, y) || format!("{:?}", b.kind) != kind || seen.contains(&b.door) || !crate::interior::enterable(&b) {
                    continue;
                }
                seen.push(b.door);
                if seen.len() > nth {
                    return Some(b);
                }
            }
        }
    }
    None
}

/// A house from inside. `FISHCLI_KIND` (default Cottage), `FISHCLI_NTH`
/// (which of them, nearest first), `FISHCLI_HOUR`, `FISHCLI_FOCUS`
/// (0..1, the zoom and blur), `FISHCLI_AT=dx,dy` (player cell from the
/// middle of the plan), into `FISHCLI_DUMP/FISHCLI_NAME.ppm`.
#[test]
#[ignore]
fn dump_interior() {
    let env = |k: &str| std::env::var(k).ok();
    let seed = env("FISHCLI_SEED").and_then(|s| s.parse().ok()).unwrap_or(0xDEAD_BEEF);
    let world = World::new(seed);
    let kind = env("FISHCLI_KIND").unwrap_or_else(|| "Cottage".into());
    let nth = env("FISHCLI_NTH").and_then(|s| s.parse().ok()).unwrap_or(0);
    let hour: f32 = env("FISHCLI_HOUR").and_then(|s| s.parse().ok()).unwrap_or(13.0);
    let focus: f32 = env("FISHCLI_FOCUS").and_then(|s| s.parse().ok()).unwrap_or(1.0);
    // FISHCLI_DOOR=x,y: the building with its door there, anywhere.
    let at_door = env("FISHCLI_DOOR").and_then(|s| {
        let v: Vec<i32> = s.split(',').filter_map(|t| t.trim().parse().ok()).collect();
        crate::world::build_at(*v.first()?, *v.get(1)?, seed)
    });
    let b = at_door.or_else(|| find_kind(&world, &kind, nth)).expect("no such building near the origin");
    let t0 = std::time::Instant::now();
    let plan = crate::interior::plan_for(&world, &b).unwrap();
    eprintln!("plan in {:.2} ms", t0.elapsed().as_secs_f64() * 1000.0);
    eprintln!("{kind} #{nth} at {:?} door {:?}, {}x{} cells, household {}, chimney {:?}", (b.x0, b.y0), b.door, plan.w, plan.h, plan.household, plan.chimney);
    for r in &plan.rooms {
        eprintln!("  room {:?} {:?} {:?}", r.purpose, r.rect, r.floor);
    }
    for it in &plan.items {
        eprintln!("  {:?} at {},{} {}x{} face {:?} lift {}", it.kind, it.x, it.y, it.w, it.h, it.face, it.lift);
    }
    // The plan as text: walls, doorways, windows, and solid pieces by
    // the first letter of their kind.
    for y in 0..plan.h {
        let row: String = (0..plan.w)
            .map(|x| {
                let c = (x, y);
                match plan.at(c) {
                    crate::interior::Cell::Out => ' ',
                    crate::interior::Cell::Wall if plan.windows.iter().any(|w| w.cell == c) => 'o',
                    crate::interior::Cell::Wall => '#',
                    crate::interior::Cell::Gap => '+',
                    crate::interior::Cell::Floor(_) => match plan.items.iter().find(|i| i.covers(c) && i.solid && i.lift == 0.0) {
                        Some(i) => format!("{:?}", i.kind).chars().next().unwrap(),
                        None => '.',
                    },
                }
            })
            .collect();
        eprintln!("  |{row}|");
    }
    // The player, off the middle of the plan on the nearest open cell.
    let off: Vec<i32> = env("FISHCLI_AT").map(|s| s.split(',').map(|t| t.trim().parse().unwrap()).collect()).unwrap_or(vec![0, 1]);
    let want = (plan.w / 2 + off[0], plan.h / 2 + off[1]);
    let mut cells: Vec<(i32, i32)> = (0..plan.h).flat_map(|y| (0..plan.w).map(move |x| (x, y))).filter(|&c| plan.walkable(c)).collect();
    cells.sort_by_key(|c| (c.0 - want.0).pow(2) + (c.1 - want.1).pow(2));
    let mid = Plan::mid(cells[0]);
    let pos = (plan.origin.0 as f32 + mid.0, plan.origin.1 as f32 + mid.1);
    let player = (pos.0.floor() as i32, pos.1.floor() as i32);
    let slide = (pos.0 - player.0 as f32 - 0.5, pos.1 - player.1 as f32 - 0.5);
    // The household where the hour has them.
    let night = !(6.0..21.0).contains(&hour);
    let mut folk = [None; FOLK_MAX];
    let mut used = vec![false; plan.spots.len()];
    for k in 0..plan.household.min(6) as usize {
        let order: &[Act] = if night { &[Act::Sleep] } else { &[Act::Cook, Act::Sit, Act::Work, Act::Stand] };
        let pick = (0..order.len()).map(|j| order[(j + k) % order.len()]).find_map(|a| (0..plan.spots.len()).find(|&i| !used[i] && plan.spots[i].act == a));
        let Some(si) = pick else { continue };
        used[si] = true;
        let s = plan.spots[si];
        let w = crate::wayfarer::Walker {
            who: (0x5157_u64.wrapping_mul(k as u64 + 3) ^ (b.door.0 as u64) << 20) | 1,
            fig: 0,
            kind: crate::wayfarer::Kind::Resident,
            tile: player,
            pos: (0.5, 0.5),
            face: s.face,
            walked: 0.0,
            moving: false,
            home: Some(b.door),
            chore: 0,
        };
        folk[k] = Some(Indoor { w, act: s.act, at: (plan.origin.0 as f32 + s.at.0, plan.origin.1 as f32 + s.at.1), face: s.face, trade: None });
    }
    // ---- sacred ---- nobody lives in a church: its own people.
    if plan.household == 0 {
        eprintln!("  Town of {} buildings", crate::world::settlement_size_at(b.door.0, b.door.1, seed));
        for (k, f) in crate::app::sacred_folk(&plan, b.door, seed, hour).into_iter().take(6).enumerate() {
            folk[k] = Some(f);
        }
    }
    // ---- trade ----
    let mut n = folk.iter().flatten().count();
    for s in &plan.spots {
        eprintln!("  spot {:?} at {:?} cell {:?}", s.act, s.at, s.cell);
    }
    for f in staff_folk(&plan, hour) {
        eprintln!("  staff {:?} {:?} at {:?}", f.trade, f.act, f.at);
        if n < FOLK_MAX {
            folk[n] = Some(f);
            n += 1;
        }
    }
    // ---- end trade ----
    let iv = InsideView { build: b, cut: true, focus, face: (0.0, 1.0), step: 0.0, gait: 0.0, folk };
    let marks = Marks { slide, inside: Some(iv), ..Marks::default() };
    let (w, h) = (1500, 1000);
    // Once to warm the caches the game has warm, then timed.
    let _ = render(&world, player, w, h, sun_at(hour), hour, 7.25, Air::wind(0.2), marks);
    let t0 = std::time::Instant::now();
    let c = render(&world, player, w, h, sun_at(hour), hour, 7.25, Air::wind(0.2), marks);
    eprintln!("frame in {:.1} ms (1500x1000, warm)", t0.elapsed().as_secs_f64() * 1000.0);
    // The same spot from outside, for what being inside costs.
    let out_marks = Marks { slide, ..Marks::default() };
    let t1 = std::time::Instant::now();
    let _ = render(&world, player, w, h, sun_at(hour), hour, 7.25, Air::wind(0.2), out_marks);
    eprintln!("frame outside in {:.1} ms (same spot, zoom 1)", t1.elapsed().as_secs_f64() * 1000.0);
    // ---- indoor highlight ----
    // `FISHCLI_LIT=item:K|person:K|cell:X,Y` lays the hover highlight
    // over the still, `FISHCLI_LIT_FOCUS` the same for the faced piece.
    let mut px = c.px.to_vec();
    let lit = |k: &str| {
        let v = env(k)?;
        let (what, at) = v.split_once(':')?;
        let n: Vec<i32> = at.split(',').filter_map(|t| t.trim().parse().ok()).collect();
        match what {
            "item" => Some(Highlight::Item(n[0] as usize)),
            "person" => Some(Highlight::Person(n[0] as usize)),
            _ => Some(Highlight::Cell((n[0], n[1]))),
        }
    };
    for (k, rgba) in [("FISHCLI_LIT_FOCUS", LIT_FOCUS), ("FISHCLI_LIT", LIT_HOVER)] {
        let Some(l) = lit(k) else { continue };
        let rgba = if matches!(l, Highlight::Cell(_)) { LIT_RING } else { rgba };
        let t = std::time::Instant::now();
        let s = lit_sprite(&world, player, w, h, slide, iv.zoom(), &iv, &[(l, rgba)]);
        eprintln!("{k} {l:?}: sprite in {:.3} ms, {} KB", t.elapsed().as_secs_f64() * 1000.0, s.as_ref().map_or(0, |s| s.px.len() / 1024));
        let Some(s) = s else { continue };
        for y in 0..s.h {
            for x in 0..s.w {
                let (ox, oy) = (s.x + x, s.y + y);
                let i = ((y * s.w + x) * 4) as usize;
                let a = s.px[i + 3] as f32 / 255.0;
                if a == 0.0 || ox < 0 || oy < 0 || ox >= w || oy >= h {
                    continue;
                }
                let o = ((oy * w + ox) * 4) as usize;
                for ch in 0..3 {
                    px[o + ch] = (px[o + ch] as f32 * (1.0 - a) + s.px[i + ch] as f32 * a) as u8;
                }
            }
        }
    }
    let dir = env("FISHCLI_DUMP").unwrap_or_else(|| "/tmp".into());
    let name = env("FISHCLI_NAME").unwrap_or_else(|| "interior".into());
    let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
    out.extend(px.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]));
    std::fs::write(format!("{dir}/{name}.ppm"), out).unwrap();
}
