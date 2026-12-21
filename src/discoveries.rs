//! Discoveries: small things left about the surface that the player walks
//! up to and deals with once, forever. A hollow log, a cairn, a bottle in
//! the wrack, a heron's feather by an oxbow.
//!
//! The catalog is text in `assets/discoveries/<site>.txt`. An `arch` is a
//! generated kind: any of its `do` lines (what the player does) reads
//! before any of its `find` lines (what turns up), so a kind with five of
//! one and six of the other is thirty distinct discoveries. A `one` is a
//! hand-written single. Ids are positions in those files, so the files are
//! APPEND ONLY: add kinds at the end of a site, lines at the end of a kind.
//!
//! Placement is a hash of the cell, gated on open natural ground away from
//! anything a route depends on. Spots never block: the tile under one is
//! still the grass or sand it was, and the player stands beside it.
//!
//! What has been taken is a [`Ledger`] of packed positions and found ids,
//! not a table of the world.

use crate::effects::{Cond, Stat, Water};
use crate::world::{Biome, Dimension, Tile, World};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{OnceLock, RwLock};

// ---- sites --------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Site {
    Meadow,
    Forest,
    Rocky,
    Scrub,
    Desert,
    Tundra,
    Swamp,
    River,
    Lake,
    Beach,
    Marsh,
}

impl Site {
    pub const ALL: [Site; 11] = [
        Site::Meadow,
        Site::Forest,
        Site::Rocky,
        Site::Scrub,
        Site::Desert,
        Site::Tundra,
        Site::Swamp,
        Site::River,
        Site::Lake,
        Site::Beach,
        Site::Marsh,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Site::Meadow => "meadow",
            Site::Forest => "forest",
            Site::Rocky => "rocky",
            Site::Scrub => "scrub",
            Site::Desert => "desert",
            Site::Tundra => "tundra",
            Site::Swamp => "swamp",
            Site::River => "river",
            Site::Lake => "lake",
            Site::Beach => "beach",
            Site::Marsh => "marsh",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Site::Meadow => "Meadow",
            Site::Forest => "Forest",
            Site::Rocky => "Rocky hills",
            Site::Scrub => "Scrubland",
            Site::Desert => "Desert",
            Site::Tundra => "Tundra",
            Site::Swamp => "Swamp",
            Site::River => "River banks",
            Site::Lake => "Lake shores",
            Site::Beach => "Beaches",
            Site::Marsh => "Marsh pools",
        }
    }

    fn of_biome(b: Biome) -> Site {
        match b {
            Biome::Meadow => Site::Meadow,
            Biome::Forest => Site::Forest,
            Biome::Rocky => Site::Rocky,
            Biome::Scrub => Site::Scrub,
            Biome::Desert => Site::Desert,
            Biome::Tundra => Site::Tundra,
            Biome::Swamp => Site::Swamp,
        }
    }

    /// The water a spot on this edge stands by, for talisman affinity.
    pub fn water(self) -> Option<Water> {
        match self {
            Site::River => Some(Water::River),
            Site::Lake | Site::Marsh => Some(Water::Lake),
            Site::Beach => Some(Water::Ocean),
            _ => None,
        }
    }

    fn index(self) -> usize {
        self as usize
    }
}

// ---- props --------------------------------------------------------------

/// The model a spot is drawn with. A dozen and a half shapes carry every
/// text in the catalog.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Prop {
    Log,
    Cairn,
    Nest,
    Bottle,
    Bones,
    Crate,
    Campfire,
    Mushrooms,
    Stone,
    Boot,
    Sled,
    Trap,
    Burrow,
    Feather,
    Hive,
    Wheel,
    Shrine,
}

