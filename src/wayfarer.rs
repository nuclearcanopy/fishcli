//! Wayfarers: the people met on the country roads, between settlements.
//!
//! Where they are is a pure function of the seed, the road and a clock:
//! each road keeps a few regulars who walk it end to end, rest out of
//! sight at the far end and walk back. The app owns the clock and one
//! thing more, a per-party lag: a party the player has hailed, or one
//! the player is standing in front of, waits, and the wait is added to
//! its lag so it picks up where it stopped instead of jumping ahead.
//!
//! The app steps them once a tick and publishes the result on its
//! `World` (`World::wayfarers`). The renderer draws exactly that list and
//! the pick and every interaction read the same list, so a figure drawn
//! on a tile is the one the game finds there at the same tick.
//!
//! A party is one or two people. Identity for gifts and trades is the
//! party (`who`), stable for a seed and a road, so walking away and back
//! meets the same person, who remembers what they already gave.

use crate::world::{Dimension, World};
use std::collections::HashMap;
use std::sync::Arc;

/// Sample spacing along a way, in tiles.
const D: f32 = 0.05;
/// Shortest stretch of road worth walking, in tiles.
const MIN_RUN: f32 = 20.0;
/// How far round the player ways are gathered, in tiles. Past the
/// furthest the renderer draws, so nobody walks into view off a road
/// that was not asked for.
pub const REACH: i32 = 48;
/// Ways are gathered again when the player crosses into another block
/// this many tiles across.
const BLOCK: i32 = 24;
/// Ticks a party waits for the player to get out of its way before it
/// steps round them: three seconds.
const PATIENCE: u32 = 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Merchant,
    Pilgrim,
    Tinker,
    Peddler,
    Courier,
    Angler,
    /// Somebody who lives in a village: see `villagers`.
    Resident,
    /// A settlement's farmer at work: see `farmers`.
    Farmer,
}

impl Kind {
    pub const ALL: [Kind; 6] = [Kind::Merchant, Kind::Pilgrim, Kind::Tinker, Kind::Peddler, Kind::Courier, Kind::Angler];

    /// The `assets/npcs.json` template that speaks for this kind.
    pub fn npc_id(self) -> &'static str {
        match self {
            Kind::Merchant => "wayfarer-merchant",
            Kind::Pilgrim => "wayfarer-pilgrim",
            Kind::Tinker => "wayfarer-tinker",
            Kind::Peddler => "wayfarer-peddler",
            Kind::Courier => "wayfarer-courier",
            Kind::Angler => "wayfarer-angler",
            Kind::Resident => "villager",
            Kind::Farmer => "farmer",
        }
    }

    pub fn npc(self) -> &'static crate::npc::Npc {
        crate::npc::template_by_id(self.npc_id()).expect("wayfarer template missing from assets/npcs.json")
    }

    /// Out of a hundred regulars.
    fn weight(self) -> u32 {
        match self {
            Kind::Merchant => 22,
            Kind::Pilgrim => 17,
            Kind::Tinker => 15,
            Kind::Peddler => 15,
            Kind::Courier => 15,
            Kind::Angler => 16,
            Kind::Resident | Kind::Farmer => 0,
        }
    }

    /// Chance in a hundred the regular travels with a companion.
    fn paired(self) -> u32 {
        match self {
            Kind::Pilgrim => 50,
            Kind::Merchant => 35,
            Kind::Courier | Kind::Resident | Kind::Farmer => 0,
            _ => 15,
        }
    }
}

/// One person on a road at one tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Walker {
    /// The party: what a gift or a trade is recorded against.
    pub who: u64,
    /// 0 the one who does the talking, 1 their companion.
    pub fig: u8,
    pub kind: Kind,
    /// The tile they are on, as far as the game is concerned.
    pub tile: (i32, i32),
    /// Where they are drawn, in world tiles: a tile's middle is at
    /// `tile + 0.5`. Always within a step of `tile`.
    pub pos: (f32, f32),
    /// Unit heading.
    pub face: (f32, f32),
    /// Ground covered, in tiles, which turns the legs over.
    pub walked: f32,
    pub moving: bool,
    /// A villager's front door: the house they live in.
    pub home: Option<(i32, i32)>,
    /// What a farmer is doing and holding, `farms::life::chore`; 0 for
    /// everybody else.
    pub chore: u16,
}

