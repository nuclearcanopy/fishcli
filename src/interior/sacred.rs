//! Designers for the sacred buildings: a parish church and a wayside
//! shrine.
//!
//! A church's plan is the exterior's own (`iso::church`): a west tower,
//! a long nave, a short chancel and a porch over the south door. Cells
//! outside those masses are open ground. The nave is laid out the way a
//! small parish church is: pews either side of a centre aisle facing the
//! altar, the font by the door, the pulpit and lectern at the chancel
//! arch, an organ in a town (a harmonium in a village), and the tower
//! base doing duty as ringing chamber and vestry.
//!
//! Everything is placed in a frame where the tower is at low x (west);
//! a church with its tower at the other end is mirrored, and pieces that
//! must back on a far wall fall back to one when the mirror turns them.
//!
//! A shrine is a plinth under a canopy: its "walls" are the kerb.

use super::*;

/// Buildings in a settlement from which its church has a pipe organ.
/// Hamlets and villages below it make do with a harmonium, or nothing.
pub const ORGAN_TOWN: u32 = 14;
/// Below this a church has no instrument at all.
const HARMONIUM_TOWN: u32 = 6;
/// Height of the sanctuary step.
pub const DAIS_H: f32 = 0.07;

/// Cells with their middle inside `[a, b]` tiles: `lo..=hi`.
fn span(a: f32, b: f32) -> (i32, i32) {
    (((a * SUB as f32) - 0.5).ceil() as i32, ((b * SUB as f32) - 0.5).floor() as i32)
}

/// Cell ranges of a tile rectangle: x0, y0, x1, y1 inclusive.
fn cells_of(r: (f32, f32, f32, f32)) -> (i32, i32, i32, i32) {
    let (x0, x1) = span(r.0, r.2);
    let (y0, y1) = span(r.1, r.3);
    (x0, y0, x1, y1)
}

/// The church's masses, plan-local tiles. A plot too shallow for the
/// exterior's porch still needs a way from the door to the nave, so one
/// is made the porch's width.
fn masses(b: &Build) -> Vec<(f32, f32, f32, f32)> {
    let ch = crate::iso::church(b);
    let mut v = vec![ch.nave, ch.tower];
    v.extend(ch.chancel);
    match ch.porch {
        Some(p) => v.push(p),
        None => {
            let dx = (b.door.0 - b.x0) as f32 + 0.5;
            let r = if ch.along { ch.nave.3 } else { ch.nave.2 };
            v.push((dx - 0.5, r - 0.06, dx + 0.5, b.h() as f32));
        }
    }
    v
}

/// Whether plan cell `c` of church `b` is inside its walls.
pub fn church_mask(b: &Build, c: (i32, i32)) -> bool {
    let (x, z) = Plan::mid(c);
    masses(b).iter().any(|r| x >= r.0 && x <= r.2 && z >= r.1 && z <= r.3)
}

/// The frame the church is laid out in: tower at low x. `flip` mirrors
/// x for a church whose tower stands at the east end.
#[derive(Clone, Copy)]
struct Frame {
    flip: bool,
    w: i32,
}

impl Frame {
    fn x(&self, x: i32) -> i32 {
        if self.flip { self.w - 1 - x } else { x }
    }
    fn side(&self, s: Side) -> Side {
        match (self.flip, s) {
            (true, Side::E) => Side::W,
            (true, Side::W) => Side::E,
            _ => s,
        }
    }
    /// A rectangle given in the frame, as plan cells.
    fn rect(&self, r: (i32, i32, i32, i32)) -> (i32, i32, i32, i32) {
        let (a, b) = (self.x(r.0), self.x(r.2));
        (a.min(b), r.1, a.max(b), r.3)
    }
    /// A plan rectangle, in the frame.
    fn unrect(&self, r: (i32, i32, i32, i32)) -> (i32, i32, i32, i32) {
        self.rect(r)
    }
}