impl Prop {
    pub const ALL: [Prop; 17] = [
        Prop::Log,
        Prop::Cairn,
        Prop::Nest,
        Prop::Bottle,
        Prop::Bones,
        Prop::Crate,
        Prop::Campfire,
        Prop::Mushrooms,
        Prop::Stone,
        Prop::Boot,
        Prop::Sled,
        Prop::Trap,
        Prop::Burrow,
        Prop::Feather,
        Prop::Hive,
        Prop::Wheel,
        Prop::Shrine,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Prop::Log => "log",
            Prop::Cairn => "cairn",
            Prop::Nest => "nest",
            Prop::Bottle => "bottle",
            Prop::Bones => "bones",
            Prop::Crate => "crate",
            Prop::Campfire => "campfire",
            Prop::Mushrooms => "mushrooms",
            Prop::Stone => "stone",
            Prop::Boot => "boot",
            Prop::Sled => "sled",
            Prop::Trap => "trap",
            Prop::Burrow => "burrow",
            Prop::Feather => "feather",
            Prop::Hive => "hive",
            Prop::Wheel => "wheel",
            Prop::Shrine => "shrine",
        }
    }

    fn parse(s: &str) -> Option<Prop> {
        Prop::ALL.iter().copied().find(|p| p.key() == s)
    }

    /// Whether the thing is still there once dealt with. A cairn, a log
    /// or a stone stays where it is; a bottle, a boot or a feather goes
    /// into the pack.
    pub fn stays(self) -> bool {
        !matches!(self, Prop::Bottle | Prop::Boot | Prop::Feather)
    }
}

// ---- the catalog --------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub enum Reward {
    /// A talisman of the place, leaning rarer by this many percent.
    Talisman(f32),
    Wear(String),
    /// A keepsake by name; the find text is its note.
    Keep(String),
    Bait(String, u32),
    Coins(u64),
    Wood(u32),
    /// Stat, percent, minutes of play.
    Boost(Stat, f32, u32),
    Lore,
    Nothing,
}

#[derive(Clone, Debug)]
pub enum Gate {
    /// Only while any of these hold.
    When(Vec<Cond>),
    /// Costs one of this bait.
    FeedBait(String),
    FeedWood(u32),
    /// Needs this rod tier.
    Rod(u32),
    /// Two visits: this text first, the find on a later day.
    Wait(String),
}

#[derive(Clone, Debug)]
pub struct Arch {
    pub slug: String,
    pub prop: Prop,
    pub rarity: u8,
    pub name: String,
    pub dos: Vec<String>,
    pub finds: Vec<(Reward, String)>,
    pub gate: Option<Gate>,
    pub hint: String,
    /// Hand-written single.
    pub one: bool,
}

impl Arch {
    pub fn len(&self) -> usize {
        self.dos.len() * self.finds.len()
    }
}

pub struct Book {
    pub site: Site,
    pub archs: Vec<Arch>,
    /// Running spawn weight, for the weighted pick.
    cum: Vec<u32>,
}

/// Spawn weight by rarity: the best ones are genuinely scarce.
const WEIGHT: [u32; 6] = [0, 120, 40, 12, 3, 1];

pub type FindId = u32;

const SITE_SHIFT: u32 = 26;
const ARCH_SHIFT: u32 = 16;

pub fn make_id(site: Site, arch: usize, d: usize, f: usize) -> FindId {
    ((site as u32) << SITE_SHIFT) | ((arch as u32) << ARCH_SHIFT) | ((d as u32) << 8) | f as u32
}

fn split_id(id: FindId) -> (usize, usize, usize, usize) {
    (
        (id >> SITE_SHIFT) as usize,
        ((id >> ARCH_SHIFT) & 0x3FF) as usize,
        ((id >> 8) & 0xFF) as usize,
        (id & 0xFF) as usize,
    )
}

const FILES: [(Site, &str); 11] = [
    (Site::Meadow, include_str!("../assets/discoveries/meadow.txt")),
    (Site::Forest, include_str!("../assets/discoveries/forest.txt")),
    (Site::Rocky, include_str!("../assets/discoveries/rocky.txt")),
    (Site::Scrub, include_str!("../assets/discoveries/scrub.txt")),
    (Site::Desert, include_str!("../assets/discoveries/desert.txt")),
    (Site::Tundra, include_str!("../assets/discoveries/tundra.txt")),
    (Site::Swamp, include_str!("../assets/discoveries/swamp.txt")),
    (Site::River, include_str!("../assets/discoveries/river.txt")),
    (Site::Lake, include_str!("../assets/discoveries/lake.txt")),
    (Site::Beach, include_str!("../assets/discoveries/beach.txt")),
    (Site::Marsh, include_str!("../assets/discoveries/marsh.txt")),
];

