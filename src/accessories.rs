//! Talismans: small trinkets carried in the accessory bag. Every talisman
//! in the bag is active; a second copy of one already bagged does nothing
//! (as in Skyblock, distinct talismans stack, duplicates do not). There is
//! no cap on the bag.
//!
//! The catalog has two parts:
//!   * hand-written talismans in `assets/talismans.txt`, ids 1..=9999;
//!   * generated talismans, one per (rarity, stat, condition), named from
//!     material, form and epithet tables. Their id encodes the parts, so it
//!     is stable for as long as the tables below are only appended to.
//!
//! Effects are [`crate::effects::Effect`]s; the engine lives there.

use crate::effects::{parse_effect, Cond, Effect, Instrument, Moon, Sky, Stat, Tracker, Water};
use crate::gametime::{Season, TimeOfDay};
use crate::world::Biome;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::OnceLock;

const HAND_TXT: &str = include_str!("../assets/talismans.txt");

/// Talisman id. 1..=9999 hand-written; `GEN_BASE | ...` generated.
pub type TalismanId = u32;

const GEN_BASE: u32 = 0x1000_0000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Rarity {
    Common = 1,
    Uncommon = 2,
    Rare = 3,
    Epic = 4,
    Legendary = 5,
}

impl Rarity {
    pub const ALL: [Rarity; 5] =
        [Rarity::Common, Rarity::Uncommon, Rarity::Rare, Rarity::Epic, Rarity::Legendary];

    pub fn tier(self) -> u8 {
        self as u8
    }

    pub fn from_tier(t: u8) -> Rarity {
        Rarity::ALL[(t.clamp(1, 5) - 1) as usize]
    }

