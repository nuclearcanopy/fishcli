//! Effect engine shared by talismans and worn equipment.
//!
//! An [`Effect`] is a stat modifier, optionally gated by conditions on the
//! moment ([`Cond`], all must hold) and optionally armed by an ordered
//! sequence of actions ([`Seq`]). Gameplay code feeds actions in with
//! [`Tracker::feed`] and reads a stat with [`total`]: the sum of every
//! active effect for that stat whose gate holds now.
//!
//! Effects are written in a small text form, parsed by [`parse_effect`]:
//!
//! ```text
//! fish_speed+15 after catch>chop>mine for day
//! bite+8 if rain & night
//! stamina_max+10
//! ```

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A number gameplay reads. Most are percentages; `StaminaMax` is flat
/// points. Discriminants are part of generated talisman ids: append only.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Stat {
    FishingSpeed,
    BiteSpeed,
    RareChance,
    SellValue,
    StaminaMax,
    StaminaRegen,
    WalkSpeed,
    ChopSpeed,
    MineSpeed,
    Luck,
    XpGain,
    DoubleCatch,
    BaitSaver,
    ScaleFind,
    WoodYield,
}

impl Stat {
    pub const ALL: [Stat; 15] = [
        Stat::FishingSpeed,
        Stat::BiteSpeed,
        Stat::RareChance,
        Stat::SellValue,
        Stat::StaminaMax,
        Stat::StaminaRegen,
        Stat::WalkSpeed,
        Stat::ChopSpeed,
        Stat::MineSpeed,
        Stat::Luck,
        Stat::XpGain,
        Stat::DoubleCatch,
        Stat::BaitSaver,
        Stat::ScaleFind,
        Stat::WoodYield,
    ];

    /// Token used in effect text.
    pub fn key(self) -> &'static str {
        match self {
            Stat::FishingSpeed => "fish_speed",
            Stat::BiteSpeed => "bite",
            Stat::RareChance => "rare",
            Stat::SellValue => "sell",
            Stat::StaminaMax => "stamina_max",
            Stat::StaminaRegen => "stamina_regen",
            Stat::WalkSpeed => "walk",
            Stat::ChopSpeed => "chop",
            Stat::MineSpeed => "mine",
            Stat::Luck => "luck",
            Stat::XpGain => "xp",
            Stat::DoubleCatch => "double",
            Stat::BaitSaver => "bait_saver",
            Stat::ScaleFind => "scales",
            Stat::WoodYield => "wood",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Stat::FishingSpeed => "fishing speed",
            Stat::BiteSpeed => "bite speed",
            Stat::RareChance => "rare chance",
            Stat::SellValue => "sell value",
            Stat::StaminaMax => "max stamina",
            Stat::StaminaRegen => "stamina regen",
            Stat::WalkSpeed => "walk speed",
            Stat::ChopSpeed => "chop speed",
            Stat::MineSpeed => "mine speed",
            Stat::Luck => "luck",
            Stat::XpGain => "xp gain",
            Stat::DoubleCatch => "double catch",
            Stat::BaitSaver => "bait saved",
            Stat::ScaleFind => "scale find",
            Stat::WoodYield => "wood yield",
        }
    }

    /// Flat stats print without a percent sign.
    pub fn flat(self) -> bool {
        matches!(self, Stat::StaminaMax)
    }

    /// Stats that only matter with a line in the water. Water conditions
    /// only make sense on these.
    pub fn fishing(self) -> bool {
        matches!(
            self,
            Stat::FishingSpeed
                | Stat::BiteSpeed
                | Stat::RareChance
                | Stat::XpGain
                | Stat::DoubleCatch
                | Stat::BaitSaver
                | Stat::ScaleFind
        )
    }

    fn from_key(s: &str) -> Option<Stat> {
        Stat::ALL.iter().copied().find(|t| t.key() == s)
    }
}

/// Something the player did. Discriminants index [`Tracker::counts`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Ev {
    Catch,
    Escape,
    Cast,
    Chop,
    Mine,
    Sell,
    Cook,
    Forage,
    Bug,
    Chest,
    RareCatch,
    JunkCatch,
    Smelt,
    Forge,
    DayStart,
}