pub fn books() -> &'static [Book] {
    static B: OnceLock<Vec<Book>> = OnceLock::new();
    B.get_or_init(|| {
        FILES
            .iter()
            .map(|(site, src)| parse_book(*site, src).unwrap_or_else(|e| panic!("discoveries/{}: {e}", site.key())))
            .collect()
    })
}

pub fn book(site: Site) -> &'static Book {
    &books()[site.index()]
}

fn parse_reward(s: &str) -> Result<Reward, String> {
    let s = s.trim();
    let mut it = s.split(':');
    let head = it.next().unwrap_or("");
    let rest: Vec<&str> = it.collect();
    let num = |i: usize| -> Result<u64, String> {
        rest.get(i).and_then(|v| v.trim().parse::<u64>().ok()).ok_or_else(|| format!("bad number in reward '{s}'"))
    };
    Ok(match head {
        "tal" => Reward::Talisman(0.0),
        "tal+" => Reward::Talisman(25.0),
        "wear" => {
            let id = rest.first().ok_or("wear needs an id")?.trim();
            if crate::equipment::wear(id).is_none() {
                return Err(format!("unknown wear '{id}'"));
            }
            Reward::Wear(id.to_string())
        }
        "keep" => {
            let n = s["keep:".len().min(s.len())..].trim();
            if n.is_empty() {
                return Err("keep needs a name".into());
            }
            Reward::Keep(n.to_string())
        }
        "bait" => {
            let id = rest.first().ok_or("bait needs an id")?.trim();
            if crate::bait::def_by_id(id).is_none() {
                return Err(format!("unknown bait '{id}'"));
            }
            Reward::Bait(id.to_string(), num(1)?.clamp(1, 20) as u32)
        }
        "coins" => Reward::Coins(num(0)?),
        "wood" => Reward::Wood(num(0)? as u32),
        "buff" => {
            let k = rest.first().ok_or("buff needs a stat")?.trim();
            let stat = Stat::ALL.iter().copied().find(|st| st.key() == k).ok_or_else(|| format!("unknown stat '{k}'"))?;
            Reward::Boost(stat, num(1)? as f32, num(2)?.clamp(1, 120) as u32)
        }
        "lore" => Reward::Lore,
        "none" => Reward::Nothing,
        _ => return Err(format!("unknown reward '{s}'")),
    })
}