impl Draft<'_> {
    /// `kind` facing `face` (frame side) with its frame top-left at
    /// `(x, y)`, as a `Want::At` in plan cells.
    fn at_f(&self, f: Frame, kind: Furn, x: i32, y: i32, face: Side) -> Want {
        let (a, dp) = kind.size();
        let w = if matches!(face, Side::N | Side::S) { a } else { dp };
        let px = if f.flip { f.w - 1 - (x + w - 1) } else { x };
        Want::At(px, y, f.side(face))
    }

    /// A piece of any size, placed exactly: a runner, a dais.
    fn sized(&mut self, kind: Furn, room: usize, r: (i32, i32, i32, i32), face: Side) -> Option<usize> {
        let mut it = self.item(kind, r.0, r.1, face);
        it.w = r.2 - r.0 + 1;
        it.h = r.3 - r.1 + 1;
        self.put(it, Some(room)).then(|| self.items.len() - 1)
    }
}

pub fn church(d: &mut Draft) {
    let b = d.inp.build;
    let ch = crate::iso::church(&b);
    // ---- the shell: the exterior's masses, walled round ----
    let inside: Vec<bool> = (0..d.h).flat_map(|y| (0..d.w).map(move |x| (x, y))).map(|c| church_mask(&b, c)).collect();
    let (w, h) = (d.w, d.h);
    let mask = |c: (i32, i32)| c.0 >= 0 && c.1 >= 0 && c.0 < w && c.1 < h && inside[(c.1 * w + c.0) as usize];
    for y in 0..h {
        for x in 0..w {
            let v = if !mask((x, y)) {
                Cell::Out
            } else if (-1..=1).any(|dy| (-1..=1).any(|dx| !mask((x + dx, y + dy)))) {
                Cell::Wall
            } else {
                Cell::Floor(0)
            };
            d.set((x, y), v);
        }
    }
    let door = d.front();
    d.set(door, Cell::Gap);
    if !ch.along {
        // Every plot the generator gives a church is wider than deep;
        // a deep one gets the same masses and a plain arrangement.
        return plain(d);
    }
    let f = Frame { flip: ch.tower.0 > ch.nave.0, w };
    let nave = f.unrect(cells_of(ch.nave));
    let tower = f.unrect(cells_of(ch.tower));
    let chancel = ch.chancel.map(|r| f.unrect(cells_of(r)));
    let porch = masses(&b)[masses(&b).len() - 1];
    let porch = f.unrect(cells_of(porch));
    let dc = f.x(door.0);
    // The nave's middle row: the aisle.
    let ar = (((ch.nave.1 + ch.nave.3) * 0.5) * SUB as f32).floor() as i32;
    // Inner floor of the nave, in the frame.
    let (nx0, ny0, nx1, ny1) = (tower.2 + 1, nave.1 + 1, nave.2 - 1, nave.3 - 1);

    // ---- partitions ----
    // The tower arch: the tower's east wall, open three cells wide on
    // the aisle.
    d.wall_x(f.x(tower.2), tower.1 + 1, tower.3 - 1, ar - 1, 3);
    // The south door, where the porch meets the nave wall.
    for x in porch.0 + 1..=porch.2 - 1 {
        let c = (f.x(x), nave.3);
        if x == dc {
            d.set(c, Cell::Gap);
            d.doors.push(Opening { cell: c, along_x: true, front: false });
        } else {
            d.set(c, Cell::Wall);
        }
    }

    // ---- windows: lancets where the wall builder puts them ----
    // The nave's north wall keeps every other one from the altar end,
    // and never the westmost, so there is wall for the organ, the hymn
    // board and the banners; the exterior never shows that face, only
    // its light at night.
    let mut north: Vec<(i32, i32)> = Vec::new();
    for (side, (u, v)) in crate::iso::lancets(&b) {
        let cx = ((u * SUB as f32).floor() as i32).clamp(0, w - 1);
        let cy = ((v * SUB as f32).floor() as i32).clamp(0, h - 1);
        let c = match side {
            Side::N => (cx, span(v, v + 1.0).0),
            Side::S => (cx, span(v - 1.0, v).1),
            Side::W => (span(u, u + 1.0).0, cy),
            Side::E => (span(u - 1.0, u).1, cy),
        };
        let (ox, oy) = side.step();
        let (ix, iy) = side.back().step();
        if d.at(c) != Cell::Wall || d.at((c.0 + ox, c.1 + oy)) != Cell::Out || !matches!(d.at((c.0 + ix, c.1 + iy)), Cell::Floor(_)) {
            continue;
        }
        if d.windows.iter().any(|w| w.cell == c) {
            continue;
        }
        if side == Side::N && c.1 == nave.1 {
            north.push(c);
            continue;
        }
        d.windows.push(Window { side, cell: c });
    }
    north.sort_by_key(|c| -f.x(c.0));
    let nn = north.len();
    for (i, c) in north.into_iter().enumerate() {
        if i % 2 == 0 && (i + 1 < nn || nn == 1) {
            d.windows.push(Window { side: Side::N, cell: c });
        }
    }

    // ---- rooms ----
    let nv = d.room(f.rect((nx0, ny0, nx1, ny1)), Purpose::Nave, FloorMat::Flags);
    let tw = d.room(f.rect((tower.0 + 1, tower.1 + 1, tower.2 - 1, tower.3 - 1)), Purpose::TowerBase, FloorMat::Flags);
    let cr = chancel.map(|c| (nave.2, c.1 + 1, c.2 - 1, c.3 - 1));
    let cn = cr.map(|r| d.room(f.rect(r), Purpose::Chancel, FloorMat::Brick));
    // A chapel's porch can be nothing but its two doorways.
    let pr = (porch.3 - 1 > nave.3).then(|| d.room(f.rect((porch.0 + 1, nave.3 + 1, porch.2 - 1, porch.3 - 1)), Purpose::Porch, FloorMat::Flags));
    // The nave's east wall cells beside a missing chancel, and the
    // arch column, are nave floor.
    let town = d.inp.town;

    // ---- the sanctuary ----
    let (alt_room, alt_x) = match (cn, cr) {
        (Some(c), Some(r)) => (c, r.2),
        _ => (nv, nx1),
    };
    d.place_any(Furn::Altar, alt_room, &[d.at_f(f, Furn::Altar, alt_x, ar - 1, Side::W), Want::Wall(f.side(Side::E)), Want::AnyWall]);
    if let (Some(c), Some(r)) = (cn, cr) {
        // The step under everything east of the arch.
        let dais = f.rect((r.0 + 1, r.1, r.2, r.3));
        d.sized(Furn::Dais, c, dais, f.side(Side::W));
        // Standard candlesticks either side of the altar.
        for y in [ar - 2, ar + 2] {
            let wn = d.at_f(f, Furn::CandleStand, alt_x, y, Side::W);
            d.place(Furn::CandleStand, c, wn);
        }
        // The communion rail across the arch, open in the middle.
        for y in [r.1, r.3] {
            let wn = d.at_f(f, Furn::AltarRail, r.0, y, Side::W);
            d.place(Furn::AltarRail, c, wn);
        }
    }

    // ---- the nave ----
    // The runner down the aisle, west door of the tower arch to the
    // chancel step.
    d.sized(Furn::Runner, nv, f.rect((nx0, ar, nx1, ar)), f.side(Side::E));
    // Pulpit on the north side of the arch, lectern on the south.
    // A chapel too narrow for a pulpit is preached to from the lectern.
    if nx1 - nx0 >= 6 {
        d.place_any(Furn::Pulpit, nv, &[d.at_f(f, Furn::Pulpit, nx1 - 1, ny0, Side::W), d.at_f(f, Furn::Pulpit, nx1 - 1, ny0 + 1, Side::W)]);
    }
    d.place_any(Furn::Lectern, nv, &[d.at_f(f, Furn::Lectern, nx1, ar + 2, Side::W), d.at_f(f, Furn::Lectern, nx1, ar + 3, Side::W)]);
    // The organ at the west end of the north side, or a harmonium by
    // the pulpit; it takes the place of a pew.
    let organ = if town >= ORGAN_TOWN {
        let o = d.place_any(Furn::Organ, nv, &[d.at_f(f, Furn::Organ, nx0, ny0, Side::S), d.at_f(f, Furn::Organ, nx0 + 1, ny0, Side::S), Want::Wall(Side::N)]);
        if let Some(i) = o {
            let it = d.items[i];
            let bench = d.item(Furn::Bench, it.x, it.y + it.h, Side::N);
            d.put(bench, Some(nv));
        }
        o
    } else {
        None
    };
    // The font by the south door, at the west end.
    d.place_any(Furn::Font, nv, &[d.at_f(f, Furn::Font, nx0, ny1 - 1, Side::E), d.at_f(f, Furn::Font, nx0, ny1 - 2, Side::E), d.at_f(f, Furn::Font, nx0 + 1, ny1 - 1, Side::E)]);
    // Pews, front to back either side of the aisle, a cell of legroom
    // before each. None across the way in from the south door.
    let mut x = nx1 - 2;
    while x >= nx0 + 2 {
        for (y0, ok) in [(ar - 3, ar - 3 >= ny0), (ar + 1, ar + 3 <= ny1)] {
            if !ok || (y0 > ar && x == dc) {
                continue;
            }
            let wn = d.at_f(f, Furn::Pew, x, y0, Side::E);
            d.place(Furn::Pew, nv, wn);
        }
        x -= 2;
    }
    if organ.is_none() && town >= HARMONIUM_TOWN {
        d.place_any(Furn::Harmonium, nv, &[d.at_f(f, Furn::Harmonium, nx1 - 1, ny1, Side::N), d.at_f(f, Furn::Harmonium, nx0, ny0, Side::S), Want::Wall(Side::N)]);
    }
    // On the north wall, between the lancets: the hymn board near the
    // front, banners further back.
    d.place_any(Furn::HymnBoard, nv, &[d.at_f(f, Furn::HymnBoard, nx1 - 2, ny0, Side::S), d.at_f(f, Furn::HymnBoard, nx1 - 3, ny0, Side::S), Want::Wall(Side::N)]);
    for _ in 0..2 {
        d.place(Furn::Banner, nv, Want::Wall(Side::N));
    }
    // Votive candles by the tower arch, the alms box by the door.
    d.place_any(Furn::CandleStand, nv, &[d.at_f(f, Furn::CandleStand, nx0, ny0, Side::S), d.at_f(f, Furn::CandleStand, nx0, ar - 2, Side::E), d.at_f(f, Furn::CandleStand, nx0, ny0 + 1, Side::E)]);
    d.place_any(Furn::AlmsBox, nv, &[d.at_f(f, Furn::AlmsBox, dc + 1, ny1, Side::N), d.at_f(f, Furn::AlmsBox, dc - 1, ny1, Side::N), d.at_f(f, Furn::AlmsBox, dc + 2, ny1, Side::N)]);

    // ---- the tower base: ringing chamber and vestry ----
    let (tx0, ty0, tx1, ty1) = (tower.0 + 1, tower.1 + 1, tower.2 - 1, tower.3 - 1);
    let bells = if town >= ORGAN_TOWN { 3 } else if town >= HARMONIUM_TOWN { 2 } else { 1 };
    let (mx, my) = ((tx0 + tx1) / 2, (ty0 + ty1) / 2);
    let ropes = [(mx, my - 1), (mx - 1, my), (mx + 1, my)];
    for &(x, y) in ropes.iter().take(bells) {
        let wn = d.at_f(f, Furn::BellRope, x, y, Side::S);
        d.place(Furn::BellRope, tw, wn);
    }
    d.place_any(Furn::Ladder, tw, &[d.at_f(f, Furn::Ladder, tx0, ty0, Side::E), Want::Wall(Side::N), Want::FarWall]);
    d.place_any(Furn::Vestments, tw, &[d.at_f(f, Furn::Vestments, tx0 + 2, ty0, Side::S), d.at_f(f, Furn::Vestments, tx0 + 1, ty0, Side::S), Want::Wall(Side::N)]);
    d.place_any(Furn::Chest, tw, &[d.at_f(f, Furn::Chest, tx0 + 2, ty0, Side::S), d.at_f(f, Furn::Chest, tx0 + 1, ty0, Side::S), Want::AnyWall]);
    if let Some(k) = d.place_any(Furn::Desk, tw, &[d.at_f(f, Furn::Desk, tx0, ty1 - 1, Side::E), d.at_f(f, Furn::Desk, tx0, ty1 - 2, Side::E), Want::AnyWall]) {
        let it = d.items[k];
        let (sx, sy) = it.face.step();
        let c = (it.x + if sx > 0 { it.w } else if sx < 0 { -1 } else { 0 }, it.y + if sy > 0 { it.h } else if sy < 0 { -1 } else { 0 });
        let chair = d.item(Furn::Chair, c.0, c.1, it.face.back());
        d.put(chair, Some(tw));
        let (cx, cy) = (it.x + it.w / 2, it.y + it.h / 2);
        d.on(Furn::Candle, k, (cx, cy));
    }

    // ---- the porch ----
    if let Some(pr) = pr {
        d.place_any(Furn::Notices, pr, &[Want::Wall(f.side(Side::W)), Want::FarWall, Want::AnyWall]);
    }

    // Everything standing in the sanctuary stands on its step.
    if let Some(r) = cr {
        let dais = f.rect((r.0 + 1, r.1, r.2, r.3));
        for it in d.items.iter_mut() {
            if it.kind != Furn::Dais && it.x >= dais.0 && it.x + it.w - 1 <= dais.2 && it.y >= dais.1 && it.y + it.h - 1 <= dais.3 {
                it.lift += DAIS_H;
            }
        }
    }
    church_spots(d, f, alt_x, ar);
}