/// A way as sampled: a point every `D` tiles and the tile under each,
/// every one of them checked standable.
struct Track {
    id: u32,
    pts: Vec<(f32, f32)>,
    tiles: Vec<(i32, i32)>,
}

/// A regular of one track.
#[derive(Clone, Copy)]
struct Regular {
    who: u64,
    kind: Kind,
    pair: bool,
    /// Samples per tick.
    speed: f32,
    /// Ticks from one end to the other.
    walk: u64,
    /// Ticks out of sight at each end.
    rest: u64,
    off: u64,
}

fn mix(a: u64) -> u64 {
    let mut z = a.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Sample a centreline and keep the runs a person could walk: every
/// tile standable, every step between tiles one a player could take.
fn tracks_of(world: &World, way: &crate::roads::Way) -> Vec<Track> {
    let ok = |t: (i32, i32)| {
        world.get_cached(t.0, t.1).walkable() && crate::npc::npc_at_dim(t.0, t.1, world.dim, world.seed).is_none()
    };
    let mut out = Vec::new();
    let (mut pts, mut tiles): (Vec<(f32, f32)>, Vec<(i32, i32)>) = (Vec::new(), Vec::new());
    let mut run = 0u32;
    let mut flush = |pts: &mut Vec<(f32, f32)>, tiles: &mut Vec<(i32, i32)>, run: &mut u32| {
        if pts.len() as f32 * D >= MIN_RUN {
            out.push(Track {
                id: way.id ^ run.wrapping_mul(0x51ED_270B),
                pts: std::mem::take(pts),
                tiles: std::mem::take(tiles),
            });
        }
        pts.clear();
        tiles.clear();
        *run += 1;
    };
    let mut last_ok: Option<(i32, i32)> = None;
    for w in way.pts.windows(2) {
        let (a, b) = (w[0], w[1]);
        let len = (b.0 - a.0).hypot(b.1 - a.1);
        let n = (len / D).ceil().max(1.0) as usize;
        for i in 0..n {
            let f = i as f32 / n as f32;
            let p = (a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f);
            let t = (p.0.round() as i32, p.1.round() as i32);
            let step_ok = match last_ok {
                None => true,
                Some(l) if l == t => true,
                Some(l) => {
                    let (dx, dy) = (t.0 - l.0, t.1 - l.1);
                    dx.abs() <= 1 && dy.abs() <= 1 && crate::world::bridge_step_ok(world, l.0, l.1, dx, dy)
                }
            };
            if Some(t) == last_ok || (step_ok && ok(t)) {
                pts.push(p);
                tiles.push(t);
                last_ok = Some(t);
            } else {
                flush(&mut pts, &mut tiles, &mut run);
                last_ok = ok(t).then_some(t);
                if last_ok.is_some() {
                    pts.push(p);
                    tiles.push(t);
                }
            }
        }
    }
    flush(&mut pts, &mut tiles, &mut run);
    out
}

impl Track {
    fn len(&self) -> f32 {
        (self.pts.len().saturating_sub(1)) as f32 * D
    }

    /// The people who use this road. Sparse by design: a road of any
    /// length keeps one to three, a fifth of roads keep none, and each
    /// spends more of their time off it than on it.
    fn regulars(&self, seed: u32) -> Vec<Regular> {
        let len = self.len();
        // The network is sparse, so each road carries a few: one party
        // to every 120 tiles or so.
        let slots = (1 + (len / 120.0) as u32).min(4);
        let base = mix(((seed as u64) << 32) | self.id as u64);
        (0..slots)
            .filter_map(|k| {
                let h = mix(base ^ (k as u64 + 1).wrapping_mul(0xD6E8_FEB8_6659_FD93));
                if h % 100 >= 80 {
                    return None;
                }
                let mut pick = ((h >> 8) % 100) as u32;
                let kind = Kind::ALL
                    .iter()
                    .copied()
                    .find(|k| {
                        if pick < k.weight() {
                            true
                        } else {
                            pick -= k.weight();
                            false
                        }
                    })
                    .unwrap_or(Kind::Pilgrim);
                let pair = ((h >> 16) % 100) < kind.paired() as u64;
                // About two fifths of a tile a second, the pace the
                // watch walks its wall at, give or take a tenth.
                let v = 0.019 + 0.005 * ((h >> 24) % 1000) as f32 / 1000.0;
                let speed = v / D;
                let walk = ((self.pts.len() - 1) as f32 / speed).ceil() as u64;
                let rest = (walk as f32 * (0.4 + 0.8 * ((h >> 34) % 1000) as f32 / 1000.0)) as u64 + 600;
                let off = (h >> 44) % (2 * (walk + rest));
                Some(Regular { who: h | 1, kind, pair, speed, walk, rest, off })
            })
            .collect()
    }

    /// The figures of one party at its own time `t`.
    fn figures(&self, r: &Regular, t: u64, out: &mut Vec<Walker>) {
        let period = 2 * (r.walk + r.rest);
        let u = (t.wrapping_add(r.off)) % period;
        let last = (self.pts.len() - 1) as f32;
        let (s, dir, gone) = if u < r.walk {
            (u as f32 * r.speed, 1.0f32, u)
        } else if u < r.walk + r.rest {
            return;
        } else if u < 2 * r.walk + r.rest {
            let g = u - r.walk - r.rest;
            (last - g as f32 * r.speed, -1.0, g)
        } else {
            return;
        };
        let walked = gone as f32 * r.speed * D;
        // Leader a little right of the crown of the road, keeping to
        // their own side so two parties pass rather than meet; a
        // companion half a pace left and a step behind.
        let put = |s: f32, fig: u8, side: f32, out: &mut Vec<Walker>| {
            if !(0.0..=last).contains(&s) {
                return;
            }
            let i = s.floor() as usize;
            let j = (i + 1).min(self.pts.len() - 1);
            let f = s - i as f32;
            let p = (
                self.pts[i].0 + (self.pts[j].0 - self.pts[i].0) * f,
                self.pts[i].1 + (self.pts[j].1 - self.pts[i].1) * f,
            );
            let k = s.round() as usize;
            let tile = self.tiles[k];
            let (lo, hi) = (k.saturating_sub(12), (k + 12).min(self.pts.len() - 1));
            let (mut fx, mut fy) = (self.pts[hi].0 - self.pts[lo].0, self.pts[hi].1 - self.pts[lo].1);
            let l = fx.hypot(fy).max(1e-4);
            fx = fx / l * dir;
            fy = fy / l * dir;
            // Right of the heading, with y running south.
            let (rx, ry) = (-fy, fx);
            // Kept inside the tile the game says they are on: the
            // renderer draws them from that cell and the pick tests it.
            let mut pos = (p.0 + 0.5 + rx * side, p.1 + 0.5 + ry * side);
            pos.0 = pos.0.clamp(tile.0 as f32 + 0.02, tile.0 as f32 + 0.98);
            pos.1 = pos.1.clamp(tile.1 as f32 + 0.02, tile.1 as f32 + 0.98);
            out.push(Walker { who: r.who, fig, kind: r.kind, tile, pos, face: (fx, fy), walked, moving: true, home: None, chore: 0 });
        };
        put(s, 0, 0.20, out);
        if r.pair {
            put(s - dir * (0.95 / D), 1, -0.18, out);
        }
    }
}

/// The road people near the player, stepped once a tick.
#[derive(Default)]
pub struct Wayfarers {
    tracks: Vec<(Arc<Track>, Vec<Regular>)>,
    block: Option<(i32, i32, u32)>,
    /// Ticks each party has spent waiting.
    lag: HashMap<u64, u64>,
    /// Ticks each party has been kept from its next step by the player.
    stuck: HashMap<u64, u32>,
    /// Who is out on the roads at the current tick.
    pub now: Vec<Walker>,
    /// Gather on a worker thread instead of in `step` (the game does;
    /// tests step synchronously).
    behind: bool,
    pending: Option<((i32, i32, u32), std::sync::mpsc::Receiver<Vec<(Arc<Track>, Vec<Regular>)>>)>,
}

type Tracks = Vec<(Arc<Track>, Vec<Regular>)>;

/// The tracks round `block`, reusing those in `old` already sampled.
fn collect(world: &World, block: (i32, i32, u32), old: &[(Arc<Track>, Vec<Regular>)]) -> Tracks {
    let _sp = crate::spike::scope("wayfarer roads", 2.0);
    let (cx, cy) = (block.0 * BLOCK + BLOCK / 2, block.1 * BLOCK + BLOCK / 2);
    let ways = crate::roads::ways_near(cx - REACH, cy - REACH, cx + REACH, cy + REACH, world.seed);
    let mut keep: Tracks = Vec::new();
    for w in &ways {
        // Tracks already sampled keep their samples: the road has not
        // moved.
        let had: Vec<_> = old.iter().filter(|(t, _)| same_way(t.id, w.id)).cloned().collect();
        if !had.is_empty() {
            keep.extend(had);
            continue;
        }
        for t in tracks_of(world, w) {
            let regs = t.regulars(world.seed);
            keep.push((Arc::new(t), regs));
        }
    }
    keep.sort_by_key(|(t, _)| t.id);
    keep.dedup_by_key(|(t, _)| t.id);
    keep
}

impl Wayfarers {
    /// One that gathers on a worker thread, as the game wants.
    pub fn behind() -> Self {
        Self { behind: true, ..Default::default() }
    }

    fn gather(&mut self, world: &World, player: (i32, i32)) {
        let block = (player.0.div_euclid(BLOCK), player.1.div_euclid(BLOCK), world.seed);
        if let Some((b, rx)) = &self.pending {
            match rx.try_recv() {
                Ok(keep) => {
                    let b = *b;
                    self.pending = None;
                    self.adopt(b, keep);
                }
                Err(std::sync::mpsc::TryRecvError::Empty) if *b == block => return,
                Err(_) => self.pending = None,
            }
        }
        if self.block == Some(block) || self.pending.is_some() {
            return;
        }
        if !self.behind {
            let keep = collect(world, block, &self.tracks);
            self.adopt(block, keep);
            return;
        }
        // The roads are surveyed off the game thread; the old tracks go
        // on being walked until the new ones land.
        let (tx, rx) = std::sync::mpsc::channel();
        let (snap, old) = (world.snapshot(), self.tracks.clone());
        std::thread::spawn(move || {
            let _ = tx.send(collect(&snap, block, &old));
        });
        self.pending = Some((block, rx));
    }

    fn adopt(&mut self, block: (i32, i32, u32), keep: Tracks) {
        self.block = Some(block);
        let live: std::collections::HashSet<u64> = keep.iter().flat_map(|(_, r)| r.iter().map(|r| r.who)).collect();
        self.lag.retain(|w, _| live.contains(w));
        self.stuck.retain(|w, _| live.contains(w));
        self.tracks = keep;
    }

    /// Move everyone on to tick `tick`. `held(who)` keeps a party where
    /// it is (the player is dealing with it); `blocked(x, y)` is a tile
    /// nobody may step on to (the player's own).
    pub fn step(&mut self, world: &World, player: (i32, i32), tick: u64, held: impl Fn(u64) -> bool, blocked: impl Fn(i32, i32) -> bool) {
        if world.dim != Dimension::Surface {
            self.now.clear();
            return;
        }
        self.gather(world, player);
        let deck = |t: (i32, i32)| crate::world::deck_key(world, t.0, t.1);
        // Which party holds each bridge deck: a deck takes one party at
        // a time, and a party that would step on to one already taken
        // waits at the end of it. Seeded with last tick's people and
        // updated as each party moves, so two cannot claim one deck in
        // the same tick from either end.
        let mut decks: HashMap<(i32, i32), u64> = HashMap::new();
        for w in &self.now {
            if let Some(k) = deck(w.tile) {
                decks.insert(k, w.who);
            }
        }
        let mut now = Vec::with_capacity(self.now.len() + 4);
        let mut cur = Vec::with_capacity(2);
        let mut next = Vec::with_capacity(2);
        for (t, regs) in &self.tracks {
            for r in regs {
                let lag = self.lag.get(&r.who).copied().unwrap_or(0);
                let at = tick.wrapping_sub(lag);
                cur.clear();
                next.clear();
                t.figures(r, at.wrapping_sub(1), &mut cur);
                t.figures(r, at, &mut next);
                let was: Vec<(i32, i32)> = cur.iter().map(|w| w.tile).collect();
                // Somebody in the way is waited for, but not for ever: a
                // player standing in the middle of a bridge would
                // otherwise queue the whole road up behind them.
                let in_way = next.iter().any(|w| !was.contains(&w.tile) && blocked(w.tile.0, w.tile.1));
                let patience = self.stuck.get(&r.who).copied().unwrap_or(0);
                if in_way {
                    self.stuck.insert(r.who, patience + 1);
                } else if patience > 0 {
                    self.stuck.remove(&r.who);
                }
                let wait = held(r.who)
                    || (in_way && patience < PATIENCE)
                    || next.iter().any(|w| {
                        deck(w.tile).is_some_and(|k| {
                            decks.get(&k).is_some_and(|&o| o != r.who) && !was.iter().any(|&c| deck(c) == Some(k))
                        })
                    });
                let shown = if wait {
                    *self.lag.entry(r.who).or_insert(0) += 1;
                    for w in cur.iter_mut() {
                        w.moving = false;
                    }
                    &cur
                } else {
                    &next
                };
                decks.retain(|_, o| *o != r.who);
                for w in shown {
                    if let Some(k) = deck(w.tile) {
                        decks.insert(k, r.who);
                    }
                }
                now.extend_from_slice(shown);
            }
        }
        self.now = now;
    }

    /// The figure on a tile, if any: the one who does the talking
    /// first.
    pub fn at(list: &[Walker], x: i32, y: i32) -> Option<Walker> {
        let mut best: Option<Walker> = None;
        for w in list {
            if w.tile == (x, y) && best.is_none_or(|b| w.fig < b.fig) {
                best = Some(*w);
            }
        }
        best
    }
}

/// What a travelling merchant carries, and at what price: four of the
/// village shop's baits a little dearer than the shop, and two wild ones
/// the shop never sells. Fixed per merchant, so the same pack turns up
/// each time they are met.
pub fn wares(who: u64) -> Vec<(&'static crate::bait::BaitDef, Option<u64>)> {
    let defs = crate::bait::defs();
    let shop: Vec<_> = defs.iter().filter(|d| d.cost > 0).collect();
    let wild: Vec<_> = defs.iter().filter(|d| crate::bait::is_wild(&d.id)).collect();
    let mut out: Vec<(&'static crate::bait::BaitDef, Option<u64>)> = Vec::new();
    let mut h = mix(who ^ 0x3A5E_11A2);
    let mut take = |from: &[&'static crate::bait::BaitDef], n: usize, out: &mut Vec<_>, price: &dyn Fn(&crate::bait::BaitDef) -> u64| {
        for _ in 0..n * 4 {
            if from.is_empty() || out.len() >= 6 {
                break;
            }
            h = mix(h);
            let d = from[(h % from.len() as u64) as usize];
            if !out.iter().any(|(o, _): &(&crate::bait::BaitDef, Option<u64>)| o.id == d.id) {
                out.push((d, Some(price(d))));
                if out.iter().filter(|(o, _)| from.iter().any(|f| f.id == o.id)).count() >= n {
                    break;
                }
            }
        }
    };
    take(&shop, 4, &mut out, &|d| d.cost + d.cost.div_ceil(4));
    take(&wild, 2, &mut out, &|d| 25 + (d.magnitude * 250.0) as u64);
    out.sort_by_key(|(_, p)| *p);
    out
}

/// Whether a sampled track came from this way. Track ids are the way id
/// with the run folded in, so compare against the first few runs.
fn same_way(track: u32, way: u32) -> bool {
    (0..8u32).any(|k| track == way ^ k.wrapping_mul(0x51ED_270B))
}

/// Everyone out at `tick` near `player`, as if nobody had ever been
/// held up: for stills and tests that want a moment without playing
/// up to it.
pub fn sample(world: &World, player: (i32, i32), tick: u64) -> Vec<Walker> {
    let mut w = Wayfarers::default();
    w.step(world, player, tick, |_| false, |_, _| false);
    w.now
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hydro::BRIDGE_KIND;

    const SEED: u32 = 0xDEAD_BEEF;

    /// Standing bridges a road crosses, in a window north of home, by
    /// their centre.
    fn bridges(world: &World) -> Vec<(i32, i32)> {
        let ways = crate::roads::ways_near(-400, -500, 400, -20, SEED);
        crate::hydro::bridges_near(-400, -500, 400, -20, SEED)
            .into_iter()
            .filter(|b| !b.broken && crate::world::hydro_at(b.x, b.y, SEED).bridge & BRIDGE_KIND != 0)
            .filter(|b| {
                let Some(key) = crate::world::deck_key(world, b.x, b.y) else {
                    return false;
                };
                ways.iter().any(|w| {
                    w.pts.iter().any(|p| crate::world::deck_key(world, p.0.round() as i32, p.1.round() as i32) == Some(key))
                })
            })
            .map(|b| (b.x, b.y))
            .collect()
    }

    /// Points along the link roads in the same window, one a way, off
    /// any bridge.
    fn road_spots(world: &World) -> Vec<(i32, i32)> {
        let mut ways = crate::roads::ways_near(-400, -500, 400, -20, SEED);
        ways.sort_by_key(|w| w.id);
        ways.iter()
            .filter(|w| w.pts.len() >= 60)
            .filter_map(|w| {
                let p = w.pts[w.pts.len() / 2];
                let t = (p.0.round() as i32, p.1.round() as i32);
                (crate::world::deck_key(world, t.0, t.1).is_none() && (-400..=400).contains(&t.0) && (-500..=-20).contains(&t.1)).then_some(t)
            })
            .collect()
    }

    /// Nobody loiters on a bridge: a deck carries one party at a time,
    /// so never more than two people, and most of the time nobody.
    #[test]
    fn bridge_people_are_few_and_passing() {
        let world = World::new(SEED);
        let spans = bridges(&world);
        println!("{} bridges carry a road", spans.len());
        assert!(!spans.is_empty(), "no road crosses a bridge");
        let (mut busy, mut seen, mut crossed) = (0u32, 0u32, 0u32);
        for &(bx, by) in spans.iter().take(10) {
            let key = crate::world::deck_key(&world, bx, by).unwrap();
            let mut w = Wayfarers::default();
            let mut was_on: Option<u64> = None;
            for tick in 0..24_000u64 {
                // The player stands well off the deck.
                w.step(&world, (bx + 30, by + 30), tick, |_| false, |_, _| false);
                if tick % 10 != 0 {
                    continue;
                }
                let on: Vec<&Walker> =
                    w.now.iter().filter(|p| crate::world::deck_key(&world, p.tile.0, p.tile.1) == Some(key)).collect();
                assert!(on.len() <= 2, "{} people on the bridge at ({bx}, {by}), tick {tick}", on.len());
                let parties: std::collections::HashSet<u64> = on.iter().map(|p| p.who).collect();
                assert!(parties.len() <= 1, "two parties on the bridge at ({bx}, {by})");
                assert!(on.iter().all(|p| p.moving), "somebody standing about on the bridge at ({bx}, {by})");
                seen += 1;
                if !on.is_empty() {
                    busy += 1;
                }
                let now_on = on.first().map(|p| p.who);
                if was_on.is_some() && now_on.is_none() {
                    crossed += 1;
                }
                was_on = now_on;
            }
        }
        let frac = busy as f32 / seen as f32;
        println!("bridges busy {:.1}% of the time, {crossed} crossings", frac * 100.0);
        assert!(frac < 0.25, "bridges busy {:.0}% of the time", frac * 100.0);
        assert!(crossed > 0, "nobody ever crossed a bridge");
    }

    /// A stretch of road is usually empty: someone is met every so
    /// often, not all the time.
    #[test]
    fn roads_are_mostly_empty() {
        let world = World::new(SEED);
        let mut w = Wayfarers::default();
        let (mut with, mut n, mut most) = (0u32, 0u32, 0usize);
        let spots = road_spots(&world);
        println!("{} road spots", spots.len());
        assert!(spots.len() >= 6, "{} road spots", spots.len());
        for &(bx, by) in spots.iter().take(12) {
            for tick in (0..40_000u64).step_by(200) {
                w.step(&world, (bx, by), tick, |_| false, |_, _| false);
                let near = w.now.iter().filter(|p| (p.tile.0 - bx).abs() <= 20 && (p.tile.1 - by).abs() <= 20).count();
                most = most.max(near);
                n += 1;
                if near > 0 {
                    with += 1;
                }
            }
        }
        let frac = with as f32 / n as f32;
        println!("someone within 20 tiles {:.0}% of the time, at most {most}", frac * 100.0);
        assert!(frac > 0.05 && frac < 0.6, "someone in view {:.0}% of the time", frac * 100.0);
        assert!(most <= 6, "{most} people in one stretch of road");
    }

    /// Everyone is on a tile a person can stand on, drawn inside it, and
    /// moves at most one tile a tick.
    #[test]
    fn walkers_keep_to_the_road() {
        let world = World::new(SEED);
        let mut w = Wayfarers::default();
        let (bx, by) = road_spots(&world)[0];
        let mut last: HashMap<(u64, u8), (i32, i32)> = HashMap::new();
        let mut any = false;
        for tick in 0..30_000u64 {
            w.step(&world, (bx, by), tick, |_| false, |_, _| false);
            for p in &w.now {
                any = true;
                assert!(world.get_cached(p.tile.0, p.tile.1).walkable(), "{p:?} off the road");
                assert!(p.pos.0 >= p.tile.0 as f32 && p.pos.0 <= p.tile.0 as f32 + 1.0, "{p:?} drawn outside its tile");
                assert!(p.pos.1 >= p.tile.1 as f32 && p.pos.1 <= p.tile.1 as f32 + 1.0, "{p:?} drawn outside its tile");
                if let Some(l) = last.insert((p.who, p.fig), p.tile) {
                    assert!((l.0 - p.tile.0).abs() <= 1 && (l.1 - p.tile.1).abs() <= 1, "{p:?} jumped from {l:?}");
                }
            }
            last.retain(|k, _| w.now.iter().any(|p| (p.who, p.fig) == *k));
        }
        assert!(any, "nobody on the roads round ({bx}, {by})");
    }

    /// A held party stays exactly where it was, and carries on from
    /// there once let go rather than jumping ahead.
    #[test]
    fn a_held_party_waits_and_resumes() {
        let world = World::new(SEED);
        let (bx, by) = road_spots(&world)[0];
        let mut w = Wayfarers::default();
        let mut tick = 0u64;
        let first = loop {
            w.step(&world, (bx, by), tick, |_| false, |_, _| false);
            if let Some(p) = w.now.iter().find(|p| p.fig == 0) {
                break *p;
            }
            tick += 1;
            assert!(tick < 200_000, "nobody came by");
        };
        for _ in 0..300 {
            tick += 1;
            w.step(&world, (bx, by), tick, |who| who == first.who, |_, _| false);
            let p = w.now.iter().find(|p| p.who == first.who && p.fig == 0).unwrap();
            assert_eq!((p.tile, p.pos), (first.tile, first.pos));
            assert!(!p.moving);
        }
        tick += 1;
        w.step(&world, (bx, by), tick, |_| false, |_, _| false);
        let p = w.now.iter().find(|p| p.who == first.who && p.fig == 0).unwrap();
        let d = (p.pos.0 - first.pos.0).hypot(p.pos.1 - first.pos.1);
        assert!(d < 0.1, "jumped {d} tiles on being let go");
    }

    /// A player standing in the middle of a bridge is waited for, but
    /// does not queue the road up behind them for good.
    #[test]
    fn a_player_in_the_way_is_stepped_round() {
        let world = World::new(SEED);
        for (bx, by) in bridges(&world).into_iter().take(4) {
            let mut w = Wayfarers::default();
            for tick in 0..60_000u64 {
                w.step(&world, (bx, by), tick, |_| false, |x, y| (x, y) == (bx, by));
            }
            let worst = w.lag.values().copied().max().unwrap_or(0);
            assert!(worst < 3_000, "held up {worst} ticks by a player on the bridge at ({bx}, {by})");
        }
    }

    /// For stills: ticks at which somebody is on a bridge near home, and
    /// at which somebody is on each of a few roads.
    #[test]
    #[ignore]
    fn find_crossings() {
        let world = World::new(SEED);
        let mut w = Wayfarers::default();
        for (bx, by) in bridges(&world).into_iter().take(12) {
            let key = crate::world::deck_key(&world, bx, by).unwrap();
            for tick in (0..200_000u64).step_by(40) {
                w.step(&world, (bx, by), tick, |_| false, |_, _| false);
                let now = &w.now;
                if let Some(p) = now.iter().find(|p| crate::world::deck_key(&world, p.tile.0, p.tile.1) == Some(key)) {
                    let n = now.iter().filter(|q| q.who == p.who).count();
                    println!("CROSSING FISHCLI_VIEW=\"{},{},13,{tick}\" {:?} x{n}", bx, by + 4, p.kind);
                    break;
                }
            }
        }
        for (bx, by) in road_spots(&world).into_iter().take(12) {
            for tick in (0..200_000u64).step_by(40) {
                w.step(&world, (bx, by), tick, |_| false, |_, _| false);
                let now = &w.now;
                if let Some(p) = now.iter().find(|p| p.fig == 0 && crate::world::deck_key(&world, p.tile.0, p.tile.1).is_none()) {
                    println!("ROAD FISHCLI_VIEW=\"{},{},13,{tick}\" {:?} at {:?}", p.tile.0, p.tile.1 + 3, p.kind, p.tile);
                    break;
                }
            }
        }
    }
}