fn parse_book(site: Site, src: &str) -> Result<Book, String> {
    let mut archs: Vec<Arch> = Vec::new();
    let mut seen_site = false;
    for (ln, raw) in src.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let at = |e: String| format!("line {}: {e}", ln + 1);
        let (kw, rest) = match line.find(char::is_whitespace) {
            Some(i) => (&line[..i], line[i..].trim()),
            None => (line, ""),
        };
        if !seen_site {
            if kw != "site" || rest != site.key() {
                return Err(at(format!("expected 'site {}'", site.key())));
            }
            seen_site = true;
            continue;
        }
        match kw {
            "arch" | "one" => {
                let f: Vec<&str> = rest.split('|').map(str::trim).collect();
                if f.len() != 4 {
                    return Err(at("header wants slug | prop | rarity | name".into()));
                }
                let prop = Prop::parse(f[1]).ok_or_else(|| at(format!("unknown prop '{}'", f[1])))?;
                let rarity: u8 = f[2].parse().map_err(|_| at("bad rarity".into()))?;
                if !(1..=5).contains(&rarity) {
                    return Err(at("rarity is 1..5".into()));
                }
                archs.push(Arch {
                    slug: f[0].to_string(),
                    prop,
                    rarity,
                    name: f[3].to_string(),
                    dos: Vec::new(),
                    finds: Vec::new(),
                    gate: None,
                    hint: String::new(),
                    one: kw == "one",
                });
            }
            _ => {
                let a = archs.last_mut().ok_or_else(|| at("line before any arch".into()))?;
                match kw {
                    "do" => a.dos.push(rest.to_string()),
                    "find" => {
                        let (r, text) = rest.split_once('|').ok_or_else(|| at("find wants reward | text".into()))?;
                        a.finds.push((parse_reward(r).map_err(at)?, text.trim().to_string()));
                    }
                    "hint" => a.hint = rest.to_string(),
                    "when" => {
                        let mut cs = Vec::new();
                        for tok in rest.split(',') {
                            cs.push(crate::effects::parse_cond(tok).map_err(at)?);
                        }
                        a.gate = Some(Gate::When(cs));
                    }
                    "feed" => {
                        a.gate = Some(match rest.strip_prefix("wood:") {
                            Some(n) => Gate::FeedWood(n.trim().parse().map_err(|_| at("bad wood".into()))?),
                            None => {
                                if crate::bait::def_by_id(rest).is_none() {
                                    return Err(at(format!("unknown bait '{rest}'")));
                                }
                                Gate::FeedBait(rest.to_string())
                            }
                        })
                    }
                    "rod" => a.gate = Some(Gate::Rod(rest.parse().map_err(|_| at("bad rod tier".into()))?)),
                    "wait" => a.gate = Some(Gate::Wait(rest.to_string())),
                    _ => return Err(at(format!("unknown keyword '{kw}'"))),
                }
            }
        }
    }
    for a in &archs {
        if a.dos.is_empty() || a.finds.is_empty() {
            return Err(format!("{}: needs a do and a find", a.slug));
        }
        if a.dos.len() > 255 || a.finds.len() > 255 {
            return Err(format!("{}: too many lines", a.slug));
        }
        if a.one && (a.dos.len() != 1 || a.finds.len() != 1) {
            return Err(format!("{}: a one has one do and one find", a.slug));
        }
        if matches!(a.gate, Some(ref g) if !matches!(g, Gate::Wait(_))) && a.hint.is_empty() {
            return Err(format!("{}: a condition needs a hint", a.slug));
        }
    }
    if archs.len() > 1023 {
        return Err("too many kinds".into());
    }
    let mut cum = Vec::with_capacity(archs.len());
    let mut acc = 0;
    for a in &archs {
        acc += WEIGHT[a.rarity as usize];
        cum.push(acc);
    }
    Ok(Book { site, archs, cum })
}

/// One discovery, resolved from its id.
#[derive(Clone, Copy)]
pub struct Entry {
    pub id: FindId,
    #[allow(dead_code)]
    pub site: Site,
    pub arch: &'static Arch,
    pub act: &'static str,
    pub reward: &'static Reward,
    pub text: &'static str,
}

pub fn entry(id: FindId) -> Option<Entry> {
    let (s, a, d, f) = split_id(id);
    let book = books().get(s)?;
    let arch = book.archs.get(a)?;
    let act = arch.dos.get(d)?;
    let (reward, text) = arch.finds.get(f)?;
    Some(Entry { id, site: book.site, arch, act, reward, text })
}

/// Every id in the catalog, in file order.
#[cfg(test)]
pub fn all_ids() -> impl Iterator<Item = FindId> {
    books().iter().flat_map(|b| {
        b.archs.iter().enumerate().flat_map(move |(ai, a)| {
            (0..a.dos.len()).flat_map(move |d| (0..a.finds.len()).map(move |f| make_id(b.site, ai, d, f)))
        })
    })
}

// ---- placement ----------------------------------------------------------

fn mix(x: i32, y: i32, s: u32) -> u32 {
    let mut h = (x as u32).wrapping_mul(0x8DA6_B343) ^ (y as u32).wrapping_mul(0xD816_3841) ^ s.wrapping_mul(0xCB1A_B31F);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297A_2D39);
    h ^ (h >> 15)
}