impl Ev {
    pub const ALL: [Ev; 15] = [
        Ev::Catch,
        Ev::Escape,
        Ev::Cast,
        Ev::Chop,
        Ev::Mine,
        Ev::Sell,
        Ev::Cook,
        Ev::Forage,
        Ev::Bug,
        Ev::Chest,
        Ev::RareCatch,
        Ev::JunkCatch,
        Ev::Smelt,
        Ev::Forge,
        Ev::DayStart,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Ev::Catch => "catch",
            Ev::Escape => "escape",
            Ev::Cast => "cast",
            Ev::Chop => "chop",
            Ev::Mine => "mine",
            Ev::Sell => "sell",
            Ev::Cook => "cook",
            Ev::Forage => "forage",
            Ev::Bug => "bug",
            Ev::Chest => "chest",
            Ev::RareCatch => "rare_catch",
            Ev::JunkCatch => "junk",
            Ev::Smelt => "smelt",
            Ev::Forge => "forge",
            Ev::DayStart => "dawn",
        }
    }

    /// Past-tense phrase for descriptions: "catch a fish".
    pub fn phrase(self) -> &'static str {
        match self {
            Ev::Catch => "catch a fish",
            Ev::Escape => "lose a fish",
            Ev::Cast => "cast",
            Ev::Chop => "fell a tree",
            Ev::Mine => "mine an ore",
            Ev::Sell => "sell something",
            Ev::Cook => "cook a dish",
            Ev::Forage => "forage",
            Ev::Bug => "net a bug",
            Ev::Chest => "open a chest",
            Ev::RareCatch => "land a rare fish",
            Ev::JunkCatch => "reel in junk",
            Ev::Smelt => "smelt an ingot",
            Ev::Forge => "forge gear",
            Ev::DayStart => "see a new day",
        }
    }

    fn noun(self) -> &'static str {
        match self {
            Ev::Catch => "catches",
            Ev::Escape => "lost fish",
            Ev::Cast => "casts",
            Ev::Chop => "trees felled",
            Ev::Mine => "ores mined",
            Ev::Sell => "sales",
            Ev::Cook => "dishes cooked",
            Ev::Forage => "forages",
            Ev::Bug => "bugs netted",
            Ev::Chest => "chests opened",
            Ev::RareCatch => "rare catches",
            Ev::JunkCatch => "junk reeled in",
            Ev::Smelt => "ingots smelted",
            Ev::Forge => "pieces forged",
            Ev::DayStart => "dawns",
        }
    }

    fn from_key(s: &str) -> Option<Ev> {
        Ev::ALL.iter().copied().find(|e| e.key() == s)
    }
}

/// The sky as conditions see it. Dimension weathers fold into `Other`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sky {
    Clear,
    Cloudy,
    Rain,
    Snow,
    Storm,
    Fog,
    Wind,
    Heat,
    Sand,
    Other,
}

impl Sky {
    pub fn of(w: crate::weather::Weather) -> Sky {
        use crate::weather::Weather as W;
        match w {
            W::Clear => Sky::Clear,
            W::Cloudy => Sky::Cloudy,
            W::Rain => Sky::Rain,
            W::Snow => Sky::Snow,
            W::Blizzard | W::Thunderstorm => Sky::Storm,
            W::Fog => Sky::Fog,
            W::Windy => Sky::Wind,
            W::Scorching | W::HeatWave => Sky::Heat,
            W::Sandstorm => Sky::Sand,
            _ => Sky::Other,
        }
    }
}

/// Water under the line, as conditions see it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Water {
    Ocean,
    Lake,
    River,
    Well,
    Pool,
    Lava,
    Atlantis,
}

impl Water {
    pub fn from_kind(k: &str) -> Option<Water> {
        Some(match k {
            "ocean" => Water::Ocean,
            "lake" => Water::Lake,
            "river" => Water::River,
            "well" => Water::Well,
            "mineral_pool" => Water::Pool,
            "lava" => Water::Lava,
            "atlantis" => Water::Atlantis,
            _ => return None,
        })
    }
}

/// Phase of the moon. A month is 28 days, one lunar cycle: day 1 is new,
/// day 15 full.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Moon {
    New,
    Waxing,
    Full,
    Waning,
}

impl Moon {
    pub fn of_day(day_of_month: u32) -> Moon {
        match day_of_month {
            1 | 2 | 28 => Moon::New,
            3..=13 => Moon::Waxing,
            14..=16 => Moon::Full,
            _ => Moon::Waning,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Moon::New => "new moon",
            Moon::Waxing => "waxing moon",
            Moon::Full => "full moon",
            Moon::Waning => "waning moon",
        }
    }

    pub fn icon(self) -> char {
        match self {
            Moon::New => '\u{25cb}',
            Moon::Waxing => '\u{25d1}',
            Moon::Full => '\u{25cf}',
            Moon::Waning => '\u{25d0}',
        }
    }
}