    pub fn label(self) -> &'static str {
        match self {
            Rarity::Common => "common",
            Rarity::Uncommon => "uncommon",
            Rarity::Rare => "rare",
            Rarity::Epic => "epic",
            Rarity::Legendary => "legendary",
        }
    }

    pub fn next(self) -> Option<Rarity> {
        (self.tier() < 5).then(|| Rarity::from_tier(self.tier() + 1))
    }

    fn letter(c: char) -> Option<Rarity> {
        Some(match c {
            'C' => Rarity::Common,
            'U' => Rarity::Uncommon,
            'R' => Rarity::Rare,
            'E' => Rarity::Epic,
            'L' => Rarity::Legendary,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug)]
pub struct TalismanDef {
    pub id: TalismanId,
    pub name: String,
    pub rarity: Rarity,
    pub effects: Vec<Effect>,
    pub flavor: String,
    /// Instrument this reveals on the HUD while bagged.
    pub reveals: Option<Instrument>,
    /// In the random pools (fishing, chests, curios, `roll`). Quest and
    /// recipe talismans are not.
    pub drops: bool,
    /// Biomes this one is found in more often (bit per `Biome as u8`).
    pub biomes: u8,
    /// Waters this one is fished up from more often (bit per `Water`).
    pub waters: u8,
    pub generated: bool,
}

impl TalismanDef {
    /// One line per effect, plus the reveal.
    pub fn effect_lines(&self) -> Vec<String> {
        let mut v: Vec<String> = self.effects.iter().map(|e| e.describe()).collect();
        match self.reveals {
            Some(Instrument::WeatherGlass) => v.push("Shows the weather on the almanac".into()),
            Some(Instrument::Astrolabe) => v.push("Shows the season and moon on the almanac".into()),
            Some(Instrument::Watch) => v.push("Shows the time and date on the almanac".into()),
            None => {}
        }
        v
    }

    /// Parts of a generated id: (rarity, stat, condition index).
    pub fn gen_parts(&self) -> Option<(Rarity, Stat, usize)> {
        decode_gen(self.id)
    }
}

// ---- generated catalog ------------------------------------------------

/// Generated conditions, indexed by the low byte of a generated id.
/// APPEND ONLY. (cond, epithet, difficulty factor)
fn gen_conds() -> &'static [(Option<Cond>, &'static str, f32)] {
    use crate::effects::Ev;
    static C: OnceLock<Vec<(Option<Cond>, &'static str, f32)>> = OnceLock::new();
    C.get_or_init(|| {
        vec![
            (None, "", 1.0),
            (Some(Cond::Tod(TimeOfDay::Morning)), "of First Light", 1.5),
            (Some(Cond::Tod(TimeOfDay::Day)), "of High Noon", 1.3),
            (Some(Cond::Tod(TimeOfDay::Evening)), "of the Long Evening", 1.6),
            (Some(Cond::Tod(TimeOfDay::Dusk)), "of Dusk", 2.0),
            (Some(Cond::Tod(TimeOfDay::Night)), "of the Night Watch", 1.5),
            (Some(Cond::Tod(TimeOfDay::Midnight)), "of Midnight", 3.0),
            (Some(Cond::Sky(Sky::Clear)), "of Fair Skies", 1.5),
            (Some(Cond::Sky(Sky::Cloudy)), "of Grey Days", 1.7),
            (Some(Cond::Sky(Sky::Rain)), "of the Drizzle", 2.0),
            (Some(Cond::Sky(Sky::Snow)), "of Snowfall", 2.2),
            (Some(Cond::Sky(Sky::Storm)), "of the Tempest", 2.8),
            (Some(Cond::Sky(Sky::Fog)), "of the Mist", 2.4),
            (Some(Cond::Sky(Sky::Wind)), "of the Gale", 2.2),
            (Some(Cond::Sky(Sky::Heat)), "of the Furnace", 2.4),
            (Some(Cond::Sky(Sky::Sand)), "of Drifting Sand", 2.8),
            (Some(Cond::Season(Season::Spring)), "of Spring", 1.6),
            (Some(Cond::Season(Season::Summer)), "of Summer", 1.5),
            (Some(Cond::Season(Season::Autumn)), "of Autumn", 1.6),
            (Some(Cond::Season(Season::Winter)), "of Winter", 1.5),
            (Some(Cond::Biome(Biome::Meadow)), "of the Meadow", 1.8),
            (Some(Cond::Biome(Biome::Forest)), "of the Greenwood", 1.8),
            (Some(Cond::Biome(Biome::Rocky)), "of the Scree", 2.0),
            (Some(Cond::Biome(Biome::Scrub)), "of the Scrubland", 2.0),
            (Some(Cond::Biome(Biome::Desert)), "of the Dunes", 2.2),
            (Some(Cond::Biome(Biome::Tundra)), "of the Tundra", 2.2),
            (Some(Cond::Biome(Biome::Swamp)), "of the Fen", 2.2),
            (Some(Cond::Water(Water::Ocean)), "of the Tide", 1.6),
            (Some(Cond::Water(Water::Lake)), "of Still Water", 1.6),
            (Some(Cond::Water(Water::River)), "of the Current", 1.8),
            (Some(Cond::Water(Water::Well)), "of the Wellshaft", 2.6),
            (Some(Cond::Water(Water::Pool)), "of the Mineral Pool", 2.6),
            (Some(Cond::Water(Water::Lava)), "of the Cinder Sea", 3.0),
            (Some(Cond::Water(Water::Atlantis)), "of the Drowned City", 3.0),
            (Some(Cond::Underground), "of the Deep Earth", 2.0),
            (Some(Cond::StaminaEmpty), "of the Spent", 3.5),
            (Some(Cond::StaminaBelow(25)), "of Weariness", 2.5),
            (Some(Cond::StaminaAbove(75)), "of Vigour", 1.6),
            (Some(Cond::StaminaFull), "of the Well-Rested", 2.0),
            (Some(Cond::OnBridge), "of the Bridge", 2.6),
            (Some(Cond::OnBoat), "of the Hull", 2.2),
            (Some(Cond::OnDock), "of the Pier", 2.0),
            (Some(Cond::Moon(Moon::New)), "of the New Moon", 3.5),
            (Some(Cond::Moon(Moon::Waxing)), "of the Waxing Moon", 1.5),
            (Some(Cond::Moon(Moon::Full)), "of the Full Moon", 3.5),
            (Some(Cond::Moon(Moon::Waning)), "of the Waning Moon", 1.5),
            (Some(Cond::StreakAtLeast(5)), "of Momentum", 2.5),
            (Some(Cond::StreakAtLeast(20)), "of the Unbroken Line", 3.5),
            (Some(Cond::TodayAtLeast(Ev::Catch, 10)), "of the Full Creel", 2.2),
            (Some(Cond::NoneToday(Ev::Catch)), "of First Cast", 3.0),
            (Some(Cond::LastWas(Ev::Chop)), "of Sawdust", 2.6),
            (Some(Cond::LastWas(Ev::Mine)), "of Ore Dust", 2.6),
            (Some(Cond::PurseBelow(100)), "of the Pauper", 3.5),
            (Some(Cond::BasketEmpty), "of the Empty Basket", 2.4),
            (Some(Cond::BasketAtLeast(50)), "of the Heavy Basket", 3.0),
            (Some(Cond::TodayAtLeast(Ev::Chop, 5)), "of the Woodpile", 2.6),
            (Some(Cond::TodayAtLeast(Ev::Mine, 5)), "of the Rockface", 2.6),
            (Some(Cond::LastWas(Ev::Escape)), "of Second Chances", 2.8),
            (Some(Cond::Surface), "of Open Sky", 1.2),
        ]
    })
}

/// Common-rarity base magnitude per stat (indexed by `Stat as usize`).
const GEN_BASE_MAG: [f32; 15] = [2.0, 2.0, 1.0, 2.0, 3.0, 4.0, 2.0, 3.0, 3.0, 2.0, 2.0, 1.0, 2.0, 1.0, 3.0];
const RARITY_MULT: [f32; 5] = [1.0, 2.0, 3.5, 6.0, 10.0];

/// Three forms per stat, disjoint across stats so names never collide.
const FORMS: [[&str; 3]; 15] = [
    ["Hook", "Reel Charm", "Spinner"],
    ["Bobber", "Lure Bead", "Chime"],
    ["Eye", "Prism", "Pearl"],
    ["Coin", "Scale Weight", "Tally"],
    ["Heart", "Hearthstone", "Gourd"],
    ["Leaf", "Teacup", "Sprig"],
    ["Feather", "Sandal", "Wing"],
    ["Axehead", "Wedge", "Acorn"],
    ["Pick Charm", "Chisel", "Geode"],
    ["Clover", "Die", "Horseshoe"],
    ["Quill", "Lantern", "Scroll"],
    ["Twin Knot", "Mirror", "Locket"],
    ["Thimble", "Tin", "Pouch Charm"],
    ["Scale", "Comb", "Shard"],
    ["Pinecone", "Burl", "Bark Token"],
];

/// Eight materials per rarity, disjoint across rarities.
const MATERIALS: [[&str; 8]; 5] = [
    ["Driftwood", "Clay", "Tin", "Bone", "Reed", "Pewter", "Shell", "Twine"],
    ["Copper", "Brass", "Jade", "Amber", "Horn", "Cedar", "Bronze", "Slate"],
    ["Silver", "Coral", "Garnet", "Obsidian", "Ivory", "Lapis", "Moonstone", "Opal"],
    ["Gold", "Sapphire", "Ruby", "Emerald", "Meteoric", "Ambergris", "Nacre", "Mithril"],
    ["Sunforged", "Leviathan", "Abyssal", "Celestial", "Krakenbone", "Dragonglass", "Starborn", "Eternal"],
];

const ORIGINS: [&str; 16] = [
    "Washed up after a storm.",
    "Traded by a river peddler for a song.",
    "Found wedged in the gills of an old pike.",
    "Carved by a hermit who never gave his name.",
    "Pried from the hull of a wreck.",
    "Dug out of a riverbank with bare hands.",
    "Left on a shrine with no god on it.",
    "Won at cards from a sailor who wanted it gone.",
    "Grandmother swore it was lucky. She was right twice.",
    "Smells faintly of salt no matter how long it dries.",
    "Hums when held over moving water.",
    "Older than the village, by the look of the wear.",
    "Stamped with a maker's mark nobody recognises.",
    "Warm to the touch, even in winter.",
    "The fish seem to notice it.",
    "Someone scratched a tally of catches on the back.",
];

fn mix(mut h: u32) -> u32 {
    h ^= h >> 16;
    h = h.wrapping_mul(0x7feb_352d);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846c_a68b);
    h ^ (h >> 16)
}

