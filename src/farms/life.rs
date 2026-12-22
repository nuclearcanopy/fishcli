//! A farm's year and day: which crop is in which field, how far on it
//! is at any minute, where each farmer is and what they are doing, and
//! what has gone into the crop store.
//!
//! All of it is a function of the farm and the game clock. A field runs
//! in cycles of `Field::len` days: day 0 the ground is manured, ploughed
//! and harrowed, day 1 it is sown, then it grows for the crop's days
//! (watered unless it rains, hoed now and then), the day it is ripe it
//! is harvested, and grain stands in stooks a day before it is carted.
//! Every fifth cycle the field lies fallow under clover. A farmer's day
//! is worked out from the jobs the farmer's fields need that day, and
//! the minute the farmer reaches each tile is the minute that tile
//! changes. Nothing is saved: coming back after a week finds the fields
//! exactly as they would have been.

use super::{Cell, Farm, Field};
use crate::crops::{Crop, Family, Form, Reap, CROPS};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// Game minutes in a day.
pub const DAY: f64 = 1440.0;
/// Tiles a game minute: the villagers' two fifths of a tile a second.
pub const PACE: f64 = 2.4;
/// Tiles a can waters.
const CAN: usize = 12;
/// Days of harvest the store holds before the town has eaten it.
pub const KEEP_DAYS: i64 = 14;
/// Hens and beasts.
pub const HENS: u32 = 4;

/// What a farmer is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Act {
    None = 0,
    Walk,
    Manure,
    Plough,
    Harrow,
    Poles,
    Broadcast,
    Plant,
    Water,
    Fill,
    Hoe,
    Scythe,
    Dig,
    Pick,
    Cut,
    Pull,
    Stook,
    Cart,
    Deposit,
    Feed,
    Thresh,
    Rest,
    Fetch,
    Mend,
    Shoo,
}

/// What a farmer is carrying.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Gear {
    None = 0,
    Fork,
    Plough,
    Rake,
    Mallet,
    SeedBag,
    Can,
    Hoe,
    Scythe,
    Spade,
    Basket,
    Knife,
    Barrow,
    Sack,
    Bucket,
    Flail,
}

impl Act {
    pub fn from_u8(v: u8) -> Act {
        use Act::*;
        const ALL: [Act; 25] = [None, Walk, Manure, Plough, Harrow, Poles, Broadcast, Plant, Water, Fill, Hoe, Scythe, Dig, Pick, Cut, Pull, Stook, Cart, Deposit, Feed, Thresh, Rest, Fetch, Mend, Shoo];
        ALL.get(v as usize).copied().unwrap_or(None)
    }

    /// What they would say they are at.
    pub fn words(self) -> &'static str {
        match self {
            Act::None | Act::Walk => "on the way somewhere",
            Act::Manure => "spreading muck",
            Act::Plough => "ploughing",
            Act::Harrow => "harrowing",
            Act::Poles => "setting poles",
            Act::Broadcast => "sowing broadcast",
            Act::Plant => "planting out",
            Act::Water => "watering",
            Act::Fill => "filling the can",
            Act::Hoe => "hoeing the weeds",
            Act::Scythe => "scything",
            Act::Dig => "digging",
            Act::Pick => "picking",
            Act::Cut => "cutting",
            Act::Pull => "pulling",
            Act::Stook => "carting the sheaves",
            Act::Cart => "taking the cart to the store",
            Act::Deposit => "unloading at the store",
            Act::Feed => "feeding the beasts",
            Act::Thresh => "threshing",
            Act::Rest => "having a sit down",
            Act::Fetch => "at the tool rack",
            Act::Mend => "mending the fence",
            Act::Shoo => "chasing the birds off",
        }
    }
}

impl Gear {
    pub fn from_u8(v: u8) -> Gear {
        use Gear::*;
        const ALL: [Gear; 16] = [None, Fork, Plough, Rake, Mallet, SeedBag, Can, Hoe, Scythe, Spade, Basket, Knife, Barrow, Sack, Bucket, Flail];
        ALL.get(v as usize).copied().unwrap_or(None)
    }
}

/// `Walker::chore` for a farmer at work: act, then gear.
pub fn chore(act: Act, gear: Gear) -> u16 {
    act as u16 | (gear as u16) << 8
}

pub fn unchore(c: u16) -> (Act, Gear) {
    (Act::from_u8(c as u8), Gear::from_u8((c >> 8) as u8))
}

// ---- the calendar ----------------------------------------------------------

pub fn season_of_day(day: i64) -> crate::gametime::Season {
    let month = (day.max(0) as u64 / crate::gametime::DAYS_PER_MONTH) % crate::gametime::MONTHS_PER_YEAR;
    crate::gametime::season_for_month(month as u32)
}

/// The weather over the farm on a day: (rain 0..1, storm).
pub fn weather(farm: &Farm, day: i64, seed: u32) -> (f32, bool) {
    let w = crate::weather::weather_for_with_season(day.max(0) as u64, crate::world::Dimension::Surface, farm.biome, seed, season_of_day(day));
    let r = w.rain().max(w.snow() * 0.5);
    (r, w == crate::weather::Weather::Thunderstorm || w == crate::weather::Weather::Blizzard)
}

/// One cycle of one field.
#[derive(Clone, Copy, Debug)]
pub struct Cycle {
    pub index: i64,
    /// First day of the cycle.
    pub start: i64,
    /// `None` lies fallow.
    pub crop: Option<&'static Crop>,
    /// Muck spread before ploughing.
    pub manure: bool,
}

impl Cycle {
    /// Day of the cycle the crop is harvested on.
    pub fn harvest_day(&self) -> Option<i64> {
        self.crop.map(|c| self.start + 2 + c.grow as i64)
    }
    /// Day the crop goes to the store.
    pub fn cart_day(&self, len: u32) -> Option<i64> {
        let c = self.crop?;
        let h = self.start + 2 + c.grow as i64;
        Some(if c.reap == Reap::Scythe && h + 1 < self.start + len as i64 { h + 1 } else { h })
    }
}