/// A gate on the moment. Each variant reads one thing out of [`Ctx`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cond {
    Tod(crate::gametime::TimeOfDay),
    Sky(Sky),
    Season(crate::gametime::Season),
    Biome(crate::world::Biome),
    Water(Water),
    Underground,
    Surface,
    StaminaEmpty,
    StaminaFull,
    /// Stamina under this percent of max.
    StaminaBelow(u8),
    /// Stamina over this percent of max.
    StaminaAbove(u8),
    OnBridge,
    OnBoat,
    OnDock,
    Moon(Moon),
    /// Consecutive catches without losing one.
    StreakAtLeast(u16),
    /// This many of an action today.
    TodayAtLeast(Ev, u16),
    /// None of an action yet today.
    NoneToday(Ev),
    /// The last action taken was this one.
    LastWas(Ev),
    PurseBelow(u64),
    PurseAbove(u64),
    BasketEmpty,
    BasketAtLeast(u32),
    DayOfMonth(u8),
}

/// What the gate reads: a snapshot of the moment the stat is asked for.
#[derive(Clone, Debug)]
pub struct Ctx {
    pub tod: crate::gametime::TimeOfDay,
    pub sky: Sky,
    pub season: crate::gametime::Season,
    pub biome: Option<crate::world::Biome>,
    pub water: Option<Water>,
    pub underground: bool,
    pub stamina: f32,
    pub stamina_max: f32,
    pub on_bridge: bool,
    pub on_boat: bool,
    pub on_dock: bool,
    pub day_of_month: u32,
    pub streak: u32,
    pub purse: u64,
    pub basket: usize,
    /// Game day number, for "rest of the day" arming.
    pub day: u64,
    /// Total play seconds, for timed arming.
    pub secs: u64,
}

impl Default for Ctx {
    fn default() -> Self {
        Ctx {
            tod: crate::gametime::TimeOfDay::Day,
            sky: Sky::Clear,
            season: crate::gametime::Season::Spring,
            biome: None,
            water: None,
            underground: false,
            stamina: 100.0,
            stamina_max: 100.0,
            on_bridge: false,
            on_boat: false,
            on_dock: false,
            day_of_month: 1,
            streak: 0,
            purse: 0,
            basket: 0,
            day: 0,
            secs: 0,
        }
    }
}

impl Cond {
    pub fn holds(&self, c: &Ctx, t: &Tracker) -> bool {
        let frac = if c.stamina_max > 0.0 { c.stamina / c.stamina_max } else { 0.0 };
        match *self {
            Cond::Tod(x) => c.tod == x,
            Cond::Sky(x) => c.sky == x,
            Cond::Season(x) => c.season == x,
            Cond::Biome(x) => c.biome == Some(x) && !c.underground,
            Cond::Water(x) => c.water == Some(x),
            Cond::Underground => c.underground,
            Cond::Surface => !c.underground,
            Cond::StaminaEmpty => c.stamina <= 0.5,
            Cond::StaminaFull => c.stamina >= c.stamina_max - 0.5,
            Cond::StaminaBelow(p) => frac * 100.0 < p as f32,
            Cond::StaminaAbove(p) => frac * 100.0 > p as f32,
            Cond::OnBridge => c.on_bridge,
            Cond::OnBoat => c.on_boat,
            Cond::OnDock => c.on_dock,
            Cond::Moon(m) => Moon::of_day(c.day_of_month) == m,
            Cond::StreakAtLeast(n) => c.streak >= n as u32,
            Cond::TodayAtLeast(e, n) => t.today(e, c.day) >= n as u32,
            Cond::NoneToday(e) => t.today(e, c.day) == 0,
            Cond::LastWas(e) => t.last == Some(e),
            Cond::PurseBelow(v) => c.purse < v,
            Cond::PurseAbove(v) => c.purse > v,
            Cond::BasketEmpty => c.basket == 0,
            Cond::BasketAtLeast(n) => c.basket >= n as usize,
            Cond::DayOfMonth(d) => c.day_of_month == d as u32,
        }
    }

