//! The trade buildings from inside: the mill's round wall and floor, the
//! smithy's cinder floor, and the people at work (`staff_folk`), dressed
//! and posed for their trade.

use super::*;
use crate::interior::Trade;

/// Who is at work in a trade building at `hour`, as the renderer draws
/// them. Empty for a house.
pub fn staff_folk(plan: &Plan, hour: f32) -> Vec<Indoor> {
    crate::interior::trade::staff(plan, hour)
        .into_iter()
        .map(|(tr, s, who)| {
            let at = (plan.origin.0 as f32 + s.at.0, plan.origin.1 as f32 + s.at.1);
            let w = Walker {
                who,
                fig: 0,
                kind: crate::wayfarer::Kind::Resident,
                tile: (at.0.floor() as i32, at.1.floor() as i32),
                pos: at,
                face: s.face,
                walked: 0.0,
                moving: false,
                home: None,
                chore: 0,
            };
            Indoor { w, act: s.act, at, face: s.face, trade: Some(tr) }
        })
        .collect()
}

/// Put someone in their trade's clothes, with the tool going.
pub(super) fn dress(fo: &mut Folk, tr: Trade, who: u64, wave: f32) {
    let ph = (who % 997) as f32 * 0.37;
    match tr {
        Trade::Smith | Trade::Striker => {
            fo.apron = Some(LEATHER);
            fo.hat = Hat::None;
            fo.skirt = 0;
            fo.scarf = None;
            fo.glasses = false;
            if tr == Trade::Smith {
                // Cropped and dark: a bald head is lost against the brick.
                fo.cut = Cut::Crop;
                fo.hair = if who & 4 == 0 { [0.12, 0.09, 0.07] } else { [0.20, 0.13, 0.08] };
                fo.beard = 2;
                fo.build = 1.12;
                fo.kit = Kit::Hammer;
                fo.work = wave * 4.2 + ph;
                // A linen shirt under the leather, sleeves rolled: the
                // apron reads against it, and he against the soot.
                fo.tunic = [0.80, 0.74, 0.62];
                fo.trouser = [0.36, 0.30, 0.26];
            } else {
                // Pumping in time with the bellows' own puff.
                fo.kit = Kit::Wares;
                fo.work = wave * 1.4;
                fo.beard = 0;
                fo.tall *= 0.94;
            }
        }
        Trade::Keeper => {
            fo.apron = Some(LINEN);
            fo.hat = Hat::None;
            fo.kit = Kit::Wares;
            fo.work = wave * 1.1 + ph;
        }
        Trade::Cook => {
            fo.apron = Some(LINEN);
            fo.hat = Hat::Toque;
            fo.kit = Kit::Ladle;
            fo.work = wave * 1.6 + ph;
        }
        Trade::Musician => {
            fo.hat = Hat::Cap;
            fo.hat_rgb = [0.52, 0.22, 0.18];
            fo.scarf = Some([0.78, 0.58, 0.22]);
        }
        Trade::Patron => {}
        Trade::Miller => {
            // A blue smock and a dark cap, only dusted: all white, he was
            // lost against the limewash and the sacks.
            fo.apron = Some(LINEN);
            fo.hat = Hat::Cap;
            fo.hat_rgb = [0.22, 0.20, 0.19];
            fo.tunic = mix([0.24, 0.33, 0.50], [0.86, 0.84, 0.78], 0.12);
            fo.trouser = [0.30, 0.25, 0.20];
            fo.hair = mix(fo.hair, [0.86, 0.84, 0.78], 0.20);
            fo.skirt = 0;
        }
        // ---- fishing trade ----
        Trade::Shopkeeper => {
            // A green baize apron over a waistcoat, sleeves gartered.
            fo.apron = Some([0.22, 0.36, 0.26]);
            fo.hat = Hat::None;
            fo.kit = Kit::Wares;
            fo.work = wave * 0.9 + ph;
            fo.tunic = [0.78, 0.76, 0.68];
            fo.glasses = who & 2 == 0;
        }
        Trade::Teacher => {
            // Tweed and a cap, the school's blue scarf.
            fo.hat = Hat::Cap;
            fo.hat_rgb = [0.36, 0.30, 0.22];
            fo.tunic = [0.44, 0.38, 0.28];
            fo.trouser = [0.28, 0.25, 0.22];
            fo.scarf = Some([0.24, 0.40, 0.62]);
            fo.glasses = true;
            fo.apron = None;
            fo.skirt = 0;
        }
        Trade::Pupil => {
            fo.tall *= 0.86;
            fo.beard = 0;
            fo.scarf = Some([0.24, 0.40, 0.62]);
        }
    }
}