fn mixh(a: u64) -> u64 {
    let mut z = a.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// The cycle field `f` of `farm` is in on `day`.
pub fn cycle(farm: &Farm, f: &Field, day: i64) -> Cycle {
    let len = f.len as i64;
    let d = day + f.off as i64;
    let index = d.div_euclid(len);
    let start = day - d.rem_euclid(len);
    let season = crate::crops::season_bit(season_of_day(start + 1));
    let h = mixh((f.salt as u64) << 32 ^ index as u64);
    let pick = |ok: &dyn Fn(&Crop) -> bool| -> Option<&'static Crop> {
        let c: Vec<&'static Crop> = CROPS
            .iter()
            .filter(|c| c.climate & farm.climate != 0 && c.seasons & season != 0 && c.grow as i64 + 3 <= len && (c.form == Form::Paddy) == f.paddy && ok(c))
            .collect();
        (!c.is_empty()).then(|| c[(h % c.len() as u64) as usize])
    };
    let crop = if f.paddy {
        if index.rem_euclid(4) == 3 {
            None
        } else {
            pick(&|_| true)
        }
    } else {
        let slot = (index + (f.salt % 5) as i64).rem_euclid(5);
        let fam: &[Family] = match slot {
            0 => &[Family::Grain],
            1 => &[Family::Legume],
            2 => &[Family::Root],
            3 => match (index / 5).rem_euclid(3) {
                0 => &[Family::Leaf],
                1 => &[Family::Fruit],
                _ => &[Family::Fibre],
            },
            _ => &[],
        };
        if fam.is_empty() {
            None
        } else {
            pick(&|c| fam.contains(&c.family)).or_else(|| pick(&|_| true))
        }
    };
    Cycle { index, start, crop, manure: index.rem_euclid(2) == 0, }
}

// ---- jobs --------------------------------------------------------------------

/// A job a field needs on a day.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Job {
    Gather,
    Harvest,
    Poles,
    Sow,
    Manure,
    Plough,
    Harrow,
    Water,
    Hoe,
}

impl Job {
    fn critical(self) -> bool {
        !matches!(self, Job::Water | Job::Hoe)
    }
}

/// The jobs field `f` needs on `day`, in the order they are done.
pub fn jobs(farm: &Farm, f: &Field, day: i64, rain: f32) -> Vec<Job> {
    let cy = cycle(farm, f, day);
    let Some(crop) = cy.crop else { return Vec::new() };
    let k = day - cy.start;
    let g = crop.grow as i64;
    let mut out = Vec::new();
    match k {
        0 => {
            if cy.manure {
                out.push(Job::Manure);
            }
            out.push(Job::Plough);
            out.push(Job::Harrow);
        }
        1 => {
            if crop.form == Form::Pole {
                out.push(Job::Poles);
            }
            out.push(Job::Sow);
            if rain < 0.3 && !f.paddy {
                out.push(Job::Water);
            }
        }
        k if k >= 2 && k < 2 + g => {
            if rain < 0.3 && !f.paddy {
                out.push(Job::Water);
            }
            if k == 3 || k == 5 {
                out.push(Job::Hoe);
            }
        }
        k if k == 2 + g => {
            out.push(Job::Harvest);
            if cy.cart_day(f.len) == Some(day) && crop.reap == Reap::Scythe {
                out.push(Job::Gather);
            }
        }
        k if Some(cy.start + k) == cy.cart_day(f.len) && crop.reap == Reap::Scythe => out.push(Job::Gather),
        _ => {}
    }
    out
}

/// Whether a tile carries a stook once its grain is cut.
pub fn stook(f: &Field, x: i32, y: i32) -> bool {
    (x - f.rect.0) % 3 == 1 && (y - f.rect.1) % 3 == 1
}

/// Units a field yields.
pub fn yield_of(f: &Field, crop: &Crop) -> u32 {
    (f.area() as u32 * crop.yield10 as u32 / 10).max(1)
}

// ---- the day -----------------------------------------------------------------

/// Where a farmer is over a stretch of the day.
#[derive(Clone, Debug)]
pub enum Way {
    /// Walking a route, ends included.
    Walk(Arc<Vec<(i32, i32)>>),
    /// On a tile, having stepped onto it from `from`.
    At { tile: (i32, i32), from: (i32, i32), face: (f32, f32) },
    /// Indoors.
    In,
}

#[derive(Clone, Debug)]
pub struct Seg {
    /// Minutes since the start of the day.
    pub t0: f64,
    pub t1: f64,
    pub way: Way,
    pub act: Act,
    pub gear: Gear,
}

/// One day of a farm, worked out once.
pub struct DayPlan {
    pub day: i64,
    pub rain: f32,
    pub storm: bool,
    /// Per farmer, in time order, covering the whole day.
    pub farmers: Vec<Vec<Seg>>,
    /// The minute (of this day) each tile of a field is passed by a job.
    passes: HashMap<(usize, Job), Vec<f32>>,
    /// What went into the store: (minute of the day, item, units).
    pub deposits: Vec<(f64, &'static str, u32)>,
}

impl DayPlan {
    /// When job `j` reached tile `i` of field `f` today, if it did.
    pub fn pass(&self, f: usize, j: Job, i: usize) -> Option<f32> {
        self.passes.get(&(f, j)).and_then(|v| v.get(i).copied()).filter(|t| t.is_finite())
    }
    pub fn has(&self, f: usize, j: Job) -> bool {
        self.passes.contains_key(&(f, j))
    }
}

struct Builder<'a> {
    farm: &'a Farm,
    t: f64,
    at: (i32, i32),
    gear: Gear,
    segs: Vec<Seg>,
    routes: &'a mut HashMap<((i32, i32), (i32, i32), i32), Arc<Vec<(i32, i32)>>>,
}