fn gen_id(r: Rarity, s: Stat, c: usize) -> TalismanId {
    GEN_BASE | ((r.tier() as u32) << 16) | ((s as u32) << 8) | c as u32
}

fn decode_gen(id: TalismanId) -> Option<(Rarity, Stat, usize)> {
    if id & 0xF000_0000 != GEN_BASE {
        return None;
    }
    let r = ((id >> 16) & 0xFF) as u8;
    let s = ((id >> 8) & 0xFF) as usize;
    let c = (id & 0xFF) as usize;
    if !(1..=5).contains(&r) || s >= Stat::ALL.len() || c >= gen_conds().len() {
        return None;
    }
    Some((Rarity::from_tier(r), Stat::ALL[s], c))
}

/// Whether a (stat, condition) pair is worth generating: water only gates
/// fishing stats, and nothing about trees happens underground or afloat.
fn gen_valid(s: Stat, c: Option<Cond>) -> bool {
    match c {
        Some(Cond::Water(_)) => s.fishing(),
        Some(Cond::OnBoat) => !matches!(s, Stat::ChopSpeed | Stat::WoodYield | Stat::MineSpeed),
        Some(Cond::Underground) => !matches!(s, Stat::ChopSpeed | Stat::WoodYield),
        _ => true,
    }
}