const SALT: u32 = 0xD15C_0E5D;
/// Hits per `GATE` cells: inland ground, and the strip along water, which
/// is a line and would otherwise see almost none.
const GATE: u32 = 8192;
const INLAND: u32 = 9;
const EDGE: u32 = 80;

/// A discovery standing at a cell.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub x: i32,
    pub y: i32,
    pub site: Site,
    pub arch: u16,
    pub base: FindId,
    pub prop: Prop,
}

/// Open ground a spot may stand on.
fn ground(t: Tile) -> bool {
    matches!(t, Tile::Grass | Tile::Flower | Tile::Sand | Tile::Pebble)
}

/// Natural surroundings. Anything built (a path, a deck, a door, a
/// fitting, a wall) disqualifies the cell next to it, so a spot never
/// sits in a street, on a jetty or across a doorway.
fn natural(t: Tile) -> bool {
    matches!(
        t,
        Tile::Grass
            | Tile::Flower
            | Tile::Sand
            | Tile::Pebble
            | Tile::Water
            | Tile::TreeTrunk
            | Tile::TreeCanopy
            | Tile::Rock
            | Tile::MediumRock
            | Tile::BigRock
            | Tile::Cactus
            | Tile::Mountain
            | Tile::MountainSnow
    )
}

/// The home village and a margin round it.
fn in_home(x: i32, y: i32) -> bool {
    use crate::world::{HOME_HALF_W, HOME_Y0, HOME_Y1};
    x.abs() <= HOME_HALF_W + 4 && (HOME_Y0 - 4..=HOME_Y1 + 1).contains(&y)
}

/// A prop forced onto one cell, for renderer stills of every kind.
#[cfg(test)]
pub static FORCE: RwLock<Option<(i32, i32, Prop)>> = RwLock::new(None);

/// The discovery at a surface cell, if any, whether or not it has been
/// taken. Cheap for the cells without one: one hash.
pub fn spot_at(world: &World, x: i32, y: i32) -> Option<Spot> {
    if world.dim != Dimension::Surface {
        return None;
    }
    #[cfg(test)]
    if let Some((fx, fy, prop)) = *FORCE.read().unwrap() {
        if (fx, fy) == (x, y) {
            return Some(Spot { x, y, site: Site::Meadow, arch: 0, base: 0, prop });
        }
    }
    let seed = world.seed;
    let h = mix(x, y, seed ^ SALT);
    let roll = h % GATE;
    if roll >= EDGE || in_home(x, y) {
        return None;
    }
    if !ground(world.get(x, y)) {
        return None;
    }
    // Never two touching: the earlier cell of a pair keeps it.
    for (dx, dy) in [(-1, -1), (0, -1), (1, -1), (-1, 0)] {
        if mix(x + dx, y + dy, seed ^ SALT) % GATE < EDGE {
            return None;
        }
    }
    // The ring right round it is dry land, so the renderer's waterline
    // never closes over the prop; water one step further out makes it a
    // shore find.
    let mut open = false;
    for (dx, dy) in [(-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)] {
        let (nx, ny) = (x + dx, y + dy);
        let t = world.get(nx, ny);
        if !natural(t) || t == Tile::Water || crate::world::hydro_at(nx, ny, seed).bridge != 0 {
            return None;
        }
        if dx * dy == 0 && t.walkable() {
            open = true;
        }
    }
    let mut wet: Option<Site> = None;
    for k in 0..16 {
        let (dx, dy) = match k {
            0..=4 => (k - 2, -2),
            5..=9 => (k - 7, 2),
            10..=12 => (-2, k - 11),
            _ => (2, k - 14),
        };
        let (nx, ny) = (x + dx, y + dy);
        let t = world.get(nx, ny);
        if matches!(t, Tile::Path | Tile::Dock) {
            return None;
        }
        if t == Tile::Water {
            let hy = crate::world::hydro_at(nx, ny, seed);
            let s = if hy.river() {
                Site::River
            } else if hy.still() {
                Site::Marsh
            } else if ny >= 5 {
                Site::Beach
            } else {
                Site::Lake
            };
            wet = Some(match wet {
                Some(Site::River) => Site::River,
                Some(w) if w != Site::Lake => w,
                _ => s,
            });
        }
    }
    if !open {
        return None;
    }
    let site = match wet {
        Some(s) => s,
        None if roll < INLAND => Site::of_biome(world.biome(x, y)),
        None => return None,
    };
    if crate::npc::npc_at_dim(x, y, Dimension::Surface, seed).is_some() {
        return None;
    }
    let b = book(site);
    let total = *b.cum.last()?;
    let pick = mix(x, y, seed ^ SALT ^ 0x5A5A) % total;
    let ai = b.cum.partition_point(|&c| c <= pick);
    let a = &b.archs[ai];
    let h2 = mix(y, x, seed ^ 0x0BAD_F00D);
    let d = (h2 as usize) % a.dos.len();
    let f = (h2 as usize / 256) % a.finds.len();
    Some(Spot { x, y, site, arch: ai as u16, base: make_id(site, ai, d, f), prop: a.prop })
}