impl Builder<'_> {
    fn push(&mut self, dur: f64, way: Way, act: Act) {
        let t1 = self.t + dur.max(0.0);
        self.segs.push(Seg { t0: self.t, t1, way, act, gear: self.gear });
        self.t = t1;
    }

    fn stand(&mut self, dur: f64, act: Act, face: (f32, f32)) {
        let at = self.at;
        self.push(dur, Way::At { tile: at, from: at, face }, act);
    }

    /// Walk to `to`, over the walkways and, if given, field `inside`.
    fn walk(&mut self, to: (i32, i32), inside: Option<usize>, act: Act) {
        if self.at == to {
            return;
        }
        let key = (self.at, to, inside.map(|i| i as i32).unwrap_or(-1));
        let farm = self.farm;
        let from = self.at;
        let route = self
            .routes
            .entry(key)
            .or_insert_with(|| {
                let f = inside.map(|i| &farm.fields[i]);
                let (bx0, by0, bx1, by1) = farm.bbox;
                let open = |x: i32, y: i32| (x, y) == to || farm.walkway(x, y) || (f.is_some_and(|f| f.contains(x, y)) && matches!(farm.cell(x, y), Some(Cell::Field(_))));
                Arc::new(super::bfs(from, |p| p == to, open, (bx0 - 1, by0 - 1, bx1 + 1, by1 + 1)).unwrap_or_else(|| vec![from, to]))
            })
            .clone();
        let dur = (route.len() as f64 - 1.0).max(1.0) / PACE;
        self.push(dur, Way::Walk(route), act);
        self.at = to;
    }

    fn fetch(&mut self, gear: Gear) {
        if self.gear == gear {
            return;
        }
        self.walk(self.farm.rack_step, None, Act::Walk);
        self.stand(2.0, Act::Fetch, face(self.farm.rack_step, lean_to(self.farm)));
        self.gear = gear;
    }

    /// Work `tiles` of field `fi` in order at `per` minutes a tile,
    /// returning the minute each was reached.
    fn work(&mut self, fi: usize, tiles: &[(usize, (i32, i32))], per: f64, act: Act, refill: bool, n: usize) -> Vec<f32> {
        let mut passes = vec![f32::NAN; n];
        let mut since = 0;
        let mut prev = self.at;
        for (k, &(i, tile)) in tiles.iter().enumerate() {
            if refill && since >= CAN {
                // Off to the butt and back.
                self.walk(self.farm.butt_step, Some(fi), Act::Walk);
                self.stand(1.5, Act::Fill, face(self.farm.butt_step, butt(self.farm)));
                since = 0;
                prev = self.at;
            }
            if k == 0 || (tile.0 - prev.0).abs() + (tile.1 - prev.1).abs() > 1 {
                self.walk(tile, Some(fi), Act::Walk);
                prev = self.at;
            }
            let next = tiles.get(k + 1).map(|t| t.1).unwrap_or(tile);
            let dir = if next != tile { face(tile, next) } else { face(prev, tile) };
            passes[i] = self.t as f32;
            self.push(per, Way::At { tile, from: prev, face: dir }, act);
            self.at = tile;
            prev = tile;
            since += 1;
        }
        passes
    }
}

fn face(a: (i32, i32), b: (i32, i32)) -> (f32, f32) {
    let (dx, dy) = ((b.0 - a.0) as f32, (b.1 - a.1) as f32);
    let l = dx.hypot(dy);
    if l < 1e-3 {
        (0.0, 1.0)
    } else {
        (dx / l, dy / l)
    }
}

fn lean_to(farm: &Farm) -> (i32, i32) {
    farm.props.iter().find(|p| p.1 == super::Prop::LeanTo).map(|p| p.0).unwrap_or(farm.rack_step)
}

fn butt(farm: &Farm) -> (i32, i32) {
    farm.props.iter().find(|p| p.1 == super::Prop::Butt).map(|p| p.0).unwrap_or(farm.butt_step)
}

/// Minutes a tile of each job takes, what it is done with, and what it
/// looks like being done.
fn method(j: Job, crop: &Crop) -> (f64, Gear, Act) {
    match j {
        Job::Manure => (0.22, Gear::Fork, Act::Manure),
        Job::Plough => (0.42, Gear::Plough, Act::Plough),
        Job::Harrow => (0.22, Gear::Rake, Act::Harrow),
        Job::Poles => (0.30, Gear::Mallet, Act::Poles),
        Job::Sow if crop.family == Family::Grain && crop.form != Form::Maize => (0.16, Gear::SeedBag, Act::Broadcast),
        Job::Sow => (0.35, Gear::SeedBag, Act::Plant),
        Job::Water => (0.25, Gear::Can, Act::Water),
        Job::Hoe => (0.27, Gear::Hoe, Act::Hoe),
        Job::Harvest => match crop.reap {
            Reap::Scythe => (0.32, Gear::Scythe, Act::Scythe),
            Reap::Dig => (0.55, Gear::Spade, Act::Dig),
            Reap::Pick => (0.40, Gear::Basket, Act::Pick),
            Reap::Cut => (0.37, Gear::Knife, Act::Cut),
            Reap::Pull => (0.35, Gear::Basket, Act::Pull),
        },
        Job::Gather => (0.8, Gear::Barrow, Act::Stook),
    }
}

