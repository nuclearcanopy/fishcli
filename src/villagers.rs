//! Villagers: the people who live in a settlement's houses.
//!
//! Every house keeps a household of one to four, fixed by the seed and
//! the house, and a settlement's people are its households and nobody
//! else: the named roster standing at their stalls and stations counts
//! against the households first, and the rest are the people here.
//!
//! A villager's day is a string of errands a minute long: out of the
//! front door, over to the well or a stall, a neighbour's step or a bit
//! of street, a while there, then on, with a spell back indoors every so
//! often. Towards their bedtime the errand is home, and once through the
//! door they stay in until morning, so at night the streets are empty
//! and the lit windows are where everybody is.
//!
//! Like the road people (`wayfarer`), they are stepped by the app and
//! published on `World::people`, which the renderer draws and the pick
//! reads, and a party the player is dealing with waits.

use crate::wayfarer::{Kind, Walker};
use crate::world::{BuildKind, Dimension, Tile, World};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

/// Ticks in one errand: a minute.
const LEG: u64 = 1200;
/// Ticks in a game hour: a day is 2.4 real hours, at twenty ticks a
/// second.
#[cfg(test)]
const HOUR: f32 = 7200.0;
/// Walking pace, tiles a tick: the same unhurried two fifths of a tile
/// a second as the road people.
const PACE: f32 = 0.02;
/// How far round the player settlements are peopled.
const REACH: i32 = 48;
/// Most people one house holds.
const PER_HOUSE: u32 = 4;

/// A house somebody lives in.
#[derive(Clone, Copy, Debug)]
pub struct House {
    pub door: (i32, i32),
    /// The open cell in front of the door.
    pub step: (i32, i32),
    pub kind: BuildKind,
    /// Household, one to four.
    pub size: u32,
}

#[derive(Clone, Copy)]
struct Resident {
    who: u64,
    home: usize,
    /// Hours of their day out: up and out at `wake`, in for the night
    /// by `sleep`.
    wake: f32,
    sleep: f32,
    off: u64,
}

/// One settlement, surveyed once.
pub struct Town {
    pub id: (i32, i32),
    bounds: (i32, i32, i32, i32),
    pub homes: Vec<House>,
    /// Named people standing in it, who count against the households.
    pub roster: u32,
    /// Where errands go: beside a well or a stall, the square.
    spots: Vec<(i32, i32)>,
    /// Street, for a stroll.
    streets: Vec<(i32, i32)>,
    /// Open ground, by which connected stretch of it each cell is on:
    /// an errand only goes where its walk can reach.
    open: HashMap<(i32, i32), u32>,
    residents: Vec<Resident>,
}