fn affinity(c: Option<Cond>) -> (u8, u8) {
    match c {
        Some(Cond::Biome(b)) => (1 << b as u8, 0),
        Some(Cond::Water(w)) => (0, 1 << w as u8),
        Some(Cond::Sky(Sky::Sand)) | Some(Cond::Sky(Sky::Heat)) => (1 << Biome::Desert as u8, 0),
        Some(Cond::Sky(Sky::Snow)) => (1 << Biome::Tundra as u8, 0),
        Some(Cond::Sky(Sky::Fog)) => (1 << Biome::Swamp as u8, 0),
        _ => (0, 0),
    }
}

fn build_gen(r: Rarity, s: Stat, ci: usize) -> TalismanDef {
    let (cond, epithet, factor) = gen_conds()[ci];
    let id = gen_id(r, s, ci);
    let h = mix(id);
    let mat = MATERIALS[r.tier() as usize - 1][(h % 8) as usize];
    let form = FORMS[s as usize][((h >> 8) % 3) as usize];
    let name = if epithet.is_empty() {
        format!("{mat} {form}")
    } else {
        format!("{mat} {form} {epithet}")
    };
    let raw = GEN_BASE_MAG[s as usize] * RARITY_MULT[r.tier() as usize - 1] * factor;
    let amount = raw.round().max(1.0);
    let effect = Effect { stat: s, amount, when: cond.into_iter().collect(), seq: None };
    let (biomes, waters) = affinity(cond);
    TalismanDef {
        id,
        name,
        rarity: r,
        effects: vec![effect],
        flavor: ORIGINS[((h >> 16) % ORIGINS.len() as u32) as usize].to_string(),
        reveals: None,
        drops: true,
        biomes,
        waters,
        generated: true,
    }
}

// ---- hand-written catalog ---------------------------------------------