/// Plan one farmer's day.
fn farmer_day(farm: &Farm, me: u8, day: i64, rain: f32, storm: bool, passes: &mut HashMap<(usize, Job), Vec<f32>>, deposits: &mut Vec<(f64, &'static str, u32)>, routes: &mut HashMap<((i32, i32), (i32, i32), i32), Arc<Vec<(i32, i32)>>>) -> Vec<Seg> {
    let h = mixh((farm.vhash as u64) << 20 ^ (me as u64) << 8 ^ day as u64);
    let wake = 5.5 * 60.0 + (h % 50) as f64 + me as f64 * 6.0;
    let bed = 19.0 * 60.0 + ((h >> 8) % 60) as f64;
    let mut b = Builder { farm, t: 0.0, at: farm.door_step, gear: Gear::None, segs: Vec::new(), routes };
    b.push(wake, Way::In, Act::None);
    b.stand(3.0, Act::None, (0.0, 1.0));
    // The beasts are fed first thing, by the first one up.
    if me == 0 {
        b.gear = Gear::Bucket;
        b.walk(farm.trough_step, None, Act::Walk);
        b.stand(8.0, Act::Feed, (0.0, -1.0));
        b.gear = Gear::None;
    }
    let mut todo: Vec<(Job, usize)> = Vec::new();
    for (fi, f) in farm.fields.iter().enumerate() {
        if f.farmer != me {
            continue;
        }
        for j in jobs(farm, f, day, rain) {
            todo.push((j, fi));
        }
    }
    // Harvest and gathering first, then sowing, then the ground for the
    // next crop, then the watering and the hoe. A field's own jobs stay
    // in their order: muck, plough, harrow.
    todo.sort_by_key(|&(j, fi)| (match j {
        Job::Gather | Job::Harvest => 0,
        Job::Poles | Job::Sow => 1,
        Job::Manure | Job::Plough | Job::Harrow => 2,
        Job::Water => 3,
        Job::Hoe => 4,
    }, fi, j));
    let mut rested = false;
    let rest = |b: &mut Builder, rested: &mut bool| {
        if *rested {
            return;
        }
        *rested = true;
        let g = b.gear;
        b.walk(farm.bench, None, Act::Walk);
        let until = (13.0 * 60.0f64).max(b.t + 40.0);
        b.gear = g;
        b.stand(until - b.t, Act::Rest, (0.0, 1.0));
    };
    let mut threshed = false;
    // Storms and downpours keep him in but for what cannot wait.
    let indoors = storm || rain >= 0.8;
    // Pace: an easy day is worked steadily, a heavy one briskly, so the
    // day's work fits between the morning feed and about five.
    let load: f64 = todo
        .iter()
        .filter(|(j, _)| !indoors || j.critical())
        .filter_map(|&(j, fi)| {
            let f = &farm.fields[fi];
            let crop = cycle(farm, f, day).crop?;
            let n = if j == Job::Gather { f.order.iter().filter(|&&(x, y)| stook(f, x, y)).count() } else { f.order.len() };
            Some(method(j, crop).0 * n as f64)
        })
        .sum();
    let pace = if load > 0.0 { (7.0 * 60.0 / load).clamp(1.0, 2.2) } else { 1.0 };
    for (j, fi) in todo {
        if indoors && !j.critical() {
            continue;
        }
        if !j.critical() && b.t > 17.0 * 60.0 {
            continue;
        }
        if b.t > 12.0 * 60.0 {
            rest(&mut b, &mut rested);
        }
        let f = &farm.fields[fi];
        let cy = cycle(farm, f, day);
        let Some(crop) = cy.crop else { continue };
        let (per, gear, act) = method(j, crop);
        let per = per * pace;
        let n = f.order.len();
        match j {
            Job::Plough => {
                // Yoke the ox in the pen first.
                b.walk(farm.trough_step, None, Act::Walk);
                b.stand(3.0, Act::Fetch, (0.0, -1.0));
                b.gear = gear;
            }
            Job::Manure => {
                b.fetch(gear);
                b.walk(farm.manure_step, None, Act::Walk);
                b.stand(4.0, Act::Manure, face(farm.manure_step, (farm.manure_step.0 - 1, farm.manure_step.1)));
            }
            Job::Water => {
                b.fetch(gear);
                b.walk(farm.butt_step, None, Act::Walk);
                b.stand(1.5, Act::Fill, face(farm.butt_step, butt(farm)));
            }
            Job::Gather => {
                b.fetch(gear);
            }
            _ => b.fetch(gear),
        }
        let tiles: Vec<(usize, (i32, i32))> = if j == Job::Gather {
            f.order.iter().copied().enumerate().filter(|(_, (x, y))| stook(f, *x, *y)).collect()
        } else {
            f.order.iter().copied().enumerate().collect()
        };
        let p = b.work(fi, &tiles, per, act, j == Job::Water, n);
        passes.insert((fi, j), p);
        match j {
            Job::Plough => {
                b.walk(farm.trough_step, Some(fi), Act::Walk);
                b.stand(3.0, Act::Fetch, (0.0, -1.0));
                b.gear = Gear::None;
            }
            Job::Harvest if crop.reap != Reap::Scythe => cart(&mut b, fi, crop, day, deposits),
            Job::Gather => {
                if !threshed {
                    threshed = true;
                    b.walk(farm.thresh, Some(fi), Act::Walk);
                    b.gear = Gear::Flail;
                    b.stand(24.0, Act::Thresh, (1.0, 0.0));
                    b.gear = Gear::Barrow;
                }
                cart(&mut b, fi, crop, day, deposits);
            }
            _ => {}
        }
    }
    // Back with the tools, then odd jobs until the evening feed.
    if b.gear != Gear::None {
        b.walk(farm.rack_step, None, Act::Walk);
        b.stand(2.0, Act::Fetch, face(farm.rack_step, lean_to(farm)));
        b.gear = Gear::None;
    }
    if indoors && b.t < 17.0 * 60.0 {
        // In by the fire until the evening round.
        b.walk(farm.door_step, None, Act::Walk);
        b.stand(1.0, Act::None, (0.0, -1.0));
        b.push(17.0 * 60.0 - b.t, Way::In, Act::None);
        b.stand(2.0, Act::None, (0.0, 1.0));
    }
    let mut odd = 0u64;
    while b.t < 17.2 * 60.0 && !indoors {
        if b.t > 11.6 * 60.0 {
            rest(&mut b, &mut rested);
            if b.t >= 17.2 * 60.0 {
                break;
            }
        }
        let r = mixh(h ^ odd.wrapping_mul(0x51ED));
        odd += 1;
        let mine: Vec<&Field> = farm.fields.iter().filter(|f| f.farmer == me).collect();
        if mine.is_empty() {
            break;
        }
        let f = mine[(r % mine.len() as u64) as usize];
        // A walk round to the field's edge to look it over, see the
        // birds off it, or mend the fence by it.
        let (ex, ey) = (f.rect.0 - 1, f.rect.1 + ((r >> 8) as i32).rem_euclid(f.rect.3 - f.rect.1 + 1));
        let spot = if farm.walkway(ex, ey) { (ex, ey) } else { (f.rect.2 + 1, ey) };
        if !farm.walkway(spot.0, spot.1) {
            break;
        }
        b.walk(spot, None, Act::Walk);
        let (act, gear, dur) = match r >> 20 & 3 {
            0 => (Act::Shoo, Gear::None, 6.0),
            1 => (Act::Mend, Gear::Mallet, 14.0),
            _ => (Act::None, Gear::None, 10.0),
        };
        b.gear = gear;
        b.stand(dur, act, face(spot, ((f.rect.0 + f.rect.2) / 2, (f.rect.1 + f.rect.3) / 2)));
        b.gear = Gear::None;
        if b.t > 16.5 * 60.0 {
            break;
        }
    }
    if me == 0 {
        b.gear = Gear::Bucket;
        b.walk(farm.trough_step, None, Act::Walk);
        b.stand(8.0, Act::Feed, (0.0, -1.0));
        b.gear = Gear::None;
    }
    // An hour on the bench at dusk, then in; straight in when wet.
    if !indoors && b.t < bed {
        b.walk(farm.bench, None, Act::Walk);
        b.stand((bed - b.t).min(70.0), Act::Rest, (0.0, 1.0));
    }
    b.walk(farm.door_step, None, Act::Walk);
    b.stand(2.0, Act::None, (0.0, -1.0));
    let t = b.t;
    b.push((DAY - t).max(0.0), Way::In, Act::None);
    b.segs
}

/// Load the cart in the yard, push it to the store and unload.
fn cart(b: &mut Builder, fi: usize, crop: &'static Crop, _day: i64, deposits: &mut Vec<(f64, &'static str, u32)>) {
    let farm = b.farm;
    b.gear = Gear::Barrow;
    b.walk(farm.cart_step, Some(fi), Act::Walk);
    b.stand(3.0, Act::Cart, (-1.0, 0.0));
    b.walk(farm.store_step, None, Act::Cart);
    b.gear = Gear::Sack;
    b.stand(7.0, Act::Deposit, (0.0, -1.0));
    deposits.push((b.t, crop.id, yield_of(&farm.fields[fi], crop)));
    b.gear = Gear::Barrow;
    b.walk(farm.cart_step, None, Act::Cart);
    b.stand(2.0, Act::Cart, (-1.0, 0.0));
    b.gear = Gear::None;
}