fn mix(a: u64) -> u64 {
    let mut z = a.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn u01(h: u64) -> f32 {
    (h % 10_000) as f32 / 10_000.0
}

/// Kinds of building a household lives in.
pub fn is_home(k: BuildKind) -> bool {
    matches!(
        k,
        BuildKind::Cottage | BuildKind::LHouse | BuildKind::TwoStorey | BuildKind::DirtHut | BuildKind::Roman | BuildKind::FishersHut
    )
}

/// How many live behind the door at `door`. Two or three in most
/// houses; a widow in one in five, a full house in one in seven.
pub fn household_size(seed: u32, door: (i32, i32)) -> u32 {
    let h = mix(((seed as u64) << 32) ^ (door.0 as u32 as u64) << 16 ^ door.1 as u32 as u64);
    match h % 100 {
        0..=19 => 1,
        20..=54 => 2,
        55..=85 => 3,
        _ => PER_HOUSE,
    }
}

/// Ground a villager walks on.
fn open_tile(t: Tile) -> bool {
    // Not through the crops either (`farms`).
    t.walkable() && !matches!(t, Tile::DeepWater | Tile::Seabed | Tile::Kelp | Tile::Field)
}

impl Town {
    /// Walk the settlement's box once: its houses and their doors, the
    /// roster standing in it, and the places worth an errand.
    pub fn survey(world: &World, id: (i32, i32), bounds: (i32, i32, i32, i32)) -> Town {
        let seed = world.seed;
        let (x0, y0, x1, y1) = bounds;
        let mut homes: Vec<House> = Vec::new();
        let mut seen: HashSet<(i32, i32)> = HashSet::new();
        let mut open: HashMap<(i32, i32), u32> = HashMap::new();
        let (mut spots, mut streets) = (Vec::new(), Vec::new());
        let mut roster = 0;
        for y in y0..=y1 {
            for x in x0..=x1 {
                let t = world.get_cached(x, y);
                if crate::npc::npc_at_dim(x, y, Dimension::Surface, seed).is_some() {
                    roster += 1;
                    continue;
                }
                if open_tile(t) {
                    open.insert((x, y), u32::MAX);
                    // A farm's yard and track are the farmer's (`farms`).
                    if t == Tile::Path && crate::farms::farm_at(x, y, seed).is_none() {
                        streets.push((x, y));
                        if crate::world::in_market_square(x, y) && id == (0, 0) {
                            spots.push((x, y));
                        }
                    }
                    continue;
                }
                match t {
                    Tile::Well | Tile::Stall | Tile::Lamppost => {
                        for (dx, dy) in [(0, 1), (1, 0), (0, -1), (-1, 0)] {
                            if open_tile(world.get_cached(x + dx, y + dy)) {
                                spots.push((x + dx, y + dy));
                            }
                        }
                    }
                    Tile::DoorHouse => {
                        let Some(b) = crate::world::build_at(x, y, seed) else { continue };
                        if !is_home(b.kind) || b.door != (x, y) || !seen.insert(b.door) {
                            continue;
                        }
                        let step = [(0, 1), (1, 0), (0, -1), (-1, 0)]
                            .into_iter()
                            .map(|(dx, dy)| (x + dx, y + dy))
                            .find(|&(sx, sy)| {
                                !(b.x0..=b.x1).contains(&sx) || !(b.y0..=b.y1).contains(&sy)
                            })
                            .filter(|&(sx, sy)| open_tile(world.get_cached(sx, sy)));
                        let Some(step) = step else { continue };
                        let size = household_size(seed, (x, y));
                        homes.push(House { door: (x, y), step, kind: b.kind, size });
                    }
                    _ => {}
                }
            }
        }
        homes.sort_by_key(|h| h.door);
        // Label each connected stretch of open ground.
        let cells: Vec<(i32, i32)> = open.keys().copied().collect();
        let mut label = 0;
        for c in cells {
            if open[&c] != u32::MAX {
                continue;
            }
            let mut q = VecDeque::from([c]);
            open.insert(c, label);
            while let Some(p) = q.pop_front() {
                for (dx, dy) in [(0, 1), (1, 0), (0, -1), (-1, 0)] {
                    let n = (p.0 + dx, p.1 + dy);
                    if open.get(&n) == Some(&u32::MAX) {
                        open.insert(n, label);
                        q.push_back(n);
                    }
                }
            }
            label += 1;
        }
        // A rare quiet street is fine; a market of thirty spots in a
        // hamlet is not.
        spots.sort_unstable();
        spots.dedup();
        // The roster lives in the first houses, then everyone else.
        let mut owed = roster;
        let mut residents = Vec::new();
        for (i, hs) in homes.iter().enumerate() {
            let take = owed.min(hs.size);
            owed -= take;
            for k in take..hs.size {
                let h = mix(((hs.door.0 as u32 as u64) << 32 | hs.door.1 as u32 as u64) ^ (seed as u64) << 7 ^ (k as u64 + 1) * 0x51ED);
                residents.push(Resident {
                    who: h | 1,
                    home: i,
                    wake: 5.5 + 2.5 * u01(h >> 8),
                    sleep: 19.5 + 2.0 * u01(h >> 24),
                    off: (h >> 40) % LEG,
                });
            }
        }
        // A city has no more wells and stalls than a hamlet but ten
        // times the people: one stand per 3x3, and street corners a few
        // tiles apart added until there is one spot per two residents.
        // The home village's square is spots enough already.
        if id != (0, 0) {
            let apart = |a: (i32, i32), b: (i32, i32), d: i32| (a.0 - b.0).abs().max((a.1 - b.1).abs()) >= d;
            let mut kept: Vec<(i32, i32)> = Vec::new();
            for &c in &spots {
                if kept.iter().all(|&k| apart(k, c, 3)) {
                    kept.push(c);
                }
            }
            let want = residents.len().div_ceil(2);
            if kept.len() < want {
                let mut cand: Vec<(u64, (i32, i32))> =
                    streets.iter().map(|&c| (mix((c.0 as u32 as u64) << 32 ^ c.1 as u32 as u64 ^ (seed as u64) << 13), c)).collect();
                cand.sort_unstable();
                for (_, c) in cand {
                    if kept.len() >= want {
                        break;
                    }
                    if kept.iter().all(|&k| apart(k, c, 4)) {
                        kept.push(c);
                    }
                }
            }
            spots = kept;
        }
        Town { id, bounds, homes, roster, spots, streets, open, residents }
    }

    /// People who can be out at once: households less the roster.
    pub fn population(&self) -> usize {
        self.residents.len()
    }

    /// Where errand `k` of resident `r` ends: home, a spot, a neighbour's
    /// step or a bit of street.
    fn pick(&self, r: &Resident, k: u64) -> (i32, i32) {
        let h = mix(r.who ^ k.wrapping_mul(0xA24B_AED4_963E_E407));
        let home = self.homes[r.home].step;
        let roll = h % 100;
        let mine = self.open.get(&home).copied();
        let reach = |c: (i32, i32)| self.open.get(&c).copied() == mine;
        let any = |v: &[(i32, i32)]| {
            (0..8u64)
                .filter(|_| !v.is_empty())
                .map(|i| v[((mix(h ^ i) >> 8) % v.len() as u64) as usize])
                .find(|&c| reach(c))
        };
        let at = if roll < 30 {
            Some(home)
        } else if roll < 58 {
            any(&self.spots)
        } else if roll < 76 {
            let steps: Vec<(i32, i32)> = self.homes.iter().map(|hs| hs.step).collect();
            any(&steps)
        } else {
            any(&self.streets)
        };
        at.unwrap_or(home)
    }

    /// Shortest walk between two cells inside the settlement, eight ways
    /// round, never cutting a corner. Ends included.
    fn route(&self, a: (i32, i32), b: (i32, i32)) -> Option<Vec<(i32, i32)>> {
        if a == b {
            return Some(vec![a]);
        }
        let mut prev: HashMap<(i32, i32), (i32, i32)> = HashMap::new();
        let mut q = VecDeque::from([a]);
        prev.insert(a, a);
        while let Some(c) = q.pop_front() {
            if c == b {
                let mut out = vec![b];
                let mut at = b;
                while at != a {
                    at = prev[&at];
                    out.push(at);
                }
                out.reverse();
                return Some(out);
            }
            for (dx, dy) in [(0, 1), (1, 0), (0, -1), (-1, 0), (1, 1), (1, -1), (-1, 1), (-1, -1)] {
                let n = (c.0 + dx, c.1 + dy);
                if prev.contains_key(&n) || !self.open.contains_key(&n) {
                    continue;
                }
                if dx != 0 && dy != 0 && !(self.open.contains_key(&(c.0 + dx, c.1)) && self.open.contains_key(&(c.0, c.1 + dy))) {
                    continue;
                }
                prev.insert(n, c);
                q.push_back(n);
            }
        }
        None
    }
}

/// The settlements round the player and the people in them.
#[derive(Default)]
pub struct Villagers {
    towns: Vec<Arc<Town>>,
    block: Option<(i32, i32, u32)>,
    /// Routes worked out, by resident and errand.
    routes: HashMap<(u64, u64), Arc<Vec<(i32, i32)>>>,
    lag: HashMap<u64, u64>,
    stuck: HashMap<u64, u32>,
    pub now: Vec<Walker>,
    /// Survey on a worker thread instead of in `step` (the game does;
    /// tests step synchronously).
    behind: bool,
    pending: Option<((i32, i32, u32), std::sync::mpsc::Receiver<Vec<Arc<Town>>>)>,
}

/// The settlements round `player`, reusing the towns in `old`.
fn survey_near(world: &World, player: (i32, i32), old: &[Arc<Town>]) -> Vec<Arc<Town>> {
    let near = crate::world::settlements_near(player.0, player.1, REACH, world.seed);
    let mut keep: Vec<Arc<Town>> = Vec::new();
    for (id, bounds) in near {
        match old.iter().find(|t| t.id == id) {
            Some(t) => keep.push(t.clone()),
            None => {
                let _sp = crate::spike::scope("villagers survey", 2.0);
                keep.push(Arc::new(Town::survey(world, id, bounds)));
            }
        }
    }
    keep
}

impl Villagers {
    /// One that gathers on a worker thread, as the game wants.
    pub fn behind() -> Self {
        Self { behind: true, ..Default::default() }
    }

    fn gather(&mut self, world: &World, player: (i32, i32)) {
        let block = (player.0.div_euclid(24), player.1.div_euclid(24), world.seed);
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
            let keep = survey_near(world, player, &self.towns);
            self.adopt(block, keep);
            return;
        }
        // Surveyed off the game thread; the old towns go on until the
        // new ones land.
        let (tx, rx) = std::sync::mpsc::channel();
        let (snap, old) = (world.snapshot(), self.towns.clone());
        std::thread::spawn(move || {
            let _ = tx.send(survey_near(&snap, player, &old));
        });
        self.pending = Some((block, rx));
    }

    fn adopt(&mut self, block: (i32, i32, u32), keep: Vec<Arc<Town>>) {
        self.block = Some(block);
        let live: HashSet<u64> = keep.iter().flat_map(|t| t.residents.iter().map(|r| r.who)).collect();
        self.lag.retain(|w, _| live.contains(w));
        self.stuck.retain(|w, _| live.contains(w));
        self.routes.retain(|(w, _), _| live.contains(w));
        self.towns = keep;
    }

    /// The settlements surveyed round the player.
    pub fn towns(&self) -> &[Arc<Town>] {
        &self.towns
    }

    /// Where resident `r` of `town` is at their own time `t`, or `None`
    /// indoors. `hour_at(t)` is the hour of the day at tick `t`.
    fn figure(
        routes: &mut HashMap<(u64, u64), Arc<Vec<(i32, i32)>>>,
        town: &Town,
        r: &Resident,
        t: u64,
        hour_at: &dyn Fn(u64) -> f32,
    ) -> Option<Walker> {
        let k = (t + r.off) / LEG;
        let u = (t + r.off) % LEG;
        let start = |k: u64| (k * LEG).saturating_sub(r.off);
        let out = |k: u64| {
            let h = hour_at(start(k));
            h >= r.wake && h < r.sleep
        };
        if !out(k) {
            return None;
        }
        let home = town.homes[r.home].step;
        let dest = |k: u64| if out(k + 1) { town.pick(r, k) } else { home };
        let from = if k > 0 && out(k - 1) { dest(k - 1) } else { home };
        let to = dest(k);
        let path = routes
            .entry((r.who, k))
            .or_insert_with(|| Arc::new(town.route(from, to).unwrap_or_else(|| vec![from])))
            .clone();
        let len = path.len().saturating_sub(1) as f32;
        // Never more than most of the errand on the way: a long walk is
        // a brisker one.
        let pace = PACE.max(len / (LEG as f32 * 0.85));
        let walk = (len / pace).ceil() as u64;
        let s = (u as f32 * pace).min(len);
        // Home for a while: once through the door they are indoors for
        // the rest of the errand, and for the night if it is late.
        if u >= walk && to == home && len > 0.0 {
            return None;
        }
        if u >= walk && from == home && to == home {
            return None;
        }
        let i = s.floor() as usize;
        let j = (i + 1).min(path.len() - 1);
        let f = s - i as f32;
        let (a, b) = (path[i], path[j]);
        let p = (a.0 as f32 + (b.0 - a.0) as f32 * f, a.1 as f32 + (b.1 - a.1) as f32 * f);
        let tile = path[(s.round() as usize).min(path.len() - 1)];
        let moving = u < walk && len > 0.0;
        let (lo, hi) = (i.saturating_sub(1), (i + 2).min(path.len() - 1));
        let (mut fx, mut fy) = ((path[hi].0 - path[lo].0) as f32, (path[hi].1 - path[lo].1) as f32);
        if !moving || (fx == 0.0 && fy == 0.0) {
            // Standing: half turned to the camera, as the street's
            // idlers always stood.
            let a = (u01(r.who >> 12) - 0.5) * 1.9;
            (fx, fy) = (a.sin(), a.cos());
        }
        let l = fx.hypot(fy).max(1e-4);
        let pos = (
            (p.0 + 0.5).clamp(tile.0 as f32 + 0.02, tile.0 as f32 + 0.98),
            (p.1 + 0.5).clamp(tile.1 as f32 + 0.02, tile.1 as f32 + 0.98),
        );
        Some(Walker {
            who: r.who,
            fig: 0,
            kind: Kind::Resident,
            tile,
            pos,
            face: (fx / l, fy / l),
            walked: s + k as f32 * 7.0,
            moving,
            home: Some(town.homes[r.home].door),
            chore: 0,
        })
    }

    /// Move every villager round the player on to `tick`. As
    /// `Wayfarers::step`; `hour_at(t)` is the hour of the day at tick
    /// `t`.
    pub fn step(
        &mut self,
        world: &World,
        player: (i32, i32),
        tick: u64,
        hour_at: &dyn Fn(u64) -> f32,
        held: impl Fn(u64) -> bool,
        blocked: impl Fn(i32, i32) -> bool,
    ) {
        if world.dim != Dimension::Surface {
            self.now.clear();
            return;
        }
        self.gather(world, player);
        let mut now = Vec::new();
        for town in &self.towns {
            for r in &town.residents {
                let lag = self.lag.get(&r.who).copied().unwrap_or(0);
                let at = tick.saturating_sub(lag);
                let cur = Self::figure(&mut self.routes, town, r, at.saturating_sub(1), hour_at);
                let next = Self::figure(&mut self.routes, town, r, at, hour_at);
                let stepping = next.filter(|n| cur.is_none_or(|c| c.tile != n.tile));
                let in_way = stepping.is_some_and(|n| blocked(n.tile.0, n.tile.1));
                // A busy street: nobody steps into a 3x3 that already
                // holds four, they wait their turn.
                // Standing at `t` would put five in somebody's 3x3, theirs
                // or the newcomer's own.
                let busy = |t: (i32, i32), now: &[Walker]| {
                    let near = |a: (i32, i32), b: (i32, i32)| (a.0 - b.0).abs() <= 1 && (a.1 - b.1).abs() <= 1;
                    let round: Vec<(i32, i32)> = now.iter().map(|o| o.tile).filter(|&o| near(o, t)).collect();
                    round.len() >= 4 || round.iter().any(|&o| now.iter().filter(|p| near(p.tile, o)).count() >= 4)
                };
                let crowded = next.is_some_and(|n| busy(n.tile, &now));
                let patience = self.stuck.get(&r.who).copied().unwrap_or(0);
                if in_way || crowded {
                    self.stuck.insert(r.who, patience + 1);
                } else if patience > 0 {
                    self.stuck.remove(&r.who);
                }
                let still = |w: Option<Walker>| {
                    w.map(|mut c| {
                        c.moving = false;
                        c
                    })
                };
                let shown = if held(r.who) || (in_way && patience < 60) {
                    *self.lag.entry(r.who).or_insert(0) += 1;
                    still(cur)
                } else if crowded && patience < 600 {
                    if cur.is_none_or(|c| !busy(c.tile, &now)) {
                        *self.lag.entry(r.who).or_insert(0) += 1;
                        still(cur)
                    } else {
                        // Already in the crowd (the last look was a while
                        // ago): put them back along their way to where it
                        // was clear, as if they had waited there.
                        let back = (20..=600u64).step_by(20).find_map(|k| {
                            let w = Self::figure(&mut self.routes, town, r, at.saturating_sub(k), hour_at);
                            w.is_none_or(|w| !busy(w.tile, &now)).then_some((k, w))
                        });
                        match back {
                            Some((k, w)) => {
                                *self.lag.entry(r.who).or_insert(0) += k;
                                still(w)
                            }
                            // Stood there all along: step aside.
                            None => next.map(|mut n| {
                                let aside = (1..=3i32)
                                    .flat_map(|d| (-d..=d).flat_map(move |dy| (-d..=d).map(move |dx| (dx, dy))))
                                    .map(|(dx, dy)| (n.tile.0 + dx, n.tile.1 + dy))
                                    .find(|&c| town.open.contains_key(&c) && !busy(c, &now));
                                if let Some(c) = aside {
                                    n.tile = c;
                                    n.pos = (c.0 as f32 + 0.5, c.1 as f32 + 0.5);
                                    n.moving = false;
                                }
                                n
                            }),
                        }
                    }
                } else {
                    next
                };
                now.extend(shown);
            }
        }
        // Errands only ever look one back.
        if self.routes.len() > 4096 {
            let floor = tick.saturating_sub(4 * LEG) / LEG;
            self.routes.retain(|(_, k), _| *k + 2 >= floor);
        }
        self.now = now;
    }

    /// Who of the household behind `door` is indoors at `tick`, each as
    /// the walker they are when out (for the look), and whether the
    /// hour has them in bed.
    pub fn home_now(&mut self, door: (i32, i32), tick: u64, hour_at: &dyn Fn(u64) -> f32) -> Vec<(Walker, bool)> {
        let mut out = Vec::new();
        for town in &self.towns {
            let Some(hi) = town.homes.iter().position(|h| h.door == door) else {
                continue;
            };
            let step = town.homes[hi].step;
            for r in town.residents.iter().filter(|r| r.home == hi) {
                let lag = self.lag.get(&r.who).copied().unwrap_or(0);
                let at = tick.saturating_sub(lag);
                if Self::figure(&mut self.routes, town, r, at, hour_at).is_some() {
                    continue;
                }
                let h = hour_at(at);
                let w = Walker {
                    who: r.who,
                    fig: 0,
                    kind: Kind::Resident,
                    tile: step,
                    pos: (step.0 as f32 + 0.5, step.1 as f32 + 0.5),
                    face: (0.0, 1.0),
                    walked: 0.0,
                    moving: false,
                    home: Some(door),
                    chore: 0,
                };
                out.push((w, h < r.wake || h >= r.sleep));
            }
        }
        out
    }
}