/// Parse `assets/talismans.txt`. Lines: `id | name | rarity[*] | effects
/// separated by ';' | flavor`. `*` keeps it out of the random pools.
/// `reveal:weather` / `reveal:season` mark an instrument; `@biome` and
/// `~water` tokens add drop affinity.
pub fn parse_hand(src: &str) -> Result<Vec<TalismanDef>, String> {
    let mut out = Vec::new();
    for (ln, line) in src.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let err = |m: String| format!("talismans.txt:{}: {m}", ln + 1);
        let cols: Vec<&str> = line.split('|').map(|c| c.trim()).collect();
        if cols.len() != 5 {
            return Err(err(format!("want 5 columns, got {}", cols.len())));
        }
        let id: u32 = cols[0].parse().map_err(|_| err("bad id".into()))?;
        if id == 0 || id > 9999 {
            return Err(err("id out of 1..=9999".into()));
        }
        let mut rc = cols[2].chars();
        let rarity = rc
            .next()
            .and_then(Rarity::letter)
            .ok_or_else(|| err("bad rarity".into()))?;
        let drops = rc.next() != Some('*');
        let mut def = TalismanDef {
            id,
            name: cols[1].to_string(),
            rarity,
            effects: Vec::new(),
            flavor: cols[4].to_string(),
            reveals: None,
            drops,
            biomes: 0,
            waters: 0,
            generated: false,
        };
        for part in cols[3].split(';').map(|p| p.trim()).filter(|p| !p.is_empty()) {
            match part {
                "reveal:weather" => def.reveals = Some(Instrument::WeatherGlass),
                "reveal:season" => def.reveals = Some(Instrument::Astrolabe),
                "reveal:time" => def.reveals = Some(Instrument::Watch),
                p if p.starts_with('@') || p.starts_with('~') => {
                    for tok in p.split_whitespace() {
                        if let Some(b) = tok.strip_prefix('@') {
                            match crate::effects::parse_effect(&format!("luck+0 if {b}"))
                                .map_err(err)?
                                .when[0]
                            {
                                Cond::Biome(b) => def.biomes |= 1 << b as u8,
                                _ => return Err(err(format!("not a biome '{b}'"))),
                            }
                        } else if let Some(w) = tok.strip_prefix('~') {
                            match crate::effects::parse_effect(&format!("luck+0 if {w}"))
                                .map_err(err)?
                                .when[0]
                            {
                                Cond::Water(w) => def.waters |= 1 << w as u8,
                                _ => return Err(err(format!("not a water '{w}'"))),
                            }
                        }
                    }
                }
                p => def.effects.push(parse_effect(p).map_err(err)?),
            }
        }
        // Gates in the effect text are affinities too.
        for e in &def.effects {
            for c in &e.when {
                let (b, w) = affinity(Some(*c));
                def.biomes |= b;
                def.waters |= w;
            }
        }
        out.push(def);
    }
    Ok(out)
}

// ---- catalog ----------------------------------------------------------

struct Catalog {
    all: Vec<TalismanDef>,
    by_id: HashMap<TalismanId, usize>,
    /// Droppable ids per rarity.
    pool: [Vec<TalismanId>; 5],
}

fn catalog() -> &'static Catalog {
    static CAT: OnceLock<Catalog> = OnceLock::new();
    CAT.get_or_init(|| {
        let mut all = parse_hand(HAND_TXT).expect("assets/talismans.txt");
        for r in Rarity::ALL {
            for s in Stat::ALL {
                for (ci, (c, _, _)) in gen_conds().iter().enumerate() {
                    if gen_valid(s, *c) {
                        all.push(build_gen(r, s, ci));
                    }
                }
            }
        }
        let by_id = all.iter().enumerate().map(|(i, d)| (d.id, i)).collect();
        let mut pool: [Vec<TalismanId>; 5] = Default::default();
        for d in &all {
            if d.drops {
                pool[d.rarity.tier() as usize - 1].push(d.id);
            }
        }
        Catalog { all, by_id, pool }
    })
}

pub fn all() -> &'static [TalismanDef] {
    &catalog().all
}

pub fn def(id: TalismanId) -> Option<&'static TalismanDef> {
    let c = catalog();
    c.by_id.get(&id).map(|&i| &c.all[i])
}

/// The generated talisman with the same stat and condition one rarity up.
pub fn upgrade_of(id: TalismanId) -> Option<TalismanId> {
    let (r, s, c) = decode_gen(id)?;
    let up = gen_id(r.next()?, s, c);
    def(up).map(|d| d.id)
}

/// Hand-written talisman ids for the instruments.
pub const STORM_GLASS: TalismanId = 1;
pub const BRASS_BAROMETER: TalismanId = 2;
pub const POCKET_ASTROLABE: TalismanId = 3;
pub const GOLDEN_ARMILLARY: TalismanId = 4;

/// A random talisman fit for a place and a rarity, deterministic in
/// `seed`. Talismans tied to the biome (or the water, when given) are
/// four times as likely as the rest. This is the entry point for anything
/// that hands out talismans: fishing, chests, curios, world interactables.
pub fn roll(biome: Biome, rarity: Rarity, seed: u32) -> TalismanId {
    roll_in(Some(biome), None, rarity, seed)
}