fn build_day(farm: &Farm, day: i64, seed: u32) -> DayPlan {
    let _sp = crate::spike::scope("farm day", 2.0).what(|| format!("{:?} day {day}", farm.town));
    let (rain, storm) = weather(farm, day, seed);
    let mut passes = HashMap::new();
    let mut deposits = Vec::new();
    let mut routes = HashMap::new();
    let farmers = (0..farm.farmers).map(|me| farmer_day(farm, me, day, rain, storm, &mut passes, &mut deposits, &mut routes)).collect();
    // The hens lay and the cow is milked; it goes over with the rest.
    deposits.push((7.5 * 60.0, crate::crops::EGGS, HENS * if storm { 1 } else { 2 } / 2));
    deposits.push((7.5 * 60.0, crate::crops::MILK, 2));
    DayPlan { day, rain, storm, farmers, passes, deposits }
}

type PlanKey = ((i32, i32), u32, i64);
static PLANS: Mutex<Option<HashMap<PlanKey, Arc<DayPlan>>>> = Mutex::new(None);

/// The plan for `day`, built once.
pub fn day_plan(farm: &Farm, day: i64, seed: u32) -> Arc<DayPlan> {
    let key = (farm.town, seed, day);
    if let Some(p) = PLANS.lock().unwrap().as_ref().and_then(|m| m.get(&key).cloned()) {
        return p;
    }
    let p = Arc::new(build_day(farm, day, seed));
    let mut m = PLANS.lock().unwrap();
    let m = m.get_or_insert_with(Default::default);
    if m.len() > 600 {
        m.retain(|k, _| (k.2 - day).abs() <= KEEP_DAYS + 2);
    }
    m.entry(key).or_insert(p).clone()
}

// ---- what a tile looks like ------------------------------------------------

/// The ground and what is on it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Stage {
    /// Clover and grass, `0..1` grown in.
    Fallow(f32),
    /// Stubble or bare picked-over ground after a crop.
    Stubble,
    /// Muck spread on the old ground.
    Manured,
    /// Fresh furrows.
    Ploughed,
    /// Raked fine.
    Harrowed,
    /// Seed in, nothing up.
    Sown,
    /// Up and growing, `0..1` of the way to ripe.
    Growing(f32),
    Ripe,
    /// Mown grain with a stook standing on the tile or not.
    Cut { stook: bool },
}