/// The fiddle under the musician's chin and the bow going over it.
pub(super) fn fiddle<SH, G>(s: &Site<'_, SH, G>, t: &mut Mesh, fo: &Folk, wave: f32)
where
    SH: Fn(V3, [f32; 3], f32) -> [f32; 3],
    G: Fn(f32, f32) -> f32,
{
    let ps = Site { turn: fo.face, ..*s };
    let y = fo.tall * 0.62 - 0.25 * fo.tall / FOLK_H;
    let body = [0.58, 0.30, 0.14];
    ps.bx(t, [-0.16, y - 0.03, 0.06], [-0.04, y + 0.02, 0.14], body);
    ps.limb(t, [-0.04, y, 0.10], [0.08, y + 0.05, 0.12], 0.6, [0.18, 0.12, 0.08]);
    let b = 0.06 * (wave * 5.0).sin();
    ps.limb(t, [-0.20 + b, y + 0.06, 0.16], [0.02 + b, y - 0.06, 0.16], 0.5, [0.80, 0.74, 0.60]);
}

/// The inner face of the walls: a smithy's bare brick, black with soot
/// toward the head; anything else as it was.
pub(super) fn finish(plan: &Plan, finish: [f32; 3], sh: &Shell) -> [f32; 3] {
    match plan.kind {
        crate::world::BuildKind::Blacksmith => mix(sh.wall, [0.20, 0.17, 0.15], 0.35),
        _ => finish,
    }
}

/// A smithy's floor: beaten earth gone black, cinders and scale in it,
/// darker round the forge.
pub(super) fn cinder<SH, G>(s: &Site<'_, SH, G>, t: &mut Mesh, r: (f32, f32, f32, f32), plan: &Plan, rs: u32)
where
    SH: Fn(V3, [f32; 3], f32) -> [f32; 3],
    G: Fn(f32, f32) -> f32,
{
    let (x0, z0, x1, z1) = r;
    let up = V3::new(0.0, 1.0, 0.0);
    let quad = |t: &mut Mesh, a: f32, b: f32, c: f32, d: f32, y: f32, col: [f32; 3]| {
        s.face(t, [[a, y, b], [c, y, b], [c, y, d], [a, y, d]], up, col, false);
    };
    let earth = jit([0.25, 0.21, 0.18], plan.origin.0, plan.origin.1, rs ^ 0x51, 0.06);
    quad(t, x0, z0, x1, z1, 0.004, earth);
    let area = (x1 - x0) * (z1 - z0);
    // Trodden patches, lighter and darker.
    for i in 0..(area * 9.0) as i32 {
        let (px, pz) = (x0 + (x1 - x0) * r01(i, 0, rs ^ 0x52), z0 + (z1 - z0) * r01(i, 1, rs ^ 0x52));
        let rr = 0.06 + 0.12 * r01(i, 2, rs ^ 0x52);
        let c = jit(earth, i, 3, rs ^ 0x53, 0.22);
        quad(t, (px - rr).max(x0), (pz - rr * 0.7).max(z0), (px + rr).min(x1), (pz + rr * 0.7).min(z1), 0.005, c);
    }
    // Cinders and flakes of scale.
    for i in 0..(area * 16.0) as i32 {
        let (px, pz) = (x0 + (x1 - x0) * r01(i, 4, rs ^ 0x54), z0 + (z1 - z0) * r01(i, 5, rs ^ 0x54));
        let rr = 0.006 + 0.010 * r01(i, 6, rs ^ 0x54);
        let c = if r01(i, 7, rs ^ 0x54) < 0.3 { [0.36, 0.30, 0.28] } else { [0.08, 0.07, 0.07] };
        quad(t, px - rr, pz - rr, px + rr, pz + rr, 0.006, c);
    }
}

/// The mill's meal floor: boards inside the round wall, and the wall
/// itself in facets, standing full height on the far side of the tower
/// and cut to a stub on the near, a door through it and two deep slits.
pub(super) fn round<SH, G>(s: &Site<'_, SH, G>, t: &mut Mesh, plan: &Plan, sh: &Shell, top: f32, night: f32)
where
    SH: Fn(V3, [f32; 3], f32) -> [f32; 3],
    G: Fn(f32, f32) -> f32,
{
    let k = 1.0 / SUB as f32;
    let ((mx, my), rr) = crate::interior::trade::mill_round(plan.w / SUB, plan.h / SUB);
    let (cx, cz, ro) = (mx * k, my * k, rr * k);
    let ri = ro - k;
    let up = V3::new(0.0, 1.0, 0.0);
    let pt0 = |a: f32, r: f32| (cx + a.cos() * r, cz + a.sin() * r);
    // Boards, clipped row by row to the circle.
    let rs = plan.key ^ 0x2E11;
    let wood = jit([0.52, 0.40, 0.27], plan.origin.0, plan.origin.1, rs ^ 0x11, 0.06);
    let quad = |t: &mut Mesh, a: f32, b: f32, c: f32, d: f32, y: f32, col: [f32; 3]| {
        s.face(t, [[a, y, b], [c, y, b], [c, y, d], [a, y, d]], up, col, false);
    };
    let bw = 0.105;
    let rows = ((2.0 * ri) / bw).ceil() as i32;
    for j in 0..rows {
        let za = cz - ri + j as f32 * bw;
        let zb = (za + bw).min(cz + ri);
        let dz = ((za + zb) * 0.5 - cz).abs();
        if dz >= ri {
            continue;
        }
        let half = (ri * ri - dz * dz).sqrt() + 0.02;
        let (x0, x1) = (cx - half, cx + half);
        quad(t, x0, za, x1, zb, 0.002, sc(wood, 0.45));
        let mut x = x0 - r01(j, 0, rs ^ 0x12) * 0.6;
        let mut n = 0;
        while x < x1 {
            let len = 0.45 + 0.55 * r01(j, n, rs ^ 0x13);
            let (a, b) = (x.max(x0), (x + len).min(x1));
            if b - a > 0.02 {
                let c = jit(wood, j * 31 + n, 7, rs ^ 0x14, 0.10);
                quad(t, a + 0.006, za + 0.006, b - 0.006, zb - 0.004, 0.004, c);
            }
            x += len;
            n += 1;
        }
    }
    // The plinth the tower stands on, round its foot.
    for i in 0..24 {
        let a0 = i as f32 * TAU / 24.0;
        let a1 = (i + 1) as f32 * TAU / 24.0;
        let (p0, p1) = (pt0(a0, ro * 1.10), pt0(a1, ro * 1.10));
        let (q0, q1) = (pt0(a0, ro), pt0(a1, ro));
        let am = (a0 + a1) * 0.5;
        s.face(t, [[q0.0, 0.10, q0.1], [q1.0, 0.10, q1.1], [p1.0, 0.10, p1.1], [p0.0, 0.10, p0.1]], up, sc(sh.wall, 0.82), false);
        s.face(t, [[p0.0, 0.10, p0.1], [p1.0, 0.10, p1.1], [p1.0, -0.4, p1.1], [p0.0, -0.4, p0.1]], V3::new(am.cos(), 0.0, am.sin()), sc(sh.wall, 0.70), true);
    }
    // The front door's threshold, through the thickness of the wall.
    let f = plan.front();
    let (dx, dz) = (f.0 as f32 * k, f.1 as f32 * k);
    let doorx = dx + k * 0.5;
    quad(t, dx, dz - k, dx + k, dz + k, 0.006, mix(sh.wall, [0.5, 0.5, 0.5], 0.3));
    // The wall, in facets.
    let finish = mix(sh.wall, CREAM, 0.50);
    let section = mix(sc(sh.wall, 0.42), [0.16, 0.12, 0.10], 0.3);
    let n = 28;
    let pt = |a: f32, r: f32| (cx + a.cos() * r, cz + a.sin() * r);
    let (wsill, whead) = (0.62, 1.18);
    for i in 0..n {
        let a0 = i as f32 * TAU / n as f32;
        let a1 = (i + 1) as f32 * TAU / n as f32;
        let am = (a0 + a1) * 0.5;
        let (o0, o1) = (pt(a0, ro), pt(a1, ro));
        let (i0, i1) = (pt(a0, ri), pt(a1, ri));
        // Through the door: no wall where the passage is.
        let (mx2, _) = pt(am, (ro + ri) * 0.5);
        if am.sin() > 0.5 && (mx2 - doorx).abs() < k * 0.75 {
            continue;
        }
        let far = am.cos() + am.sin() < -0.25;
        let h = if far { top } else { STUB };
        let inward = V3::new(-am.cos(), 0.0, -am.sin());
        let outward = V3::new(am.cos(), 0.0, am.sin());
        // A deep slit in the far wall, two of them, rolled per mill.
        let slit = far && (i == (n * 5 / 8 + (plan.key % 2) as usize) || i == (n * 7 / 8 - 1));
        let col = jit(finish, i as i32, 0, 0x7A01, 0.05);
        if slit {
            s.face(t, [[i0.0, wsill, i0.1], [i1.0, wsill, i1.1], [i1.0, 0.0, i1.1], [i0.0, 0.0, i0.1]], inward, col, true);
            s.face(t, [[i0.0, h, i0.1], [i1.0, h, i1.1], [i1.0, whead, i1.1], [i0.0, whead, i0.1]], inward, col, true);
            // The reveal going back to the glass, and the glass.
            let day = 1.0 - night;
            let glass = mix([0.06, 0.08, 0.16], [0.56, 0.71, 0.88], day);
            let g = |p: (f32, f32), r: f32| (p.0 + (p.0 - cx) * r, p.1 + (p.1 - cz) * r);
            let (g0, g1) = (g(i0, 0.10), g(i1, 0.10));
            let ins = 0.25;
            let (q0, q1) = ((i0.0 + (i1.0 - i0.0) * ins, i0.1 + (i1.1 - i0.1) * ins), (i0.0 + (i1.0 - i0.0) * (1.0 - ins), i0.1 + (i1.1 - i0.1) * (1.0 - ins)));
            let (r0, r1) = ((g0.0 + (g1.0 - g0.0) * ins, g0.1 + (g1.1 - g0.1) * ins), (g0.0 + (g1.0 - g0.0) * (1.0 - ins), g0.1 + (g1.1 - g0.1) * (1.0 - ins)));
            s.face(t, [[i0.0, whead, i0.1], [q0.0, whead, q0.1], [q0.0, wsill, q0.1], [i0.0, wsill, i0.1]], inward, col, true);
            s.face(t, [[q1.0, whead, q1.1], [i1.0, whead, i1.1], [i1.0, wsill, i1.1], [q1.0, wsill, q1.1]], inward, col, true);
            s.face(t, [[q0.0, wsill, q0.1], [q1.0, wsill, q1.1], [r1.0, wsill, r1.1], [r0.0, wsill, r0.1]], up, sc(col, 0.9), false);
            t.quad([s.p(r0.0, whead, r0.1), s.p(r1.0, whead, r1.1), s.p(r1.0, wsill, r1.1), s.p(r0.0, wsill, r0.1)], glass);
            if day > 0.2 {
                let (f0, f1) = ((q0.0 - (q0.0 - cx) * 0.5, q0.1 - (q0.1 - cz) * 0.5), (q1.0 - (q1.0 - cx) * 0.5, q1.1 - (q1.1 - cz) * 0.5));
                t.quad_blend([s.p(q0.0, 0.007, q0.1), s.p(q1.0, 0.007, q1.1), s.p(f1.0, 0.007, f1.1), s.p(f0.0, 0.007, f0.1)], [1.0, 0.94, 0.80], 0.10 * day);
            }
        } else {
            s.face(t, [[i0.0, h, i0.1], [i1.0, h, i1.1], [i1.0, 0.0, i1.1], [i0.0, 0.0, i0.1]], inward, col, true);
            if far && h > 0.5 {
                // Damp at the foot.
                s.face(t, [[i0.0, 0.10, i0.1], [i1.0, 0.10, i1.1], [i1.0, 0.0, i1.1], [i0.0, 0.0, i0.1]], inward, sc(col, 0.80), true);
            }
        }
        s.face(t, [[o0.0, h, o0.1], [o1.0, h, o1.1], [o1.0, -0.5, o1.1], [o0.0, -0.5, o0.1]], outward, sh.wall, true);
        s.face(t, [[o0.0, h, o0.1], [o1.0, h, o1.1], [i1.0, h, i1.1], [i0.0, h, i0.1]], up, jit(section, i as i32, 1, 0x7A02, 0.06), false);
        if far {
            // The first floor's joists, cut, at the wall head.
            let (j0, j1) = (pt(am - 0.03, ri), pt(am + 0.03, ri));
            let (j2, j3) = (pt(am + 0.03, ri - 0.12), pt(am - 0.03, ri - 0.12));
            s.face(t, [[j0.0, top, j0.1], [j1.0, top, j1.1], [j2.0, top, j2.1], [j3.0, top, j3.1]], up, [0.30, 0.20, 0.13], false);
            s.face(t, [[j3.0, top, j3.1], [j2.0, top, j2.1], [j2.0, top - 0.10, j2.1], [j3.0, top - 0.10, j3.1]], inward, [0.26, 0.17, 0.11], true);
        }
    }
}