/// [`roll`] with an optional water kind for fished-up talismans.
pub fn roll_in(biome: Option<Biome>, water: Option<Water>, rarity: Rarity, seed: u32) -> TalismanId {
    let pool = &catalog().pool[rarity.tier() as usize - 1];
    let bmask = biome.map(|b| 1u8 << b as u8).unwrap_or(0);
    let wmask = water.map(|w| 1u8 << w as u8).unwrap_or(0);
    let weight = |id: &TalismanId| -> u32 {
        let d = def(*id).unwrap();
        if d.biomes & bmask != 0 || d.waters & wmask != 0 {
            4
        } else {
            1
        }
    };
    let total: u32 = pool.iter().map(weight).sum();
    let mut pick = mix(seed ^ 0x51ed_270b) % total.max(1);
    for id in pool {
        let w = weight(id);
        if pick < w {
            return *id;
        }
        pick -= w;
    }
    pool[0]
}

/// Roll a rarity from a 0..1 draw, nudged up by luck (percent).
pub fn roll_rarity(u: f32, luck_pct: f32) -> Rarity {
    let u = (u * (1.0 + luck_pct / 100.0)).min(0.9999);
    match u {
        x if x < 0.55 => Rarity::Common,
        x if x < 0.82 => Rarity::Uncommon,
        x if x < 0.95 => Rarity::Rare,
        x if x < 0.993 => Rarity::Epic,
        _ => Rarity::Legendary,
    }
}

// ---- the player's talismans --------------------------------------------

/// Owned talismans: loose copies in storage and the active bag.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Accessories {
    /// Loose copies in storage: id -> count.
    #[serde(default)]
    pub stash: BTreeMap<TalismanId, u32>,
    /// Active talismans. One per id.
    #[serde(default)]
    pub bag: BTreeSet<TalismanId>,
    /// Effect engine state (sequences, today's counts).
    #[serde(default)]
    pub tracker: Tracker,
    /// Every id ever owned, for the collection count.
    #[serde(default)]
    pub found: BTreeSet<TalismanId>,
}

impl Accessories {
    pub fn grant(&mut self, id: TalismanId, n: u32) {
        if def(id).is_none() || n == 0 {
            return;
        }
        *self.stash.entry(id).or_insert(0) += n;
        self.found.insert(id);
    }

    pub fn loose(&self, id: TalismanId) -> u32 {
        self.stash.get(&id).copied().unwrap_or(0)
    }

    pub fn owns(&self, id: TalismanId) -> bool {
        self.bag.contains(&id) || self.loose(id) > 0
    }

    pub fn take(&mut self, id: TalismanId, n: u32) -> bool {
        let have = self.loose(id);
        if have < n {
            return false;
        }
        if have == n {
            self.stash.remove(&id);
        } else {
            self.stash.insert(id, have - n);
        }
        true
    }

    /// Move a loose copy into the bag. Fails if none is loose or one is
    /// already bagged.
    pub fn bag_in(&mut self, id: TalismanId) -> Result<(), &'static str> {
        if self.bag.contains(&id) {
            return Err("already in the bag; duplicates do not stack");
        }
        if !self.take(id, 1) {
            return Err("none in storage");
        }
        self.bag.insert(id);
        Ok(())
    }

    pub fn bag_out(&mut self, id: TalismanId) -> bool {
        if self.bag.remove(&id) {
            *self.stash.entry(id).or_insert(0) += 1;
            true
        } else {
            false
        }
    }

    /// Live effect sources: (id, effects) for every bagged talisman.
    pub fn active(&self) -> impl Iterator<Item = (u32, &'static [Effect])> + '_ {
        self.bag.iter().filter_map(|id| def(*id).map(|d| (*id, d.effects.as_slice())))
    }

    pub fn reveals(&self, i: Instrument) -> bool {
        self.bag.iter().any(|id| def(*id).and_then(|d| d.reveals) == Some(i))
    }

    pub fn loose_total(&self) -> u64 {
        self.stash.values().map(|n| *n as u64).sum()
    }
}

// ---- recipes -----------------------------------------------------------