#[derive(Clone, Copy, Debug)]
pub struct Look {
    pub stage: Stage,
    /// The crop growing, or the one before for stubble.
    pub crop: Option<&'static Crop>,
    /// `0..1`: how freshly watered or rained on.
    pub wet: f32,
    /// Poles standing.
    pub poles: bool,
    pub paddy: bool,
    /// Weeds coming through, `0..1`.
    pub weeds: f32,
}

/// How field `fi`'s tile `i` looks at absolute game minute `t`.
pub fn look(farm: &Farm, fi: usize, i: usize, t: f64, seed: u32) -> Look {
    let f = &farm.fields[fi];
    let day = (t / DAY).floor() as i64;
    let m = (t - day as f64 * DAY) as f32;
    let cy = cycle(farm, f, day);
    let k = day - cy.start;
    let plan = day_plan(farm, day, seed);
    let passed = |j: Job| plan.pass(fi, j, i).is_some_and(|p| m >= p);
    let (x, y) = f.order.get(i).copied().unwrap_or((f.rect.0, f.rect.1));
    let mut wet = plan.rain.min(1.0) * 0.9;
    if let Some(p) = plan.pass(fi, Job::Water, i) {
        if m >= p {
            wet = wet.max(1.0 - (m - p) / 420.0);
        }
    }
    if m < 9.0 * 60.0 {
        // Last evening's watering is still in the ground at dawn.
        let y = day_plan(farm, day - 1, seed);
        if let Some(p) = y.pass(fi, Job::Water, i) {
            wet = wet.max(0.5 - (m + DAY as f32 - p) / 1400.0);
        }
    }
    let wet = wet.clamp(0.0, 1.0);
    let before = |at: i64| -> (Stage, Option<&'static Crop>) {
        // What the previous cycle left: stubble, or clover after fallow.
        let prev = cycle(farm, f, at - 1);
        match prev.crop {
            Some(c) => (Stage::Stubble, Some(c)),
            None => (Stage::Fallow(1.0), None),
        }
    };
    let base = Look { stage: Stage::Stubble, crop: cy.crop, wet, poles: false, paddy: f.paddy, weeds: 0.0 };
    let Some(crop) = cy.crop else {
        // Fallow: clover comes up through the old stubble.
        let g = ((k as f32 + m / DAY as f32) / f.len as f32 * 1.6 + 0.15).min(1.0);
        let (_, prev) = before(cy.start);
        return Look { stage: Stage::Fallow(g), crop: prev, ..base };
    };
    let g = crop.grow as i64;
    let poles = crop.form == Form::Pole;
    match k {
        0 => {
            let (st, prev) = before(cy.start);
            let stage = if passed(Job::Harrow) {
                Stage::Harrowed
            } else if passed(Job::Plough) {
                Stage::Ploughed
            } else if passed(Job::Manure) {
                Stage::Manured
            } else {
                st
            };
            let crop = if matches!(stage, Stage::Stubble | Stage::Fallow(_) | Stage::Manured) { prev } else { Some(crop) };
            Look { stage, crop, ..base }
        }
        1 => {
            let stage = if passed(Job::Sow) { Stage::Sown } else { Stage::Harrowed };
            Look { stage, poles: poles && passed(Job::Poles), ..base }
        }
        k if k < 2 + g => {
            let sow = day_plan(farm, cy.start + 1, seed).pass(fi, Job::Sow, i).unwrap_or(9.0 * 60.0) as f64;
            let sown = (cy.start + 1) as f64 * DAY + sow;
            let p = ((t - sown) / (g as f64 * DAY)) as f32;
            // Sprouts take a few hours to show.
            let stage = if t - sown < 300.0 { Stage::Sown } else { Stage::Growing(p.clamp(0.0, 0.999)) };
            // Weeds come up between the hoeings on days 3 and 5.
            let weeds = match k {
                2 => 0.15,
                3 | 5 if !passed(Job::Hoe) => 0.45,
                _ => 0.0,
            };
            Look { stage, poles, weeds, ..base }
        }
        k if k == 2 + g => {
            if passed(Job::Gather) {
                Look { stage: Stage::Stubble, ..base }
            } else if passed(Job::Harvest) {
                if crop.reap == Reap::Scythe {
                    Look { stage: Stage::Cut { stook: stook(f, x, y) }, ..base }
                } else {
                    Look { stage: Stage::Stubble, poles, ..base }
                }
            } else {
                Look { stage: Stage::Ripe, poles, ..base }
            }
        }
        k if Some(cy.start + k) == cy.cart_day(f.len) && crop.reap == Reap::Scythe => {
            let left = stook(f, x, y) && !passed(Job::Gather);
            Look { stage: Stage::Cut { stook: left }, ..base }
        }
        _ => Look { stage: Stage::Stubble, ..base },
    }
}

/// A farmer at one instant.
#[derive(Clone, Copy, Debug)]
pub struct Pose {
    pub tile: (i32, i32),
    pub pos: (f32, f32),
    pub face: (f32, f32),
    pub moving: bool,
    pub walked: f32,
    pub act: Act,
    pub gear: Gear,
}