/// A church on a deep plot: the same shell, furnished by preference.
fn plain(d: &mut Draft) {
    let r = d.inner();
    let n = d.room(r, Purpose::Nave, FloorMat::Flags);
    d.place_any(Furn::Altar, n, &[Want::Wall(Side::N), Want::FarWall]);
    for _ in 0..6 {
        d.place(Furn::Pew, n, Want::Middle);
    }
    d.place(Furn::Font, n, Want::AnyWall);
    d.place(Furn::CandleStand, n, Want::AnyWall);
    let items = d.items.clone();
    for it in items.iter().filter(|i| i.kind == Furn::Pew) {
        let (cx, cy) = it.centre();
        d.spot(Act::Sit, (cx, cy), it.face.dir());
    }
}

/// Where the people of a church are drawn: the priest at the altar, at
/// the lectern and at the vestry desk; the congregation in the pews,
/// two to a pew, facing the altar; the organist on the organ bench.
fn church_spots(d: &mut Draft, f: Frame, alt_x: i32, ar: i32) {
    let s = 1.0 / SUB as f32;
    let east = f.side(Side::E).dir();
    // Before the altar, facing it.
    let c = (f.x(alt_x - 1), ar);
    d.spot(Act::Stand, Plan::mid(c), east);
    let items = d.items.clone();
    for it in &items {
        let (cx, cy) = it.centre();
        let (fx, fy) = it.face.dir();
        match it.kind {
            // Reading from the lectern, which faces the people, from
            // behind it, or beside it where the rail is.
            Furn::Lectern => {
                let free = |d: &Draft, c: (i32, i32)| matches!(d.at(c), Cell::Floor(_) | Cell::Gap) && !d.items.iter().any(|i| i.solid && i.covers(c));
                let (bx, by) = (it.x - it.face.step().0, it.y - it.face.step().1);
                let side = (it.x + it.face.step().1, it.y - it.face.step().0);
                if free(d, (bx, by)) {
                    d.spot(Act::Stand, (cx - fx * 0.9 * s, cy - fy * 0.9 * s), (fx, fy));
                } else if free(d, side) {
                    d.spot(Act::Stand, Plan::mid(side), (fx, fy));
                }
            }
            Furn::Pew => {
                let across = (-fy, fx);
                for k in [-0.8f32, 0.8] {
                    d.spot(Act::Sit, (cx + across.0 * k * s, cy + across.1 * k * s), (fx, fy));
                }
            }
            Furn::Bench => d.spot(Act::Sit, (cx, cy), (fx, fy)),
            Furn::Chair => d.spot(Act::Sit, (cx, cy), (fx, fy)),
            _ => {}
        }
    }
}