    /// Clause for descriptions: "while it rains".
    pub fn phrase(&self) -> String {
        use crate::gametime::Season as S;
        use crate::gametime::TimeOfDay as T;
        match *self {
            Cond::Tod(T::Morning) => "in the morning".into(),
            Cond::Tod(T::Day) => "during the day".into(),
            Cond::Tod(T::Evening) => "in the evening".into(),
            Cond::Tod(T::Dusk) => "at dusk".into(),
            Cond::Tod(T::Night) => "at night".into(),
            Cond::Tod(T::Midnight) => "at the midnight hour".into(),
            Cond::Sky(Sky::Clear) => "under a clear sky".into(),
            Cond::Sky(Sky::Cloudy) => "under cloud".into(),
            Cond::Sky(Sky::Rain) => "while it rains".into(),
            Cond::Sky(Sky::Snow) => "while it snows".into(),
            Cond::Sky(Sky::Storm) => "in a storm".into(),
            Cond::Sky(Sky::Fog) => "in fog".into(),
            Cond::Sky(Sky::Wind) => "in the wind".into(),
            Cond::Sky(Sky::Heat) => "in scorching heat".into(),
            Cond::Sky(Sky::Sand) => "in a sandstorm".into(),
            Cond::Sky(Sky::Other) => "under a strange sky".into(),
            Cond::Season(S::Spring) => "in spring".into(),
            Cond::Season(S::Summer) => "in summer".into(),
            Cond::Season(S::Autumn) => "in autumn".into(),
            Cond::Season(S::Winter) => "in winter".into(),
            Cond::Biome(b) => format!("in the {}", b.label()),
            Cond::Water(w) => match w {
                Water::Ocean => "fishing the sea".into(),
                Water::Lake => "fishing a lake".into(),
                Water::River => "fishing a river".into(),
                Water::Well => "fishing a well".into(),
                Water::Pool => "fishing a mineral pool".into(),
                Water::Lava => "fishing lava".into(),
                Water::Atlantis => "fishing the deep".into(),
            },
            Cond::Underground => "below the surface".into(),
            Cond::Surface => "under open sky".into(),
            Cond::StaminaEmpty => "with no stamina left".into(),
            Cond::StaminaFull => "at full stamina".into(),
            Cond::StaminaBelow(p) => format!("under {p}% stamina"),
            Cond::StaminaAbove(p) => format!("over {p}% stamina"),
            Cond::OnBridge => "standing on a bridge".into(),
            Cond::OnBoat => "aboard your boat".into(),
            Cond::OnDock => "on a pier".into(),
            Cond::Moon(m) => format!("under a {}", m.label()),
            Cond::StreakAtLeast(n) => format!("on a {n}-catch streak"),
            Cond::TodayAtLeast(e, n) => format!("after {n} {} today", e.noun()),
            Cond::NoneToday(e) => format!("before you {} today", e.phrase()),
            Cond::LastWas(e) => format!("right after you {}", e.phrase()),
            Cond::PurseBelow(v) => format!("with under {v}$V on you"),
            Cond::PurseAbove(v) => format!("with over {v}$V on you"),
            Cond::BasketEmpty => "with an empty basket".into(),
            Cond::BasketAtLeast(n) => format!("with {n}+ fish in the basket"),
            Cond::DayOfMonth(d) => format!("on day {d} of the month"),
        }
    }

    /// Whether the gate reads hidden information the HUD gates behind
    /// an instrument. Used to show "unknown" instead of a live tick.
    pub fn needs(&self) -> Option<Instrument> {
        match self {
            Cond::Tod(_) | Cond::DayOfMonth(_) => Some(Instrument::Watch),
            Cond::Sky(_) => Some(Instrument::WeatherGlass),
            Cond::Season(_) | Cond::Moon(_) => Some(Instrument::Astrolabe),
            _ => None,
        }
    }
}

/// The three instruments that reveal the almanac.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Instrument {
    Watch,
    WeatherGlass,
    Astrolabe,
}

/// How long a completed sequence keeps its effect armed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Lasts {
    /// Until the game day rolls over.
    Day,
    /// For this many game hours.
    Hours(u16),
    /// For this many catches.
    Catches(u16),
}

/// An ordered chain of actions that arms an effect.
#[derive(Clone, Debug, PartialEq)]
pub struct Seq {
    pub steps: Vec<Ev>,
    pub lasts: Lasts,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Effect {
    pub stat: Stat,
    /// Percent (or flat points for flat stats).
    pub amount: f32,
    pub when: Vec<Cond>,
    pub seq: Option<Seq>,
}

impl Effect {
    pub fn plain(stat: Stat, amount: f32) -> Effect {
        Effect { stat, amount, when: Vec::new(), seq: None }
    }