/// How a house is spoken of: "the cottage by the well, in Brindle".
pub fn house_words(world: &World, door: (i32, i32)) -> String {
    let what = match crate::world::build_at(door.0, door.1, world.seed).map(|b| b.kind) {
        Some(BuildKind::Cottage) => "cottage",
        Some(BuildKind::LHouse) => "house with the crooked roof",
        Some(BuildKind::TwoStorey) => "tall house",
        Some(BuildKind::DirtHut) => "hut",
        Some(BuildKind::Roman) => "courtyard house",
        Some(BuildKind::FishersHut) => "fisher's hut on the water",
        _ => "house",
    };
    let near = |want: Tile, r: i32| {
        (-r..=r).flat_map(|dy| (-r..=r).map(move |dx| (dx, dy))).any(|(dx, dy)| world.get_cached(door.0 + dx, door.1 + dy) == want)
    };
    let by = if near(Tile::Well, 6) {
        " by the well"
    } else if crate::world::in_market_square(door.0, door.1 + 1) || near(Tile::Stall, 5) {
        " on the market"
    } else if near(Tile::Water, 3) || near(Tile::Dock, 3) {
        " down by the water"
    } else {
        ""
    };
    match crate::world::location_name_at(door.0, door.1, world.seed) {
        Some(place) => format!("the {what}{by}, in {place}"),
        None => format!("the {what}{by}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEED: u32 = 0xDEAD_BEEF;

    fn hour(h: f32) -> impl Fn(u64) -> f32 {
        move |t: u64| (h + t as f32 / HOUR).rem_euclid(24.0)
    }

    /// Settlements in a window north of home, the home village first.
    fn towns(world: &World) -> Vec<Arc<Town>> {
        let mut v = Villagers::default();
        let mut out: Vec<Arc<Town>> = Vec::new();
        // Home, then the nearest few settlements: placement moves with
        // world updates, so fixed points would sample open country.
        let mut ats = vec![(0, -20)];
        let mut vs = crate::world::villages_in_rect(-500, -700, 500, -60, SEED);
        vs.retain(|v| v.kind != crate::world::VillageKind::Floating);
        vs.sort_by_key(|v| v.ax.abs() + v.ay.abs());
        ats.extend(vs.iter().take(5).map(|v| (v.ax, v.ay)));
        for at in ats {
            v.block = None;
            v.gather(world, at);
            for t in v.towns() {
                if !out.iter().any(|o| o.id == t.id) {
                    out.push(t.clone());
                }
            }
        }
        out
    }

    /// Nobody lives anywhere but in a house, four to a house at most,
    /// the roster included, and every settlement with houses has people.
    #[test]
    fn people_are_households_and_nothing_more() {
        let world = World::new(SEED);
        let ts = towns(&world);
        assert!(ts.len() >= 4, "{} settlements sampled", ts.len());
        let mut v = Villagers::default();
        for t in &ts {
            let cap = t.homes.iter().map(|h| h.size).sum::<u32>();
            assert!(t.homes.iter().all(|h| (1..=PER_HOUSE).contains(&h.size)));
            assert!(t.population() as u32 + t.roster <= cap.max(t.roster), "{:?}: {} people and {} named for {} houses", t.id, t.population(), t.roster, t.homes.len());
            if t.id != (0, 0) {
                assert!(t.roster as usize <= 3 + t.homes.len(), "{:?}: roster of {}", t.id, t.roster);
            }
            println!("{:?}: {} houses, {} residents, {} named", t.id, t.homes.len(), t.population(), t.roster);
            // Out by day at most everyone, at once.
            let centre = ((t.bounds.0 + t.bounds.2) / 2, (t.bounds.1 + t.bounds.3) / 2);
            let mut most = 0;
            for tick in (0..LEG * 30).step_by(97) {
                v.step(&world, centre, tick, &hour(10.0), |_| false, |_, _| false);
                let here = v.now.iter().filter(|w| {
                    (t.bounds.0..=t.bounds.2).contains(&w.tile.0) && (t.bounds.1..=t.bounds.3).contains(&w.tile.1)
                });
                most = most.max(here.count());
            }
            assert!(most as u32 <= PER_HOUSE * t.homes.len() as u32);
        }
    }

    /// By day they are about, never more than a few in one place; at
    /// night they are indoors.
    #[test]
    fn about_by_day_and_in_by_night() {
        let world = World::new(SEED);
        let ts = towns(&world);
        let mut v = Villagers::default();
        let (mut day_seen, mut night_seen, mut moving, mut n) = (0usize, 0usize, 0usize, 0usize);
        for t in ts.iter().filter(|t| t.population() >= 4) {
            let centre = ((t.bounds.0 + t.bounds.2) / 2, (t.bounds.1 + t.bounds.3) / 2);
            for (h, night) in [(11.0f32, false), (14.0, false), (1.0, true), (3.5, true)] {
                for tick in (LEG * 4..LEG * 12).step_by(211) {
                    v.step(&world, centre, tick, &hour(h - LEG as f32 * 4.0 / HOUR), |_| false, |_, _| false);
                    let here: Vec<&Walker> = v.now.iter().filter(|w| w.home.is_some_and(|d| t.homes.iter().any(|hs| hs.door == d))).collect();
                    if night {
                        night_seen += here.len();
                    } else {
                        day_seen += here.len();
                        moving += here.iter().filter(|w| w.moving).count();
                        n += 1;
                        for w in &here {
                            let crowd = here.iter().filter(|o| (o.tile.0 - w.tile.0).abs() <= 1 && (o.tile.1 - w.tile.1).abs() <= 1).count();
                            assert!(crowd <= 4, "{crowd} villagers in a huddle at {:?}", w.tile);
                        }
                    }
                }
            }
        }
        println!("by day {:.1} out per look, {}% of them walking; at night {night_seen}", day_seen as f32 / n as f32, moving * 100 / day_seen.max(1));
        assert!(day_seen > 0, "nobody about by day");
        assert_eq!(night_seen, 0, "villagers out in the small hours");
        assert!(moving * 3 >= day_seen, "most villagers standing about");
    }

    /// Everyone stands on open ground inside their settlement, drawn
    /// inside their tile, and steps at most one tile a tick.
    #[test]
    fn villagers_keep_to_the_streets() {
        let world = World::new(SEED);
        let mut v = Villagers::default();
        let mut last: HashMap<u64, (i32, i32)> = HashMap::new();
        let mut any = false;
        for tick in 0..LEG * 6 {
            v.step(&world, (0, -20), tick, &hour(9.0), |_| false, |_, _| false);
            for w in &v.now {
                any = true;
                assert!(open_tile(world.get_cached(w.tile.0, w.tile.1)), "{w:?} off the street");
                assert!(w.pos.0 >= w.tile.0 as f32 && w.pos.0 <= w.tile.0 as f32 + 1.0, "{w:?}");
                assert!(w.pos.1 >= w.tile.1 as f32 && w.pos.1 <= w.tile.1 as f32 + 1.0, "{w:?}");
                if let Some(l) = last.insert(w.who, w.tile) {
                    assert!((l.0 - w.tile.0).abs() <= 1 && (l.1 - w.tile.1).abs() <= 1, "{w:?} jumped from {l:?}");
                }
            }
            last.retain(|k, _| v.now.iter().any(|w| w.who == *k));
        }
        assert!(any, "nobody about in the home village");
    }
}