/// Where farmer `k` of `farm` is at absolute minute `t`, or `None`
/// indoors.
pub fn farmer_at(farm: &Farm, k: u8, t: f64, seed: u32) -> Option<Pose> {
    let day = (t / DAY).floor() as i64;
    let m = t - day as f64 * DAY;
    let plan = day_plan(farm, day, seed);
    let segs = plan.farmers.get(k as usize)?;
    let i = segs.partition_point(|s| s.t0 <= m).saturating_sub(1);
    let s = segs.get(i)?;
    let u = ((m - s.t0) / (s.t1 - s.t0).max(1e-6)).clamp(0.0, 1.0) as f32;
    let mid = |c: (i32, i32)| (c.0 as f32 + 0.5, c.1 as f32 + 0.5);
    match &s.way {
        Way::In => None,
        Way::Walk(path) => {
            let len = (path.len() - 1) as f32;
            let d = u * len;
            let a = (d.floor() as usize).min(path.len() - 1);
            let b = (a + 1).min(path.len() - 1);
            let f = d - a as f32;
            let (pa, pb) = (mid(path[a]), mid(path[b]));
            let pos = (pa.0 + (pb.0 - pa.0) * f, pa.1 + (pb.1 - pa.1) * f);
            let tile = path[(d.round() as usize).min(path.len() - 1)];
            let pos = (pos.0.clamp(tile.0 as f32 + 0.02, tile.0 as f32 + 0.98), pos.1.clamp(tile.1 as f32 + 0.02, tile.1 as f32 + 0.98));
            let dir = face(path[a], path[b.max(a)]);
            let dir = if path[a] == path[b] { face(path[a.saturating_sub(1)], path[a]) } else { dir };
            Some(Pose { tile, pos, face: dir, moving: len > 0.0, walked: (t * PACE) as f32 % 4096.0, act: s.act, gear: s.gear })
        }
        Way::At { tile, from, face: dir } => {
            // Stepping across from the last tile over the first part of it.
            let step = (u / 0.3).min(1.0);
            let (pa, pb) = (mid(*from), mid(*tile));
            let mut pos = (pa.0 + (pb.0 - pa.0) * step, pa.1 + (pb.1 - pa.1) * step);
            if step >= 1.0 && matches!(s.act, Act::Broadcast | Act::Water | Act::Hoe | Act::Harrow | Act::Plough | Act::Manure) {
                // These are worked walking: drift on through the tile.
                let w = (u - 0.3) / 0.7 * 0.36;
                pos = (pb.0 + dir.0 * w, pb.1 + dir.1 * w);
            }
            let pos = (pos.0.clamp(tile.0 as f32 + 0.02, tile.0 as f32 + 0.98), pos.1.clamp(tile.1 as f32 + 0.02, tile.1 as f32 + 0.98));
            let moving = step < 1.0 && from != tile || matches!(s.act, Act::Broadcast | Act::Water | Act::Plough | Act::Harrow);
            Some(Pose { tile: *tile, pos, face: *dir, moving, walked: (t * PACE) as f32 % 4096.0, act: s.act, gear: s.gear })
        }
    }
}