    /// "+15% fishing speed while it rains".
    pub fn describe(&self) -> String {
        let num = if self.amount.fract().abs() < 0.01 {
            format!("{:+}", self.amount.round() as i32)
        } else {
            format!("{:+.1}", self.amount)
        };
        let unit = if self.stat.flat() { "" } else { "%" };
        let mut s = format!("{num}{unit} {}", self.stat.label());
        if let Some(q) = &self.seq {
            let chain: Vec<&str> = q.steps.iter().map(|e| e.phrase()).collect();
            let lasts = match q.lasts {
                Lasts::Day => "for the rest of the day".to_string(),
                Lasts::Hours(h) => format!("for {h} hours"),
                Lasts::Catches(n) => format!("for {n} catches"),
            };
            if chain.len() == 1 {
                s.push_str(&format!(" {lasts} after you {}", chain[0]));
            } else {
                s.push_str(&format!(" {lasts} after you {} in order", chain.join(", then ")));
            }
        }
        for (i, c) in self.when.iter().enumerate() {
            s.push_str(if i == 0 { " " } else { " and " });
            s.push_str(&c.phrase());
        }
        s
    }
}

/// Where one sequence stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SeqState {
    /// Steps matched so far.
    #[serde(default)]
    pub step: u8,
    /// Armed until the end of this game day (when `armed_day` > 0).
    #[serde(default)]
    pub armed_day: u64,
    /// Armed until this many play seconds.
    #[serde(default)]
    pub armed_secs: u64,
    /// Catches left on a catch-counted arming.
    #[serde(default)]
    pub armed_catches: u16,
}

impl SeqState {
    fn armed(&self, ctx_day: u64, secs: u64) -> bool {
        (self.armed_day != 0 && self.armed_day == ctx_day + 1)
            || secs < self.armed_secs
            || self.armed_catches > 0
    }
}

/// Engine state that outlives a single query: today's action counts, the
/// last action, and each sequence's progress. Saved.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Tracker {
    /// Game day the counts are for.
    #[serde(default)]
    pub day: u64,
    #[serde(default)]
    pub counts: BTreeMap<Ev, u32>,
    #[serde(default)]
    pub last: Option<Ev>,
    /// Keyed by [`seq_key`].
    #[serde(default)]
    pub seqs: BTreeMap<u64, SeqState>,
}

/// Identity of one effect for sequence tracking: owner id and the
/// effect's index on it.
pub fn seq_key(owner: u32, idx: usize) -> u64 {
    ((owner as u64) << 8) | (idx as u64 & 0xFF)
}

impl Tracker {
    pub fn today(&self, e: Ev, day: u64) -> u32 {
        if self.day != day {
            return 0;
        }
        self.counts.get(&e).copied().unwrap_or(0)
    }

    /// Start a new day: counts clear, part-done sequences reset. Armed
    /// effects keep their own clocks.
    pub fn roll_day(&mut self, day: u64) {
        if self.day == day {
            return;
        }
        self.day = day;
        self.counts.clear();
        for s in self.seqs.values_mut() {
            s.step = 0;
            if s.armed_day != 0 && s.armed_day != day + 1 {
                s.armed_day = 0;
            }
        }
        self.seqs.retain(|_, s| *s != SeqState::default());
    }

    /// Record an action. `active` lists every live effect with its owner
    /// id. Returns the effects whose sequence completed on this action,
    /// for the narrator.
    pub fn feed<'a>(
        &mut self,
        ev: Ev,
        day: u64,
        secs: u64,
        active: impl Iterator<Item = (u32, &'a [Effect])>,
    ) -> Vec<(u32, usize)> {
        self.roll_day(day);
        *self.counts.entry(ev).or_insert(0) += 1;
        self.last = Some(ev);
        let mut done = Vec::new();
        for (owner, effects) in active {
            for (i, e) in effects.iter().enumerate() {
                let Some(q) = &e.seq else { continue };
                let key = seq_key(owner, i);
                let st = self.seqs.entry(key).or_default();
                if ev == Ev::Catch && st.armed_catches > 0 {
                    st.armed_catches -= 1;
                }
                let n = q.steps.len();
                if n == 0 {
                    continue;
                }
                let at = st.step as usize;
                if q.steps.get(at) == Some(&ev) {
                    st.step += 1;
                } else if q.steps.contains(&ev) {
                    // Out of order: start over, counting this one if it
                    // is where the chain begins.
                    st.step = (q.steps[0] == ev) as u8;
                }
                if st.step as usize >= n {
                    st.step = 0;
                    match q.lasts {
                        Lasts::Day => st.armed_day = day + 1,
                        Lasts::Hours(h) => st.armed_secs = secs + h as u64 * 360,
                        Lasts::Catches(c) => st.armed_catches = c,
                    }
                    done.push((owner, i));
                }
            }
        }
        self.seqs.retain(|_, s| *s != SeqState::default());
        done
    }