/// One input to a recipe.
#[derive(Clone, Copy, Debug)]
pub enum Part {
    Wood(u32),
    Ingot(&'static str, u32),
    AnyFish(u32),
    Fish(&'static str, u32),
    Talisman(TalismanId, u32),
    Bait(&'static str, u32),
    Scales(u64),
    Valu(u64),
}

impl Part {
    pub fn label(&self) -> String {
        match *self {
            Part::Wood(n) => format!("{n} wood"),
            Part::Ingot(i, n) => format!("{n} {i} ingot{}", if n == 1 { "" } else { "s" }),
            Part::AnyFish(n) => format!("{n} fish"),
            Part::Fish(f, n) => format!("{n} {f}"),
            Part::Talisman(id, n) => {
                format!("{n} {}", def(id).map(|d| d.name.as_str()).unwrap_or("?"))
            }
            Part::Bait(b, n) => format!("{n} {}", crate::bait::def_by_id(b).map(|d| d.name.as_str()).unwrap_or(b)),
            Part::Scales(n) => format!("{n} scales"),
            Part::Valu(n) => format!("{n}$V"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Out {
    Talisman(TalismanId),
    Wear(&'static str),
}

impl Out {
    pub fn name(&self) -> String {
        match *self {
            Out::Talisman(id) => def(id).map(|d| d.name.clone()).unwrap_or_default(),
            Out::Wear(w) => crate::equipment::wear(w).map(|d| d.name.to_string()).unwrap_or_default(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Recipe {
    pub out: Out,
    pub parts: Vec<Part>,
}

/// Hand recipes at the workbench. Fusing three loose copies of a generated
/// talisman into the next rarity is a recipe too; see [`fuse_recipes`].
pub fn recipes() -> &'static [Recipe] {
    static R: OnceLock<Vec<Recipe>> = OnceLock::new();
    R.get_or_init(|| {
        use Part::*;
        let t = |id| Out::Talisman(id);
        let w = |s| Out::Wear(s);
        vec![
            Recipe { out: t(STORM_GLASS), parts: vec![AnyFish(5), Valu(150)] },
            Recipe { out: t(POCKET_ASTROLABE), parts: vec![Ingot("copper", 2), Valu(200)] },
            Recipe { out: t(BRASS_BAROMETER), parts: vec![Talisman(STORM_GLASS, 1), Ingot("copper", 4), Ingot("iron", 2)] },
            Recipe { out: t(GOLDEN_ARMILLARY), parts: vec![Talisman(POCKET_ASTROLABE, 1), Ingot("gold", 6), Valu(5_000)] },
            Recipe { out: w("tin-wristwatch"), parts: vec![Ingot("iron", 2), Valu(120)] },
            Recipe { out: w("brass-chronometer"), parts: vec![Ingot("copper", 6), Ingot("silver", 2), Valu(2_000)] },
            Recipe { out: w("tide-watch"), parts: vec![Ingot("silver", 6), Fish("great white shark", 1)] },
            Recipe { out: w("fingerless-gloves"), parts: vec![AnyFish(10), Valu(300)] },
            Recipe { out: w("lumber-gloves"), parts: vec![Wood(60), Valu(400)] },
            Recipe { out: w("tackle-belt"), parts: vec![Bait("earthworm", 10), Valu(250)] },
            Recipe { out: w("ore-pouch-belt"), parts: vec![Ingot("iron", 5), Wood(20)] },
            Recipe { out: w("rubber-waders"), parts: vec![AnyFish(25), Wood(10), Valu(800)] },
            Recipe { out: w("polarized-specs"), parts: vec![Ingot("silver", 3), Valu(1_500)] },
            Recipe { out: w("shell-earring"), parts: vec![Fish("bluegill", 3), Valu(100)] },
            Recipe { out: w("canvas-trousers"), parts: vec![Wood(15), Valu(200)] },
            Recipe { out: w("miners-goggles"), parts: vec![Ingot("copper", 3), Ingot("iron", 3)] },
            Recipe { out: t(10), parts: vec![Wood(10), AnyFish(3)] },
            Recipe { out: t(11), parts: vec![Ingot("copper", 1), Wood(5)] },
            Recipe { out: t(12), parts: vec![Ingot("iron", 2), Ingot("copper", 2)] },
            Recipe { out: t(13), parts: vec![Scales(10), AnyFish(5)] },
            Recipe { out: t(14), parts: vec![Ingot("silver", 2), Bait("glowfly", 3)] },
            Recipe { out: t(15), parts: vec![Ingot("gold", 3), Scales(25)] },
            Recipe { out: t(16), parts: vec![Wood(100), Ingot("iron", 4)] },
            Recipe { out: t(17), parts: vec![Ingot("diamond", 1), Ingot("gold", 4), Scales(50)] },
            Recipe { out: t(18), parts: vec![Bait("midnight-moth", 5), Ingot("amethyst", 2)] },
            Recipe { out: t(19), parts: vec![Ingot("ruby", 2), Ingot("sapphire", 2), Ingot("emerald", 2)] },
        ]
    })
}

/// Fuse recipes for whatever the stash holds three or more of.
pub fn fuse_recipes(acc: &Accessories) -> Vec<Recipe> {
    acc.stash
        .iter()
        .filter(|(_, n)| **n >= 3)
        .filter_map(|(id, _)| {
            upgrade_of(*id).map(|up| Recipe {
                out: Out::Talisman(up),
                parts: vec![Part::Talisman(*id, 3)],
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_catalog_has_thousands_with_unique_ids_and_names() {
        let all = all();
        assert!(all.len() >= 3000, "only {}", all.len());
        let ids: BTreeSet<_> = all.iter().map(|d| d.id).collect();
        assert_eq!(ids.len(), all.len());
        let names: std::collections::HashSet<_> = all.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names.len(), all.len(), "duplicate names");
        let hand = all.iter().filter(|d| !d.generated).count();
        assert!(hand >= 200, "only {hand} hand-written");
        for d in all {
            assert!(def(d.id).is_some());
            assert!(!d.effects.is_empty() || d.reveals.is_some(), "{} does nothing", d.name);
        }
    }

    #[test]
    fn generated_ids_are_stable() {
        // Pinned: changing a table index would orphan saved talismans.
        let id = gen_id(Rarity::Rare, Stat::FishingSpeed, 9);
        assert_eq!(id, 0x1003_0009);
        let d = def(id).unwrap();
        assert!(d.name.ends_with("of the Drizzle"), "{}", d.name);
        assert_eq!(d.effects[0].describe(), "+14% fishing speed while it rains");
        assert_eq!(upgrade_of(id), Some(0x1004_0009));
    }

    #[test]
    fn roll_is_deterministic_and_respects_rarity_and_place() {
        let a = roll(Biome::Desert, Rarity::Epic, 42);
        assert_eq!(a, roll(Biome::Desert, Rarity::Epic, 42));
        assert_eq!(def(a).unwrap().rarity, Rarity::Epic);
        let desert = (0..2000)
            .filter(|s| def(roll(Biome::Desert, Rarity::Common, *s)).unwrap().biomes & (1 << Biome::Desert as u8) != 0)
            .count();
        let tundra = (0..2000)
            .filter(|s| def(roll(Biome::Tundra, Rarity::Common, *s)).unwrap().biomes & (1 << Biome::Desert as u8) != 0)
            .count();
        assert!(desert > tundra * 2, "desert {desert} tundra {tundra}");
        // Instruments never drop at random.
        for s in 0..5000 {
            for r in Rarity::ALL {
                assert!(def(roll(Biome::Meadow, r, s)).unwrap().reveals.is_none());
            }
        }
    }

    #[test]
    fn duplicates_do_not_stack_in_the_bag() {
        let mut acc = Accessories::default();
        acc.grant(10, 2);
        assert!(acc.bag_in(10).is_ok());
        assert!(acc.bag_in(10).is_err());
        assert_eq!(acc.loose(10), 1);
        assert_eq!(acc.active().count(), 1);
        assert!(acc.bag_out(10));
        assert_eq!(acc.loose(10), 2);
    }

    #[test]
    fn instruments_reveal_from_the_bag() {
        let mut acc = Accessories::default();
        acc.grant(STORM_GLASS, 1);
        assert!(!acc.reveals(Instrument::WeatherGlass));
        acc.bag_in(STORM_GLASS).unwrap();
        assert!(acc.reveals(Instrument::WeatherGlass));
        assert!(!acc.reveals(Instrument::Astrolabe));
    }

    #[test]
    fn recipes_name_real_things() {
        for r in recipes() {
            assert!(!r.out.name().is_empty(), "{:?}", r.out);
            for p in &r.parts {
                if let Part::Bait(b, _) = p {
                    assert!(crate::bait::def_by_id(b).is_some(), "{b}");
                }
                if let Part::Ingot(i, _) = p {
                    assert!(crate::mining::ore_by_name(i).is_some(), "{i}");
                }
                if let Part::Fish(f, _) = p {
                    assert!(crate::fishlist::fish().iter().any(|d| d.name == *f), "{f}");
                }
            }
        }
    }
}