// ---- the shrine --------------------------------------------------------

/// A plinth under a canopy: the figure in the middle with room to walk
/// round it, its offering table and a mat before it, candles either
/// side, votive tablets behind, and the bell hung at the front corner.
pub fn shrine(d: &mut Draft) {
    let r = d.inner();
    let s = d.room(r, Purpose::Sanctum, FloorMat::Flags);
    let (x0, y0, x1, y1) = r;
    let mx = (x0 + x1) / 2;
    let iy = (y0 + 2).max((y0 + y1) / 2 - 1);
    let idol = d.place_any(Furn::Idol, s, &[Want::At(mx - 1, iy, Side::S), Want::At(mx - 1, iy - 1, Side::S), Want::FarWall]);
    let ty = idol.map(|i| d.items[i].y + d.items[i].h).unwrap_or(iy + 2);
    if let Some(t) = d.place_any(Furn::OfferingTable, s, &[Want::At(mx - 1, ty, Side::S), Want::Near(mx as f32, ty as f32, Side::S)]) {
        let it = d.items[t];
        d.on(Furn::OfferingBowl, t, (it.x, it.y));
        d.on(Furn::Incense, t, (it.x + 1, it.y));
        d.on(Furn::OfferingBowl, t, (it.x + 2, it.y));
    }
    d.place_any(Furn::Mat, s, &[Want::At(mx - 1, ty + 1, Side::S), Want::At(mx - 1, y1 - 1, Side::S)]);
    for x in [mx - 2, mx + 2] {
        d.place_any(Furn::CandleStand, s, &[Want::At(x, iy, Side::S), Want::At(x, iy + 1, Side::S)]);
    }
    for x in [x0, x1 - 2] {
        d.place(Furn::Votives, s, Want::At(x, y0, Side::S));
    }
    d.place_any(Furn::ShrineBell, s, &[Want::At(x1, y1 - 1, Side::S), Want::At(x1, y1 - 2, Side::S)]);
    for c in [(x0, y1 - 1), (x1, iy + 2)] {
        if let Some(i) = d.place(Furn::Plant, s, Want::At(c.0, c.1, Side::S)) {
            d.items[i].var |= 2;
        }
    }
    let sc = 1.0 / SUB as f32;
    // Kneeling on the mat, and the keeper by the candles.
    if let Some(m) = d.items.iter().find(|i| i.kind == Furn::Mat).copied() {
        let (cx, cy) = m.centre();
        d.spot(Act::Sit, (cx, cy - 0.3 * sc), (0.0, -1.0));
    }
    d.spot(Act::Stand, Plan::mid((x1 - 1, iy + 1)), (-1.0, 0.0));
}