    /// Progress on a sequence: (steps matched, armed).
    pub fn progress(&self, owner: u32, idx: usize, ctx: &Ctx) -> (u8, bool) {
        match self.seqs.get(&seq_key(owner, idx)) {
            Some(s) => (
                if self.day == ctx.day { s.step } else { 0 },
                s.armed(ctx.day, ctx.secs),
            ),
            None => (0, false),
        }
    }
}

/// Whether an effect applies right now.
pub fn live(owner: u32, idx: usize, e: &Effect, ctx: &Ctx, t: &Tracker) -> bool {
    if !e.when.iter().all(|c| c.holds(ctx, t)) {
        return false;
    }
    match &e.seq {
        None => true,
        Some(_) => t.progress(owner, idx, ctx).1,
    }
}

/// Sum of a stat over every live effect.
pub fn total<'a>(
    stat: Stat,
    ctx: &Ctx,
    t: &Tracker,
    active: impl Iterator<Item = (u32, &'a [Effect])>,
) -> f32 {
    let mut sum = 0.0;
    for (owner, effects) in active {
        for (i, e) in effects.iter().enumerate() {
            if e.stat == stat && live(owner, i, e, ctx, t) {
                sum += e.amount;
            }
        }
    }
    sum
}

// ---- text form --------------------------------------------------------

fn parse_cond(tok: &str) -> Result<Cond, String> {
    use crate::gametime::Season as S;
    use crate::gametime::TimeOfDay as T;
    use crate::world::Biome as B;
    let t = tok.trim();
    let num = |s: &str| -> Result<u64, String> {
        s.trim().parse::<u64>().map_err(|_| format!("bad number in '{t}'"))
    };
    Ok(match t {
        "morning" => Cond::Tod(T::Morning),
        "day" => Cond::Tod(T::Day),
        "evening" => Cond::Tod(T::Evening),
        "dusk" => Cond::Tod(T::Dusk),
        "night" => Cond::Tod(T::Night),
        "midnight" => Cond::Tod(T::Midnight),
        "clear" => Cond::Sky(Sky::Clear),
        "cloudy" => Cond::Sky(Sky::Cloudy),
        "rain" => Cond::Sky(Sky::Rain),
        "snow" => Cond::Sky(Sky::Snow),
        "storm" => Cond::Sky(Sky::Storm),
        "fog" => Cond::Sky(Sky::Fog),
        "wind" => Cond::Sky(Sky::Wind),
        "heat" => Cond::Sky(Sky::Heat),
        "sand" => Cond::Sky(Sky::Sand),
        "spring" => Cond::Season(S::Spring),
        "summer" => Cond::Season(S::Summer),
        "autumn" => Cond::Season(S::Autumn),
        "winter" => Cond::Season(S::Winter),
        "meadow" => Cond::Biome(B::Meadow),
        "forest" => Cond::Biome(B::Forest),
        "rocky" => Cond::Biome(B::Rocky),
        "scrub" => Cond::Biome(B::Scrub),
        "desert" => Cond::Biome(B::Desert),
        "tundra" => Cond::Biome(B::Tundra),
        "swamp" => Cond::Biome(B::Swamp),
        "ocean" => Cond::Water(Water::Ocean),
        "lake" => Cond::Water(Water::Lake),
        "river" => Cond::Water(Water::River),
        "well" => Cond::Water(Water::Well),
        "pool" => Cond::Water(Water::Pool),
        "lava" => Cond::Water(Water::Lava),
        "deep" => Cond::Water(Water::Atlantis),
        "underground" => Cond::Underground,
        "surface" => Cond::Surface,
        "stamina=0" => Cond::StaminaEmpty,
        "stamina=max" => Cond::StaminaFull,
        "bridge" => Cond::OnBridge,
        "boat" => Cond::OnBoat,
        "dock" => Cond::OnDock,
        "newmoon" => Cond::Moon(Moon::New),
        "waxing" => Cond::Moon(Moon::Waxing),
        "fullmoon" => Cond::Moon(Moon::Full),
        "waning" => Cond::Moon(Moon::Waning),
        "basket=0" => Cond::BasketEmpty,
        _ => {
            if let Some(v) = t.strip_prefix("stamina<") {
                Cond::StaminaBelow(num(v)?.min(100) as u8)
            } else if let Some(v) = t.strip_prefix("stamina>") {
                Cond::StaminaAbove(num(v)?.min(100) as u8)
            } else if let Some(v) = t.strip_prefix("streak>=") {
                Cond::StreakAtLeast(num(v)? as u16)
            } else if let Some(v) = t.strip_prefix("purse<") {
                Cond::PurseBelow(num(v)?)
            } else if let Some(v) = t.strip_prefix("purse>") {
                Cond::PurseAbove(num(v)?)
            } else if let Some(v) = t.strip_prefix("basket>=") {
                Cond::BasketAtLeast(num(v)? as u32)
            } else if let Some(v) = t.strip_prefix("monthday=") {
                Cond::DayOfMonth(num(v)?.clamp(1, 28) as u8)
            } else if let Some(v) = t.strip_prefix("none:") {
                Cond::NoneToday(Ev::from_key(v).ok_or(format!("unknown action '{v}'"))?)
            } else if let Some(v) = t.strip_prefix("last:") {
                Cond::LastWas(Ev::from_key(v).ok_or(format!("unknown action '{v}'"))?)
            } else if let Some(v) = t.strip_prefix("today:") {
                let (e, n) = v.split_once(">=").ok_or(format!("bad '{t}'"))?;
                Cond::TodayAtLeast(
                    Ev::from_key(e).ok_or(format!("unknown action '{e}'"))?,
                    num(n)? as u16,
                )
            } else {
                return Err(format!("unknown condition '{t}'"));
            }
        }
    })
}