/// What the player actually gets at a spot, given what they have found:
/// its own entry if new, else another of the same kind, else another
/// thing of the same shape in the same place, so a player does not read
/// the same text twice while there is any left to read.
pub fn resolve(spot: &Spot, found: &BTreeSet<FindId>) -> FindId {
    if !found.contains(&spot.base) {
        return spot.base;
    }
    let b = book(spot.site);
    let start = mix(spot.x, spot.y, 0x7E57) as usize;
    let fresh = |ai: usize| -> Option<FindId> {
        let a = &b.archs[ai];
        let n = a.len();
        (0..n)
            .map(|k| (start + k * 7919) % n)
            .map(|i| make_id(spot.site, ai, i / a.finds.len(), i % a.finds.len()))
            .find(|id| !found.contains(id))
    };
    if let Some(id) = fresh(spot.arch as usize) {
        return id;
    }
    let n = b.archs.len();
    let order = (0..n).map(|k| (start + k) % n);
    let same: Vec<usize> = order.clone().filter(|&ai| b.archs[ai].prop == spot.prop && !b.archs[ai].one).collect();
    let rest: Vec<usize> = order.filter(|&ai| !b.archs[ai].one).collect();
    same.into_iter().chain(rest).find_map(fresh).unwrap_or(spot.base)
}

// ---- the ledger ---------------------------------------------------------

/// Pack a cell of a dimension into one key: 5 bits of dimension and 29
/// signed bits of each axis, which is a quarter of a billion tiles out.
pub fn pack(dim: Dimension, x: i32, y: i32) -> u64 {
    const M: u64 = (1 << 29) - 1;
    ((dim as u64) << 58) | (((x as u32 as u64) & M) << 29) | ((y as u32 as u64) & M)
}

/// A short boost from a discovery.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Boost {
    /// `Stat::key`, so a renamed variant does not break a save.
    pub stat: String,
    pub pct: f32,
    /// Play-seconds it lasts until.
    pub until: u64,
}

/// Everything saved about discoveries.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Ledger {
    /// Cells already dealt with, `pack`ed. Also the old curios searched.
    #[serde(default)]
    pub spent: BTreeSet<u64>,
    /// Catalog ids found, for the journal.
    #[serde(default)]
    pub found: BTreeSet<FindId>,
    /// Two-visit spots begun: cell to (id, game day begun).
    #[serde(default)]
    pub waiting: BTreeMap<u64, (FindId, u64)>,
    #[serde(default)]
    pub boosts: Vec<Boost>,
}

impl Ledger {
    pub fn is_spent(&self, dim: Dimension, x: i32, y: i32) -> bool {
        self.spent.contains(&pack(dim, x, y))
    }

    /// Live boost for a stat, percent.
    pub fn boost(&self, stat: Stat, secs: u64) -> f32 {
        self.boosts.iter().filter(|b| b.until > secs && b.stat == stat.key()).map(|b| b.pct).sum()
    }

    pub fn found_in(&self, site: Site) -> impl Iterator<Item = FindId> + '_ {
        let lo = make_id(site, 0, 0, 0);
        let hi = lo | ((1 << SITE_SHIFT) - 1);
        self.found.range(lo..=hi).copied()
    }
}