/// What the store has had put in it over the last `KEEP_DAYS` up to
/// absolute minute `t`, by item, before anybody has taken any.
pub fn deposited(farm: &Farm, t: f64, seed: u32) -> Vec<(&'static str, u32)> {
    let day = (t / DAY).floor() as i64;
    let mut out: Vec<(&'static str, u32)> = Vec::new();
    for d in (day - KEEP_DAYS + 1).max(0)..=day {
        let plan = day_plan(farm, d, seed);
        for &(m, item, n) in &plan.deposits {
            if d < day || m <= t - day as f64 * DAY {
                match out.iter_mut().find(|e| e.0 == item) {
                    Some(e) => e.1 += n,
                    None => out.push((item, n)),
                }
            }
        }
    }
    out.sort_by_key(|e| crate::crops::item_ids().position(|i| i == e.0));
    out
}

/// Units a farm's fields bring in over a week, on average: the yield of
/// every field once per cycle, fallow cycles at nothing. What the fee and
/// the allowance are scaled by.
pub fn weekly_yield(farm: &Farm) -> u32 {
    let mut units = 0f64;
    for f in &farm.fields {
        // A crop in four cycles of five, at about a typical yield.
        units += f.area() as f64 * 0.55 * (7.0 / f.len as f64) * if f.paddy { 0.75 } else { 0.8 };
    }
    units as u32 + 7 * (HENS + 2)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::farms::{farms_in, Cell};
    use crate::world::World;

    const SEED: u32 = 0xDEAD_BEEF;

    fn some_farms() -> Vec<Arc<Farm>> {
        farms_in(-700, -900, 700, -60, SEED).into_iter().take(4).collect()
    }

    fn rank(s: Stage) -> f32 {
        match s {
            Stage::Harrowed => 0.0,
            Stage::Sown => 0.5,
            Stage::Growing(p) => 1.0 + p,
            Stage::Ripe => 3.0,
            _ => -1.0,
        }
    }

    /// A farmer's day, segment by segment, for picking stills:
    /// FISHCLI_FARM="x,y" (the town) and FISHCLI_FARM_DAY.
    #[test]
    #[ignore]
    fn print_farmer_day() {
        let at: Vec<i32> = std::env::var("FISHCLI_FARM").unwrap_or_else(|_| "-501,-231".into()).split(',').map(|v| v.trim().parse().unwrap()).collect();
        let day: i64 = std::env::var("FISHCLI_FARM_DAY").ok().and_then(|s| s.parse().ok()).unwrap_or(52);
        let farm = farms_in(at[0] - 120, at[1] - 120, at[0] + 120, at[1] + 120, SEED).into_iter().find(|f| f.town == (at[0], at[1])).expect("no farm there");
        let plan = day_plan(&farm, day, SEED);
        println!("day {day} rain {:.2} storm {} store {:?} gate {:?}", plan.rain, plan.storm, farm.store_step, farm.gate);
        let w = World::new(SEED);
        println!("  track {:?}", farm.track_path.iter().map(|&(x, y)| (x, y, w.get(x, y))).collect::<Vec<_>>());
        for (i, f) in farm.fields.iter().enumerate() {
            let c = cycle(&farm, f, day);
            println!("  field {i} {:?} k={} {:?}", f.rect, day - c.start, c.crop.map(|c| c.id));
        }
        for (k, segs) in plan.farmers.iter().enumerate() {
            let mut last = Act::None;
            for s in segs {
                if s.act != last {
                    let tile = match &s.way { Way::Walk(p) => p[0], Way::At { tile, .. } => *tile, Way::In => (0, 0) };
                    println!("  f{k} {:02}:{:02} {:?} {:?} at {:?}", (s.t0 / 60.0) as u32, (s.t0 % 60.0) as u32, s.act, s.gear, tile);
                    last = s.act;
                }
            }
        }
    }

    /// Between sowing and harvest a tile only ever grows.
    #[test]
    fn growth_is_monotonic_between_sow_and_harvest() {
        let farms = some_farms();
        assert!(!farms.is_empty());
        let mut seen_growing = 0;
        for farm in &farms {
            for (fi, f) in farm.fields.iter().enumerate().take(3) {
                let day0 = 40 + f.off as i64 % 7;
                let cy = cycle(farm, f, day0);
                let Some(crop) = cy.crop else { continue };
                let sow = cy.start + 1;
                let harvest = cy.start + 2 + crop.grow as i64;
                for i in [0usize, f.order.len() / 2, f.order.len() - 1] {
                    let mut last = -10.0f32;
                    let mut t = sow as f64 * DAY;
                    while t < harvest as f64 * DAY + 5.0 * 60.0 {
                        let l = look(farm, fi, i, t, SEED);
                        let r = rank(l.stage);
                        assert!(r >= 0.0, "{:?} field {fi} tile {i} at {t}: {:?}", farm.town, l.stage);
                        assert!(r >= last, "{:?} field {fi} tile {i} shrank at minute {t}: {r} after {last}", farm.town);
                        if matches!(l.stage, Stage::Growing(_)) {
                            seen_growing += 1;
                        }
                        last = r;
                        t += 37.0;
                    }
                    assert_eq!(look(farm, fi, i, harvest as f64 * DAY + 60.0, SEED).stage, Stage::Ripe);
                }
            }
        }
        assert!(seen_growing > 100);
    }

    /// Every field gets its crop sown, harvested and into the store: no
    /// job is left undone at the end of a day.
    #[test]
    fn every_crop_is_sown_harvested_and_stored() {
        for farm in some_farms() {
            for (fi, f) in farm.fields.iter().enumerate() {
                for day in 30..30 + f.len as i64 * 2 {
                    let rain = weather(&farm, day, SEED).0;
                    let plan = day_plan(&farm, day, SEED);
                    for j in jobs(&farm, f, day, rain) {
                        if !j.critical() {
                            continue;
                        }
                        assert!(plan.has(fi, j), "{:?} field {fi} day {day}: {j:?} not done", farm.town);
                    }
                    if cycle(&farm, f, day).cart_day(f.len) == Some(day) {
                        assert!(plan.deposits.iter().any(|d| d.0 < DAY), "{:?} day {day}: nothing stored", farm.town);
                    }
                }
            }
        }
    }

    /// A farmer is only ever on ground a person can stand on, steps a
    /// tile at a time, and is indoors at night.
    #[test]
    fn farmer_keeps_to_walkable_ground() {
        let world = World::new(SEED);
        for farm in some_farms() {
            for k in 0..farm.farmers {
                let mut last: Option<(i32, i32)> = None;
                let mut out = 0;
                // Finer than the quickest tile of work (0.16 min).
                for step in 0..(2 * 1440 * 10) {
                    let t = 50.0 * DAY + step as f64 * 0.1;
                    let Some(p) = farmer_at(&farm, k, t, SEED) else {
                        let hour = (t / 60.0) % 24.0;
                        last = None;
                        let _ = hour;
                        continue;
                    };
                    out += 1;
                    let hour = (t / 60.0) % 24.0;
                    assert!((5.0..21.5).contains(&hour), "{:?} farmer {k} out at {hour:.2}", farm.town);
                    let tl = world.get(p.tile.0, p.tile.1);
                    assert!(tl.walkable(), "{:?} farmer {k} on {tl:?} at {:?} ({:?})", farm.town, p.tile, p.act);
                    assert!(p.pos.0 >= p.tile.0 as f32 && p.pos.0 <= p.tile.0 as f32 + 1.0 && p.pos.1 >= p.tile.1 as f32 && p.pos.1 <= p.tile.1 as f32 + 1.0);
                    if let Some(l) = last {
                        assert!((l.0 - p.tile.0).abs() <= 1 && (l.1 - p.tile.1).abs() <= 1, "{:?} farmer {k} jumped {l:?} to {:?} at {t}", farm.town, p.tile);
                    }
                    if matches!(p.act, Act::Scythe | Act::Water | Act::Plough | Act::Broadcast) {
                        assert!(matches!(farm.cell(p.tile.0, p.tile.1), Some(Cell::Field(_))), "{:?} at work off the field", p.act);
                    }
                    last = Some(p.tile);
                }
                assert!(out > 1000, "{:?} farmer {k} hardly out", farm.town);
            }
        }
    }

    /// The store fills with what was harvested, and only that.
    #[test]
    fn the_store_fills_from_the_harvest() {
        for farm in some_farms() {
            let t = 60.0 * DAY + 20.0 * 60.0;
            let got = deposited(&farm, t, SEED);
            let total: u32 = got.iter().map(|g| g.1).sum();
            assert!(total > 0);
            assert!(got.iter().any(|g| crate::crops::by_id(g.0).is_some()), "{:?}: only eggs and milk", farm.town);
            // Monotone within a day.
            let a: u32 = deposited(&farm, 60.0 * DAY + 6.0 * 60.0, SEED).iter().map(|g| g.1).sum();
            let b: u32 = deposited(&farm, 60.0 * DAY + 22.0 * 60.0, SEED).iter().map(|g| g.1).sum();
            assert!(b >= a);
        }
    }
}