/// Parse one effect: `stat+N [if c & c] [after e>e>e [for day|Nh|Ncatches]]`.
pub fn parse_effect(src: &str) -> Result<Effect, String> {
    let s = src.trim();
    let (head, rest) = match s.find(' ') {
        Some(i) => (&s[..i], s[i..].trim()),
        None => (s, ""),
    };
    let sign = head.find(['+', '-']).ok_or(format!("no amount in '{head}'"))?;
    let stat = Stat::from_key(&head[..sign]).ok_or(format!("unknown stat '{}'", &head[..sign]))?;
    let amount: f32 = head[sign..]
        .trim_end_matches('%')
        .parse()
        .map_err(|_| format!("bad amount in '{head}'"))?;
    let mut e = Effect { stat, amount, when: Vec::new(), seq: None };
    // Clauses in either order.
    let mut rest = rest;
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix("if ") {
            let end = r.find(" after ").unwrap_or(r.len());
            for c in r[..end].split('&') {
                e.when.push(parse_cond(c)?);
            }
            rest = r[end..].trim();
        } else if let Some(r) = rest.strip_prefix("after ") {
            let end = r.find(" if ").unwrap_or(r.len());
            let clause = &r[..end];
            let (chain, lasts) = match clause.split_once(" for ") {
                Some((c, l)) => (c, l.trim()),
                None => (clause, "day"),
            };
            let steps = chain
                .split('>')
                .map(|k| Ev::from_key(k.trim()).ok_or(format!("unknown action '{}'", k.trim())))
                .collect::<Result<Vec<_>, _>>()?;
            let lasts = if lasts == "day" {
                Lasts::Day
            } else if let Some(h) = lasts.strip_suffix('h') {
                Lasts::Hours(h.parse().map_err(|_| format!("bad duration '{lasts}'"))?)
            } else if let Some(n) = lasts.strip_suffix("catches") {
                Lasts::Catches(n.parse().map_err(|_| format!("bad duration '{lasts}'"))?)
            } else {
                return Err(format!("bad duration '{lasts}'"));
            };
            e.seq = Some(Seq { steps, lasts });
            rest = r[end..].trim();
        } else {
            return Err(format!("unexpected '{rest}'"));
        }
    }
    Ok(e)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_forms() {
        let e = parse_effect("fish_speed+15 after catch>chop>mine for day").unwrap();
        assert_eq!(e.stat, Stat::FishingSpeed);
        assert_eq!(e.amount, 15.0);
        assert_eq!(e.seq.as_ref().unwrap().steps, vec![Ev::Catch, Ev::Chop, Ev::Mine]);
        let e = parse_effect("bite+8 if rain & night").unwrap();
        assert_eq!(e.when.len(), 2);
        let e = parse_effect("stamina_max+10").unwrap();
        assert!(e.when.is_empty() && e.seq.is_none());
        let e = parse_effect("xp+5 if stamina<20 after cast>catch for 3catches").unwrap();
        assert_eq!(e.seq.unwrap().lasts, Lasts::Catches(3));
        assert!(parse_effect("bogus+1").is_err());
        assert!(parse_effect("bite+1 if nowhere").is_err());
    }

    #[test]
    fn describes_in_words() {
        let e = parse_effect("fish_speed+15 after catch>chop>mine").unwrap();
        assert_eq!(
            e.describe(),
            "+15% fishing speed for the rest of the day after you catch a fish, then fell a tree, then mine an ore in order"
        );
        let e = parse_effect("stamina_max+4 if fullmoon").unwrap();
        assert_eq!(e.describe(), "+4 max stamina under a full moon");
    }

    /// The user's own example: catch, chop, mine in order arms +15%
    /// fishing speed for the rest of the day, and only in that order.
    #[test]
    fn a_sequence_arms_for_the_day_and_only_in_order() {
        let fx = vec![parse_effect("fish_speed+15 after catch>chop>mine").unwrap()];
        let mut t = Tracker::default();
        let mut ctx = Ctx { day: 3, ..Ctx::default() };
        fn act(fx: &[Effect]) -> std::iter::Once<(u32, &[Effect])> {
            std::iter::once((7u32, fx))
        }
        let q = |t: &Tracker, c: &Ctx, fx: &Vec<Effect>| total(Stat::FishingSpeed, c, t, act(fx));
        // Wrong order does nothing.
        for ev in [Ev::Chop, Ev::Catch, Ev::Mine] {
            t.feed(ev, 3, 0, act(&fx));
        }
        assert_eq!(q(&t, &ctx, &fx), 0.0);
        // Unrelated actions in between do not break the chain.
        t.feed(Ev::Catch, 3, 0, act(&fx));
        t.feed(Ev::Sell, 3, 0, act(&fx));
        t.feed(Ev::Chop, 3, 0, act(&fx));
        assert_eq!(q(&t, &ctx, &fx), 0.0);
        let done = t.feed(Ev::Mine, 3, 0, act(&fx));
        assert_eq!(done, vec![(7, 0)]);
        assert_eq!(q(&t, &ctx, &fx), 15.0);
        // Still on later in the day, gone the next.
        t.feed(Ev::Catch, 3, 0, act(&fx));
        assert_eq!(q(&t, &ctx, &fx), 15.0);
        ctx.day = 4;
        t.roll_day(4);
        assert_eq!(q(&t, &ctx, &fx), 0.0);
    }

    #[test]
    fn conditions_gate_on_the_moment() {
        let fx = vec![parse_effect("fish_speed+50 if stamina=0").unwrap()];
        let t = Tracker::default();
        let act = || std::iter::once((1u32, fx.as_slice()));
        let mut ctx = Ctx::default();
        assert_eq!(total(Stat::FishingSpeed, &ctx, &t, act()), 0.0);
        ctx.stamina = 0.0;
        assert_eq!(total(Stat::FishingSpeed, &ctx, &t, act()), 50.0);
        assert_eq!(total(Stat::BiteSpeed, &ctx, &t, act()), 0.0);
    }

    #[test]
    fn catch_counted_arming_runs_out() {
        let fx = vec![parse_effect("rare+10 after escape for 2catches").unwrap()];
        let mut t = Tracker::default();
        let ctx = Ctx::default();
        let act = || std::iter::once((1u32, fx.as_slice()));
        t.feed(Ev::Escape, 0, 0, act());
        assert_eq!(total(Stat::RareChance, &ctx, &t, act()), 10.0);
        t.feed(Ev::Catch, 0, 0, act());
        assert_eq!(total(Stat::RareChance, &ctx, &t, act()), 10.0);
        t.feed(Ev::Catch, 0, 0, act());
        assert_eq!(total(Stat::RareChance, &ctx, &t, act()), 0.0);
    }

    #[test]
    fn day_counts_feed_conditions() {
        let fx = vec![parse_effect("sell+10 if today:catch>=3 & none:sell").unwrap()];
        let mut t = Tracker::default();
        let ctx = Ctx { day: 9, ..Ctx::default() };
        let act = || std::iter::once((1u32, fx.as_slice()));
        for _ in 0..3 {
            t.feed(Ev::Catch, 9, 0, act());
        }
        assert_eq!(total(Stat::SellValue, &ctx, &t, act()), 10.0);
        t.feed(Ev::Sell, 9, 0, act());
        assert_eq!(total(Stat::SellValue, &ctx, &t, act()), 0.0);
    }
}