/// The surface cells spent, mirrored for the renderer, which sees the
/// world but not the game. Written by the game on load and on each take.
fn mirror() -> &'static RwLock<BTreeSet<u64>> {
    static M: OnceLock<RwLock<BTreeSet<u64>>> = OnceLock::new();
    M.get_or_init(Default::default)
}

pub fn publish(l: &Ledger) {
    if let Ok(mut m) = mirror().write() {
        *m = l.spent.clone();
    }
}

/// Whether the renderer should draw a spot as already dealt with.
pub fn shown_spent(x: i32, y: i32) -> bool {
    mirror().read().map(|m| m.contains(&pack(Dimension::Surface, x, y))).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{HashMap, HashSet};

    const SEED: u32 = 0xDEAD_BEEF;

    #[test]
    fn every_site_parses_with_a_large_pool() {
        for b in books() {
            let n: usize = b.archs.iter().map(Arch::len).sum();
            let ones = b.archs.iter().filter(|a| a.one).count();
            assert!(n >= 300, "{}: only {n} discoveries", b.site.key());
            assert!(ones >= 25, "{}: only {ones} hand-written", b.site.key());
            assert!(b.archs.iter().any(|a| a.gate.is_some()), "{}: nothing conditional", b.site.key());
        }
    }

    #[test]
    fn ids_are_unique_and_stable() {
        let ids: Vec<FindId> = all_ids().collect();
        let set: HashSet<FindId> = ids.iter().copied().collect();
        assert_eq!(ids.len(), set.len());
        assert!(ids.len() > 3000, "{}", ids.len());
        for &id in ids.iter().step_by(37) {
            let e = entry(id).unwrap();
            assert_eq!(e.id, id);
            assert_eq!(id >> SITE_SHIFT, e.site as u32);
        }
        // The layout is part of the save format.
        assert_eq!(make_id(Site::Beach, 3, 2, 1), (9 << 26) | (3 << 16) | (2 << 8) | 1);
        assert_eq!(entry(make_id(Site::Meadow, 0, 0, 0)).unwrap().arch.slug, books()[0].archs[0].slug);
    }

    #[test]
    fn slugs_unique_and_text_never_repeats() {
        let mut lines = HashSet::new();
        for b in books() {
            let mut slugs = HashSet::new();
            for a in &b.archs {
                assert!(slugs.insert(&a.slug), "{}: slug {} twice", b.site.key(), a.slug);
                for t in a.dos.iter().chain(a.finds.iter().map(|f| &f.1)) {
                    assert!(t.is_ascii(), "{}: not ascii: {t}", a.slug);
                    assert!(!t.contains('\u{2014}'));
                    lines.insert(t.as_str());
                }
            }
        }
        // Whole texts: every do+find pair is distinct across the catalog.
        let mut texts = HashSet::new();
        for id in all_ids() {
            let e = entry(id).unwrap();
            assert!(texts.insert(format!("{} {}", e.act, e.text)), "repeat at {id:#x}");
        }
    }

    fn world() -> World {
        World::new(SEED)
    }

    /// Placement over a large area: never on a route-critical tile or
    /// next to one, never in the home village, at a useful density.
    #[test]
    fn placement_is_safe_and_dense_enough() {
        let w = world();
        let mut per_site: HashMap<Site, usize> = HashMap::new();
        let mut n = 0;
        let mut land = 0;
        let (x0, x1, y0, y1) = (-400, 400, -500, 60);
        for y in y0..y1 {
            for x in x0..x1 {
                if w.get_cached(x, y).walkable() {
                    land += 1;
                }
                let Some(s) = spot_at(&w, x, y) else { continue };
                n += 1;
                *per_site.entry(s.site).or_default() += 1;
                assert!(!in_home(x, y));
                let t = w.get(x, y);
                assert!(ground(t), "{t:?} at {x},{y}");
                assert!(t.walkable());
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        let t = w.get(x + dx, y + dy);
                        assert!(
                            !matches!(
                                t,
                                Tile::Path
                                    | Tile::Dock
                                    | Tile::DoorHouse
                                    | Tile::DoorRod
                                    | Tile::DoorSchool
                                    | Tile::LandmarkDoor
                                    | Tile::Wall
                                    | Tile::Roof
                                    | Tile::DimPortal
                                    | Tile::MineEntrance
                                    | Tile::MountainEntrance
                            ),
                            "{t:?} beside spot at {x},{y}"
                        );
                        assert!(!crate::world::hydro_at(x + dx, y + dy, SEED).deck());
                    }
                }
            }
        }
        let per = land as f64 / n.max(1) as f64;
        eprintln!("spots {n} over {land} walkable cells: one per {per:.0}; {per_site:?}");
        // A minute's walk is about 480 tiles; seen within four tiles
        // either side, that is ~4300 cells, which wants two or three.
        assert!(per < 1600.0 && per > 250.0, "one per {per:.0}");
    }

    /// Every place gets its finds somewhere: windows scattered far out.
    #[test]
    fn every_site_turns_up_in_the_world() {
        let w = world();
        let mut per_site: HashMap<Site, usize> = HashMap::new();
        for k in 0..400 {
            let cx = (mix(k, 1, 7) % 12000) as i32 - 6000;
            let cy = (mix(k, 2, 7) % 6000) as i32 - 5900;
            for y in cy..cy + 40 {
                for x in cx..cx + 40 {
                    if let Some(s) = spot_at(&w, x, y) {
                        *per_site.entry(s.site).or_default() += 1;
                    }
                }
            }
        }
        // The coast is one line, so its own strip.
        for y in 0..12 {
            for x in -3000..3000 {
                if let Some(s) = spot_at(&w, x, y) {
                    *per_site.entry(s.site).or_default() += 1;
                }
            }
        }
        eprintln!("{per_site:?}");
        for s in Site::ALL {
            assert!(per_site.get(&s).copied().unwrap_or(0) > 0, "no {s:?} in the sample");
        }
    }

    /// Resolution walks to fresh text while there is any.
    #[test]
    fn resolve_prefers_unfound() {
        let w = world();
        let spot = (0..4000)
            .flat_map(|x| (-300..-100).map(move |y| (x, y)))
            .find_map(|(x, y)| spot_at(&w, x, y).filter(|s| !book(s.site).archs[s.arch as usize].one))
            .unwrap();
        let mut found = BTreeSet::new();
        let mut seen = HashSet::new();
        for _ in 0..40 {
            let id = resolve(&spot, &found);
            assert!(seen.insert(id), "repeat {id:#x}");
            found.insert(id);
        }
    }

    /// Lists spots round `FISHCLI_VIEW=x,y`, for looking at them.
    #[test]
    #[ignore]
    fn list_spots() {
        let v = std::env::var("FISHCLI_VIEW").unwrap_or_else(|_| "0,0".into());
        let c: Vec<i32> = v.split(',').map(|s| s.trim().parse().unwrap()).collect();
        let w = world();
        let r = c.get(2).copied().unwrap_or(20);
        let mut props = HashSet::new();
        for y in c[1] - r..c[1] + r {
            for x in c[0] - r..c[0] + r {
                if let Some(s) = spot_at(&w, x, y).filter(|s| props.insert(s.prop)) {
                    let h = crate::world::hydro_at(x, y, w.seed);
                    eprintln!("{x},{y} {:?} {:?} tile {:?} hydro d {:.2} hw {:.2} marsh {}", s.site, s.prop, w.get(x, y), h.d, h.hw, h.marsh);
                }
            }
        }
    }

    #[test]
    fn pack_is_injective_near_the_origin() {
        let mut s = HashSet::new();
        for dim in [Dimension::Surface, Dimension::Mines] {
            for y in -40..40 {
                for x in [-300_000_000, -1, 0, 1, 7, 300_000_000] {
                    assert!(s.insert(pack(dim, x, y)));
                }
            }
        }
    }
}
