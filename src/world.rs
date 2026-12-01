use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier, Style},
    widgets::Widget,
};
use std::cell::RefCell;

// Direct-mapped, per-thread caches. ~10ns per lookup vs ~300ns for the
// HashMap path we used to use. We checked: for a wide terminal a frame
// makes ~50k cache calls, so the HashMap version was burning ~15ms/frame
// (30% of the 50ms 20fps budget) on cache overhead alone. Direct-mapped
// arrays drop that to ~0.5ms.
//
// Slot is (packed_xy, value). MISS = recompute and overwrite (no eviction
// chain, just a one-cell ring). Memory: 2^17 × 16 bytes ≈ 2 MB per thread
// per cache, times rayon worker count and 2 caches = a few MB total.
// Acceptable; the speedup is worth it.
const CACHE_BITS: u32 = 17;
const CACHE_SIZE: usize = 1 << CACHE_BITS;
const CACHE_MASK: usize = CACHE_SIZE - 1;

#[derive(Clone, Copy)]
struct BiomeSlot {
    key: u64,
    biome: Biome,
}

#[derive(Clone, Copy)]
struct WaterSlot {
    key: u64,
    info: CellWaterInfo,
}

// "no entry" sentinel: u64::MAX as packed key. compute_packed never
// produces it for any real (i32, i32).
const EMPTY_KEY: u64 = u64::MAX;

thread_local! {
    static BIOME_CACHE: RefCell<Vec<BiomeSlot>> = RefCell::new(
        vec![BiomeSlot { key: EMPTY_KEY, biome: Biome::Meadow }; CACHE_SIZE]
    );
    static WATER_CACHE: RefCell<Vec<WaterSlot>> = RefCell::new(
        vec![WaterSlot { key: EMPTY_KEY, info: CellWaterInfo {
            in_water: false, island_grass: false, island_sand: false,
            in_ring: false, in_shore: false,
        } }; CACHE_SIZE]
    );
    /// Per-cell rendered glyph cache. Direct-mapped, keyed by (x, y, dim)
    /// · only populated for tiles whose render is tick-independent. The
    /// gen counter matches the global GET_GEN so chopping a tree or
    /// changing dims invalidates every stale slot implicitly.
    /// Which settlement, if any, each anchor cell holds. Cells are
    /// 160x80, so a frame touches a handful of them and this is close to
    /// a free lookup; without it the overlap resolution would re-roll
    /// nine neighbours on every tile of a village.
    static VCELL_CACHE: RefCell<[VCellSlot; VCELL_CACHE_SIZE]> = const {
        RefCell::new([VCellSlot { key: EMPTY_KEY, seed: 0, v: None }; VCELL_CACHE_SIZE])
    };
    static GLYPH_CACHE: RefCell<Vec<GlyphSlot>> = RefCell::new(
        vec![GlyphSlot::empty(); CACHE_SIZE]
    );
}

const VCELL_CACHE_SIZE: usize = 64;

#[derive(Clone, Copy)]
struct VCellSlot {
    key: u64,
    seed: u32,
    v: Option<PVillage>,
}

#[derive(Clone, Copy)]
struct GlyphSlot {
    key: u64,
    gen: u32,
    glyph: char,
    style: Style,
}

impl GlyphSlot {
    const fn empty() -> Self {
        GlyphSlot {
            key: EMPTY_KEY,
            gen: 0,
            glyph: ' ',
            style: Style::new(),
        }
    }
}

#[inline(always)]
fn pack_xy(x: i32, y: i32) -> u64 {
    ((x as u32 as u64) << 32) | (y as u32 as u64)
}

#[inline(always)]
fn cache_index(packed: u64) -> usize {
    // mix bits then mask
    let mut h = packed;
    h ^= h >> 33;
    h = h.wrapping_mul(0xff51_afd7_ed55_8ccd);
    h ^= h >> 33;
    (h as usize) & CACHE_MASK
}

#[derive(Clone, Copy, Default)]
struct CellWaterInfo {
    in_water: bool,
    island_grass: bool,
    island_sand: bool,
    in_ring: bool,
    /// water cells very close to the inside edge of the ellipse - trees may
    /// anchor here so their roots stand at the shoreline
    in_shore: bool,
}

pub fn cached_biome_at(x: i32, y: i32, seed: u32) -> Biome {
    let key = pack_xy(x, y);
    let idx = cache_index(key);
    BIOME_CACHE.with(|c| {
        let mut c = c.borrow_mut();
        let slot = &c[idx];
        if slot.key == key {
            return slot.biome;
        }
        let biome = biome_at(x, y, seed);
        c[idx] = BiomeSlot { key, biome };
        biome
    })
}

fn cached_water_info(x: i32, y: i32, seed: u32) -> CellWaterInfo {
    let key = pack_xy(x, y);
    let idx = cache_index(key);
    WATER_CACHE.with(|c| {
        let mut c = c.borrow_mut();
        let slot = &c[idx];
        if slot.key == key {
            return slot.info;
        }
        let info = {
            let _s = crate::perf::AddScope::new(&crate::perf::WORLD_WATER_INFO_NS);
            compute_water_info(x, y, seed)
        };
        c[idx] = WaterSlot { key, info };
        info
    })
}

fn cached_water_body_at(x: i32, y: i32, seed: u32) -> bool {
    cached_water_info(x, y, seed).in_water
}

/// Which plane of existence the player currently inhabits.
/// Surface = Sentinel (the dry land + ocean). Mines = caverns under Sentinel.
/// Atlantis = the underwater plane where the fish civilizations live.
/// Same (x, y) maps to the same procedural cell in every dimension, so a
/// mine entrance at (10, -3) on Surface drops you onto (10, -3) in Mines.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum Dimension {
    #[default]
    Surface,
    Mines,
    Atlantis,
    /// Hellish reflection of the Mines, reached after 100 well casts. Lava
    /// instead of water; only infernal-variant fish bite.
    Inferno,
    // ---- procedurally generated specialty dims ----
    Sewer,
    HotSpring,
    Pyramid,
    SwampCave,
    BogCathedral,
    MirrorLake,
    Iceshelf,
    Wreckage,
    Crater,
    Colosseum,
    AllBlue,
    /// Flooded subterranean cavern reached via an A-frame entrance on a
    /// lake island. Eyeless, stygobitic fauna; only the lakebed fish pool
    /// rolls here.
    Lakebed,
    /// High-altitude cave hollowed out inside a river-source mountain.
    /// Glacial meltwater, snow runoff and cold-water fish.
    MountainCave,
}

impl Dimension {
    /// Rod tier required to enter this dim via the `:travel` command.
    /// Surface/Mines/Atlantis/Inferno keep their existing gates (handled
    /// elsewhere); the new dims slot into the rod-tier curve.
    pub fn min_rod_tier(self) -> u32 {
        match self {
            Dimension::Surface => 0,
            Dimension::Sewer => 1,
            Dimension::HotSpring => 5,
            Dimension::Mines => 3,
            Dimension::Pyramid => 15,
            Dimension::SwampCave => 20,
            Dimension::Lakebed => 25,
            Dimension::Wreckage => 30,
            Dimension::BogCathedral => 40,
            Dimension::Atlantis => 50,
            Dimension::MirrorLake => 60,
            Dimension::Iceshelf => 75,
            Dimension::Inferno => 75,
            Dimension::Colosseum => 90,
            Dimension::Crater => 130,
            Dimension::AllBlue => 180,
            Dimension::MountainCave => 35,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Dimension::Surface => "Surface",
            Dimension::Mines => "Mines",
            Dimension::Atlantis => "Atlantis",
            Dimension::Inferno => "Inferno",
            Dimension::Sewer => "Sewer",
            Dimension::HotSpring => "Hot Spring",
            Dimension::Pyramid => "Pyramid",
            Dimension::SwampCave => "Swamp Cave",
            Dimension::BogCathedral => "Bog Cathedral",
            Dimension::MirrorLake => "Mirror Lake",
            Dimension::Iceshelf => "Iceshelf",
            Dimension::Wreckage => "Wreckage",
            Dimension::Crater => "Crater",
            Dimension::Colosseum => "Colosseum",
            Dimension::AllBlue => "All Blue",
            Dimension::Lakebed => "Lakebed Caves",
            Dimension::MountainCave => "Mountain Cave",
        }
    }

    /// Match a user-typed dim name (case-insensitive, allows spaces or
    /// dashes). Returns None for "Surface" or unknown.
    pub fn from_name(s: &str) -> Option<Dimension> {
        let n = s.trim().to_lowercase().replace(['-', '_'], " ");
        Some(match n.as_str() {
            "mines" => Dimension::Mines,
            "atlantis" => Dimension::Atlantis,
            "inferno" => Dimension::Inferno,
            "sewer" => Dimension::Sewer,
            "hot spring" | "hotspring" => Dimension::HotSpring,
            "pyramid" => Dimension::Pyramid,
            "swamp cave" | "swampcave" => Dimension::SwampCave,
            "bog cathedral" | "bogcathedral" | "cathedral" => Dimension::BogCathedral,
            "mirror lake" | "mirrorlake" | "mirror" => Dimension::MirrorLake,
            "iceshelf" | "ice shelf" => Dimension::Iceshelf,
            "wreckage" | "wreck" => Dimension::Wreckage,
            "crater" => Dimension::Crater,
            "colosseum" | "coliseum" => Dimension::Colosseum,
            "all blue" | "allblue" | "deep" => Dimension::AllBlue,
            "lakebed" | "lakebed caves" | "lakebed cave" => Dimension::Lakebed,
            "mountain" | "mountaincave" | "mountain cave" => Dimension::MountainCave,
            "surface" => Dimension::Surface,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Biome {
    Meadow,
    Forest,
    Rocky,
    Scrub,
    Desert,
    Tundra,
    Swamp,
}

impl Biome {
    pub fn label(self) -> &'static str {
        match self {
            Biome::Meadow => "Meadow",
            Biome::Forest => "Forest",
            Biome::Rocky => "Rocky Plain",
            Biome::Scrub => "Scrubland",
            Biome::Desert => "Desert",
            Biome::Tundra => "Tundra",
            Biome::Swamp => "Swamp",
        }
    }
}

#[allow(dead_code)] // puddle_bonus is a planned hook for swamp puddles
struct BiomeParams {
    tree: f32,
    big_rock: f32,
    medium_rock: f32,
    rock: f32,
    pebble: f32,
    flower: f32,
    cactus: f32,
    puddle_bonus: f32,
}

fn biome_params(b: Biome) -> BiomeParams {
    match b {
        Biome::Meadow => BiomeParams {
            tree: 0.025,
            big_rock: 0.0,
            medium_rock: 0.0,
            rock: 0.0015,
            pebble: 0.040,
            flower: 0.012,
            cactus: 0.0,
            puddle_bonus: 0.0,
        },
        Biome::Forest => BiomeParams {
            tree: 0.090,
            big_rock: 0.0,
            medium_rock: 0.0,
            rock: 0.0010,
            pebble: 0.020,
            flower: 0.003,
            cactus: 0.0,
            puddle_bonus: 0.0,
        },
        Biome::Rocky => BiomeParams {
            tree: 0.008,
            big_rock: 0.0,
            medium_rock: 0.0,
            rock: 0.022,
            pebble: 0.120,
            flower: 0.001,
            cactus: 0.0,
            puddle_bonus: 0.0,
        },
        Biome::Scrub => BiomeParams {
            tree: 0.005,
            big_rock: 0.0,
            medium_rock: 0.0,
            rock: 0.0010,
            pebble: 0.020,
            flower: 0.002,
            cactus: 0.0,
            puddle_bonus: 0.0,
        },
        Biome::Desert => BiomeParams {
            tree: 0.0,
            big_rock: 0.0,
            medium_rock: 0.0,
            rock: 0.0070,
            pebble: 0.110,
            flower: 0.0,
            cactus: 0.012,
            puddle_bonus: 0.0,
        },
        Biome::Tundra => BiomeParams {
            tree: 0.012,
            big_rock: 0.0,
            medium_rock: 0.0,
            rock: 0.0070,
            pebble: 0.080,
            flower: 0.001,
            cactus: 0.0,
            puddle_bonus: 0.0,
        },
        Biome::Swamp => BiomeParams {
            tree: 0.050,
            big_rock: 0.0,
            medium_rock: 0.0,
            rock: 0.0005,
            pebble: 0.015,
            flower: 0.006,
            cactus: 0.0,
            puddle_bonus: 0.18,
        },
    }
}

pub fn biome_at(x: i32, y: i32, seed: u32) -> Biome {
    // Procedural villages always force their own provenance biome over
    // their footprint · so a desert town is desert throughout, never a
    // meadow patch in the middle.
    if let Some(b) = village_biome_override(x, y, seed) {
        return b;
    }
    // Frequencies halved → biomes roughly 2x larger in each dimension
    // (~4x the area). Player crosses fewer boundaries per session.
    let fx = x as f32 * 0.022;
    let fy = y as f32 * 0.028;
    let s = (seed as f32) * 0.00007;

    let warp_x = (fx * 0.42 + fy * 0.31 + s).sin() * 3.5;
    let warp_y = (fx * 0.33 - fy * 0.47 + s * 1.3).sin() * 3.5;
    let wx = fx + warp_x;
    let wy = fy + warp_y;

    let temp = (wx * 0.18 + wy * 0.07 + s).sin();
    let moist = (wx * 0.13 - wy * 0.21 + s * 1.7).sin();
    let veg = (wx * 0.08 + wy * 0.06 - s * 0.9).sin();

    if temp > 0.55 && moist < -0.1 {
        Biome::Desert
    } else if temp < -0.55 {
        Biome::Tundra
    } else if moist > 0.55 {
        Biome::Swamp
    } else if veg > 0.45 {
        Biome::Forest
    } else if moist < -0.3 && veg < 0.0 {
        Biome::Scrub
    } else if veg < -0.4 {
        Biome::Rocky
    } else {
        Biome::Meadow
    }
}

/// If (x, y) is inside a procedural village's footprint, force the biome
/// to that village's provenance biome (computed from the village's anchor).
/// Returns None for the origin Home Village (which sits at the seed) and
/// for cells outside any village footprint.
fn village_biome_override(x: i32, y: i32, seed: u32) -> Option<Biome> {
    let v = village_anchor_for(x, y, seed)?;
    // Sample biome at the village anchor (using the no-recursion variant)
    // so the whole village footprint shares its anchor's provenance biome.
    Some(biome_at_noise(v.ax, v.ay, seed))
}

/// Same as `biome_at` but does NOT consult the village override. Used by
/// village placement to pick a village's provenance biome.
pub fn biome_at_noise(x: i32, y: i32, seed: u32) -> Biome {
    let fx = x as f32 * 0.022;
    let fy = y as f32 * 0.028;
    let s = (seed as f32) * 0.00007;
    let warp_x = (fx * 0.42 + fy * 0.31 + s).sin() * 3.5;
    let warp_y = (fx * 0.33 - fy * 0.47 + s * 1.3).sin() * 3.5;
    let wx = fx + warp_x;
    let wy = fy + warp_y;
    let temp = (wx * 0.18 + wy * 0.07 + s).sin();
    let moist = (wx * 0.13 - wy * 0.21 + s * 1.7).sin();
    let veg = (wx * 0.08 + wy * 0.06 - s * 0.9).sin();
    if temp > 0.55 && moist < -0.1 {
        Biome::Desert
    } else if temp < -0.55 {
        Biome::Tundra
    } else if moist > 0.55 {
        Biome::Swamp
    } else if veg > 0.45 {
        Biome::Forest
    } else if moist < -0.3 && veg < 0.0 {
        Biome::Scrub
    } else if veg < -0.4 {
        Biome::Rocky
    } else {
        Biome::Meadow
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Tile {
    Grass,
    Wall,
    Roof,
    DoorRod,
    DoorSchool,
    /// Plain dwelling door · leads to a procedural one-room interior keyed
    /// on the door's world position.
    DoorHouse,
    /// Specialty dim portal (sparse). The destination is recomputed from
    /// the cell's (x, y, seed) hash at interact time · no extra state.
    DimPortal,
    /// Decorative stone arch wrapped around a DimPortal anchor (5w x 4h
    /// gateway). Non-walkable; the player approaches the anchor cell from
    /// the south and presses `f` to travel. Glyph + tint vary with the
    /// destination dim.
    PortalFrame,
    Water,
    /// Still water in a Roman house's courtyard bath. Non-walkable and
    /// not fishable: it is a bath, and the courtyard it sits in is open
    /// ground the player can stand on and look at it from.
    BathWater,
    Dock,
    Sand,
    TreeTrunk,
    TreeCanopy,
    Rock,
    MediumRock,
    BigRock,
    Pebble,
    Flower,
    Cactus,
    Well,
    Path,
    Lamppost,
    Bench,
    // --- mine entrances on the surface ---
    /// the wooden A-frame entrance you interact with (`f`) to descend
    MineEntrance,
    /// 3-wide, 2-tall structural frame around a MineEntrance (visual only,
    /// blocks movement). Glyph picked by render based on offset from anchor.
    MineFrame,
    // --- mines plane ---
    CaveFloor,
    CaveWall,
    Stalactite,
    Stalagmite,
    OreRock,
    /// an underground pond/lake inside the mines. fishing here yields the
    /// mineral fish pool (when wired up).
    MineralWater,
    /// the way back to the surface from inside the mines, placed at the
    /// same coord as the surface MineEntrance that brought you down.
    MineExit,
    /// red-hot inferno wall (charred basalt)
    InfernoWall,
    /// inferno floor (cracked, hot)
    InfernoFloor,
    /// lava pool · fishable like MineralWater but in the inferno dim
    Lava,
    /// generic landmark wall (Atlantean castle, Crypt, Fallen Fish's keep).
    /// Coloring is dim-specific in render_tile.
    LandmarkWall,
    /// generic landmark door · walkable, no scene transition.
    LandmarkDoor,
    /// tombstone (mines crypt)
    Tombstone,
    /// blacksmith's smelter · non-walkable. `f` opens the smelt minigame.
    /// Spawned next to every Blacksmith NPC (static + procedural).
    Smelter,
    /// blacksmith's forge · non-walkable. `f` opens the forge minigame.
    /// Spawned next to every Blacksmith NPC (static + procedural).
    Forge,
    /// the Chef's cooking pot · non-walkable. `f` opens the cookbook menu
    /// directly so cooking has a discoverable physical home next to the
    /// chef NPC.
    CookingPot,
    /// Old Angler's bait bench · non-walkable. `f` opens the lure-crafting
    /// menu so the player can convert bugs / worms / fish into curated
    /// pool-pull lures.
    BaitBench,
    /// Market stall: a trestle under a striped awning, with crates and
    /// barrels under it. Non-walkable, and hand-placed in rows across
    /// the home village's market square. Decoration only · what is for
    /// sale is sold by the people standing at it.
    Stall,
    /// Sparse inspectable curio. The specific curio (id + glyph + color)
    /// is derived from `curio_at(x, y, dim, seed)` so the same cell always
    /// hosts the same object. Non-walkable · players stand adjacent and
    /// use `x` while facing it to read its description. Lore lives in
    /// `assets/inspect.json` under `curio:<id>` keys.
    Curio,
    /// Treasure chest on a tiny ocean island. Non-walkable; player stands
    /// adjacent and presses `f` to open it (one-shot reward: valu + a
    /// random trinket). Opened chests are tracked in `World::opened_chests`
    /// and render as Sand after the reward fires.
    Chest,
    // --- mountains (surface) ---
    /// gray rocky mountain body · spiky, blocks movement
    Mountain,
    /// snow-capped mountain peak · white, blocks movement
    MountainSnow,
    /// enterable cave mouth at the base of a mountain (`f` -> MountainCave dim)
    MountainEntrance,
    // --- atlantis plane ---
    Seabed,
    /// trunk-equivalent for coral; pairs with CoralCanopy in a 4-cell shape
    CoralTrunk,
    CoralCanopy,
    Kelp,
    /// the dark deep-water background tiles you walk on in atlantis
    DeepWater,
    Anemone,
}

impl Tile {
    pub fn walkable(self) -> bool {
        // Tree canopies are walk-through: the player passes under the
        // leaves and only the root trunk cell (TreeTrunk) actually blocks.
        matches!(
            self,
            Tile::Grass
                | Tile::Sand
                | Tile::Pebble
                | Tile::Flower
                | Tile::Path
                | Tile::Dock
                | Tile::CaveFloor
                | Tile::Seabed
                | Tile::DeepWater
                | Tile::Kelp
                | Tile::InfernoFloor
                | Tile::LandmarkDoor
                | Tile::TreeCanopy
                | Tile::MountainEntrance
        )
    }

    /// True for tiles whose rendered glyph depends on the animation
    /// `tick`. The glyph cache only stores results for static-render
    /// tiles; animated ones recompute every frame so the water keeps
    /// flowing and the grass keeps shimmering.
    pub fn is_animated_render(self) -> bool {
        matches!(
            self,
            Tile::Water
                | Tile::Grass
                | Tile::Sand
                | Tile::MineralWater
                | Tile::DeepWater
                | Tile::Lava
                | Tile::Seabed
                | Tile::Kelp
                | Tile::CoralCanopy
                | Tile::Anemone
                | Tile::Curio
        )
    }

    pub fn id_str(self) -> &'static str {
        match self {
            Tile::Grass => "Grass",
            Tile::Wall => "Wall",
            Tile::Roof => "Roof",
            Tile::DoorRod => "DoorRod",
            Tile::DoorSchool => "DoorSchool",
            Tile::DoorHouse => "DoorHouse",
            Tile::Water => "Water",
            Tile::BathWater => "BathWater",
            Tile::Dock => "Dock",
            Tile::Sand => "Sand",
            Tile::TreeTrunk => "TreeTrunk",
            Tile::TreeCanopy => "TreeCanopy",
            Tile::Rock => "Rock",
            Tile::MediumRock => "MediumRock",
            Tile::BigRock => "BigRock",
            Tile::Pebble => "Pebble",
            Tile::Flower => "Flower",
            Tile::Cactus => "Cactus",
            Tile::Well => "Well",
            Tile::Path => "Path",
            Tile::Lamppost => "Lamppost",
            Tile::Bench => "Bench",
            Tile::MineEntrance => "MineEntrance",
            Tile::MineFrame => "MineFrame",
            Tile::CaveFloor => "CaveFloor",
            Tile::CaveWall => "CaveWall",
            Tile::Stalactite => "Stalactite",
            Tile::Stalagmite => "Stalagmite",
            Tile::OreRock => "OreRock",
            Tile::MineralWater => "MineralWater",
            Tile::MineExit => "MineExit",
            Tile::Seabed => "Seabed",
            Tile::CoralTrunk => "CoralTrunk",
            Tile::CoralCanopy => "CoralCanopy",
            Tile::Kelp => "Kelp",
            Tile::DeepWater => "DeepWater",
            Tile::Anemone => "Anemone",
            Tile::InfernoWall => "InfernoWall",
            Tile::InfernoFloor => "InfernoFloor",
            Tile::Lava => "Lava",
            Tile::LandmarkWall => "LandmarkWall",
            Tile::LandmarkDoor => "LandmarkDoor",
            Tile::Tombstone => "Tombstone",
            Tile::DimPortal => "DimPortal",
            Tile::PortalFrame => "PortalFrame",
            Tile::Smelter => "Smelter",
            Tile::Forge => "Forge",
            Tile::CookingPot => "CookingPot",
            Tile::BaitBench => "BaitBench",
            Tile::Stall => "Stall",
            Tile::Curio => "Curio",
            Tile::Chest => "Chest",
            Tile::Mountain => "Mountain",
            Tile::MountainSnow => "MountainSnow",
            Tile::MountainEntrance => "MountainEntrance",
        }
    }

    pub fn describe(self) -> &'static str {
        crate::inspect_text::get(&format!("tile:{}", self.id_str()))
    }
}

pub struct World {
    pub seed: u32,
    pub dim: Dimension,
    /// Chopped-tree state. Key = the tree's anchor cell (the trunk
    /// origin). Value = unix-secs timestamp at which the tree is back.
    /// Trees inside `chopped` whose timestamp hasn't elapsed yet skip
    /// rendering: their trunk/canopy cells fall through to underlying
    /// grass. Mirrors the vein cooldown map in spirit.
    pub chopped: std::collections::HashMap<(i32, i32), u64>,
    /// Chests already opened. Surface-only · keyed by the anchor cell of
    /// the chest tile inside its ocean island. Persisted in SaveData so a
    /// reload doesn't re-arm the loot drop.
    pub opened_chests: std::collections::HashSet<(i32, i32)>,
}

pub struct WorldView<'a> {
    pub world: &'a World,
    pub player: (i32, i32),
    pub player_facing: (i32, i32),
    pub tick: u64,
    pub player_on_boat: bool,
    pub player_swimming: bool,
    /// Wandering faceless figures in the Mines (Borin's "ones with no faces").
    /// Empty in every other dim. Painted as dim `o` glyphs.
    pub faceless: &'a [(i32, i32)],
    /// Current in-game day index. Used to seed deterministic bug spawns so
    /// a cell hosts the same bug all day and a fresh roll the next.
    pub day_id: u64,
    /// True during the Night / Midnight time-of-day phases. Drives whether
    /// nocturnal bugs render.
    pub is_night: bool,
    /// Cells where a bug has already been picked today (filtered to the
    /// current dim). Suppresses the bug glyph so a caught bug doesn't pop
    /// right back.
    pub bugs_picked: &'a [(i32, i32)],
    /// Cells where a soil patch has already been dug today (filtered to the
    /// current dim). Suppresses the soil overlay until tomorrow.
    pub soil_dug: &'a [(i32, i32)],
}

impl<'a> Widget for WorldView<'a> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        use rayon::prelude::*;
        if area.width == 0 || area.height == 0 {
            return;
        }
        // Kitty surface mode: the world is drawn as a bitmap by the
        // terminal, not as glyphs. Stamp the sentinel background so the
        // post-frame scan can find this region once every panel that
        // overlaps it has had its turn, and skip the per-cell work
        // entirely.
        if crate::kitty::enabled() {
            crate::kitty::set_world_rect(area.x, area.y, area.width, area.height);
            for y in area.top()..area.bottom() {
                for x in area.left()..area.right() {
                    buf[(x, y)]
                        .set_char(' ')
                        .set_style(Style::default().bg(crate::kitty::SENTINEL));
                }
            }
            return;
        }
        let half_w = (area.width as i32) / 2;
        let half_h = (area.height as i32) / 2;
        let player_style = Style::default()
            .fg(Color::White)
            .add_modifier(Modifier::BOLD);
        let area_w = area.width as usize;
        let n = area_w * area.height as usize;

        // compute (glyph, style) for every cell in parallel; thread-local
        // caches inside render_tile keep biome/water lookups cheap per worker
        let computed: Vec<(char, Style)> = (0..n)
            .into_par_iter()
            .map(|i| {
                let _cell = crate::perf::AddScope::new(&crate::perf::WORLD_CELL_NS);
                let sx = (i % area_w) as i32;
                let sy = (i / area_w) as i32;
                if sx == half_w && sy == half_h {
                    let g = if self.player_on_boat {
                        '8'
                    } else if self.player_swimming {
                        'o'
                    } else {
                        match self.player_facing {
                            (0, -1) => '^',
                            (0, 1) => 'v',
                            (-1, 0) => '<',
                            (1, 0) => '>',
                            _ => '@',
                        }
                    };
                    // When the player is standing on a TreeCanopy cell
                    // (the leaves or · for village oaks · the back row
                    // of trunk), borrow that tile's foreground so the
                    // arrow blends with what's around it instead of
                    // sticking out as a white smear.
                    let here_tile = self.world.get_cached(self.player.0, self.player.1);
                    let under = overlay_bg(self.world, self.player.0, self.player.1, self.tick);
                    if matches!(here_tile, Tile::TreeCanopy) {
                        let (_, tile_style) =
                            self.world
                                .render_tile(self.player.0, self.player.1, self.tick);
                        let mut blended = Style::default()
                            .fg(tile_style.fg.unwrap_or(Color::White))
                            .add_modifier(Modifier::BOLD);
                        if let Some(bg) = under {
                            blended = blended.bg(bg);
                        }
                        return (g, blended);
                    }
                    let mut st = player_style;
                    if let Some(bg) = under {
                        st = st.bg(bg);
                    }
                    return (g, st);
                }
                let wx = self.player.0 - half_w + sx;
                let wy = self.player.1 - half_h + sy;
                // Place-aware visibility: the perimeter walls of the spawn
                // village block sight in both directions. Cells the player
                // can't see render as pitch black space.
                if self.world.dim == Dimension::Surface
                    && !cell_visible_from(self.player.0, self.player.1, wx, wy)
                {
                    // Not pure black: a hard void punched a rectangular
                    // hole in the middle of the view. A heavily darkened
                    // ground tint keeps the terrain's shape faintly
                    // present, so blocked sight reads as unlit rather
                    // than as a rendering gap.
                    let shroud = crate::theme::mix(
                        ground_color(self.world, wx, wy),
                        Color::Rgb(3, 4, 7),
                        0.82,
                    );
                    return (' ', Style::default().bg(apply_light(shroud)));
                }
                // NPCs are per-dim now (atlantean citizens, crypt ghouls,
                // infernal imps each live only in their own dim).
                {
                    let _s = crate::perf::AddScope::new(&crate::perf::WORLD_NPC_NS);
                    if let Some(npc) =
                        crate::npc::npc_at_dim(wx, wy, self.world.dim, self.world.seed)
                    {
                        let mut st = Style::default()
                            .fg(apply_light_soft(npc.render_color()))
                            .add_modifier(Modifier::BOLD);
                        if let Some(bg) = overlay_bg(self.world, wx, wy, self.tick) {
                            st = st.bg(bg);
                        }
                        return (npc.render_char(), st);
                    }
                }
                if self.faceless.iter().any(|&(fx, fy)| fx == wx && fy == wy) {
                    let mut st = Style::default()
                        .fg(apply_light_soft(Color::Rgb(70, 60, 60)))
                        .add_modifier(Modifier::BOLD);
                    if let Some(bg) = overlay_bg(self.world, wx, wy, self.tick) {
                        st = st.bg(bg);
                    }
                    return ('o', st);
                }
                let tile = {
                    let _s = crate::perf::AddScope::new(&crate::perf::WORLD_TILE_GET_NS);
                    self.world.get_cached(wx, wy)
                };
                // Bug overlay: deterministic per-day spawn on host-eligible
                // tiles. The bug sits on top of the natural tile glyph so
                // the player sees a `,` / `*` / `v` etc dotted across the
                // biome. Suppressed within a 1-cell halo around any tree
                // cell so bugs don't visually crawl through the canopy
                // edge or stick to a trunk's shoulder.
                let tree_adjacent = (-1..=1).any(|dx: i32| {
                    (-1..=1).any(|dy: i32| {
                        if dx == 0 && dy == 0 {
                            return false;
                        }
                        matches!(
                            self.world.get_cached(wx + dx, wy + dy),
                            Tile::TreeTrunk | Tile::TreeCanopy
                        )
                    })
                });
                if !tree_adjacent
                    && crate::bugs::tile_hosts_bugs(tile)
                    && !self
                        .bugs_picked
                        .iter()
                        .any(|&(px, py)| px == wx && py == wy)
                {
                    let _s = crate::perf::AddScope::new(&crate::perf::WORLD_BUG_NS);
                    let biome = self.world.biome(wx, wy);
                    if let Some(bug) = crate::bugs::bug_at(
                        wx,
                        wy,
                        self.world.dim,
                        biome,
                        self.is_night,
                        self.day_id,
                        self.world.seed,
                    ) {
                        let mut st = Style::default()
                            .fg(apply_light_soft(bug.render_color()))
                            .add_modifier(Modifier::BOLD);
                        if let Some(bg) = overlay_bg(self.world, wx, wy, self.tick) {
                            st = st.bg(bg);
                        }
                        return (bug.render_char(), st);
                    }
                }
                if crate::bugs::tile_hosts_soil(tile)
                    && !self.soil_dug.iter().any(|&(px, py)| px == wx && py == wy)
                {
                    let _s = crate::perf::AddScope::new(&crate::perf::WORLD_SOIL_NS);
                    let biome = self.world.biome(wx, wy);
                    if crate::bugs::soil_at(wx, wy, self.world.dim, biome, self.world.seed) {
                        let mut st = Style::default()
                            .fg(apply_light_soft(Color::Rgb(120, 80, 50)))
                            .add_modifier(Modifier::BOLD);
                        if let Some(bg) = overlay_bg(self.world, wx, wy, self.tick) {
                            st = st.bg(bg);
                        }
                        return (':', st);
                    }
                }
                let _s = crate::perf::AddScope::new(&crate::perf::WORLD_RENDER_TILE_NS);
                render_tile_cached(self.world, wx, wy, self.tick)
            })
            .collect();

        // Sequential write into the ratatui buffer, with a vignette
        // applied on the way out. Falloff is only over the outermost few
        // rows and columns, which is enough to settle the eye on the
        // player without the edges reading as damage. It lives here
        // rather than in the glyph cache because it depends on screen
        // position, not world position.
        let vw = (area.width as f32 * 0.22).clamp(3.0, 14.0);
        let vh = (area.height as f32 * 0.22).clamp(2.0, 9.0);
        for (i, (g, s)) in computed.into_iter().enumerate() {
            let sx = (i % area_w) as u16;
            let sy = (i / area_w) as u16;
            let dx = (sx as f32).min((area.width - 1 - sx.min(area.width - 1)) as f32);
            let dy = (sy as f32).min((area.height - 1 - sy.min(area.height - 1)) as f32);
            let fx = (dx / vw).clamp(0.0, 1.0);
            let fy = (dy / vh).clamp(0.0, 1.0);
            // smoothstep so there's no visible ring where the falloff ends
            let e = (fx * fy).clamp(0.0, 1.0);
            let k = e * e * (3.0 - 2.0 * e);
            let f = 0.70 + 0.30 * k;
            let cx = area.x + sx;
            let cy = area.y + sy;
            let st = if f >= 0.999 { s } else { dimmed(s, f) };
            buf[(cx, cy)].set_char(g).set_style(st);
        }
    }
}

// Global direct-mapped cache for World::get results. Shared across all
// rayon workers and the pregen thread so a warmed cell is hot for every
// reader. 2^22 slots × 8 bytes = 32 MB · heavy but explicitly authorised.
//
// Slot encoding (u64): [key_low: 32][gen: 24][tile_id+1: 8]. tile_id is
// the Tile enum's #[repr(u8)] discriminant; we store id+1 so the all-zero
// slot reads as "empty" regardless of gen.
const GET_CACHE_BITS: u32 = 22;
const GET_CACHE_SIZE: usize = 1 << GET_CACHE_BITS;
const GET_CACHE_MASK: usize = GET_CACHE_SIZE - 1;

static GET_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
static GET_CACHE: std::sync::OnceLock<Vec<std::sync::atomic::AtomicU64>> =
    std::sync::OnceLock::new();

fn get_cache() -> &'static [std::sync::atomic::AtomicU64] {
    GET_CACHE.get_or_init(|| {
        (0..GET_CACHE_SIZE)
            .map(|_| std::sync::atomic::AtomicU64::new(0))
            .collect()
    })
}

fn get_full_key(x: i32, y: i32, dim: Dimension) -> u64 {
    pack_xy(x, y) ^ ((dim as u64) << 60)
}

fn get_cache_index(packed: u64) -> usize {
    let mut h = packed;
    h ^= h >> 33;
    h = h.wrapping_mul(0xff51_afd7_ed55_8ccd);
    h ^= h >> 33;
    (h as usize) & GET_CACHE_MASK
}

/// Bump the global generation. Every cached entry stamped with a prior
/// gen is implicitly invalidated. Called after mutable world state
/// changes that affect tile dispatch (chopped trees, dim-portal flips).
pub fn bump_world_get_gen() {
    GET_GEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

// ---- global light -----------------------------------------------------
//
// One coloured light multiplies every terrain colour in the world. Dawn
// is rose, noon is neutral, dusk is amber, night is a dim blue. Without
// it midnight and midday rendered identically, which is the main reason
// the overworld read as flat.
//
// The light is a multiply, which is how a coloured light actually behaves:
// a blue night light can never make a cell brighter, only drag it toward
// blue-black. Factors live in one atomic as 3x16-bit fixed point so the
// renderer can read them lock-free from every rayon worker, and the same
// word is folded into the glyph-cache key so changing the light
// invalidates exactly the cells that need it.

static LIGHT_MUL: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new((4096 << 32) | (4096 << 16) | 4096);

const LIGHT_ONE: u64 = 4096;

/// Set the world light. `tint` is the colour of the light source,
/// `amount` how saturated it is (0 = white light, 1 = fully tinted) and
/// `gain` an overall brightness multiplier (1.0 = noon).
pub fn set_light(tint: (u8, u8, u8), amount: f32, gain: f32) {
    let a = amount.clamp(0.0, 1.0);
    let g = gain.clamp(0.05, 2.0);
    let chan = |c: u8| -> u64 {
        // White blended toward the tint by `amount`, scaled by gain.
        let t = 255.0 + (c as f32 - 255.0) * a;
        let f = (t / 255.0) * g;
        let raw = ((f * LIGHT_ONE as f32) as u64).min(0xFFFF);
        // Quantise hard. The sun moves every tick, and an unquantised
        // light would mint a fresh glyph-cache generation on every frame,
        // which costs more than the whole renderer. 64 steps per channel
        // is finer than the eye can follow at these brightnesses.
        (raw / 64) * 64
    };
    let packed = (chan(tint.0) << 32) | (chan(tint.1) << 16) | chan(tint.2);
    LIGHT_MUL.store(packed, std::sync::atomic::Ordering::Relaxed);
}

/// Short tag identifying the current light, folded into the glyph-cache
/// key. Changing the light therefore shadows the stale entries instead of
/// invalidating the (much more expensive) tile-lookup cache alongside it.
#[inline]
pub fn light_tag() -> u64 {
    let p = LIGHT_MUL.load(std::sync::atomic::Ordering::Relaxed);
    (p ^ (p >> 24)) & 0x3FF
}

/// Fixed light for dimensions that have no sky. `None` means "use the
/// surface sun". These double as the dim's signature: the Inferno is lit
/// by its own lava, the Mines by a lamp, Atlantis by filtered water.
pub fn dim_light(dim: Dimension) -> Option<((u8, u8, u8), f32, f32)> {
    let l = match dim {
        Dimension::Surface => return None,
        Dimension::Mines => ((255, 186, 116), 0.40, 0.64),
        Dimension::Inferno => ((255, 116, 72), 0.52, 0.78),
        Dimension::Atlantis => ((124, 198, 255), 0.44, 0.70),
        Dimension::Sewer => ((176, 204, 150), 0.34, 0.56),
        Dimension::HotSpring => ((214, 236, 240), 0.26, 0.76),
        Dimension::Pyramid => ((255, 206, 128), 0.40, 0.66),
        Dimension::SwampCave => ((140, 190, 150), 0.38, 0.54),
        Dimension::BogCathedral => ((158, 150, 220), 0.42, 0.52),
        Dimension::MirrorLake => ((198, 220, 255), 0.30, 0.82),
        Dimension::Iceshelf => ((214, 236, 255), 0.26, 0.98),
        Dimension::Wreckage => ((130, 170, 200), 0.42, 0.56),
        Dimension::Crater => ((190, 160, 240), 0.38, 0.62),
        Dimension::Colosseum => ((255, 232, 190), 0.20, 0.90),
        Dimension::AllBlue => ((90, 150, 255), 0.50, 0.72),
        Dimension::Lakebed => ((120, 180, 210), 0.46, 0.50),
        Dimension::MountainCave => ((190, 214, 240), 0.34, 0.64),
    };
    Some(l)
}

#[inline]
fn light_factors() -> (u64, u64, u64) {
    let p = LIGHT_MUL.load(std::sync::atomic::Ordering::Relaxed);
    ((p >> 32) & 0xFFFF, (p >> 16) & 0xFFFF, p & 0xFFFF)
}

/// The world light as plain multipliers, for renderers that tint whole
/// sprites rather than individual terminal cells.
pub fn light_mul_f32() -> (f32, f32, f32) {
    let (r, g, b) = light_factors();
    let f = LIGHT_ONE as f32;
    (r as f32 / f, g as f32 / f, b as f32 / f)
}

/// Apply the world light to one colour. Non-RGB colours pass through.
pub fn apply_light(c: Color) -> Color {
    let (fr, fg, fb) = light_factors();
    if fr == LIGHT_ONE && fg == LIGHT_ONE && fb == LIGHT_ONE {
        return c;
    }
    match c {
        Color::Rgb(r, g, b) => Color::Rgb(
            ((r as u64 * fr) / LIGHT_ONE).min(255) as u8,
            ((g as u64 * fg) / LIGHT_ONE).min(255) as u8,
            ((b as u64 * fb) / LIGHT_ONE).min(255) as u8,
        ),
        other => other,
    }
}

/// Light applied at reduced strength. Backgrounds take the full multiply
/// because that is what sells the time of day; foregrounds only take part
/// of it, because a physically-correct night turns every glyph into an
/// unreadable smudge. Keeping the glyphs legible against a properly dark
/// ground is worth the small cheat.
pub fn apply_light_soft(c: Color) -> Color {
    crate::theme::mix(apply_light(c), c, 0.42)
}

/// Scale both channels of a style's colours by `f`. Used for the
/// viewport vignette, which is screen-relative and so cannot be baked
/// into the world-position-keyed glyph cache.
fn dimmed(s: Style, f: f32) -> Style {
    let scale = |c: Color| match c {
        Color::Rgb(r, g, b) => Color::Rgb(
            (r as f32 * f) as u8,
            (g as f32 * f) as u8,
            (b as f32 * f) as u8,
        ),
        other => other,
    };
    let mut out = s;
    if let Some(fg) = s.fg {
        out = out.fg(scale(fg));
    }
    if let Some(bg) = s.bg {
        out = out.bg(scale(bg));
    }
    out
}

fn lit_style(s: Style) -> Style {
    let mut out = s;
    if let Some(fg) = s.fg {
        out = out.fg(apply_light_soft(fg));
    }
    if let Some(bg) = s.bg {
        out = out.bg(apply_light(bg));
    }
    out
}

// ---- ground tint ------------------------------------------------------
//
// Most terrain glyph functions only set a foreground, which used to leave
// land sitting on the raw terminal background: a black void with coloured
// specks, next to water that *did* carry a depth-shaded blue. The world
// read as "glyphs floating in space" rather than ground.
//
// `ground_backed` paints the missing background in one place, after the
// per-tile render and before the glyph cache stores the result, so the
// cost is one blend per cache miss. Tiles that set their own background
// (water, wells, doors) keep it; the pitch-black "you can't see inside
// this wall mass" sentinel stays pitch black.

/// Base ground tint per dimension / biome. Deliberately low-luma so bright
/// glyphs keep their contrast · this is soil, not paint.
pub fn ground_base(dim: Dimension, biome: Biome) -> (u8, u8, u8) {
    match dim {
        Dimension::Surface => match biome {
            Biome::Meadow => (31, 48, 33),
            Biome::Forest => (22, 40, 28),
            Biome::Rocky => (45, 45, 42),
            Biome::Scrub => (48, 45, 31),
            Biome::Desert => (62, 48, 28),
            Biome::Tundra => (45, 53, 60),
            Biome::Swamp => (28, 39, 29),
        },
        Dimension::Mines => (36, 26, 20),
        Dimension::Atlantis => (12, 33, 54),
        Dimension::Inferno => (48, 19, 14),
        Dimension::Sewer => (29, 33, 26),
        Dimension::HotSpring => (29, 39, 42),
        Dimension::Pyramid => (54, 43, 23),
        Dimension::SwampCave => (23, 33, 26),
        Dimension::BogCathedral => (26, 25, 39),
        Dimension::MirrorLake => (26, 36, 48),
        Dimension::Iceshelf => (42, 51, 64),
        Dimension::Wreckage => (23, 28, 36),
        Dimension::Crater => (36, 29, 42),
        Dimension::Colosseum => (45, 42, 36),
        Dimension::AllBlue => (11, 23, 48),
        Dimension::Lakebed => (20, 33, 39),
        Dimension::MountainCave => (37, 43, 51),
    }
}

/// Smooth value noise in 0..1, bilinear over a `cell`-sized lattice.
/// Cheap enough to call per rendered cell on a cache miss.
fn vnoise(x: i32, y: i32, cell: i32, salt: u32) -> f32 {
    let c = cell.max(1);
    let gx = x.div_euclid(c);
    let gy = y.div_euclid(c);
    let fx = (x - gx * c) as f32 / c as f32;
    let fy = (y - gy * c) as f32 / c as f32;
    let h = |a: i32, b: i32| hash2(a, b, salt) as f32 / u32::MAX as f32;
    // smoothstep the interpolants so the lattice doesn't show as diamonds
    let sx = fx * fx * (3.0 - 2.0 * fx);
    let sy = fy * fy * (3.0 - 2.0 * fy);
    let n0 = h(gx, gy) + (h(gx + 1, gy) - h(gx, gy)) * sx;
    let n1 = h(gx, gy + 1) + (h(gx + 1, gy + 1) - h(gx, gy + 1)) * sx;
    n0 + (n1 - n0) * sy
}

/// Ground tint for one cell: the biome base, modulated by soft
/// large-scale patches so a field reads as uneven ground rather than flat
/// paint, plus a little per-cell grain to break up the lattice.
pub fn ground_color(world: &World, x: i32, y: i32) -> Color {
    let biome = if world.dim == Dimension::Surface {
        cached_biome_at(x, y, world.seed)
    } else {
        Biome::Meadow
    };
    let (r, g, b) = ground_base(world.dim, biome);
    // Two octaves: broad swells of lighter/darker soil, then a finer
    // mottle on top. Range lands around 0.82..1.22 of the base.
    let broad = vnoise(x, y, 11, world.seed ^ 0x51ED_2A17);
    let fine = vnoise(x, y, 4, world.seed ^ 0x9E37_79B9);
    let f = 0.82 + broad * 0.30 + fine * 0.10;
    let grain = (hash2(x, y, 0x9E37_79B9) % 5) as i32 - 2;
    let ch = |v: u8| ((v as f32 * f) as i32 + grain).clamp(0, 255) as u8;
    Color::Rgb(ch(r), ch(g), ch(b))
}

/// Attach `ground_color` to any render output that didn't pick its own
/// background. The `(' ', no-fg)` pair is the buried-wall sentinel and is
/// left alone so solid rock stays solid.
fn ground_backed(world: &World, x: i32, y: i32, out: (char, Style)) -> (char, Style) {
    let (glyph, style) = out;
    if style.bg.is_some() || (glyph == ' ' && style.fg.is_none()) {
        return (glyph, style);
    }
    (glyph, style.bg(ground_color(world, x, y)))
}

/// Background an overlay glyph (NPC, bug, soil, the player) should sit on
/// so it doesn't punch a black hole through the ground. Mirrors whatever
/// the tile underneath would have painted.
pub fn overlay_bg(world: &World, x: i32, y: i32, tick: u64) -> Option<Color> {
    let (glyph, style) = render_tile_cached(world, x, y, tick);
    if glyph == ' ' && style.fg.is_none() {
        return None;
    }
    style.bg
}

/// How many animation ticks share a single cached glyph. Higher = more
/// cache hits on water/grass at the cost of choppier animation. 8 ≈
/// 2.5 effective fps at 20fps tick · water is calm enough that this
/// reads as natural slow shimmer, and it cuts the per-frame water-anim
/// compute by ~88% vs the un-bucketed path.
const ANIM_TICK_BUCKET: u64 = 8;

/// Cached path for the per-cell glyph + style. Static tiles (walls,
/// paths, doors, trees, rocks, ...) use a (x, y, dim, gen) key so they
/// compute exactly once per cell-lifetime. Animated tiles (water,
/// grass, shore-sand, ...) fold the tick into the key via
/// `ANIM_TICK_BUCKET`, so consecutive frames within a bucket share a
/// cache entry and only the "edge" frame between buckets recomputes.
fn render_tile_cached(world: &World, x: i32, y: i32, tick: u64) -> (char, Style) {
    let tile = world.get_cached(x, y);
    let bucket = if tile.is_animated_render() {
        (tick / ANIM_TICK_BUCKET) & 0x3FF // 10-bit tick segment in the key
    } else {
        0
    };
    let key_full = get_full_key(x, y, world.dim) ^ (bucket << 40) ^ (light_tag() << 50);
    // GLYPH_CACHE is sized at CACHE_SIZE (1<<17). get_cache_index masks to
    // GET_CACHE_SIZE (1<<22) · use cache_index instead, which masks to
    // CACHE_SIZE. Both functions mix the key the same way.
    let idx = cache_index(key_full);
    let gen_now = (GET_GEN.load(std::sync::atomic::Ordering::Relaxed) & 0xFFFF_FFFF) as u32;
    let cached: Option<(char, Style)> = GLYPH_CACHE.with(|c| {
        let c = c.borrow();
        let slot = &c[idx];
        if slot.key == key_full && slot.gen == gen_now {
            Some((slot.glyph, slot.style))
        } else {
            None
        }
    });
    if let Some(g) = cached {
        return g;
    }
    let (glyph, raw) = ground_backed(world, x, y, world.render_tile(x, y, tick));
    let style = lit_style(raw);
    GLYPH_CACHE.with(|c| {
        c.borrow_mut()[idx] = GlyphSlot {
            key: key_full,
            gen: gen_now,
            glyph,
            style,
        };
    });
    (glyph, style)
}

impl World {
    pub fn new(seed: u32) -> Self {
        Self {
            seed,
            dim: Dimension::Surface,
            chopped: std::collections::HashMap::new(),
            opened_chests: std::collections::HashSet::new(),
        }
    }

    /// Mark the chest at (x, y) as opened so future lookups render Sand.
    pub fn open_chest(&mut self, x: i32, y: i32) {
        self.opened_chests.insert((x, y));
        bump_world_get_gen();
    }

    /// True when the tree anchored at (ax, ay) is currently chopped down
    /// (waiting for its respawn timer). Used by the renderer + by chop
    /// validation so a chopped tree can't be re-chopped before respawn.
    pub fn is_tree_chopped(&self, ax: i32, ay: i32) -> bool {
        match self.chopped.get(&(ax, ay)) {
            Some(&until) => crate::mining::now_secs() < until,
            None => false,
        }
    }

    /// Mark the tree at anchor (ax, ay) as chopped. Respawns in
    /// `secs` seconds of real wall-clock.
    pub fn chop_tree(&mut self, ax: i32, ay: i32, secs: u64) {
        let when = crate::mining::now_secs() + secs;
        self.chopped.insert((ax, ay), when);
        bump_world_get_gen();
    }

    /// Cached fast-path for `get`. Hits the global atomic cache; misses
    /// fall back to the full layered dispatch and write the result back.
    /// Fully thread-safe; concurrent writes to the same slot are benign
    /// because the result is always recomputed on a miss.
    pub fn get_cached(&self, x: i32, y: i32) -> Tile {
        use std::sync::atomic::Ordering;
        let key_full = get_full_key(x, y, self.dim);
        let idx = get_cache_index(key_full);
        let cache = get_cache();
        let slot = cache[idx].load(Ordering::Relaxed);
        let gen_now = GET_GEN.load(Ordering::Relaxed) & 0xFF_FFFF;
        let stored_key = (slot >> 32) as u32;
        let stored_gen = (slot >> 8) & 0xFF_FFFF;
        let stored_id_plus_one = slot & 0xFF;
        let key_low = (key_full & 0xFFFF_FFFF) as u32;
        if slot != 0 && stored_key == key_low && stored_gen == gen_now {
            // Safety: we only ever store ids that came from `tile as u8`,
            // and Tile is `#[repr(u8)]` with contiguous unit variants.
            let id = (stored_id_plus_one - 1) as u8;
            return unsafe { std::mem::transmute::<u8, Tile>(id) };
        }
        let tile = self.get(x, y);
        let id_plus_one = (tile as u8) as u64 + 1;
        let new_slot = ((key_low as u64) << 32) | (gen_now << 8) | id_plus_one;
        cache[idx].store(new_slot, Ordering::Relaxed);
        tile
    }

    /// Pregenerate (warm) a (-r..r) × (-r..r) square of cells around the
    /// origin in parallel. Each rayon worker walks its assigned chunk and
    /// fills the shared cache. Blocks until done.
    pub fn pregen_square(&self, r: i32) {
        use rayon::prelude::*;
        (-r..r).into_par_iter().for_each(|x| {
            for y in -r..r {
                let _ = self.get_cached(x, y);
                // Also warm ocean depth + biome + water info for water cells
                // so the inner render hot paths hit those caches too.
                let _ = cached_biome_at(x, y, self.seed);
                let _ = cached_water_info(x, y, self.seed);
            }
        });
    }

    /// Drop entries whose respawn time has elapsed. Called occasionally so
    /// the map doesn't grow unbounded over a long session.
    pub fn prune_chopped(&mut self) {
        let now = crate::mining::now_secs();
        self.chopped.retain(|_, until| *until > now);
    }

    pub fn get(&self, x: i32, y: i32) -> Tile {
        let base = match self.dim {
            Dimension::Surface => self.surface_get(x, y),
            Dimension::Mines => self.mines_get(x, y),
            Dimension::Atlantis => self.atlantis_get(x, y),
            Dimension::Inferno => self.inferno_get(x, y),
            Dimension::Sewer => sewer_get(x, y),
            Dimension::HotSpring => hot_spring_get(x, y, self.seed),
            Dimension::Pyramid => pyramid_get(x, y),
            Dimension::SwampCave => swamp_cave_get(x, y, self.seed),
            Dimension::BogCathedral => bog_cathedral_get(x, y),
            Dimension::MirrorLake => mirror_lake_get(x, y),
            Dimension::Iceshelf => iceshelf_get(x, y, self.seed),
            Dimension::Wreckage => wreckage_get(x, y),
            Dimension::Crater => crater_get(x, y),
            Dimension::Colosseum => colosseum_get(x, y),
            Dimension::AllBlue => all_blue_get(x, y, self.seed),
            Dimension::Lakebed => lakebed_get(x, y, self.seed),
            Dimension::MountainCave => mountain_cave_get(x, y, self.seed),
        };
        // Overlay a sparse curio when the underlying tile is open floor.
        // Curios block movement; the player stands adjacent and presses
        // `x` while facing one to read its lore.
        //
        // Never on paving or on decking. A curio is a thing left lying
        // in a field, and one dropped into a street or onto a jetty is
        // a bollard: those runs are often a single cell wide, and one
        // blocked cell there can shut a door or a pier for good.
        if base.walkable()
            && !matches!(base, Tile::Path | Tile::Dock)
            && curio_at(x, y, self.dim, self.seed).is_some()
        {
            return Tile::Curio;
        }
        base
    }

    fn surface_get(&self, x: i32, y: i32) -> Tile {
        // Bespoke portals first: sewer manhole inside the home-village plaza,
        // wreckage portal floating south of the pier in deep ocean. These
        // sit at fixed coords (independent of seed) so the player can find
        // them after enough exploration.
        if (x, y) == SEWER_PORTAL_XY || (x, y) == WRECKAGE_PORTAL_XY {
            return Tile::DimPortal;
        }
        // Blacksmith stations next to every Blacksmith NPC. Static
        // home-village smith sits at (-12, 1); proc-village smiths at
        // (ax+3, ay). Smelter is north of the smith, Forge south.
        if let Some(t) = blacksmith_station_at(x, y, self.seed) {
            return t;
        }
        if let Some(t) = cooking_pot_at(x, y) {
            return t;
        }
        if let Some(t) = bait_bench_at(x, y) {
            return t;
        }
        if let Some(t) = village_tile(x, y) {
            return t;
        }
        if dim_portal_for(x, y, self.seed).is_some() {
            return Tile::DimPortal;
        }
        if portal_frame_at(x, y, self.seed).is_some() {
            return Tile::PortalFrame;
        }
        if pier_cell(x, y) {
            return Tile::Dock;
        }
        // procedural village structures sit on top of water for floating towns
        if let Some(t) = procedural_village_tile(x, y, self.seed) {
            return t;
        }
        // Mountains anchor at river sources west of origin. Their footprint
        // blocks movement except for the MountainEntrance cell at the base.
        if let Some(t) = mountain_at(x, y, self.seed) {
            return t;
        }
        if bridge_at(x, y, self.seed) {
            return Tile::Dock;
        }
        if y >= 6 {
            if let Some(t) = ocean_island_tile_at(x, y, self.seed) {
                if matches!(t, Tile::Chest) && self.opened_chests.contains(&(x, y)) {
                    return Tile::Sand;
                }
                return t;
            }
            return Tile::Water;
        }
        if y == 5 {
            return Tile::Sand;
        }
        let winfo = cached_water_info(x, y, self.seed);
        if winfo.island_grass {
            return Tile::Grass;
        }
        if winfo.island_sand {
            return Tile::Sand;
        }
        // mine entrances anchor on rocky/rugged surface tiles; check before
        // trees/rocks so the structure wins the cell.
        if let Some(t) = mine_entrance_tile_at(x, y, self.seed) {
            return t;
        }
        // trees first: shoreline trees can plant their roots in the very
        // edge of a lake, and their canopies project over the water
        if !in_village_zone(x, y) {
            let biome = cached_biome_at(x, y, self.seed);
            let p = biome_params(biome);
            if let Some(part) = tree_at(x, y, self.seed, p.tree) {
                // Chopped-tree gate: skip rendering this trunk/canopy if
                // the anchor's respawn timer hasn't elapsed. Fall through
                // to whatever else this cell would have been (grass/etc).
                let still_there = find_tree_anchor(x, y, self.seed)
                    .map(|(ax, ay, _, _)| !self.is_tree_chopped(ax, ay))
                    .unwrap_or(true);
                if still_there {
                    return part;
                }
            }
            if winfo.in_water {
                return Tile::Water;
            }
            if p.cactus > 0.0 {
                let rc = hash2(x, y, self.seed.wrapping_add(0xCAC7_CAC7)) as f32 / u32::MAX as f32;
                if rc < p.cactus {
                    return Tile::Cactus;
                }
            }
            if big_rock_at(x, y, self.seed, p.big_rock) {
                return Tile::BigRock;
            }
            if medium_rock_at(x, y, self.seed, p.medium_rock) {
                return Tile::MediumRock;
            }
            let r = hash2(x, y, self.seed.wrapping_add(0x1234_5678)) as f32 / u32::MAX as f32;
            if r < p.rock {
                return Tile::Rock;
            }
            if r < p.rock + p.pebble {
                return Tile::Pebble;
            }
            if r < p.rock + p.pebble + p.flower {
                return Tile::Flower;
            }
        }
        if winfo.in_water {
            return Tile::Water;
        }
        if well_at(x, y, self.seed) {
            return Tile::Well;
        }
        Tile::Grass
    }

    /// Subterranean cave layer. Carved out by domain-warped noise: open cave
    /// floor where the noise is above a threshold, solid rock otherwise.
    /// Mine exits sit at the same (x, y) as the corresponding surface entrance.
    fn mines_get(&self, x: i32, y: i32) -> Tile {
        // The Crypt occupies a small area around (0, 0) in the mines.
        if let Some(t) = mines_crypt_at(x, y) {
            return t;
        }
        // The exit is wherever the surface had an entrance, so the player
        // can always climb back the way they came.
        if is_mine_entrance_anchor(x, y, self.seed) || is_lakebed_entrance_anchor(x, y, self.seed) {
            return Tile::MineExit;
        }
        // Carve a safe 3x3 pocket of CaveFloor around every exit so the
        // player isn't immediately walled in when they drop down.
        for dx in -1..=1i32 {
            for dy in -1..=1i32 {
                if dx == 0 && dy == 0 {
                    continue;
                }
                let ax = x + dx;
                let ay = y + dy;
                if is_mine_entrance_anchor(ax, ay, self.seed)
                    || is_lakebed_entrance_anchor(ax, ay, self.seed)
                {
                    return Tile::CaveFloor;
                }
            }
        }
        // Lakebed cave zone: mostly mineral water with the very occasional
        // stone island. No ores in the water · they only live on wall margins.
        if lakebed_region(x, y, self.seed) {
            let r = hash2(x, y, self.seed.wrapping_add(0x1A4E_BED0)) % 1000;
            if r < 20 {
                return Tile::Stalagmite;
            }
            if r < 35 {
                return Tile::Rock;
            }
            return Tile::MineralWater;
        }
        let open = cave_open_at(x, y, self.seed);
        let r = hash2(x, y, self.seed.wrapping_add(0xCAFE_C0DE)) % 1000;
        if !open {
            // Ores ONLY on wall cells that touch an open neighbor · i.e.
            // the very borders of wall masses. Walls deep inside a mass
            // never produce ore (and render invisible elsewhere).
            if r < 80 && is_mines_wall_margin(x, y, self.seed) {
                return Tile::OreRock;
            }
            if r < 55 {
                return Tile::Stalactite;
            }
            return Tile::CaveWall;
        }
        // Small underground pools · check FIRST so we don't sprinkle
        // stalagmites and rocks in the water.
        if mineral_pool_at(x, y, self.seed) {
            return Tile::MineralWater;
        }
        // open floor: scattered decoration (now only on dry cave floor)
        if r < 10 {
            return Tile::Stalagmite;
        }
        if r < 25 {
            return Tile::Rock;
        }
        if r < 40 {
            return Tile::Pebble;
        }
        Tile::CaveFloor
    }

    /// Atlantis: the wet plane. Open deep water everywhere, with patches of
    /// seabed, coral structures, and kelp forests. The player can fish from
    /// any cell · there is no surface here.
    fn atlantis_get(&self, x: i32, y: i32) -> Tile {
        // The Five Elders' castle anchored at (0, 0)
        if let Some(t) = atlantis_castle_at(x, y) {
            return t;
        }
        let r = hash2(x, y, self.seed.wrapping_add(0x0A71_A715)) % 1000;
        // Coral "trees" · same 4-cell structure as surface trees, but coral.
        if let Some(part) = coral_at(x, y, self.seed) {
            return part;
        }
        // sand bars / seabed patches
        if seabed_patch_at(x, y, self.seed) {
            if r < 30 {
                return Tile::Anemone;
            }
            return Tile::Seabed;
        }
        if r < 25 {
            return Tile::Kelp;
        }
        Tile::DeepWater
    }

    /// The Inferno: reskinned mines with lava pockets instead of mineral
    /// pools, and a much higher density of fishable lava. Reached after
    /// 100 lifetime well casts.
    fn inferno_get(&self, x: i32, y: i32) -> Tile {
        // The Fallen Fish's castle at (0, 0)
        if let Some(t) = inferno_castle_at(x, y) {
            return t;
        }
        // The exit mirrors the mines: same anchor positions act as exits.
        if is_mine_entrance_anchor(x, y, self.seed) {
            return Tile::MineExit;
        }
        let inferno_seed = self.seed.wrapping_add(0x1AFE_5A00);
        let open = cave_open_at(x, y, inferno_seed);
        let r = hash2(x, y, self.seed.wrapping_add(0xF1AE_F1AE)) % 1000;
        if !open {
            // Inferno ores also only on wall margins, never deep inside.
            if r < 60 && is_inferno_wall_margin(x, y, inferno_seed) {
                return Tile::OreRock;
            }
            if r < 50 {
                return Tile::Stalactite;
            }
            return Tile::InfernoWall;
        }
        if r < 25 {
            return Tile::Stalagmite;
        }
        if r < 45 {
            return Tile::Rock;
        }
        // Lava is much more common here than mineral water in the mines.
        if lava_pool_at(x, y, self.seed) {
            return Tile::Lava;
        }
        Tile::InfernoFloor
    }

    #[allow(dead_code)]
    pub fn biome(&self, x: i32, y: i32) -> Biome {
        biome_at(x, y, self.seed)
    }

    pub fn render_tile(&self, x: i32, y: i32, tick: u64) -> (char, Style) {
        // In dims with cave-shaped walls, any cell fully buried inside a
        // wall mass renders as pure black · the player can't see through
        // stone. This catches CaveWall, Stalactite, and anything else the
        // wall-zone procedural noise may have placed there.
        match self.dim {
            Dimension::Mines => {
                if is_buried_wall(self, x, y, self.seed) {
                    return (' ', Style::default());
                }
            }
            Dimension::Inferno => {
                if is_buried_wall(self, x, y, self.seed.wrapping_add(0x1AFE_5A00)) {
                    return (' ', Style::default());
                }
            }
            Dimension::HotSpring => {
                if is_buried_wall(self, x, y, self.seed.wrapping_add(0x4075_5E5E)) {
                    return (' ', Style::default());
                }
            }
            Dimension::SwampCave => {
                if is_buried_wall(self, x, y, self.seed.wrapping_add(0x5AA9_0CA1)) {
                    return (' ', Style::default());
                }
            }
            _ => {}
        }
        match self.get(x, y) {
            Tile::Wall => {
                // Player can't see inside walls · buried wall cells go
                // pitch-black regardless of dim. Only the outer surface
                // of any wall mass is rendered.
                if wall_buried(self, x, y) {
                    return (' ', Style::default());
                }
                match self.dim {
                    Dimension::Pyramid => sandstone_wall_glyph(x, y),
                    Dimension::Wreckage => wood_hull_glyph(x, y),
                    Dimension::Colosseum => roman_wall_glyph(x, y),
                    Dimension::BogCathedral => gothic_wall_glyph(x, y),
                    Dimension::Sewer => sewer_brick_glyph(x, y),
                    _ => perimeter_glyph(x, y).unwrap_or_else(|| {
                        // Per-house variant if this wall belongs to one.
                        if let Some(door) = house_seed_at(x, y, self.seed) {
                            wall_glyph_for_house(x, y, door)
                        } else {
                            wall_glyph(x, y)
                        }
                    }),
                }
            }
            Tile::Roof => {
                if self.dim == Dimension::Surface {
                    if let Some(door) = house_seed_at(x, y, self.seed) {
                        if house_chimney_at(x, y, door) {
                            return chimney_glyph(x, y, door);
                        }
                        return roof_glyph_for_house(x, y, door);
                    }
                }
                roof_glyph(x, y)
            }
            Tile::DoorRod => (
                'D',
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::Yellow)
                    .add_modifier(Modifier::BOLD),
            ),
            Tile::DoorSchool => (
                'D',
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::Magenta)
                    .add_modifier(Modifier::BOLD),
            ),
            Tile::DoorHouse => (
                'D',
                Style::default()
                    .fg(Color::Rgb(60, 40, 25))
                    .bg(Color::Rgb(180, 150, 110))
                    .add_modifier(Modifier::BOLD),
            ),
            Tile::Dock => ('=', Style::default().fg(Color::LightYellow)),
            // Bath water. Still, so it does not animate with the sea,
            // and pale so it reads as a lined basin rather than a pond.
            Tile::BathWater => (
                '~',
                Style::default()
                    .fg(Color::Rgb(140, 195, 215))
                    .bg(Color::Rgb(45, 70, 85)),
            ),
            Tile::Grass => {
                let _s = crate::perf::AddScope::new(&crate::perf::WORLD_GRASS_ANIM_NS);
                grass_anim(x, y, tick, cached_biome_at(x, y, self.seed))
            }
            Tile::Water => {
                // Specialty dims override the standard ocean blue with a
                // themed tint so each one reads at a glance.
                let _s = crate::perf::AddScope::new(&crate::perf::WORLD_WATER_ANIM_NS);
                let mut glyph = match self.dim {
                    Dimension::Sewer => sewer_water_glyph(x, y, tick),
                    Dimension::SwampCave => swamp_water_glyph(x, y, tick),
                    Dimension::Wreckage => wreckage_water_glyph(x, y, tick),
                    Dimension::BogCathedral => cathedral_water_glyph(x, y, tick),
                    Dimension::Pyramid => tomb_pool_glyph(x, y, tick),
                    _ => {
                        if matches!(self.get_cached(x, y - 1), Tile::Sand) {
                            shore_anim(x, 1, tick)
                        } else {
                            water_anim(x, y, tick)
                        }
                    }
                };
                // Hotspot patches stamp a 3x4 spinner over the water using
                // the same fg color, so they read as "the water itself is
                // alive here" rather than a foreign overlay.
                if let Some((_, _, dx, dy)) = hotspot_at(x, y, self.seed) {
                    glyph.0 = hotspot_glyph(dx, dy, tick);
                }
                // River cells get a flowing-glyph override that points
                // downstream and moves with the tick. The base water
                // animation stays underneath so the glyph color is the
                // matching water blue.
                if let Some(hit) = river_at(x, y, self.seed) {
                    glyph.0 = river_flow_glyph(hit.dir, hit.edge_t, x, y, tick);
                }
                // Surface ocean: bg darkens with distance from shore and
                // flips foggy past FOG_DEPTH for the endgame "Fog Sea".
                // Specialty water dims still use their themed tint.
                let bg = if matches!(self.dim, Dimension::Surface) {
                    // Depth sets the base tone; the swell lifts it toward
                    // a crest colour so the ocean has visible form.
                    let depth = ocean_depth_color(ocean_depth_at(self, x, y));
                    water_surface_bg(depth, x, y, tick, water_field(x, y, tick))
                } else {
                    water_bg_for(self.dim)
                };
                with_fishable_bg(glyph, bg)
            }
            Tile::Sand => {
                // Repurposed per dim: iceshelf = white snow, pyramid = gold
                // sand, colosseum = pale stone, others = beach sand.
                match self.dim {
                    Dimension::Iceshelf => snow_glyph(x, y),
                    Dimension::Pyramid => pyramid_sand_glyph(x, y),
                    _ => {
                        let shore = matches!(self.get(x, y + 1), Tile::Water);
                        if shore {
                            shore_anim(x, 0, tick)
                        } else {
                            let g = match hash2(x, y, 0x5A1D_5A1D) % 3 {
                                0 => ',',
                                1 => '.',
                                _ => '`',
                            };
                            (
                                g,
                                Style::default().fg(shade((198, 182, 132), x, y, 0x5A1D_5A1D, 14)),
                            )
                        }
                    }
                }
            }
            Tile::TreeTrunk | Tile::TreeCanopy => {
                let _s = crate::perf::AddScope::new(&crate::perf::WORLD_TREE_RENDER_NS);
                let base = if let Some(g) = village_oak_glyph(x, y) {
                    g
                } else {
                    tree_render(x, y, self.seed)
                };
                // If the underlying ground would have been water, tint the
                // tree glyph's bg with the matching water color so a tree
                // standing in the lake doesn't punch a dirt-coloured hole
                // through the shoreline.
                if matches!(self.dim, Dimension::Surface) && cached_water_body_at(x, y, self.seed) {
                    let bg = ocean_depth_color(ocean_depth_at(self, x, y));
                    (base.0, base.1.bg(bg))
                } else {
                    base
                }
            }
            Tile::Rock => rock_glyph(x, y),
            Tile::MediumRock => medium_rock_glyph(x, y, self.seed),
            Tile::BigRock => big_rock_glyph(x, y, self.seed),
            Tile::Pebble => pebble_glyph(x, y),
            Tile::Flower => flower_glyph(x, y),
            Tile::Cactus => cactus_glyph(x, y),
            Tile::Well => (
                'O',
                Style::default()
                    .fg(Color::Rgb(170, 170, 180))
                    .bg(Color::Rgb(10, 10, 14))
                    .add_modifier(Modifier::BOLD),
            ),
            Tile::Path => match self.dim {
                Dimension::Colosseum => roman_floor_glyph(x, y),
                Dimension::Sewer => sewer_walk_glyph(x, y),
                Dimension::BogCathedral => cathedral_floor_glyph(x, y),
                _ => {
                    let g = match hash2(x, y, 0xDADA_BABE) % 3 {
                        0 => '.',
                        1 => ',',
                        _ => '.',
                    };
                    (g, Style::default().fg(Color::Rgb(150, 135, 105)))
                }
            },
            Tile::Lamppost => (
                'i',
                Style::default()
                    .fg(Color::Rgb(220, 200, 120))
                    .add_modifier(Modifier::BOLD),
            ),
            Tile::Bench => (
                '=',
                Style::default()
                    .fg(Color::Rgb(140, 95, 55))
                    .add_modifier(Modifier::BOLD),
            ),
            Tile::Stall => (
                'n',
                Style::default()
                    .fg(Color::Rgb(205, 110, 80))
                    .add_modifier(Modifier::BOLD),
            ),
            Tile::MineEntrance => {
                // Lakebed entrances re-use the MineEntrance tile but live
                // on a lake island and drop into Dimension::Lakebed.
                // Differentiate the render so the player can tell them
                // apart: dry shaft is rusty-brown '#', lakebed is a watery
                // blue 'V' (A-frame seen from above).
                if is_lakebed_entrance_anchor(x, y, self.seed) {
                    (
                        'V',
                        Style::default()
                            .fg(Color::Rgb(110, 200, 240))
                            .add_modifier(Modifier::BOLD),
                    )
                } else {
                    (
                        '#',
                        Style::default()
                            .fg(Color::Rgb(60, 40, 25))
                            .add_modifier(Modifier::BOLD),
                    )
                }
            }
            Tile::MineFrame => mine_frame_glyph(x, y, self.seed),
            Tile::CaveFloor => match self.dim {
                Dimension::HotSpring => hot_spring_floor_glyph(x, y),
                Dimension::SwampCave => swamp_floor_glyph(x, y),
                Dimension::Crater => crater_floor_glyph(x, y),
                Dimension::Lakebed => lakebed_floor_glyph(x, y),
                _ => cave_floor_glyph(x, y),
            },
            Tile::CaveWall => {
                // Walls fully buried inside a mass render pitch black so
                // the cave reads as solid stone, not a wall of hashes.
                let buried_seed = match self.dim {
                    Dimension::HotSpring => self.seed.wrapping_add(0x4075_5E5E),
                    Dimension::SwampCave => self.seed.wrapping_add(0x5AA9_0CA1),
                    _ => self.seed,
                };
                if is_buried_wall(self, x, y, buried_seed) {
                    return (' ', Style::default());
                }
                match self.dim {
                    Dimension::HotSpring => hot_spring_wall_glyph(x, y),
                    Dimension::SwampCave => swamp_wall_glyph(x, y),
                    Dimension::Crater => crater_wall_glyph(x, y),
                    _ => cave_wall_glyph(x, y),
                }
            }
            Tile::Stalactite => {
                let h = hash2(x, y, 0x57AC_1117);
                let g = match h % 3 {
                    0 => 'V',
                    1 => 'v',
                    _ => 'y',
                };
                let shade = 140 + (h % 50) as u8;
                (
                    g,
                    Style::default().fg(Color::Rgb(shade, shade - 10, shade - 25)),
                )
            }
            Tile::Stalagmite => {
                let h = hash2(x, y, 0x57A6_A177);
                let g = match h % 3 {
                    0 => 'A',
                    1 => '^',
                    _ => 'T',
                };
                let shade = 145 + (h % 45) as u8;
                (
                    g,
                    Style::default().fg(Color::Rgb(shade - 5, shade - 15, shade - 30)),
                )
            }
            Tile::OreRock => ore_rock_glyph(x, y, self.dim, self.seed),
            Tile::MineralWater => with_fishable_bg(
                mineral_water_glyph_with(x, y, tick, mineral_palette_for(self.dim)),
                mineral_bg_for(self.dim),
            ),
            Tile::MineExit => (
                '<',
                Style::default()
                    .fg(Color::LightYellow)
                    .add_modifier(Modifier::BOLD),
            ),
            Tile::Seabed => seabed_glyph(x, y),
            Tile::CoralTrunk => coral_trunk_glyph(x, y),
            Tile::CoralCanopy => coral_canopy_glyph(x, y),
            Tile::Kelp => kelp_glyph(x, y, tick),
            Tile::DeepWater => with_fishable_bg(deep_water_glyph(x, y, tick), Color::Rgb(4, 6, 16)),
            Tile::Anemone => {
                let h = hash2(x, y, 0xA1E_A0AE);
                let g = match h % 3 {
                    0 => 'o',
                    1 => 'O',
                    _ => 'Q',
                };
                let (r, gc, b) = match h % 4 {
                    0 => (255, 150, 90),
                    1 => (255, 90, 130),
                    2 => (180, 90, 220),
                    _ => (255, 200, 110),
                };
                (
                    g,
                    Style::default()
                        .fg(Color::Rgb(r, gc, b))
                        .add_modifier(Modifier::BOLD),
                )
            }
            Tile::InfernoWall => {
                if is_buried_wall(self, x, y, self.seed.wrapping_add(0x1AFE_5A00)) {
                    (' ', Style::default())
                } else {
                    inferno_wall_glyph(x, y)
                }
            }
            Tile::InfernoFloor => inferno_floor_glyph(x, y),
            Tile::Lava => with_fishable_bg(lava_glyph(x, y, tick), Color::Rgb(18, 4, 4)),
            Tile::LandmarkWall => landmark_wall_glyph(x, y, self.dim),
            Tile::LandmarkDoor => landmark_door_glyph(self.dim),
            // Curio: distinct glyph + tinted bg so it stands out against
            // the underlying floor. Pool is dim-specific; (x, y, dim, seed)
            // picks the exact entry deterministically.
            Tile::Curio => {
                if let Some((entry, idx)) = curio_at(x, y, self.dim, self.seed) {
                    let g = entry.1.chars().nth(idx).unwrap_or('?');
                    let (r, gc, b) = entry.2;
                    (
                        g,
                        Style::default()
                            .fg(Color::Rgb(r, gc, b))
                            .add_modifier(Modifier::BOLD),
                    )
                } else {
                    // Defensive fallback (shouldn't happen in practice).
                    ('?', Style::default().fg(Color::Magenta))
                }
            }
            Tile::Chest => (
                '$',
                Style::default()
                    .fg(Color::Rgb(255, 215, 90))
                    .bg(Color::Rgb(120, 90, 35))
                    .add_modifier(Modifier::BOLD),
            ),
            // Smelter: chunky furnace glyph with a low orange glow.
            Tile::Smelter => (
                'S',
                Style::default()
                    .fg(Color::Rgb(255, 140, 60))
                    .bg(Color::Rgb(40, 12, 6))
                    .add_modifier(Modifier::BOLD),
            ),
            // Forge: anvil glyph with red-hot tint.
            Tile::Forge => (
                'F',
                Style::default()
                    .fg(Color::Rgb(255, 90, 60))
                    .bg(Color::Rgb(40, 6, 6))
                    .add_modifier(Modifier::BOLD),
            ),
            // Cooking pot: round vessel atop coals; warm orange on near-black.
            Tile::CookingPot => (
                'O',
                Style::default()
                    .fg(Color::Rgb(255, 200, 120))
                    .bg(Color::Rgb(40, 18, 6))
                    .add_modifier(Modifier::BOLD),
            ),
            // Bait Bench: wooden work surface, brown/tan glyph.
            Tile::BaitBench => (
                '=',
                Style::default()
                    .fg(Color::Rgb(180, 130, 80))
                    .bg(Color::Rgb(40, 24, 12))
                    .add_modifier(Modifier::BOLD),
            ),
            Tile::Tombstone => {
                let g = match hash2(x, y, 0x7070_85_70) % 3 {
                    0 => 'T',
                    1 => '|',
                    _ => '+',
                };
                (
                    g,
                    Style::default()
                        .fg(Color::Rgb(170, 170, 180))
                        .add_modifier(Modifier::BOLD),
                )
            }
            Tile::DimPortal => {
                // Glyph + tint hints at the destination dim so portals
                // are distinguishable across biomes.
                let dest = dim_portal_for(x, y, self.seed).unwrap_or(Dimension::Surface);
                let (g, c) = match dest {
                    Dimension::Pyramid => ('Δ', Color::Rgb(230, 200, 120)),
                    Dimension::HotSpring => ('§', Color::Rgb(220, 180, 200)),
                    Dimension::Iceshelf => ('❄', Color::Rgb(200, 230, 255)),
                    Dimension::SwampCave => ('Ω', Color::Rgb(110, 180, 110)),
                    Dimension::BogCathedral => ('†', Color::Rgb(150, 140, 170)),
                    Dimension::MirrorLake => ('☼', Color::Rgb(220, 230, 255)),
                    Dimension::Crater => ('☄', Color::Rgb(200, 170, 255)),
                    Dimension::Colosseum => ('∞', Color::Rgb(240, 240, 230)),
                    Dimension::Sewer => ('Ψ', Color::Rgb(120, 130, 110)),
                    Dimension::Wreckage => ('Φ', Color::Rgb(100, 140, 170)),
                    Dimension::AllBlue => ('◊', Color::Rgb(120, 200, 255)),
                    _ => ('¤', Color::Rgb(220, 200, 200)),
                };
                (g, Style::default().fg(c).add_modifier(Modifier::BOLD))
            }
            Tile::PortalFrame => portal_frame_glyph(x, y, self.seed),
            Tile::Mountain => mountain_glyph(x, y, self.seed, false),
            Tile::MountainSnow => mountain_glyph(x, y, self.seed, true),
            Tile::MountainEntrance => (
                'M',
                Style::default()
                    .fg(Color::Rgb(60, 60, 70))
                    .bg(Color::Rgb(220, 220, 235))
                    .add_modifier(Modifier::BOLD),
            ),
        }
    }
}

fn cave_floor_glyph(x: i32, y: i32) -> (char, Style) {
    let h = hash2(x, y, 0xCA7E_F100);
    let g = match h % 7 {
        0 => '.',
        1 => ',',
        2 => '`',
        3 => '\'',
        4 => '_',
        5 => ':',
        _ => ' ',
    };
    // dark dirt floor · keeps the walls feeling tall
    let shade = 30 + (h % 18) as u8;
    (
        g,
        Style::default().fg(Color::Rgb(shade + 12, shade, shade.saturating_sub(6))),
    )
}

fn cave_wall_glyph(x: i32, y: i32) -> (char, Style) {
    let h = hash2(x, y, 0xCAFE_5A1F);
    let g = match h % 9 {
        0 => '#',
        1 => '%',
        2 => '&',
        3 => 'M',
        4 => 'N',
        5 => 'W',
        6 => '@',
        7 => '8',
        _ => 'B',
    };
    let shade = 48 + (h % 38) as u8;
    let r = shade + 18;
    let gc = shade.saturating_sub(4);
    let b = shade.saturating_sub(18);
    (
        g,
        Style::default()
            .fg(Color::Rgb(r, gc, b))
            .add_modifier(Modifier::BOLD),
    )
}

fn ore_rock_glyph(x: i32, y: i32, dim: Dimension, seed: u32) -> (char, Style) {
    let ore = crate::mining::ore_at_vein(x, y, dim, seed);
    // glyph varies a bit per cell for texture, but color = the actual ore.
    let ch = match hash2(x, y, 0x09E5_EED1) % 4 {
        0 => '*',
        1 => '+',
        2 => 'X',
        _ => '%',
    };
    (
        ch,
        Style::default().fg(ore.color).add_modifier(Modifier::BOLD),
    )
}

#[derive(Clone, Copy)]
enum MineralPalette {
    Cyan,
    HotSpring,
    Crater,
    MirrorLake,
}

fn mineral_palette_for(dim: Dimension) -> MineralPalette {
    match dim {
        Dimension::HotSpring => MineralPalette::HotSpring,
        Dimension::Crater => MineralPalette::Crater,
        Dimension::MirrorLake => MineralPalette::MirrorLake,
        _ => MineralPalette::Cyan,
    }
}

fn mineral_water_glyph_with(x: i32, y: i32, tick: u64, pal: MineralPalette) -> (char, Style) {
    // Three overlapping sines drive a height field; the glyph follows
    // the local height. `pal` picks the color ramp so each dim's pools
    // read as a distinct material.
    let t = tick as f32 * 0.045;
    let fx = x as f32;
    let fy = y as f32;
    let w1 = (fx * 0.42 + fy * 0.23 + t * 1.0).sin();
    let w2 = (fx * 0.28 - fy * 0.51 + t * 0.7).sin();
    let w3 = (fx * 0.17 + fy * 0.34 - t * 0.5).sin() * 0.7;
    let h = w1 + w2 + w3;
    let ramps_cyan = [
        (160, 210, 225),
        (110, 170, 200),
        (85, 145, 180),
        (65, 115, 160),
        (50, 95, 140),
        (40, 80, 120),
        (30, 65, 100),
    ];
    let ramps_hot = [
        (255, 210, 180),
        (250, 160, 120),
        (230, 110, 75),
        (190, 75, 55),
        (150, 45, 40),
        (115, 30, 30),
        (85, 20, 25),
    ];
    let ramps_crater = [
        (220, 180, 255),
        (190, 135, 235),
        (160, 95, 215),
        (125, 65, 190),
        (95, 45, 160),
        (70, 30, 130),
        (50, 20, 100),
    ];
    let ramps_mirror = [
        (225, 235, 245),
        (190, 210, 225),
        (160, 185, 210),
        (135, 160, 190),
        (110, 135, 170),
        (90, 115, 150),
        (70, 95, 130),
    ];
    let ramp = match pal {
        MineralPalette::Cyan => &ramps_cyan,
        MineralPalette::HotSpring => &ramps_hot,
        MineralPalette::Crater => &ramps_crater,
        MineralPalette::MirrorLake => &ramps_mirror,
    };
    let idx = if h > 2.0 {
        0
    } else if h > 1.1 {
        1
    } else if h > 0.3 {
        2
    } else if h > -0.4 {
        3
    } else if h > -1.1 {
        4
    } else if h > -1.9 {
        5
    } else {
        6
    };
    let glyph = match idx {
        0 | 1 | 2 => '~',
        3 => '-',
        4 => '_',
        5 => '.',
        _ => ',',
    };
    let base = ramp[idx];
    // Occasional bright sparkle so the surface twinkles.
    let sparkle = hash2(x, y, 0x9A7E_5A1E).wrapping_add((tick / 5) as u32) % 90 == 0;
    if sparkle && h > 0.5 {
        let (br, bg, bb) = ramp[0];
        return (
            '*',
            Style::default()
                .fg(Color::Rgb(br, bg, bb))
                .add_modifier(Modifier::BOLD),
        );
    }
    let mut style = Style::default().fg(shade(base, x, y, 0x9A7E_5A1E, 4));
    if h > 1.1 {
        style = style.add_modifier(Modifier::BOLD);
    }
    (glyph, style)
}

fn seabed_glyph(x: i32, y: i32) -> (char, Style) {
    let h = hash2(x, y, 0x5EAB_ED01);
    let g = match h % 9 {
        0 => '.',
        1 => ',',
        2 => '`',
        3 => ':',
        4 => '\'',
        5 => '_',
        6 => '~',
        7 => '*',
        _ => ' ',
    };
    let blue = 130 + (h % 70) as u8;
    (
        g,
        Style::default().fg(Color::Rgb(
            blue.saturating_sub(30),
            blue.saturating_sub(5),
            blue.saturating_add(20).min(240),
        )),
    )
}

fn coral_trunk_glyph(x: i32, y: i32) -> (char, Style) {
    let h = hash2(x, y, 0xC0A1_7A77);
    let g = match h % 5 {
        0 => 'Y',
        1 => 'V',
        2 => '#',
        3 => '+',
        _ => 'I',
    };
    let (r, gc, b) = match h % 6 {
        0 => (240, 130, 150), // pink
        1 => (255, 180, 80),  // orange
        2 => (180, 90, 220),  // purple
        3 => (255, 220, 130), // yellow
        4 => (230, 80, 90),   // red
        _ => (130, 220, 200), // teal
    };
    (
        g,
        Style::default()
            .fg(Color::Rgb(r, gc, b))
            .add_modifier(Modifier::BOLD),
    )
}

fn coral_canopy_glyph(x: i32, y: i32) -> (char, Style) {
    let h = hash2(x, y, 0xC0A1_CA70);
    let g = match h % 6 {
        0 => '*',
        1 => '\u{B0}', // degree mark
        2 => 'o',
        3 => '%',
        4 => '#',
        _ => '+',
    };
    // brighter cousin of the trunk color
    let (r, gc, b) = match h % 6 {
        0 => (255, 170, 200),
        1 => (255, 220, 130),
        2 => (220, 140, 240),
        3 => (255, 240, 180),
        4 => (255, 130, 130),
        _ => (170, 240, 220),
    };
    (
        g,
        Style::default()
            .fg(Color::Rgb(r, gc, b))
            .add_modifier(Modifier::BOLD),
    )
}

fn kelp_glyph(x: i32, y: i32, tick: u64) -> (char, Style) {
    // gentle sway: pick glyph based on time so the kelp leans
    let sway = ((tick / 10) as i32 + y).rem_euclid(5);
    let g = match sway {
        0 | 4 => '/',
        1 | 3 => 'i',
        _ => '\\',
    };
    let h = hash2(x, y, 0xCE7_C001);
    let shade = 160 + (h % 60) as u8;
    (g, Style::default().fg(Color::Rgb(40, shade, 90)))
}

/// Caustic underwater light: shimmering bright bands that drift over the
/// deep. Combines two sine "rays" with a slow drift so the light pattern
/// flows like sunlight refracting through surface waves.
fn deep_water_glyph(x: i32, y: i32, tick: u64) -> (char, Style) {
    let t = tick as f32 * 0.06;
    let fx = x as f32;
    let fy = y as f32;
    // two crossing wave rays produce caustic intersections
    let ray1 = (fx * 0.35 + fy * 0.18 + t).sin();
    let ray2 = (fx * 0.22 - fy * 0.31 + t * 1.3).sin();
    let intensity = ray1 + ray2;
    if intensity > 1.55 {
        // bright caustic peak
        let g = match (x + y).rem_euclid(3) {
            0 => '*',
            1 => '+',
            _ => '`',
        };
        return (
            g,
            Style::default()
                .fg(Color::Rgb(220, 240, 255))
                .add_modifier(Modifier::BOLD),
        );
    }
    if intensity > 0.95 {
        let g = match (x * 3 + y).rem_euclid(4) {
            0 => '~',
            1 => '-',
            2 => '`',
            _ => '.',
        };
        return (g, Style::default().fg(Color::Rgb(150, 200, 240)));
    }
    if intensity > 0.2 {
        let g = if (x + y * 2).rem_euclid(7) == 0 {
            '~'
        } else {
            ' '
        };
        return (g, Style::default().fg(Color::Rgb(80, 140, 210)));
    }
    // dark deep: scattered tiny particulates
    let g = if hash2(x, y, 0xDEE_BEE5).wrapping_add(tick as u32 / 40) % 200 == 0 {
        '.'
    } else {
        ' '
    };
    (g, Style::default().fg(Color::Rgb(60, 110, 180)))
}

/// The Five Elders' castle in Atlantis. 16-wide x 9-tall rectangle around
/// (0, 0). Interior is open seabed. Door at south-center (0, 4).
fn atlantis_castle_at(x: i32, y: i32) -> Option<Tile> {
    // Satellite outpost · small fortified ring around 23, 16 (south-east)
    if let Some(t) = small_hut_at(x, y, 21, 14)
        .or_else(|| small_hut_at(x, y, 25, 14))
        .or_else(|| small_hut_at(x, y, 19, 17))
        .or_else(|| small_hut_at(x, y, 23, 18))
    {
        return Some(t);
    }
    // First check the central castle.
    let in_x = (-8..=8).contains(&x);
    let in_y = (-4..=4).contains(&y);
    if in_x && in_y {
        let is_perim = x == -8 || x == 8 || y == -4 || y == 4;
        let is_door = (x == 0 || x == -1 || x == 1) && y == 4;
        if is_door {
            return Some(Tile::LandmarkDoor);
        }
        if is_perim {
            return Some(Tile::LandmarkWall);
        }
        return Some(Tile::Seabed);
    }
    // Outlying citizen cottages around the castle. Each is a 4x3 hut with
    // a south-facing door. Positions are hand-placed so the city has
    // an actual shape.
    const ATLANTIS_HUTS: &[(i32, i32)] = &[(-13, 4), (-13, 8), (10, 4), (10, 8), (-6, 8), (5, 8)];
    for &(cx, cy) in ATLANTIS_HUTS {
        if let Some(t) = small_hut_at(x, y, cx, cy) {
            return Some(t);
        }
    }
    // ---- satellite cities far from the central castle -----------------
    //
    // Each entry is one city: (cx, cy, temple_half_w, temple_half_h,
    // door_y_offset, hut_pattern_id). The hut pattern is chosen by id so
    // each city has a recognisable layout silhouette. Coords were placed
    // by hand to sit in deep water away from the central cluster.
    //
    // Player teleports in at (0, 7) just south of the central castle door;
    // wandering N, NE, NW, S, SE or SW eventually surfaces one of these.
    if let Some(t) = atlantis_satellite_city(x, y) {
        return Some(t);
    }
    None
}

/// Render one of the satellite Atlantis cities if (x, y) falls within
/// any. Each has a small central temple (6×4) plus a ring of huts. The
/// temple acts as a landmark; the huts are walkable interiors so the
/// player can step in.
fn atlantis_satellite_city(x: i32, y: i32) -> Option<Tile> {
    // (city centre, temple half-extents, hut offset list)
    // hut offsets are relative to the city centre.
    struct City {
        cx: i32,
        cy: i32,
        thw: i32, // temple half-width
        thh: i32, // temple half-height
        huts: &'static [(i32, i32)],
    }
    const CITIES: &[City] = &[
        // North-east · "the Crested Reef" city
        City {
            cx: 60,
            cy: -45,
            thw: 5,
            thh: 3,
            huts: &[
                (-12, 4),
                (-7, 6),
                (0, 7),
                (7, 6),
                (12, 4),
                (-8, -6),
                (8, -6),
                (-3, -8),
                (3, -8),
            ],
        },
        // South-west · "the Trench" city, tighter layout
        City {
            cx: -70,
            cy: 35,
            thw: 6,
            thh: 3,
            huts: &[
                (-13, 5),
                (-6, 6),
                (0, 7),
                (6, 6),
                (13, 5),
                (-10, -5),
                (10, -5),
            ],
        },
        // South-east · "the Open Pearl" city, larger temple
        City {
            cx: 85,
            cy: 55,
            thw: 7,
            thh: 4,
            huts: &[
                (-14, 6),
                (-7, 7),
                (7, 7),
                (14, 6),
                (-9, -7),
                (0, -8),
                (9, -7),
            ],
        },
        // North-west · "the Cold Bell" city
        City {
            cx: -55,
            cy: -55,
            thw: 4,
            thh: 3,
            huts: &[(-9, 5), (-3, 6), (3, 6), (9, 5), (-7, -5), (7, -5)],
        },
        // Far-east outpost · "the Long Drift", just a handful of huts
        City {
            cx: 130,
            cy: 0,
            thw: 4,
            thh: 2,
            huts: &[(-8, 4), (-3, 5), (3, 5), (8, 4), (-6, -4), (6, -4)],
        },
    ];
    for city in CITIES {
        // Temple first.
        let dx = x - city.cx;
        let dy = y - city.cy;
        if dx.abs() <= city.thw && dy.abs() <= city.thh {
            let is_perim = dx.abs() == city.thw || dy.abs() == city.thh;
            let is_door = dx == 0 && dy == city.thh;
            if is_door {
                return Some(Tile::LandmarkDoor);
            }
            if is_perim {
                return Some(Tile::LandmarkWall);
            }
            return Some(Tile::Seabed);
        }
        // Hut ring.
        for &(ox, oy) in city.huts {
            if let Some(t) = small_hut_at(x, y, city.cx + ox, city.cy + oy) {
                return Some(t);
            }
        }
    }
    None
}

/// The Crypt in the Mines. 11x7 rectangle around (0, 0), interior dotted
/// with tombstones. Door at south. A smaller secondary crypt sits east.
fn mines_crypt_at(x: i32, y: i32) -> Option<Tile> {
    // Second crypt · east of central, smaller (7x5)
    let sx = x - 22;
    let sy = y;
    if (-3..=3).contains(&sx) && (-2..=2).contains(&sy) {
        let is_perim = sx == -3 || sx == 3 || sy == -2 || sy == 2;
        let is_door = sx == 0 && sy == 2;
        if is_door {
            return Some(Tile::LandmarkDoor);
        }
        if is_perim {
            return Some(Tile::LandmarkWall);
        }
        if sy == 0 && sx.abs() == 2 {
            return Some(Tile::Tombstone);
        }
        return Some(Tile::CaveFloor);
    }
    let in_x = (-5..=5).contains(&x);
    let in_y = (-3..=3).contains(&y);
    if !in_x || !in_y {
        return None;
    }
    let is_perim = x == -5 || x == 5 || y == -3 || y == 3;
    let is_door = x == 0 && y == 3;
    if is_door {
        return Some(Tile::LandmarkDoor);
    }
    if is_perim {
        return Some(Tile::LandmarkWall);
    }
    // tombstones on a sparse pattern inside, avoiding the central row
    // where NPCs stand
    if (x % 2 == 0) && y == 1 && x != 0 {
        return Some(Tile::Tombstone);
    }
    if (x % 2 != 0) && y == -1 && x != 0 {
        return Some(Tile::Tombstone);
    }
    Some(Tile::CaveFloor)
}

/// The Fallen Fish's keep in the Inferno. Larger castle than the Crypt,
/// smaller than the Atlantean palace. Door at south. Hovels of his
/// infernal subjects scattered around.
fn inferno_castle_at(x: i32, y: i32) -> Option<Tile> {
    let in_x = (-7..=7).contains(&x);
    let in_y = (-4..=4).contains(&y);
    if in_x && in_y {
        let is_perim = x == -7 || x == 7 || y == -4 || y == 4;
        let is_door = x == 0 && y == 4;
        if is_door {
            return Some(Tile::LandmarkDoor);
        }
        if is_perim {
            return Some(Tile::LandmarkWall);
        }
        return Some(Tile::InfernoFloor);
    }
    const INFERNO_HOVELS: &[(i32, i32)] = &[(-11, 4), (8, 4), (-5, 8), (5, 8)];
    for &(cx, cy) in INFERNO_HOVELS {
        if let Some(t) = small_hut_at(x, y, cx, cy) {
            return Some(t);
        }
    }
    None
}

/// 4-wide x 3-tall hut anchored at (cx, cy) (top-left). Door at south-center.
fn small_hut_at(x: i32, y: i32, cx: i32, cy: i32) -> Option<Tile> {
    let dx = x - cx;
    let dy = y - cy;
    if !(0..=3).contains(&dx) || !(0..=2).contains(&dy) {
        return None;
    }
    let is_perim = dx == 0 || dx == 3 || dy == 0 || dy == 2;
    let is_door = dx == 1 && dy == 2;
    if is_door {
        return Some(Tile::LandmarkDoor);
    }
    if is_perim {
        return Some(Tile::LandmarkWall);
    }
    Some(Tile::CaveFloor)
}

fn landmark_wall_glyph(x: i32, y: i32, dim: Dimension) -> (char, Style) {
    let h = hash2(x, y, 0x1A0D_F00D);
    let g = match h % 5 {
        0 => '#',
        1 => 'H',
        2 => '%',
        3 => '@',
        _ => '8',
    };
    let fg = match dim {
        Dimension::Atlantis => Color::Rgb(200, 230, 255), // bone-white pearl
        Dimension::Mines => Color::Rgb(140, 130, 120),    // crypt granite
        Dimension::Inferno => Color::Rgb(200, 70, 40),    // basalt + ember
        Dimension::Surface => Color::Rgb(180, 145, 95),
        // specialty dims use sensible defaults for now
        _ => Color::Rgb(170, 160, 150),
    };
    (g, Style::default().fg(fg).add_modifier(Modifier::BOLD))
}

fn landmark_door_glyph(dim: Dimension) -> (char, Style) {
    let fg = match dim {
        Dimension::Atlantis => Color::Rgb(255, 230, 130),
        Dimension::Mines => Color::Rgb(110, 100, 90),
        Dimension::Inferno => Color::Rgb(255, 130, 50),
        Dimension::Surface => Color::Rgb(210, 175, 110),
        _ => Color::Rgb(200, 175, 130),
    };
    ('D', Style::default().fg(fg).add_modifier(Modifier::BOLD))
}

fn inferno_floor_glyph(x: i32, y: i32) -> (char, Style) {
    let h = hash2(x, y, 0x1FF_F100);
    let g = match h % 7 {
        0 => '.',
        1 => ',',
        2 => '`',
        3 => '\'',
        4 => '_',
        5 => '~',
        _ => ' ',
    };
    // dim red glow with seam variation
    let r = 90 + (h % 60) as u8;
    let gc = 30 + (h % 25) as u8;
    let b = 20 + (h % 15) as u8;
    (g, Style::default().fg(Color::Rgb(r + 30, gc, b)))
}

fn inferno_wall_glyph(x: i32, y: i32) -> (char, Style) {
    let h = hash2(x, y, 0x1FF_5A11);
    let g = match h % 8 {
        0 => '#',
        1 => '%',
        2 => '&',
        3 => 'M',
        4 => 'N',
        5 => 'W',
        6 => '8',
        _ => 'B',
    };
    let shade = 90 + (h % 50) as u8;
    (
        g,
        Style::default()
            .fg(Color::Rgb(shade + 30, shade.saturating_sub(40), 30))
            .add_modifier(Modifier::BOLD),
    )
}

fn lava_glyph(x: i32, y: i32, tick: u64) -> (char, Style) {
    // pulsing lava: glyph + color shift over time so the pool moves
    let phase = ((tick / 6) as i32 + x * 2 + y).rem_euclid(4);
    let g = match (hash2(x, y, 0x1A0A_1A0A) + tick as u32 / 8) % 5 {
        0 => '~',
        1 => '*',
        2 => '.',
        3 => '&',
        _ => '~',
    };
    let (r, gc, b) = match phase {
        0 => (255, 110, 30),
        1 => (255, 140, 50),
        2 => (220, 80, 20),
        _ => (240, 100, 25),
    };
    (
        g,
        Style::default()
            .fg(Color::Rgb(r, gc, b))
            .add_modifier(Modifier::BOLD),
    )
}

fn mine_frame_glyph(x: i32, y: i32, seed: u32) -> (char, Style) {
    for dx in -1..=1i32 {
        for dy in -1..=0i32 {
            if dx == 0 && dy == 0 {
                continue;
            }
            let ax = x - dx;
            let ay = y - dy;
            if is_mine_entrance_anchor(ax, ay, seed) {
                let glyph = match (dx, dy) {
                    (-1, -1) => '/',
                    (0, -1) => '=',
                    (1, -1) => '\\',
                    (-1, 0) | (1, 0) => '|',
                    _ => '#',
                };
                return (
                    glyph,
                    Style::default()
                        .fg(Color::Rgb(140, 95, 55))
                        .add_modifier(Modifier::BOLD),
                );
            }
        }
    }
    ('#', Style::default().fg(Color::Rgb(60, 45, 30)))
}

fn is_big_rock_anchor(x: i32, y: i32, seed: u32, density: f32) -> bool {
    if in_village_zone(x, y) {
        return false;
    }
    if y >= 4 {
        return false;
    }
    if cached_water_body_at(x, y, seed) {
        return false;
    }
    let r = hash2(x, y, seed.wrapping_add(0xBEEF_FACE)) as f32 / u32::MAX as f32;
    r < density
}

fn big_rock_at(x: i32, y: i32, seed: u32, density: f32) -> bool {
    for dx in 0..2i32 {
        for dy in 0..2i32 {
            let ax = x - dx;
            let ay = y - dy;
            if is_big_rock_anchor(ax, ay, seed, density) {
                return true;
            }
        }
    }
    false
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TreeSpecies {
    /// Single-cell mossy bush, no canopy.
    Bush,
    /// Compact rounded tree · trunk + 3-cell canopy directly above.
    Round,
    /// Standard 5-cell pine.
    Pine,
    /// Wide oak · 2-tall trunk-and-canopy footprint, 5-wide top tier.
    BigOak,
    /// Tall pine · adds a fourth canopy row on top of a normal Pine.
    TallPine,
}

#[derive(Clone, Copy)]
enum TreePart {
    Trunk,
    Canopy,
}

fn tree_species(ax: i32, ay: i32, seed: u32) -> TreeSpecies {
    // Weighted picks so the forest reads as varied: ~40% Round, ~25%
    // Pine, ~15% Bush, ~12% BigOak, ~8% TallPine.
    match hash2(ax, ay, seed.wrapping_add(0xDEAD_F00D)) % 25 {
        0..=9 => TreeSpecies::Round,
        10..=15 => TreeSpecies::Pine,
        16..=18 => TreeSpecies::Bush,
        19..=21 => TreeSpecies::BigOak,
        _ => TreeSpecies::TallPine,
    }
}

fn tree_offsets(sp: TreeSpecies) -> &'static [(i32, i32, TreePart)] {
    match sp {
        TreeSpecies::Round => &[
            (0, 0, TreePart::Trunk),
            (-1, -1, TreePart::Canopy),
            (0, -1, TreePart::Canopy),
            (1, -1, TreePart::Canopy),
        ],
        TreeSpecies::Pine => &[
            (0, 0, TreePart::Trunk),
            (0, -1, TreePart::Canopy),
            (-1, -1, TreePart::Canopy),
            (1, -1, TreePart::Canopy),
            (0, -2, TreePart::Canopy),
        ],
        TreeSpecies::Bush => &[(0, 0, TreePart::Trunk)],
        // BigOak: front trunk blocks, back row of trunk is a "Canopy"
        // tile so the player can walk behind it (same trick as village
        // oaks). Wide 5-cell canopy crown on top.
        TreeSpecies::BigOak => &[
            (0, 0, TreePart::Trunk),
            (1, 0, TreePart::Trunk),
            (0, -1, TreePart::Canopy),
            (1, -1, TreePart::Canopy),
            (-1, -2, TreePart::Canopy),
            (0, -2, TreePart::Canopy),
            (1, -2, TreePart::Canopy),
            (2, -2, TreePart::Canopy),
            (-1, -3, TreePart::Canopy),
            (0, -3, TreePart::Canopy),
            (1, -3, TreePart::Canopy),
            (2, -3, TreePart::Canopy),
            (0, -4, TreePart::Canopy),
            (1, -4, TreePart::Canopy),
        ],
        TreeSpecies::TallPine => &[
            (0, 0, TreePart::Trunk),
            (0, -1, TreePart::Canopy),
            (-1, -1, TreePart::Canopy),
            (1, -1, TreePart::Canopy),
            (0, -2, TreePart::Canopy),
            (-1, -2, TreePart::Canopy),
            (1, -2, TreePart::Canopy),
            (0, -3, TreePart::Canopy),
        ],
    }
}

// At most one tree per (TREE_GRID_W x TREE_GRID_H) cell. The winner is the
// candidate inside the grid block with the smallest hash that also passes
// its density roll. Spacing is generous so trees never overlap.
const TREE_GRID_W: i32 = 6;
const TREE_GRID_H: i32 = 3;

// Ring trees are gated by an extra coarse quantization so a lake gets a
// sparse handful of perimeter trees, not a continuous wall.
const RING_PATCH_W: i32 = 8;
const RING_PATCH_H: i32 = 3;

fn tree_density_at(x: i32, y: i32, seed: u32, base: f32) -> f32 {
    let info = cached_water_info(x, y, seed);
    if info.island_grass || info.island_sand {
        return 0.0;
    }
    if info.in_water {
        // only the very edge of the lake can host a tree, with the same
        // patch gate as the ring so it stays sparse
        if !info.in_shore {
            return 0.0;
        }
        let px = x.div_euclid(RING_PATCH_W);
        let py = y.div_euclid(RING_PATCH_H);
        let ph = hash2(px, py, seed.wrapping_add(0x5E0E_F00D));
        if ph % 2 != 0 {
            return 0.0;
        }
        return 0.7;
    }
    if info.in_ring {
        let px = x.div_euclid(RING_PATCH_W);
        let py = y.div_euclid(RING_PATCH_H);
        let ph = hash2(px, py, seed.wrapping_add(0x4E11_F00D));
        if ph % 2 != 0 {
            return 0.0;
        }
        return 0.85;
    }
    base
}

fn tree_roll(x: i32, y: i32, seed: u32) -> f32 {
    hash2(x, y, seed.wrapping_add(0xC0DE_C0DE)) as f32 / u32::MAX as f32
}

fn is_tree_anchor(x: i32, y: i32, seed: u32, density: f32) -> bool {
    if in_village_zone(x, y) {
        return false;
    }
    if y >= 4 || y <= -1000 {
        return false;
    }
    // Trunk base must stand on solid ground · refuse anchors on cells that
    // would otherwise be water. The canopy (offset cells) can still extend
    // over the shore; only the root is restricted.
    if cached_water_body_at(x, y, seed) {
        return false;
    }
    let my_density = tree_density_at(x, y, seed, density);
    if my_density <= 0.0 {
        return false;
    }
    let my_roll = tree_roll(x, y, seed);
    if my_roll >= my_density {
        return false;
    }

    // grid-cell collision: only one anchor wins per grid block
    let gx = x.div_euclid(TREE_GRID_W);
    let gy = y.div_euclid(TREE_GRID_H);
    for oy in 0..TREE_GRID_H {
        for ox in 0..TREE_GRID_W {
            let cx = gx * TREE_GRID_W + ox;
            let cy = gy * TREE_GRID_H + oy;
            if (cx, cy) == (x, y) {
                continue;
            }
            if in_village_zone(cx, cy) || cy >= 4 || cy <= -1000 {
                continue;
            }
            let other_density = tree_density_at(cx, cy, seed, density);
            if other_density <= 0.0 {
                continue;
            }
            let other_roll = tree_roll(cx, cy, seed);
            if other_roll < other_density && other_roll < my_roll {
                return false; // someone in this grid cell beats me
            }
        }
    }
    true
}

const WATER_CELL_W: i32 = 36;
const WATER_CELL_H: i32 = 22;
const RING_OUTER: f32 = 1.40;

/// Size bucket for a procedural water body. Drives the radius, the
/// shape gen (smooth ellipse vs perlin-warped), island count, and
/// whether the body can host a Floating "lake village".
#[derive(Clone, Copy, PartialEq, Eq)]
enum LakeKind {
    Puddle,
    Pond,
    Lake,
    LongLake,
    HugeLake,
    Sea,
}

/// Cheap deterministic value-noise. Bilinearly interpolates random
/// values at integer lattice points scaled by `freq`. Output is in
/// roughly [-1, 1]. Used to warp shorelines and island contours so they
/// stop reading as perfect ellipses.
fn value_noise_2d(x: i32, y: i32, seed: u32, freq: f32) -> f32 {
    let fx = x as f32 * freq;
    let fy = y as f32 * freq;
    let x0 = fx.floor() as i32;
    let y0 = fy.floor() as i32;
    let tx = fx - x0 as f32;
    let ty = fy - y0 as f32;
    let smooth = |t: f32| t * t * (3.0 - 2.0 * t);
    let sx = smooth(tx);
    let sy = smooth(ty);
    let sample = |ix: i32, iy: i32| -> f32 {
        let h = hash2(ix, iy, seed);
        (h as f32 / u32::MAX as f32) * 2.0 - 1.0
    };
    let v00 = sample(x0, y0);
    let v10 = sample(x0 + 1, y0);
    let v01 = sample(x0, y0 + 1);
    let v11 = sample(x0 + 1, y0 + 1);
    let v0 = v00 * (1.0 - sx) + v10 * sx;
    let v1 = v01 * (1.0 - sx) + v11 * sx;
    v0 * (1.0 - sy) + v1 * sy
}

/// Stacked octaves of value noise. Cheap proxy for fractional Brownian
/// motion · good enough for landmass contours and river meanders.
fn value_noise_fractal(x: i32, y: i32, seed: u32, base_freq: f32, octaves: u32) -> f32 {
    let mut sum = 0.0;
    let mut amp = 1.0;
    let mut freq = base_freq;
    let mut total_amp = 0.0;
    for o in 0..octaves {
        sum += value_noise_2d(x, y, seed.wrapping_add(o.wrapping_mul(0xA5A5_5A5A)), freq) * amp;
        total_amp += amp;
        amp *= 0.5;
        freq *= 2.0;
    }
    if total_amp > 0.0 {
        sum / total_amp
    } else {
        0.0
    }
}

/// True when a candidate water body at (ax, ay) with radius (rx, ry)
/// overlaps a procedural Town or Hamlet's footprint. Floating villages
/// (lake villages) are exempt · they're meant to sit on water.
fn lake_collides_with_village(ax: i32, ay: i32, rx: i32, ry: i32, seed: u32) -> bool {
    // Check village anchors in the 3x3 grid of PV cells around the lake.
    let cx = ax.div_euclid(PV_CELL_W);
    let cy = ay.div_euclid(PV_CELL_H);
    for dcy in -1..=1 {
        for dcx in -1..=1 {
            let ccx = cx + dcx;
            let ccy = cy + dcy;
            let h = hash2(ccx, ccy, seed.wrapping_add(0xC17F_C17F));
            if h % 3 != 0 {
                continue;
            }
            let ox = ((h >> 4) as i32).rem_euclid(PV_CELL_W);
            let oy = ((h >> 12) as i32).rem_euclid(PV_CELL_H);
            let vax = ccx * PV_CELL_W + ox;
            let vay = ccy * PV_CELL_H + oy;
            if vax.abs() < 100 && vay > -40 {
                continue;
            }
            if vay > -8 {
                continue;
            }
            let kind = match (h >> 24) % 10 {
                0..=4 => VillageKind::Hamlet,
                5..=7 => VillageKind::Town,
                _ => VillageKind::Floating,
            };
            // Floating villages WANT a lake under them; everyone else
            // pushes water away.
            if matches!(kind, VillageKind::Floating) {
                continue;
            }
            let v_radius = match kind {
                VillageKind::Hamlet => 22,
                VillageKind::Town => {
                    let (hw, hh) = town_half_extents(h);
                    hw.max(hh) + 4
                }
                _ => 28,
            };
            // sphere/sphere style overlap check using village radius +
            // lake bounding radius.
            let lake_reach = rx.max(ry);
            let dx = (ax - vax).abs();
            let dy = (ay - vay).abs();
            if dx <= v_radius + lake_reach && dy <= v_radius + lake_reach {
                return true;
            }
        }
    }
    // Also reject if the candidate body would overlap the home village.
    let home_radius = 56; // a touch beyond the outer wall (50)
    let lake_reach = rx.max(ry);
    if ax.abs() <= home_radius + lake_reach && ay.abs() <= 20 + lake_reach {
        return true;
    }
    false
}

// ---- rivers -----------------------------------------------------------
//
// Rivers are horizontal noise-warped channels stamped across the world.
// A few exist per seed (the world might have zero or three) and each one
// spans most of the playable x range, snaking via perlin. Width varies
// from thin (1 cell) to hugely thick (~20+) along the channel; cells
// inside the channel render as Water with a flowing-glyph animation
// derived from the local tangent direction.

const RIVER_BAND_H: i32 = 60;

/// True when (x, y) sits inside any procedural river. Cheap on misses
/// (only checks a few hash-gated candidate bands above and below the
/// cell). The Option payload carries the flow tangent and the cell's
/// normalized distance to the riverbed centre, so the renderer can pick
/// a glyph that points downstream.
pub struct RiverHit {
    /// Flow direction unit vector at this cell. Derived from the exact
    /// analytical slope of the centerline (closed-form cos), so every
    /// cell along the channel has a consistent "current vector" and
    /// the renderer can orient its glyph downstream without any extra
    /// lookups.
    pub dir: (f32, f32),
    /// 0.0 at the centre of the channel, 1.0 right at the bank. Drives
    /// the glyph palette so the middle of the river reads as smoother
    /// flow than the rocky banks.
    pub edge_t: f32,
}

/// Resolved river parameters for one candidate band. Derived once from
/// the band hash; centerline + tangent + width are then closed-form
/// functions of `x`, no noise lookups at all.
struct RiverParams {
    base_y: f32,
    /// Two-tone meander: a primary low-frequency sweep and a secondary
    /// higher-frequency wobble. Both encoded as (amp, ang-freq, phase).
    a1: f32,
    f1: f32,
    p1: f32,
    a2: f32,
    f2: f32,
    p2: f32,
    /// Slow width sweep · one sine, period ~500 cells.
    base_w: f32,
    w_amp: f32,
    w_freq: f32,
    w_phase: f32,
    source_x: i32,
}

impl RiverParams {
    fn from_hash(band: i32, h: u32, spine: bool) -> Self {
        let base_y = band * RIVER_BAND_H + ((h >> 4) as i32).rem_euclid(RIVER_BAND_H);
        if spine {
            RiverParams {
                base_y: base_y as f32,
                a1: 28.0 + ((h >> 12) & 0x3F) as f32 * 0.7,
                f1: 0.0035 + ((h >> 18) & 0x7) as f32 * 0.0004,
                p1: (h as f32) * 1e-4,
                a2: 10.0 + ((h >> 6) & 0xF) as f32,
                f2: 0.012 + ((h >> 22) & 0x7) as f32 * 0.001,
                p2: ((h >> 14) as f32) * 1e-4,
                base_w: 7.0 + ((h >> 24) & 0x7) as f32,
                w_amp: 5.0,
                w_freq: 0.004,
                w_phase: ((h >> 16) as f32) * 1e-4,
                source_x: -550 - ((h >> 8) as i32).rem_euclid(200),
            }
        } else {
            RiverParams {
                base_y: base_y as f32,
                a1: 12.0 + ((h >> 12) & 0x1F) as f32,
                f1: 0.006 + ((h >> 17) & 0xF) as f32 * 0.0005,
                p1: (h as f32) * 1e-4,
                a2: 3.0 + ((h >> 6) & 0xF) as f32 * 0.5,
                f2: 0.025 + ((h >> 22) & 0x7) as f32 * 0.001,
                p2: ((h >> 14) as f32) * 1e-4,
                base_w: 1.5 + ((h >> 22) & 0x7) as f32 * 0.5,
                w_amp: 1.5,
                w_freq: 0.012,
                w_phase: ((h >> 16) as f32) * 1e-4,
                source_x: -550 - ((h >> 8) as i32).rem_euclid(200),
            }
        }
    }

    /// y of the centerline at column x. Two sines = two trig calls,
    /// cheap enough to call per cell without caching.
    #[inline]
    fn center_y(&self, x: i32) -> f32 {
        let fx = x as f32;
        self.base_y
            + self.a1 * (fx * self.f1 + self.p1).sin()
            + self.a2 * (fx * self.f2 + self.p2).sin()
    }

    /// Exact analytical derivative dy/dx · that's the whole point of
    /// using closed-form sines. No finite difference, no second center_y
    /// evaluation, no extra trig per cell beyond the two cos calls.
    #[inline]
    fn slope(&self, x: i32) -> f32 {
        let fx = x as f32;
        self.a1 * self.f1 * (fx * self.f1 + self.p1).cos()
            + self.a2 * self.f2 * (fx * self.f2 + self.p2).cos()
    }

    /// Channel half-width at column x. One sine, capped at 1 so a 0
    /// width can't get us into divide-by-zero territory downstream.
    #[inline]
    fn width(&self, x: i32) -> f32 {
        let fx = x as f32;
        (self.base_w + self.w_amp * (fx * self.w_freq + self.w_phase).sin()).max(1.0)
    }
}

pub fn river_at(x: i32, y: i32, seed: u32) -> Option<RiverHit> {
    if y >= 5 {
        return None;
    }
    let band = y.div_euclid(RIVER_BAND_H);
    // Spine pass · sparse but wide. Scan only 2 bands either side; the
    // base_y can fall up to ±RIVER_BAND_H from its band, so 2 covers
    // anything that could spill into the current row.
    for db in -2..=2 {
        let sh = hash2(band + db, 0, seed.wrapping_add(0x5217_E001));
        if sh % 32 != 0 {
            continue;
        }
        let p = RiverParams::from_hash(band + db, sh, true);
        if x < p.source_x {
            continue;
        }
        let center = p.center_y(x);
        let dist = y as f32 - center;
        let w = p.width(x);
        if dist.abs() > w {
            continue;
        }
        if in_village_zone(x, y) || village_anchor_for(x, y, seed).is_some() {
            return None;
        }
        let dy_dx = p.slope(x);
        let len = (1.0 + dy_dx * dy_dx).sqrt();
        return Some(RiverHit {
            dir: (1.0 / len, dy_dx / len),
            edge_t: (dist.abs() / w).min(1.0),
        });
    }
    // Band rivers · thinner, more common.
    for db in -1..=1 {
        let h = hash2(band + db, 0, seed.wrapping_add(0x812E_7100));
        if h % 20 != 0 {
            continue;
        }
        let p = RiverParams::from_hash(band + db, h, false);
        if x < p.source_x {
            continue;
        }
        let center = p.center_y(x);
        let dist = y as f32 - center;
        let w = p.width(x);
        if dist.abs() > w {
            continue;
        }
        if in_village_zone(x, y) || village_anchor_for(x, y, seed).is_some() {
            return None;
        }
        let dy_dx = p.slope(x);
        let len = (1.0 + dy_dx * dy_dx).sqrt();
        return Some(RiverHit {
            dir: (1.0 / len, dy_dx / len),
            edge_t: (dist.abs() / w).min(1.0),
        });
    }
    None
}

/// True at a cell that should render as a bridge crossing this river.
/// Bridges are deterministic and rare · every BRIDGE_SPACING cells of x,
/// gated by a per-river-per-x hash. Only fires where the river is wide
/// enough to need one.
const BRIDGE_SPACING: i32 = 80;

/// Glyph for a river cell flowing in `dir`. Cycles a short marquee of
/// Glyph for a river cell with flow vector `dir` and edge fraction
/// `edge_t` (0 at the bed centre, 1 at the bank).
///
/// The visible "current" is a single sine wave that slides downstream
/// at the local tangent. arc = projection of (x, y) onto `dir`; that's
/// the cell's parametric position along the flow. tick advances the
/// wave; perp gives the wave a side-to-side stagger across the channel.
///
/// Glyph orientation is picked by `dir`'s lean (horizontal / diagonal /
/// vertical), and the cell's edge fraction biases toward the smooth
/// "─ │ ╱ ╲" forms at the centre and the rougher "~ ¦ /" forms near the
/// bank · so the bed-centre reads as fast smooth current and the banks
/// read as rougher edge water.
pub fn river_flow_glyph(dir: (f32, f32), edge_t: f32, x: i32, y: i32, tick: u64) -> char {
    // Glyph selection is driven primarily by a per-cell hash so adjacent
    // cells never share the same character · that's what was producing
    // the "\\\\\\\\\" and "╲╲╲╲╲╲╲" wallpaper stripes on diagonal reaches.
    // A slow tick-driven crest wave passes through and biases the
    // palette toward heavier glyphs (the actual visible "swell"); the
    // tangent direction picks WHICH palette so the river still reads as
    // flowing along its bend.
    let fx = x as f32;
    let fy = y as f32;
    let arc = fx * dir.0 + fy * dir.1;
    let perp = -fy * dir.0 + fx * dir.1;
    let wave = (arc * 0.20 - tick as f32 * 0.05 + perp * 0.12).sin();
    // Stricter crest gate (0.78 vs 0.55) so swells sit at the peak ~10%
    // of cells instead of ~30% · heavy ≈ / ╲ / ╱ chars then read as
    // periodic accents rather than ambient noise.
    let crest = wave > 0.78;
    let h = hash2(x, y, 0xAA11_BB22) as usize;
    let near_bank = edge_t > 0.75;
    let horizontal = dir.0.abs() > 2.0 * dir.1.abs();
    let vertical = dir.1.abs() > 2.0 * dir.0.abs();
    if horizontal {
        if near_bank {
            const P: &[char] = &['~', '-', '~', '-', '.', ',', '~', '─'];
            P[h % P.len()]
        } else if crest {
            const P: &[char] = &['≈', '~', '≈', '~'];
            P[h % P.len()]
        } else {
            const P: &[char] = &['~', '-', '~', '─', '~', '-', '~', '─'];
            P[h % P.len()]
        }
    } else if vertical {
        if near_bank {
            const P: &[char] = &['|', '¦', '|', '.', ',', '|', '│', '¦'];
            P[h % P.len()]
        } else if crest {
            const P: &[char] = &['╎', '¦', '╎', '¦'];
            P[h % P.len()]
        } else {
            const P: &[char] = &['|', '¦', '|', '│', '|', '¦', '│', '|'];
            P[h % P.len()]
        }
    } else if dir.0 * dir.1 > 0.0 {
        // SE / NW diagonal · render mostly as flat water with a single
        // slash accent per ~8 cells so the lean is suggested rather
        // than spammed. Crests bump that density to ~50% so the eye
        // catches the periodic swell as it walks downstream.
        if near_bank {
            const P: &[char] = &['~', '-', '.', ',', '~', '-', '~', '.'];
            P[h % P.len()]
        } else if crest {
            const P: &[char] = &['╲', '~', '\\', '~'];
            P[h % P.len()]
        } else {
            const P: &[char] = &['~', '-', '~', '─', '\\', '~', '~', '-'];
            P[h % P.len()]
        }
    } else {
        if near_bank {
            const P: &[char] = &['~', '-', '.', ',', '~', '-', '~', '.'];
            P[h % P.len()]
        } else if crest {
            const P: &[char] = &['╱', '~', '/', '~'];
            P[h % P.len()]
        } else {
            const P: &[char] = &['~', '-', '~', '─', '/', '~', '~', '-'];
            P[h % P.len()]
        }
    }
}

/// How far past each riverbank a bridge extends onto land so it reads
/// as a connected crossing rather than a slab of planks floating in
/// the middle of the water. 3 cells of abutment on each side.
const BRIDGE_OVERHANG: f32 = 3.0;

pub fn bridge_at(x: i32, y: i32, seed: u32) -> bool {
    let nearest = ((x as f32 / BRIDGE_SPACING as f32).round() as i32) * BRIDGE_SPACING;
    if (x - nearest).abs() > 1 {
        return false;
    }
    if y >= 5 {
        return false;
    }
    let band = y.div_euclid(RIVER_BAND_H);
    // Spine bands first · wide rivers are the only ones that bother to
    // host a bridge anyway. Same band-scan as river_at but evaluated at
    // x = nearest (the bridge centerline), not at the cell's x, so the
    // bridge actually stays put across the channel as you walk along it.
    for db in -2..=2 {
        let sh = hash2(band + db, 0, seed.wrapping_add(0x5217_E001));
        if sh % 32 != 0 {
            continue;
        }
        let p = RiverParams::from_hash(band + db, sh, true);
        if nearest < p.source_x {
            continue;
        }
        let w = p.width(nearest);
        if w < 4.0 {
            continue;
        }
        let center = p.center_y(nearest);
        if (y as f32 - center).abs() > w + BRIDGE_OVERHANG {
            continue;
        }
        if in_village_zone(x, y) || village_anchor_for(x, y, seed).is_some() {
            return false;
        }
        let h = hash2(nearest, band + db, seed.wrapping_add(0xB21D_6E50));
        return h % 3 == 0;
    }
    for db in -1..=1 {
        let h = hash2(band + db, 0, seed.wrapping_add(0x812E_7100));
        if h % 20 != 0 {
            continue;
        }
        let p = RiverParams::from_hash(band + db, h, false);
        if nearest < p.source_x {
            continue;
        }
        let w = p.width(nearest);
        if w < 2.5 {
            continue;
        }
        let center = p.center_y(nearest);
        if (y as f32 - center).abs() > w + BRIDGE_OVERHANG {
            continue;
        }
        if in_village_zone(x, y) || village_anchor_for(x, y, seed).is_some() {
            return false;
        }
        let h2 = hash2(nearest, band + db, seed.wrapping_add(0xB21D_6E50));
        return h2 % 3 == 0;
    }
    false
}

fn compute_water_info(x: i32, y: i32, seed: u32) -> CellWaterInfo {
    let mut info = CellWaterInfo::default();
    if in_village_zone(x, y) {
        return info;
    }
    // River check first · rivers can span the whole world and aren't
    // bounded by the lake's `y >= 5` cap.
    if river_at(x, y, seed).is_some() {
        info.in_water = true;
        return info;
    }
    if y >= 5 {
        return info;
    }
    // procedural villages can FORCE water around themselves: towns get a
    // lake at their east side, floating towns sit in a big disc of water
    if let Some(v) = village_anchor_for(x, y, seed) {
        match v.kind {
            VillageKind::Town => {
                let lx = v.ax + 26;
                let ly = v.ay;
                let dxf = (x - lx) as f32 / 14.0;
                let dyf = (y - ly) as f32 / 6.0;
                let d = dxf * dxf + dyf * dyf;
                if d <= 1.0 {
                    info.in_water = true;
                    return info;
                } else if d <= RING_OUTER * RING_OUTER {
                    info.in_ring = true;
                }
            }
            VillageKind::Floating => {
                // Lake villages sit on a Sea-sized body of water with a
                // perlin-warped shoreline. The forced footprint is much
                // larger than the old 24x18 disk so the village reads as
                // perched on open water with proper bays around it.
                let dxf = (x - v.ax) as f32 / 80.0;
                let dyf = (y - v.ay) as f32 / 32.0;
                let mut d = dxf * dxf + dyf * dyf;
                let n = value_noise_fractal(x, y, v.hash ^ 0xC0FF_EE12, 0.025, 3);
                d += n * 0.30;
                if d <= 1.0 {
                    info.in_water = true;
                    return info;
                } else if d <= RING_OUTER * RING_OUTER {
                    info.in_ring = true;
                }
            }
            _ => {}
        }
    }
    let cx = x.div_euclid(WATER_CELL_W);
    let cy = y.div_euclid(WATER_CELL_H);
    // Seas are big enough to span ~5 cells; widen the candidate sweep so
    // a sea anchored on the far side of a grid block still gets noticed.
    for dcy in -3..=3 {
        for dcx in -3..=3 {
            let ccx = cx + dcx;
            let ccy = cy + dcy;
            let h = hash2(ccx, ccy, seed.wrapping_add(0xF00D_BEEF));
            if h % 8 != 0 {
                continue;
            }
            let ox = ((h >> 4) as i32).rem_euclid(WATER_CELL_W);
            let oy = ((h >> 12) as i32).rem_euclid(WATER_CELL_H);
            let ax = ccx * WATER_CELL_W + ox;
            let ay = ccy * WATER_CELL_H + oy;
            // 6 size classes. Existing lakes scaled up 2-3x; the rare
            // Sea is ~10x the original "lake" footprint and gets its own
            // perlin-warped boundary with multiple drifting islands.
            let class = (h >> 20) % 24;
            let (rx, ry, kind): (i32, i32, LakeKind) = match class {
                0..=2 => (5, 3, LakeKind::Puddle),
                3..=8 => (16, 6, LakeKind::Pond),
                9..=12 => (36, 14, LakeKind::Lake),
                13..=16 => (56, 22, LakeKind::LongLake),
                17..=22 => (90, 32, LakeKind::HugeLake),
                _ => (180, 60, LakeKind::Sea),
            };
            // Far cells can't reach this candidate · skip the heavy math.
            // Doubling the radius gives a safe bound that still rules out
            // most non-overlapping candidates.
            if (x - ax).abs() > rx * 2 || (y - ay).abs() > ry * 2 {
                continue;
            }
            if ay + ry >= 5 {
                continue;
            }
            // Town/Hamlet anchors push lakes away. Lake villages (the
            // Floating kind) are allowed to overlap · they're literally
            // meant to sit on water · so they're not gated here.
            if lake_collides_with_village(ax, ay, rx, ry, seed) {
                continue;
            }
            // Lobed shape: main ellipse plus two satellite ellipses at
            // small offsets so shorelines bulge and indent instead of
            // tracing a clean oval. The Sea variant adds a value-noise
            // warp on top so the shoreline winds rather than orbits.
            let lobe1_dx = (((h >> 24) & 0xF) as i32) - 8;
            let lobe1_dy = (((h >> 4) & 0x7) as i32) - 3;
            let lobe2_dx = (((h >> 16) & 0xF) as i32) - 8;
            let lobe2_dy = (((h >> 8) & 0x7) as i32) - 3;
            let lobe_rx = (rx * 3 / 5).max(2);
            let lobe_ry = (ry * 3 / 5).max(1);
            let dxf = (x - ax) as f32 / rx.max(1) as f32;
            let dyf = (y - ay) as f32 / ry.max(1) as f32;
            let d_main = dxf * dxf + dyf * dyf;
            let l1x = (x - (ax + lobe1_dx)) as f32 / lobe_rx.max(1) as f32;
            let l1y = (y - (ay + lobe1_dy)) as f32 / lobe_ry.max(1) as f32;
            let d_l1 = l1x * l1x + l1y * l1y;
            let l2x = (x - (ax + lobe2_dx)) as f32 / lobe_rx.max(1) as f32;
            let l2y = (y - (ay + lobe2_dy)) as f32 / lobe_ry.max(1) as f32;
            let d_l2 = l2x * l2x + l2y * l2y;
            let mut d = d_main.min(d_l1).min(d_l2);
            if matches!(kind, LakeKind::Sea) {
                // Warp the radial distance by a fractal value-noise field
                // anchored to the body's hash. ±0.30 of a normalized
                // distance is enough to create proper bays and headlands
                // without ever wholly disconnecting the body.
                let n = value_noise_fractal(x, y, h ^ 0xC0FF_EE11, 0.025, 3);
                d += n * 0.30;
            }
            if d <= 1.0 {
                info.in_water = true;
                if d > 0.82 {
                    info.in_shore = true;
                }
                if matches!(kind, LakeKind::HugeLake) {
                    // single drifting island offset from the anchor.
                    let iox = ((h >> 4) as i32 % 10) - 5;
                    let ioy = ((h >> 8) as i32 % 6) - 3;
                    let i_ax = ax + iox;
                    let i_ay = ay + ioy;
                    let i_rx = 8;
                    let i_ry = 3;
                    let idx = (x - i_ax) as f32 / i_rx as f32;
                    let idy = (y - i_ay) as f32 / i_ry as f32;
                    let id = idx * idx + idy * idy;
                    if id <= 0.55 {
                        info.island_grass = true;
                    } else if id <= 1.0 {
                        info.island_sand = true;
                    }
                }
                if matches!(kind, LakeKind::Sea) {
                    // Up to 4 perlin-warped archipelago islands per Sea.
                    // Each island's centre and size come from the body's
                    // hash; the shoreline is a noise-warped ellipse so no
                    // two read as identical ovals.
                    for ii in 0..4u32 {
                        let salt = 0x15_1A_F00D_u32.wrapping_mul(ii + 1);
                        let ih = hash2(ax + ii as i32, ay, h ^ salt);
                        let iox = ((ih >> 4) as i32).rem_euclid(rx.max(1)) - rx / 2;
                        let ioy = ((ih >> 8) as i32).rem_euclid(ry.max(1)) - ry / 2;
                        let i_ax = ax + iox;
                        let i_ay = ay + ioy;
                        let i_rx = 6 + ((ih >> 12) as i32 % 8);
                        let i_ry = 3 + ((ih >> 16) as i32 % 4);
                        let idx = (x - i_ax) as f32 / i_rx as f32;
                        let idy = (y - i_ay) as f32 / i_ry as f32;
                        let mut id = idx * idx + idy * idy;
                        let n = value_noise_fractal(x, y, ih ^ 0xA15A_BAD0, 0.07, 2);
                        id += n * 0.45;
                        if id <= 0.55 {
                            info.island_grass = true;
                            info.in_water = false;
                            break;
                        } else if id <= 1.0 {
                            info.island_sand = true;
                        }
                    }
                }
            } else if d <= RING_OUTER * RING_OUTER {
                info.in_ring = true;
            }
        }
    }
    info
}

fn tree_at(x: i32, y: i32, seed: u32, density: f32) -> Option<Tile> {
    let _ = density;
    // Scan from the southern-most candidate down. The first anchor whose
    // footprint covers (x, y) wins, so when two trees overlap the one
    // further south occludes the one further north · matches the
    // "draw bottom-row first" Z-order convention. The wider BigOak /
    // TallPine outer cells are checked before the cheaper inner box so
    // a big southern tree can shadow a small northern one.
    for dy in (3..=4i32).rev() {
        for dx in -2..=1i32 {
            let ax = x + dx;
            let ay = y + dy;
            let sp = tree_species(ax, ay, seed);
            if !matches!(sp, TreeSpecies::BigOak | TreeSpecies::TallPine) {
                continue;
            }
            let local_density = biome_params(cached_biome_at(ax, ay, seed)).tree;
            if !is_tree_anchor(ax, ay, seed, local_density) {
                continue;
            }
            for &(ox, oy, part) in tree_offsets(sp) {
                if ax + ox == x && ay + oy == y {
                    return Some(match part {
                        TreePart::Trunk => Tile::TreeTrunk,
                        TreePart::Canopy => Tile::TreeCanopy,
                    });
                }
            }
        }
    }
    for dy in (0..=2i32).rev() {
        for dx in -2..=1i32 {
            let ax = x + dx;
            let ay = y + dy;
            // dx=-2 only matters for BigOak / TallPine outer cells
            // skip it on the cheap path so we don't double-pay.
            if dx == -2 {
                let sp = tree_species(ax, ay, seed);
                if !matches!(sp, TreeSpecies::BigOak | TreeSpecies::TallPine) {
                    continue;
                }
            }
            let local_density = biome_params(cached_biome_at(ax, ay, seed)).tree;
            if !is_tree_anchor(ax, ay, seed, local_density) {
                continue;
            }
            let sp = tree_species(ax, ay, seed);
            for &(ox, oy, part) in tree_offsets(sp) {
                if ax + ox == x && ay + oy == y {
                    return Some(match part {
                        TreePart::Trunk => Tile::TreeTrunk,
                        TreePart::Canopy => Tile::TreeCanopy,
                    });
                }
            }
        }
    }
    None
}

/// Public wrapper for the internal anchor finder. App needs it to mark
/// the right tree as chopped from outside this module.
pub fn find_tree_anchor_pub(x: i32, y: i32, seed: u32) -> Option<(i32, i32)> {
    find_tree_anchor(x, y, seed).map(|(ax, ay, _, _)| (ax, ay))
}

/// Wood-yield multiplier for the tree at this cell. Bushes give half,
/// round trees baseline, pines half-again, village oaks double · bigger
/// trees, more logs.
pub fn tree_yield_mult_at(x: i32, y: i32, seed: u32) -> f32 {
    // Hand-placed village oaks have no procedural anchor; resolve them
    // first via the VILLAGE_OAKS list since they're the tallest trees in
    // the world and deserve the biggest payout.
    if village_oak_at(x, y).is_some() {
        return 2.0;
    }
    match find_tree_anchor(x, y, seed) {
        Some((_, _, TreeSpecies::Bush, _)) => 0.5,
        Some((_, _, TreeSpecies::Round, _)) => 1.0,
        Some((_, _, TreeSpecies::Pine, _)) => 1.5,
        Some((_, _, TreeSpecies::TallPine, _)) => 2.0,
        Some((_, _, TreeSpecies::BigOak, _)) => 2.5,
        None => 1.0,
    }
}

fn find_tree_anchor(x: i32, y: i32, seed: u32) -> Option<(i32, i32, TreeSpecies, TreePart)> {
    // Same southern-priority scan as tree_at · needed so the chop
    // lookup picks the same anchor the renderer drew.
    for dy in (3..=4i32).rev() {
        for dx in -2..=1i32 {
            let ax = x + dx;
            let ay = y + dy;
            let sp = tree_species(ax, ay, seed);
            if !matches!(sp, TreeSpecies::BigOak | TreeSpecies::TallPine) {
                continue;
            }
            let density = biome_params(cached_biome_at(ax, ay, seed)).tree;
            if !is_tree_anchor(ax, ay, seed, density) {
                continue;
            }
            for &(ox, oy, part) in tree_offsets(sp) {
                if ax + ox == x && ay + oy == y {
                    return Some((ax, ay, sp, part));
                }
            }
        }
    }
    for dy in (0..=2i32).rev() {
        for dx in -2..=1i32 {
            let ax = x + dx;
            let ay = y + dy;
            if dx == -2 {
                let sp = tree_species(ax, ay, seed);
                if !matches!(sp, TreeSpecies::BigOak | TreeSpecies::TallPine) {
                    continue;
                }
            }
            let density = biome_params(cached_biome_at(ax, ay, seed)).tree;
            if !is_tree_anchor(ax, ay, seed, density) {
                continue;
            }
            let sp = tree_species(ax, ay, seed);
            for &(ox, oy, part) in tree_offsets(sp) {
                if ax + ox == x && ay + oy == y {
                    return Some((ax, ay, sp, part));
                }
            }
        }
    }
    None
}

/// Bounds of the hand-placed home village, as one definition.
///
/// These used to be written out in two places with different numbers.
/// The exclusion that keeps procedural villages away was authored when
/// the home village ended at y -5 and tested `ax.abs() < 100 && ay >
/// -40`, which was ample then. When the village was rebuilt as a square
/// reaching y -62, the exclusion was not updated, so any anchor between
/// y -62 and -40 passed it and a procedural village generated inside
/// the city.
pub const HOME_HALF_W: i32 = 33;
pub const HOME_Y0: i32 = -62;
pub const HOME_Y1: i32 = 5;

fn in_village_zone(x: i32, y: i32) -> bool {
    x.abs() <= HOME_HALF_W && (HOME_Y0..=HOME_Y1).contains(&y)
}

// procedural village system: coarse grid of anchors, three village kinds.
// Origin village is hand-coded (the "Home Village"); procedural villages
// spawn far enough away to avoid colliding with it.

/// Home-village plaza coords for the Sewer manhole. Picked to sit on a
/// path cell south-east of the well so it's noticeable but doesn't block
/// any standard movement lane.
pub const SEWER_PORTAL_XY: (i32, i32) = (7, 3);
/// Open-ocean coords for the Wreckage portal. Deep past the southern
/// pier tip (pier ends at y=12); requires a boat to reach.
pub const WRECKAGE_PORTAL_XY: (i32, i32) = (0, 22);

const PV_CELL_W: i32 = 160;
const PV_CELL_H: i32 = 80;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VillageKind {
    Hamlet,
    Town,
    Floating,
}

#[derive(Clone, Copy)]
pub struct PVillage {
    pub ax: i32,
    pub ay: i32,
    pub kind: VillageKind,
    pub hash: u32,
}

const CONSONANTS: &[char] = &[
    'b', 'c', 'd', 'f', 'g', 'h', 'j', 'k', 'l', 'm', 'n', 'p', 'r', 's', 't', 'v', 'w', 'z',
];
const VOWELS: &[char] = &['a', 'e', 'i', 'o', 'u'];

/// Village/biome name at the given world coords. Returns the home village
/// name when inside the origin village zone, else a procedural village name,
/// else None (caller can fall back to biome).
pub fn location_name_at(x: i32, y: i32, seed: u32) -> Option<String> {
    if in_village_zone(x, y) {
        return Some("Home Village".to_string());
    }
    village_anchor_for(x, y, seed).map(|v| village_name(v.hash))
}

/// Generates a name like "Karovi" or "Telosa" from the anchor hash.
pub fn village_name(h: u32) -> String {
    let syllables = 2 + ((h >> 28) % 2); // 2 or 3 syllables
    let mut s = String::with_capacity(7);
    let mut x = h;
    for i in 0..syllables {
        let c = CONSONANTS[(x as usize) % CONSONANTS.len()];
        x = x.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        let v = VOWELS[(x as usize) % VOWELS.len()];
        x = x.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        if i == 0 {
            s.push(c.to_ascii_uppercase());
        } else {
            s.push(c);
        }
        s.push(v);
    }
    s
}

/// All village anchors whose footprints touch the rectangle defined by
/// (cx_min..=cx_max, cy_min..=cy_max) of world coordinates.
pub fn villages_in_rect(x0: i32, y0: i32, x1: i32, y1: i32, seed: u32) -> Vec<PVillage> {
    let cx_min = x0.div_euclid(PV_CELL_W) - 1;
    let cx_max = x1.div_euclid(PV_CELL_W) + 1;
    let cy_min = y0.div_euclid(PV_CELL_H) - 1;
    let cy_max = y1.div_euclid(PV_CELL_H) + 1;
    let mut out = Vec::new();
    for ccy in cy_min..=cy_max {
        for ccx in cx_min..=cx_max {
            if let Some(v) = village_in_cell(ccx, ccy, seed) {
                out.push(v);
            }
        }
    }
    out
}

/// Static curio pools per dimension. Each entry is (id, glyph, rgb).
/// Density is gated by `curio_at` (1-in-~700 hash hit). Players see them
/// as standout cells against the floor; `x` while facing one reads the
/// flavor text from `inspect.json` (key `curio:<id>`). User writes the
/// prose; engine just places the objects.
/// (id, glyph_string, rgb_color). `glyph_string` is 1-N pure-ASCII chars
/// · single chars for tiny objects, multi-char ASCII art for richer
/// constructions (anchors / sarcophagi / chains / etc). The string's
/// length defines the curio's horizontal footprint.
type CurioEntry = (&'static str, &'static str, (u8, u8, u8));

/// Hard cap on curio width. `curio_at` scans up to this many cells
/// westward to find an anchor whose footprint covers the queried cell,
/// so this directly drives the render hot-path cost. Keep small.
const MAX_CURIO_WIDTH: i32 = 5;

const CURIOS_SURFACE: &[CurioEntry] = &[
    ("driftwood", "~/~", (160, 130, 90)),
    ("seaglass", "<*>", (140, 210, 200)),
    ("rusted-reel", "[O]", (140, 80, 50)),
    ("cairn", "/A\\", (170, 165, 150)),
    ("broken-buoy", "(o)", (220, 150, 80)),
    ("memorial-stone", "[+]", (180, 175, 165)),
    ("crow-feather", "v", (60, 55, 70)),
    ("salt-crust", ".:.", (220, 220, 230)),
];

const CURIOS_MINES: &[CurioEntry] = &[
    ("rust-helmet", "(h)", (110, 80, 55)),
    ("broken-pick", "/=,", (140, 130, 110)),
    ("coal-heap", ":.:", (40, 35, 40)),
    ("buried-lantern", "(*)", (220, 190, 90)),
    ("skeleton-bits", "x:x", (220, 215, 200)),
    ("tally-marks", "||/", (150, 145, 130)),
    ("mineshaft-sign", "[T]", (180, 140, 90)),
];

const CURIOS_ATLANTIS: &[CurioEntry] = &[
    ("sunken-statue", "(@)", (180, 200, 215)),
    ("ancient-amphora", "[=]", (190, 165, 110)),
    ("pearl-bed", "oOo", (240, 235, 215)),
    ("whale-bone", "<_>", (230, 225, 210)),
    ("coral-skull", "@^@", (240, 180, 175)),
    ("sea-shrine", "/^\\", (170, 200, 210)),
    ("ship-anchor", "+|+", (130, 140, 150)),
];

const CURIOS_INFERNO: &[CurioEntry] = &[
    ("obsidian-shard", "<*>", (40, 35, 45)),
    ("bone-pile", "x:x", (220, 200, 170)),
    ("brimstone-vent", "(*)", (240, 200, 90)),
    ("charred-banner", "|=|", (180, 90, 50)),
    ("lava-glass", "*o*", (255, 130, 60)),
    ("rusted-chain", "===", (150, 90, 55)),
];

const CURIOS_SEWER: &[CurioEntry] = &[
    ("broken-crate", "[=]", (140, 110, 75)),
    ("rat-skull", "<x>", (200, 195, 180)),
    ("pipe-fragment", "(o)", (110, 100, 90)),
    ("coin-pile", "$$$", (220, 200, 120)),
    ("graffiti-slab", "#%#", (130, 150, 110)),
    ("soggy-paper", ":._:", (160, 150, 130)),
];

const CURIOS_HOTSPRING: &[CurioEntry] = &[
    ("bath-stone", "(O)", (200, 200, 210)),
    ("mineral-cake", "(.)", (240, 220, 180)),
    ("bamboo-basin", "{=}", (160, 180, 120)),
    ("offering-bowl", "(_)", (220, 200, 170)),
    ("steam-shrine", "/^\\", (210, 220, 230)),
];

const CURIOS_PYRAMID: &[CurioEntry] = &[
    ("sand-sarcophagus", "[==]", (210, 180, 110)),
    ("hieroglyph-slab", "#=#", (220, 195, 140)),
    ("broken-urn", "_/_", (180, 145, 95)),
    ("keystone", "<O>", (230, 200, 145)),
    ("mummy-wrap", "~~~", (215, 200, 170)),
    ("scarab-husk", "<@>", (90, 130, 70)),
];

const CURIOS_SWAMPCAVE: &[CurioEntry] = &[
    ("bog-bone", "x_x", (200, 190, 170)),
    ("sunken-log", "====", (90, 75, 55)),
    ("swamp-totem", "[I]", (110, 90, 70)),
    ("mossy-stone", "(o)", (110, 140, 80)),
    ("witch-bundle", ":~:", (140, 110, 130)),
];

const CURIOS_BOGCATHEDRAL: &[CurioEntry] = &[
    ("toppled-candle", "_|_", (220, 200, 150)),
    ("stained-glass", "<#>", (170, 130, 200)),
    ("reliquary", "[+]", (200, 180, 220)),
    ("wax-pool", "(_)", (230, 215, 165)),
    ("cracked-pew", "===", (110, 90, 75)),
    ("hymnal-scrap", "_._", (180, 170, 160)),
];

const CURIOS_MIRRORLAKE: &[CurioEntry] = &[
    ("polished-stone", "(O)", (220, 230, 240)),
    ("silver-coin", "(o)", (220, 225, 230)),
    ("glass-shard", "/*\\", (180, 210, 230)),
    ("mirror-frame", "[ ]", (190, 200, 220)),
    ("reflection-pool", "[o]", (210, 225, 240)),
];

const CURIOS_ICESHELF: &[CurioEntry] = &[
    ("frozen-fish", "<o>", (180, 210, 240)),
    ("ice-pick", "Y|.", (220, 230, 240)),
    ("frost-flower", "*.*", (220, 235, 250)),
    ("snowdrift-cairn", "/A\\", (240, 245, 250)),
    ("walrus-tusk", "/|\\", (230, 215, 190)),
];

const CURIOS_WRECKAGE: &[CurioEntry] = &[
    ("ship-bell", "(B)", (200, 170, 90)),
    ("porthole", "(o)", (160, 180, 190)),
    ("figurehead", "[+]", (180, 140, 95)),
    ("wave-worn-chest", "[_]", (130, 100, 75)),
    ("rotted-rigging", "~~~", (140, 130, 110)),
    ("captain-skull", "<X>", (220, 215, 200)),
];

const CURIOS_CRATER: &[CurioEntry] = &[
    ("star-iron", "*o*", (220, 220, 255)),
    ("impact-glass", "<*>", (180, 200, 240)),
    ("meteor-fragment", ".o.", (160, 130, 200)),
    ("cosmic-sigil", "[+]", (220, 180, 255)),
    ("crystal-bloom", "/^\\", (200, 220, 255)),
];

const CURIOS_COLOSSEUM: &[CurioEntry] = &[
    ("cracked-column", "|||", (220, 215, 200)),
    ("gladiator-helm", "(h)", (190, 170, 130)),
    ("marble-bust", "[O]", (235, 230, 215)),
    ("worn-trophy", "[Y]", (200, 175, 120)),
    ("banner-pole", "_|_", (180, 60, 60)),
];

const CURIOS_ALLBLUE: &[CurioEntry] = &[
    ("mystery-jelly", "(@)", (140, 200, 230)),
    ("lost-lantern", "(*)", (220, 200, 120)),
    ("empty-bottle", "_U_", (160, 200, 220)),
    ("single-sandal", "[_]", (200, 170, 130)),
    ("apex-fang", "/V\\", (240, 230, 220)),
];

fn curio_pool_for(dim: Dimension) -> &'static [CurioEntry] {
    match dim {
        Dimension::Surface => CURIOS_SURFACE,
        Dimension::Mines => CURIOS_MINES,
        Dimension::Atlantis => CURIOS_ATLANTIS,
        Dimension::Inferno => CURIOS_INFERNO,
        Dimension::Sewer => CURIOS_SEWER,
        Dimension::HotSpring => CURIOS_HOTSPRING,
        Dimension::Pyramid => CURIOS_PYRAMID,
        Dimension::SwampCave => CURIOS_SWAMPCAVE,
        Dimension::BogCathedral => CURIOS_BOGCATHEDRAL,
        Dimension::MirrorLake => CURIOS_MIRRORLAKE,
        Dimension::Iceshelf => CURIOS_ICESHELF,
        Dimension::Wreckage => CURIOS_WRECKAGE,
        Dimension::Crater => CURIOS_CRATER,
        Dimension::Colosseum => CURIOS_COLOSSEUM,
        Dimension::AllBlue => CURIOS_ALLBLUE,
        // Lakebed shares the cave-flavour curio pool with the Mines until
        // it gets its own lore drops.
        Dimension::Lakebed => CURIOS_MINES,
        // Mountain cave reuses the Iceshelf pool · both are cold-cave
        // flavoured until a dedicated lore drop list is authored.
        Dimension::MountainCave => CURIOS_ICESHELF,
    }
}

/// Anchor check · returns the curio whose footprint *begins* at (x, y).
/// Density: 1 in 5000 cells. Calibrated so a typical ~5600-cell viewport
/// surfaces ~1 curio at a time on screen · rare enough that finding one
/// feels like a discovery, not background clutter.
fn curio_anchor_at(x: i32, y: i32, dim: Dimension, seed: u32) -> Option<&'static CurioEntry> {
    let h = hash2(
        x,
        y,
        seed.wrapping_add(0xC0_71_05_03) ^ (dim as u32).wrapping_mul(0x9E37_79B1),
    );
    if h % 5000 != 31 {
        return None;
    }
    let pool = curio_pool_for(dim);
    if pool.is_empty() {
        return None;
    }
    Some(&pool[(h as usize / 5000) % pool.len()])
}

/// Returns Some((entry, char_index)) when (x, y) is part of any curio's
/// horizontal footprint. Scans up to `MAX_CURIO_WIDTH` cells westward
/// for an anchor whose width covers (x, y). The char index lets the
/// renderer pick the correct character of the curio's multi-char glyph
/// string.
pub fn curio_at(x: i32, y: i32, dim: Dimension, seed: u32) -> Option<(&'static CurioEntry, usize)> {
    for k in 0..MAX_CURIO_WIDTH {
        if let Some(entry) = curio_anchor_at(x - k, y, dim, seed) {
            let w = entry.1.chars().count() as i32;
            if k < w {
                return Some((entry, k as usize));
            }
        }
    }
    None
}

/// Cooking pot tile: anchored one cell north of the Chef NPC so it
/// shows as a warm orange 'O' atop the village paving right next to the
/// chef. Interacting with `f` opens the cookbook menu directly.
///
/// The chef now stands on the market square rather than off the end of
/// the old terrace: a cook selling hot food is market furniture, and
/// the square is where the crowd is.
pub fn cooking_pot_at(x: i32, y: i32) -> Option<Tile> {
    const CHEF: (i32, i32) = (-10, -27);
    if (x, y) == (CHEF.0, CHEF.1 - 1) {
        return Some(Tile::CookingPot);
    }
    None
}

/// Bait Bench tile: anchored one cell north of the Old Angler at (-4, -1)
/// so `f` from the south opens the lure-crafting menu.
pub fn bait_bench_at(x: i32, y: i32) -> Option<Tile> {
    const ANGLER: (i32, i32) = (-4, -1);
    if (x, y) == (ANGLER.0, ANGLER.1 - 1) {
        return Some(Tile::BaitBench);
    }
    None
}

/// Smelter / Forge tile placement: one of each is anchored to every
/// Blacksmith NPC (static home-village smith + every procedural village's
/// templated smith). The smelter sits one cell north of the smith, the
/// forge one cell south. `f` on either opens the matching minigame.
pub fn blacksmith_station_at(x: i32, y: i32, seed: u32) -> Option<Tile> {
    // Static home-village smith, on the high street directly in front
    // of the smithy's door. Cheapest check first.
    const HOME_SMITH: (i32, i32) = (-17, 1);
    if (x, y) == (HOME_SMITH.0, HOME_SMITH.1 - 1) {
        return Some(Tile::Smelter);
    }
    if (x, y) == (HOME_SMITH.0, HOME_SMITH.1 + 1) {
        return Some(Tile::Forge);
    }
    // Proc-village smelter/forge sit at smith.y ± 1, and proc village
    // anchors are constrained to `ay <= -8`. So smelter.y <= -9 and
    // forge.y <= -7. If y > -7 there's no chance of a proc station
    // skip the expensive village_anchor_for call entirely. This is
    // hit once per tile per frame, so the early-out matters.
    if y > -7 {
        return None;
    }
    if let Some(v) = village_anchor_for(x, y, seed) {
        let smith = (v.ax + 3, v.ay);
        if (x, y) == (smith.0, smith.1 - 1) {
            return Some(Tile::Smelter);
        }
        if (x, y) == (smith.0, smith.1 + 1) {
            return Some(Tile::Forge);
        }
    }
    None
}

/// Resolve which procedural-village merchant (if any) stands at this
/// world cell. Returns the template id. Each procedural village hosts
/// one blacksmith east of the well, one fishmonger west, and one
/// archeologist south · all on the central paths so the player can walk
/// up and press `f`.
pub fn proc_village_merchant_id_at(x: i32, y: i32, seed: u32) -> Option<&'static str> {
    // Proc village anchors sit at ay <= -8. Merchants stand within 3
    // cells of the anchor, so y > -5 can't host any of them · skip the
    // expensive village_anchor_for lookup in that band.
    if y > -5 {
        return None;
    }
    let v = village_anchor_for(x, y, seed)?;
    if (x, y) == (v.ax + 3, v.ay) {
        return Some("blacksmith-template");
    }
    if (x, y) == (v.ax - 3, v.ay) {
        return Some("fishmonger-template");
    }
    if (x, y) == (v.ax, v.ay + 3) {
        return Some("archeologist-template");
    }
    None
}


/// Half-extents of the ground a settlement actually occupies, as
/// opposed to the gate its tile query answers inside. Used to decide
/// whether two of them are standing in each other.
fn village_extent(kind: VillageKind, h: u32) -> (i32, i32) {
    match kind {
        VillageKind::Hamlet => (HAMLET_RING_W, HAMLET_RING_H),
        VillageKind::Town => town_half_extents(h),
        // The lake village's forced water is 80 by 32 with a warped
        // shore, and the piers reach most of the way across it.
        VillageKind::Floating => (80, 34),
    }
}

/// The settlement rolled for anchor cell `(ccx, ccy)`, before any
/// neighbour has a say.
fn village_roll(ccx: i32, ccy: i32, seed: u32) -> Option<PVillage> {
    let h = hash2(ccx, ccy, seed.wrapping_add(0xC17F_C17F));
    if h % 3 != 0 {
        return None;
    }
    let ox = ((h >> 4) as i32).rem_euclid(PV_CELL_W);
    let oy = ((h >> 12) as i32).rem_euclid(PV_CELL_H);
    let ax = ccx * PV_CELL_W + ox;
    let ay = ccy * PV_CELL_H + oy;
    if ay > -8 {
        return None; // out to sea
    }
    let kind = match (h >> 24) % 10 {
        0..=4 => VillageKind::Hamlet,
        5..=7 => VillageKind::Town,
        _ => VillageKind::Floating,
    };
    // Keep clear of the home village, measured against its actual
    // bounds and this settlement's own extent rather than against two
    // numbers that have to be remembered. The pair this replaces was
    // written for a home village ending at y -5 and silently stopped
    // covering it when the village was rebuilt reaching y -62.
    const CLEAR: i32 = 14;
    let (rx, ry) = village_extent(kind, h);
    if ax.abs() <= HOME_HALF_W + rx + CLEAR
        && ay - ry <= HOME_Y1 + CLEAR
        && ay + ry >= HOME_Y0 - CLEAR
    {
        return None;
    }
    Some(PVillage {
        ax,
        ay,
        kind,
        hash: h,
    })
}

/// The settlement in anchor cell `(ccx, ccy)`, with overlaps resolved.
///
/// Anchors are rolled anywhere inside a 160x80 cell, so two in
/// neighbouring cells can end up a handful of tiles apart, and a huge
/// town reaches 44 cells. Before the tile query composed every
/// settlement whose gate covered a cell, the collision was merely
/// invisible: whichever was found first won and the other simply did
/// not exist over the shared ground. Composed, it is a castle wall
/// marching through the middle of another town and cutting it in half.
///
/// So when two settlements stand in each other, the one with the larger
/// hash keeps its ground. The comparison is on the raw roll and never on
/// the resolved answer, so it cannot recurse and both sides agree.
fn village_in_cell(ccx: i32, ccy: i32, seed: u32) -> Option<PVillage> {
    let key = pack_xy(ccx, ccy);
    let idx = cache_index(key) & (VCELL_CACHE_SIZE - 1);
    VCELL_CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if c[idx].key == key && c[idx].seed == seed {
            return c[idx].v;
        }
        let v = village_in_cell_uncached(ccx, ccy, seed);
        c[idx] = VCellSlot { key, seed, v };
        v
    })
}

fn village_in_cell_uncached(ccx: i32, ccy: i32, seed: u32) -> Option<PVillage> {
    let v = village_roll(ccx, ccy, seed)?;
    let (rx, ry) = village_extent(v.kind, v.hash);
    for dcy in -1..=1 {
        for dcx in -1..=1 {
            if (dcx, dcy) == (0, 0) {
                continue;
            }
            let Some(o) = village_roll(ccx + dcx, ccy + dcy, seed) else {
                continue;
            };
            if (o.hash, o.ax, o.ay) <= (v.hash, v.ax, v.ay) {
                continue;
            }
            let (ox, oy) = village_extent(o.kind, o.hash);
            if (o.ax - v.ax).abs() <= rx + ox + 4 && (o.ay - v.ay).abs() <= ry + oy + 4 {
                return None;
            }
        }
    }
    Some(v)
}

/// Every settlement whose gate reaches `(x, y)`, in the sweep's own
/// order. `village_anchor_for` is this with the first answer taken.
fn village_anchors_for(
    x: i32,
    y: i32,
    seed: u32,
    out: &mut [Option<PVillage>; 9],
) -> usize {
    if y > 38 {
        return 0;
    }
    let cx = x.div_euclid(PV_CELL_W);
    let cy = y.div_euclid(PV_CELL_H);
    let mut n = 0;
    for dcy in -1..=1 {
        for dcx in -1..=1 {
            let Some(v) = village_in_cell(cx + dcx, cy + dcy, seed) else {
                continue;
            };
            if (x - v.ax).abs() <= village_gate(v.kind, v.hash)
                && (y - v.ay).abs() <= village_gate(v.kind, v.hash)
            {
                out[n] = Some(v);
                n += 1;
            }
        }
    }
    n
}

/// How far out from its anchor a settlement's tile query can answer.
/// Wider than the settlement itself, because the lake village's piers
/// fan a long way out over the water.
fn village_gate(kind: VillageKind, h: u32) -> i32 {
    match kind {
        VillageKind::Hamlet => 22,
        VillageKind::Town => {
            let (hw, hh) = town_half_extents(h);
            hw.max(hh) + 4
        }
        VillageKind::Floating => 60,
    }
}

fn village_anchor_for(x: i32, y: i32, seed: u32) -> Option<PVillage> {
    let mut out = [None; 9];
    let n = village_anchors_for(x, y, seed, &mut out);
    out[..n].iter().flatten().next().copied()
}

fn procedural_village_tile(x: i32, y: i32, seed: u32) -> Option<Tile> {
    // Every settlement whose gate reaches this cell gets asked, not just
    // the first one found. Village gates overlap - a lake village has a
    // 60-cell reach and a huge town 46 - and taking only the first match
    // meant the loser's layout silently vanished inside the winner's
    // gate: a town overlapping a lake village had its whole east end
    // served as open water, buildings and rampart and all.
    let mut out = [None; 9];
    let n = village_anchors_for(x, y, seed, &mut out);
    for v in out[..n].iter().flatten() {
        let dx = x - v.ax;
        let dy = y - v.ay;
        let t = match v.kind {
            VillageKind::Hamlet => hamlet_tile(dx, dy, v.hash, v.ax, v.ay, seed),
            VillageKind::Town => town_tile(dx, dy, v.hash, v.ax, v.ay, seed),
            VillageKind::Floating => floating_tile(dx, dy, v.hash),
        };
        if t.is_some() {
            return t;
        }
    }
    None
}

/// Town footprint half-width / half-height. Picked from the village
/// hash so each town has its own size · small ones are ~24 wide, big
/// ones up to ~70 wide. The walled rectangle uses these as the inner
/// extent; the wall row sits one tile beyond.
fn town_half_extents(vhash: u32) -> (i32, i32) {
    // 5 size buckets · tuned so the largest comfortably hosts 15-20
    // procedural houses while staying inside the village radius gate.
    // Sized to the slot grid rather than to round numbers. A footprint
    // sits inside a 10x7 slot and needs a cell of doorstep in front of
    // it, so a town less than about sixteen by ten has rows and columns
    // of slots that nothing can stand in, and the smallest bucket used
    // to come out with one or two houses in it or none at all.
    let (hw, hh) = match (vhash >> 18) % 5 {
        0 => (16, 10), // small
        1 => (22, 12),
        2 => (28, 16), // medium
        3 => (36, 19),
        _ => (44, 23), // huge
    };
    (hw, hh)
}

/// House slot grid for procedural settlements. Slot dimensions chosen so
/// the largest footprint (8x5) fits with a one-cell gap on each side,
/// leaving room for paths.
const HOUSE_SLOT_W: i32 = 10;
const HOUSE_SLOT_H: i32 = 7;

// ---- settlement buildings --------------------------------------------
//
// A settlement is planned once, as a list of buildings, and the per-tile
// query then reads that plan back. The older code rolled a footprint
// inside the per-tile call, which the player could see going wrong in
// two ways. The roll never asked whether the plan was clipped, so a
// footprint that ran into the reserved cross-paths or into the town wall
// lost those columns and left a partial house standing - and the iso
// renderer, which recovers a rectangle by walking the roof course, then
// recovered the wrong rectangle and roofed the house crooked. Nor did
// anything ask whether the ground under the plan was dry, so towns built
// over their own ponds.
//
// Planning the town up front also happens to be the only way to hold a
// quota - a quarter of a city is a special building - without a global
// counter, which the determinism rules forbid.

/// What a settlement building is.
///
/// One enum drives both the tile mask the generator writes and the
/// silhouette the isometric renderer raises, so the two can never
/// disagree about what a building is. Collision, the 2D glyph view and
/// the door logic all read the tiles; only the look reads the kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuildKind {
    // ---- regular housing ----
    /// Plain rectangle under a pitched roof.
    Cottage,
    /// Rectangle with a bite out of one back corner, two ridges meeting
    /// over the elbow.
    LHouse,
    /// Taller walls, a string course between the floors, steeper roof.
    TwoStorey,
    /// Deliberately crude: low daub walls, a shaggy thatch, no chimney.
    DirtHut,
    /// C-shaped range round an open courtyard with a bath in it. The
    /// courtyard is outdoor ground the player walks into, so the bath is
    /// a thing you can stand next to rather than interior content.
    Roman,
    // ---- trade ----
    /// Flat roof behind a parapet, forge stack, no pitch at all.
    Blacksmith,
    /// Thatched box on driven posts over water, reached by a jetty.
    FishersHut,
    // ---- special ----
    /// Tall west tower with a spire, long low nave behind it.
    Church,
    /// Squat blockhouse, a storey of blind wall above the eave, barred
    /// slits instead of windows.
    Prison,
    /// Tapering round tower with a lantern and a gallery.
    Lighthouse,
    /// Long shed, one huge cart door, roof vents.
    Warehouse,
    /// Open arcade of piers carrying a wide hipped roof.
    MarketHall,
    /// Narrow stone tower with a battlement.
    Watchtower,
    /// Round tower with a cap and four sails.
    Mill,
    /// Gable end open to the water, slipway running out of it.
    Boathouse,
    /// Two storeys with the upper one jettied out over the street, and a
    /// sign on a bracket.
    Tavern,
    /// Stone plinth under a small canopy on four posts.
    Shrine,
    // ---- the fishing trade -------------------------------------------
    //
    // Two kinds rather than one, because a shop and a school are
    // different buildings, but they share a blue roof so the player can
    // pick the fishing trade out of a street at a glance. The door tile
    // is not what makes one: `DoorSchool` is also a church's door, so a
    // school has to be a kind of its own or the renderer is guessing.
    /// Jettied shop front under a blue roof, a rod and a hanging fish on
    /// a bracket over the door, rods racked against the wall.
    RodShop,
    /// Blue-roofed hall with a lantern over the entrance and a fishing
    /// rod the length of the ridge standing over it, line and float
    /// hanging off the tip. The one building in the village meant to be
    /// recognised from the far side of the square.
    FishingSchool,
}

impl BuildKind {
    /// Counts toward the "at least a quarter of a city" floor. Roman
    /// houses and the smithy are ordinary fabric of a town, and the
    /// fisherman's hut belongs to a pond rather than to the street
    /// grid, so all three sit outside the numerator.
    pub fn is_special(self) -> bool {
        use BuildKind::*;
        !matches!(
            self,
            Cottage | LHouse | TwoStorey | DirtHut | Roman | Blacksmith | FishersHut
        )
    }

    /// Candidate footprints, widest first, so a slot that is partly wet
    /// or partly clipped can shrink instead of standing empty.
    fn foots(self) -> &'static [(i32, i32)] {
        use BuildKind::*;
        match self {
            Cottage => &[(8, 5), (7, 4), (6, 4), (5, 3), (4, 3)],
            LHouse => &[(8, 5), (7, 5), (6, 4)],
            TwoStorey => &[(6, 4), (5, 4), (5, 3), (4, 3)],
            DirtHut => &[(4, 3), (3, 3)],
            // The courtyard needs a clear column from the street
            // entrance to the house door plus room for the bath beside
            // it, which does not fit under seven cells of width.
            Roman => &[(8, 5), (7, 5)],
            Blacksmith => &[(6, 4), (5, 3)],
            FishersHut => &[(3, 3)],
            Church => &[(8, 5), (7, 4)],
            Prison => &[(7, 5), (6, 4)],
            Lighthouse => &[(3, 3)],
            Warehouse => &[(8, 4), (7, 4), (6, 3)],
            MarketHall => &[(8, 5), (7, 4)],
            Watchtower => &[(3, 3)],
            Mill => &[(4, 4), (3, 3)],
            Boathouse => &[(6, 4), (5, 3)],
            Tavern => &[(7, 4), (6, 4), (5, 3)],
            Shrine => &[(3, 3)],
            RodShop => &[(7, 5), (6, 4), (5, 3)],
            // The rod on the ridge is as long as the ridge, so the
            // school needs a roof worth standing one on.
            FishingSchool => &[(8, 5), (7, 5), (6, 4)],
        }
    }
}

/// One planned building, in world cells.
///
/// `x0..=x1`, `y0..=y1` is the bounding box; the mask in `build_tile`
/// decides which of those cells the building actually occupies. `key`
/// seeds every roll the renderer makes about this building, so it keeps
/// its shape between frames and between runs.
#[derive(Clone, Copy, Debug)]
pub struct Build {
    pub kind: BuildKind,
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
    pub door: (i32, i32),
    pub door_tile: Tile,
    pub key: u32,
    /// Shape variant: which back corner an L loses, which end a church
    /// puts its tower on, which way a boathouse faces.
    pub var: u32,
}

impl Build {
    pub fn w(&self) -> i32 {
        self.x1 - self.x0 + 1
    }
    pub fn h(&self) -> i32 {
        self.y1 - self.y0 + 1
    }
    fn contains(&self, x: i32, y: i32) -> bool {
        (self.x0..=self.x1).contains(&x) && (self.y0..=self.y1).contains(&y)
    }
}

/// The notch an L-shaped house loses, as `(x0, y0, x1, y1)` inclusive
/// local offsets, or `None` for every other kind. Shared by the tile
/// mask and the renderer so the roof covers exactly what is built.
pub fn l_notch(b: &Build) -> Option<(i32, i32, i32, i32)> {
    if b.kind != BuildKind::LHouse {
        return None;
    }
    let (w, h) = (b.w(), b.h());
    // Always a *back* corner. The front row carries the door and the
    // renderer puts the main ridge along it, so biting the front would
    // have to move both.
    let nw = (w / 3).max(2);
    let nh = (h / 2).max(1);
    if b.var & 1 == 0 {
        Some((0, 0, nw - 1, nh - 1))
    } else {
        Some((w - nw, 0, w - 1, nh - 1))
    }
}

/// The courtyard of a Roman house, as inclusive local offsets, plus the
/// bath inside it. The ranges are one cell of masonry wide on the north
/// (which is two deep, because the house door goes in its inner face),
/// so a seven-wide plan leaves a five by two court.
fn roman_court(b: &Build) -> ((i32, i32, i32, i32), (i32, i32, i32, i32)) {
    let (w, h) = (b.w(), b.h());
    let court = (1, 2, w - 2, h - 2);
    // Bath against the west range, clear of the column the door and the
    // street entrance share, so the way in is never blocked.
    let bath = (1, 2, 2, h - 2);
    (court, bath)
}

/// Where the piers of a market hall's arcade stand, as inclusive local
/// offsets into its plan.
///
/// Shared by the tile mask and the renderer, because an arcade is the
/// one building whose walls are mostly holes: if the two disagreed the
/// player would walk through a column or bump into open air.
///
/// Perimeter only, and the bays between piers are two or three cells
/// wide. Narrower than that and a bay is a slot rather than a way in;
/// wider and the roof has nothing under it where the eye expects
/// support.
pub fn market_pier(b: &Build, ix: i32, iy: i32) -> bool {
    let (w, h) = (b.w(), b.h());
    // Corners always, then an even split of what is left. Rounding
    // to nearest keeps the bays within a cell of each other, so the
    // arcade reads as a rhythm rather than as a mistake at one end.
    let on = |n: i32, i: i32| -> bool {
        let last = (n - 1).max(1);
        let bays = ((last * 2 + 3) / 5).max(1);
        (0..=bays).any(|k| (k * last * 2 + bays) / (2 * bays) == i)
    };
    ((iy == 0 || iy == h - 1) && on(w, ix)) || ((ix == 0 || ix == w - 1) && on(h, iy))
}

/// Which tile the generator writes at `(x, y)` for this building, or
/// `None` where the plan does not reach.
///
/// The convention the rest of the game reads is unchanged: the back row
/// is `Roof`, the door is where `Build::door` says, everything else
/// solid is `Wall`. Only the open parts are new: an L's notch, a Roman
/// court, and a market hall, which is all open but its piers.
pub fn build_tile(b: &Build, x: i32, y: i32) -> Option<Tile> {
    if !b.contains(x, y) {
        return None;
    }
    let (ix, iy) = (x - b.x0, y - b.y0);
    let (w, h) = (b.w(), b.h());
    if let Some((nx0, ny0, nx1, ny1)) = l_notch(b) {
        if (nx0..=nx1).contains(&ix) && (ny0..=ny1).contains(&iy) {
            return None;
        }
    }
    if b.kind == BuildKind::Roman {
        let ((cx0, cy0, cx1, cy1), (bx0, by0, bx1, by1)) = roman_court(b);
        let in_court = (cx0..=cx1).contains(&ix) && (cy0..=cy1).contains(&iy);
        if in_court {
            if (bx0..=bx1).contains(&ix) && (by0..=by1).contains(&iy) {
                return Some(Tile::BathWater);
            }
            return Some(Tile::Path);
        }
        // Street entrance: a gap in the front range on the door's own
        // column, so the player walks off the street into the court and
        // then north through the door.
        if iy == h - 1 && ix == b.door.0 - b.x0 {
            return Some(Tile::Path);
        }
    }
    if b.kind == BuildKind::MarketHall {
        // An arcade is a roof on piers and nothing else, so everything
        // that is not a pier is floor the player walks on. It used to
        // be solid wall under the whole footprint, which made the one
        // building at the centre of the square a closed box you could
        // not get into, and it has no door for the same reason: a hall
        // you walk into has nothing to open.
        //
        // The back course stays `Roof` where it is solid, because that
        // is the convention the renderer anchors a model on and the
        // corner cell is always a pier.
        if market_pier(b, ix, iy) {
            return Some(if iy == 0 { Tile::Roof } else { Tile::Wall });
        }
        return Some(Tile::Path);
    }
    if (x, y) == b.door {
        return Some(b.door_tile);
    }
    if iy == 0 {
        return Some(Tile::Roof);
    }
    let _ = w;
    Some(Tile::Wall)
}

/// Perimeter wall style. A settlement's wall says how big and how rich
/// it is, so the tier comes off the same size bucket the extents do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WallTier {
    /// Split logs driven upright, pointed tops, no two the same height.
    Palisade,
    /// Coursed stone with a pier every few cells and a coping band.
    Stone,
    /// Thick curtain, crenellated, with towers over the corners and
    /// along each run.
    Castle,
}

impl WallTier {
    /// How many cells deep the curtain runs, measured inward from the
    /// ring line. Piers and towers stand one cell deeper again.
    pub fn thickness(self) -> i32 {
        match self {
            WallTier::Palisade => 1,
            WallTier::Stone => 1,
            WallTier::Castle => 2,
        }
    }
    /// How tall the curtain is built, in tile units. The renderer reads
    /// this rather than `tile_look`, because a log fence and a castle
    /// curtain are the same `Tile::Wall` and have no business being the
    /// same height.
    pub fn curtain(self) -> f32 {
        match self {
            WallTier::Palisade => 1.44,
            WallTier::Stone => 1.62,
            WallTier::Castle => 2.15,
        }
    }
    /// How far above the curtain the wall-walk's parapet reaches: the
    /// coping the walk is laid on, plus the taller of the two parapets
    /// that fence it.
    ///
    /// The renderer builds the walk to this and throws the cell's shadow
    /// off it, so a merlon's shadow is as long as the merlon is tall and
    /// the two cannot drift apart. A palisade is the exception: its
    /// parapet is the row of driven stakes, which already stands above
    /// the curtain line, and its fighting platform hangs inside the
    /// stakes rather than on top of them.
    pub fn parapet(self) -> f32 {
        match self {
            WallTier::Palisade => 0.14,
            WallTier::Stone => 0.55,
            WallTier::Castle => 0.67,
        }
    }
    /// Cells between piers along a run.
    fn pier_step(self) -> i32 {
        match self {
            WallTier::Palisade => 7,
            WallTier::Stone => 6,
            WallTier::Castle => 5,
        }
    }
}

/// Which part of the perimeter a wall cell is. A wall that is one
/// extruded rectangle reads as a slab, so the generator writes the
/// structure into the tiles and the renderer builds piers, infill
/// panels and towers as different things.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WallPart {
    /// Infill between two piers.
    Panel,
    /// Pier or buttress, standing proud of the panels and taller.
    Pier,
    /// Watchtower, 3x3 and well above the curtain.
    Tower,
}

/// One cell of a settlement's perimeter, answered for the renderer.
///
/// The generator already decides this structure: `ring_wall_part` is
/// what says which cells are wall at all, so collision and geometry
/// are two readings of the same answer and cannot drift apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WallCell {
    pub tier: WallTier,
    pub part: WallPart,
    /// 0 on the outer face, growing inward through the thickness.
    pub depth: i32,
    /// How far along the run this cell sits. Crenellation and log
    /// spacing are keyed on this and not on the tile, so the pattern
    /// carries over a tile boundary instead of restarting at every one
    /// of them.
    pub along: i32,
    /// True where the run travels along world x.
    pub along_x: bool,
    /// Unit step out of the settlement, square to the run. A buttress
    /// has to stand on the face people see it from, and the generator
    /// is the only thing that knows which side of the wall is outside.
    pub out: (i32, i32),
    /// For `Tower`: the low corner of the turret's footprint in world
    /// cells, and its size. Only the cell at that corner raises the
    /// turret; the rest of the footprint builds nothing, or the thing
    /// comes out once per cell it stands on.
    pub tower: Option<(i32, i32, i32, i32)>,
}

impl WallCell {
    /// Everything this cell puts in the sky, including the pier head or
    /// the battlement that is stacked on the curtain rather than built
    /// into it. The renderer throws the shadow off this; the masonry
    /// itself only ever reaches `tier.curtain()`, so a run of it has
    /// one flat top and no seam where two tiles of unequal height meet.
    pub fn height(&self) -> f32 {
        let c = self.tier.curtain();
        // What a cell puts in the sky is the parapet fencing the walk,
        // not the stone the walk is laid on. A pier head rises past the
        // parapet by enough to read as a column from below.
        let w = self.tier.parapet();
        let head = if self.tier == WallTier::Palisade {
            0.32
        } else {
            0.24
        };
        match self.part {
            WallPart::Panel => c + w,
            WallPart::Pier => c + w + head,
            WallPart::Tower => c * 1.78 + 0.85,
        }
    }
}

/// Perimeter wall tier for a town, off the same bucket as its extents
/// so a huge town is never ringed by a garden fence.
fn town_wall_tier(vhash: u32) -> WallTier {
    match (vhash >> 18) % 5 {
        0 | 1 => WallTier::Palisade,
        2 | 3 => WallTier::Stone,
        _ => WallTier::Castle,
    }
}

/// Tower stations along a ring of half-extents `(hw, hh)`: the four
/// corners and the quarter points of each run. The quarter points are
/// deliberately not the midpoints, because the midpoints are where the
/// gates are and a tower there would seal the town.
fn tower_stations(hw: i32, hh: i32) -> [(i32, i32); 12] {
    let (qx, qy) = ((hw / 2).max(4), (hh / 2).max(4));
    [
        (-hw, -hh),
        (hw, -hh),
        (-hw, hh),
        (hw, hh),
        (-qx, -hh),
        (qx, -hh),
        (-qx, hh),
        (qx, hh),
        (-hw, -qy),
        (-hw, qy),
        (hw, -qy),
        (hw, qy),
    ]
}

/// Which part of a ring wall of half-extents `(hw, hh)` sits at the
/// settlement-local cell `(dx, dy)`, and how deep into the thickness it
/// is (0 on the outer face).
///
/// `gate` is the half-width of the opening left at each cardinal
/// midpoint. The opening is cut through the whole thickness and through
/// any tower that would have straddled it, so the cross-paths always
/// reach the outside.
fn ring_wall_part(
    dx: i32,
    dy: i32,
    hw: i32,
    hh: i32,
    tier: WallTier,
    gate: i32,
    towers: bool,
) -> Option<WallCell> {
    let tn = tier.thickness();
    let step = tier.pier_step();
    if towers {
        for (tx, ty) in tower_stations(hw, hh) {
            // A tower is 3x3 on the ring line. Never over a gate: the
            // stations avoid the midpoints, but a small ring could still
            // put a quarter point within reach of one.
            if (dx - tx).abs() <= 1 && (dy - ty).abs() <= 1 {
                let over_gate = (tx.abs() == hw && dy.abs() <= gate)
                    || (ty.abs() == hh && dx.abs() <= gate);
                if !over_gate {
                    return Some(WallCell {
                        tier,
                        part: WallPart::Tower,
                        depth: 0,
                        along: if ty.abs() == hh { dx } else { dy },
                        along_x: ty.abs() == hh,
                        out: if ty.abs() == hh {
                            (0, ty.signum())
                        } else {
                            (tx.signum(), 0)
                        },
                        tower: Some((tx - 1, ty - 1, 3, 3)),
                    });
                }
            }
        }
    }
    // Each run in turn: depth inward from its line, position along it.
    let runs = [
        (dy + hh, dx, hw, true, (0, -1)),
        (hh - dy, dx, hw, true, (0, 1)),
        (dx + hw, dy, hh, false, (-1, 0)),
        (hw - dx, dy, hh, false, (1, 0)),
    ];
    let mut best: Option<WallCell> = None;
    for (depth, along, along_max, along_x, out) in runs {
        if along.abs() > along_max || along.abs() <= gate || depth < 0 {
            continue;
        }
        let pier = along.abs() == along_max || (along.abs() % step == 0 && along.abs() > gate + 1);
        let lim = if pier { tn + 1 } else { tn };
        if depth >= lim {
            continue;
        }
        let cand = WallCell {
            tier,
            part: if pier { WallPart::Pier } else { WallPart::Panel },
            depth,
            along,
            along_x,
            out,
            tower: None,
        };
        // A corner cell is claimed by two runs; the pier wins so the
        // corner reads as one mass and not as two panels meeting.
        best = match best {
            Some(b) if b.part == WallPart::Pier => Some(WallCell {
                depth: b.depth.min(cand.depth),
                ..b
            }),
            _ => Some(cand),
        };
    }
    best
}

/// Turret footprints on the home village's hand-placed rampart, each
/// the low corner of a 2x2 block of cells.
///
/// Two cells rather than the procedural three, because this rampart is
/// two thick and no more: every cell listed here is already wall, so a
/// turret covers nothing the player could otherwise walk on and cannot
/// seal the village or stand in a gateway. `village_turrets_are_wall`
/// is the test that keeps that true.
// Spaced about eleven cells apart, which is close enough that each
// tower is in sight of its neighbours: the circuit is meant to read as
// something a guard walks, and a square ring of this size needs
// twenty-odd towers for that rather than the ten the old ribbon took.
const VILLAGE_TURRETS: &[(i32, i32)] = &[
    // The four corners.
    (WALL_L_OUT, WALL_TOP_EDGE),
    (WALL_R_IN, WALL_TOP_EDGE),
    (WALL_L_OUT, WALL_BOT_CAP),
    (WALL_R_IN, WALL_BOT_CAP),
    // Along the two long runs. Clear of the north gate at x -3..3 and
    // of the dock gap at x -3..4.
    (-24, WALL_TOP_SHADOW),
    (-12, WALL_TOP_SHADOW),
    (10, WALL_TOP_SHADOW),
    (22, WALL_TOP_SHADOW),
    (-24, WALL_BOT_CAP),
    (-12, WALL_BOT_CAP),
    (10, WALL_BOT_CAP),
    (22, WALL_BOT_CAP),
    // Down the two side runs, clear of the side gates at y -2..2.
    (WALL_L_OUT, -54),
    (WALL_L_OUT, -43),
    (WALL_L_OUT, -32),
    (WALL_L_OUT, -21),
    (WALL_L_OUT, -10),
    (WALL_R_IN, -54),
    (WALL_R_IN, -43),
    (WALL_R_IN, -32),
    (WALL_R_IN, -21),
    (WALL_R_IN, -10),
];

/// Perimeter wall at a world cell, for the renderer. `None` where the
/// cell is not part of a settlement's ring.
///
/// The home village's hand-placed rampart is read as `Castle`: it is
/// the largest settlement in the world and two cells thick all the way
/// round, so a curtain with turrets on it is what the layout already
/// describes. Its tiles are fixed and hand-tuned, so the piers and the
/// turrets are worked out from position and change nothing underfoot.
pub fn village_wall_at(x: i32, y: i32, seed: u32) -> Option<WallCell> {
    if in_village_zone(x, y) {
        village_perimeter(x, y)?;
        // Distance in from each of the four outer lines. The nearest
        // says which run the cell belongs to and how deep into that
        // run's thickness it is, which is what the battlement needs:
        // merlons go on the outer cell and the walk behind them.
        let (dn, ds) = (y - WALL_TOP_SHADOW, WALL_BOT_EDGE - y);
        let (dw, de) = (x - WALL_L_OUT, WALL_R_OUT - x);
        let along_x = dn.min(ds) <= dw.min(de);
        let depth = dn.min(ds).min(dw).min(de).max(0);
        let out = if along_x {
            (0, if dn <= ds { -1 } else { 1 })
        } else {
            (if dw <= de { -1 } else { 1 }, 0)
        };
        // Along the top and bottom runs the pier spacing is read off x,
        // down the sides off y.
        let along = if along_x { x } else { y };
        for &(tx, ty) in VILLAGE_TURRETS {
            if (x == tx || x == tx + 1) && (y == ty || y == ty + 1) {
                return Some(WallCell {
                    tier: WallTier::Castle,
                    part: WallPart::Tower,
                    depth: 0,
                    along,
                    along_x,
                    out,
                    tower: Some((tx, ty, 2, 2)),
                });
            }
        }
        let part = if along.rem_euclid(5) == 0 {
            WallPart::Pier
        } else {
            WallPart::Panel
        };
        return Some(WallCell {
            tier: WallTier::Castle,
            part,
            depth,
            along,
            along_x,
            out,
            tower: None,
        });
    }
    let v = village_anchor_for(x, y, seed)?;
    let (dx, dy) = (x - v.ax, y - v.ay);
    let cell = match v.kind {
        VillageKind::Town => {
            let (hw, hh) = town_half_extents(v.hash);
            let tier = town_wall_tier(v.hash);
            ring_wall_part(dx, dy, hw, hh, tier, 2, tier == WallTier::Castle)
        }
        VillageKind::Hamlet => ring_wall_part(
            dx,
            dy,
            HAMLET_RING_W,
            HAMLET_RING_H,
            WallTier::Palisade,
            1,
            false,
        ),
        VillageKind::Floating => None,
    }?;
    // Towers come out of the ring in settlement-local cells; the
    // renderer wants world ones.
    Some(WallCell {
        tower: cell.tower.map(|(tx, ty, w, h)| (v.ax + tx, v.ay + ty, w, h)),
        ..cell
    })
}

/// The clear stretch of wall-walk a cell belongs to: one guard's beat.
///
/// The walk on top of a rampart is not one loop. Every turret stands
/// proud of it and has to be walked round, and every gateway is a
/// stretch with no wall under it at all. A guard whose route ignored
/// either would stride through a tower or out over a gateway on
/// nothing, so the beat is whatever the two nearest of those leave.
///
/// Inclusive, and in the run's own `along` coordinate: the same one
/// `WallCell::along` reports, so the renderer can ask whether the
/// guard is over *this* cell by comparing integers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WallBeat {
    pub lo: i32,
    pub hi: i32,
}

impl WallBeat {
    /// Cells in the stretch.
    pub fn len(&self) -> i32 {
        self.hi - self.lo + 1
    }
}

/// The beat the wall-walk at this cell belongs to, or `None` where the
/// cell is not walk at all.
///
/// Towers answer `None`: a guard is drawn by the cell he stands over
/// and a turret cell draws the turret instead, so a beat that ran
/// through one would have nobody to draw its guard.
pub fn wall_beat_at(x: i32, y: i32, seed: u32) -> Option<WallBeat> {
    let rc = village_wall_at(x, y, seed)?;
    if rc.part == WallPart::Tower {
        return None;
    }
    let a = rc.along;
    // Start from the run's two ends and bring them in. `cut` takes an
    // inclusive blocked interval and keeps whichever side of `a` it
    // falls on, which is all a bracket needs: the nearest blocked cell
    // below and the nearest above.
    let (mut lo, mut hi) = if in_village_zone(x, y) {
        // The inner line of each pair of corners, not the outer one.
        // The north run's outer row is a cell shorter at both ends
        // than its inner row, and a beat that ran to the outer row's
        // end would reach a cell where only one of the two courses
        // exists. Both corners are turrets in any case, so nothing is
        // lost by stopping at the shorter of the two.
        if rc.along_x {
            (WALL_L_IN, WALL_R_IN)
        } else {
            (WALL_TOP_EDGE, WALL_BOT_CAP)
        }
    } else {
        let v = village_anchor_for(x, y, seed)?;
        let (hw, hh) = match v.kind {
            VillageKind::Town => town_half_extents(v.hash),
            VillageKind::Hamlet => (HAMLET_RING_W, HAMLET_RING_H),
            VillageKind::Floating => return None,
        };
        let m = if rc.along_x { hw } else { hh };
        (-m, m)
    };
    // A cell whose own position along the run falls *inside* one of
    // the blocked spans has no beat at all. It happens at the four
    // corners, where the outer course runs one cell past the turret
    // that closes the inner one: there is curtain there, but a guard
    // standing on it would be standing in the tower next door.
    let mut inside = false;
    let mut cut = |b0: i32, b1: i32| {
        if b1 < a {
            lo = lo.max(b1 + 1);
        } else if b0 > a {
            hi = hi.min(b0 - 1);
        } else {
            inside = true;
        }
    };
    if in_village_zone(x, y) {
        // Turrets on *this* run. A corner tower is on two runs and
        // closes the end of both, which is what makes the four corners
        // the places a guard turns rather than rounds.
        for &(tx, ty) in VILLAGE_TURRETS {
            let on = if rc.along_x {
                if rc.out.1 < 0 {
                    ty <= WALL_TOP_EDGE
                } else {
                    ty >= WALL_BOT_CAP
                }
            } else if rc.out.0 < 0 {
                tx <= WALL_L_IN
            } else {
                tx >= WALL_R_IN
            };
            if !on {
                continue;
            }
            if rc.along_x {
                cut(tx, tx + 1);
            } else {
                cut(ty, ty + 1);
            }
        }
        // The gateways, which are holes in the run rather than things
        // standing on it. Each is the same opening the tiles leave.
        if rc.along_x {
            if rc.out.1 < 0 {
                cut(-3, 3);
            } else {
                cut(-3, 4);
            }
        } else {
            cut(-2, 2);
        }
    } else {
        let v = village_anchor_for(x, y, seed)?;
        let (hw, hh, gate, towers) = match v.kind {
            VillageKind::Town => {
                let (hw, hh) = town_half_extents(v.hash);
                (hw, hh, 2, town_wall_tier(v.hash) == WallTier::Castle)
            }
            VillageKind::Hamlet => (HAMLET_RING_W, HAMLET_RING_H, 1, false),
            VillageKind::Floating => return None,
        };
        cut(-gate, gate);
        if towers {
            for (tx, ty) in tower_stations(hw, hh) {
                let on = if rc.along_x {
                    ty.abs() == hh && ty.signum() == rc.out.1
                } else {
                    tx.abs() == hw && tx.signum() == rc.out.0
                };
                if !on {
                    continue;
                }
                // The station the ring itself skipped, because it would
                // have straddled a gate, is not standing there to be
                // walked round.
                let over_gate =
                    (tx.abs() == hw && ty.abs() <= gate) || (ty.abs() == hh && tx.abs() <= gate);
                if over_gate {
                    continue;
                }
                let c = if rc.along_x { tx } else { ty };
                cut(c - 1, c + 1);
            }
        }
    }
    (!inside && lo <= a && a <= hi).then_some(WallBeat { lo, hi })
}

/// Hamlet palisade ring. Wide enough to clear every hut (the furthest
/// reaches x 18 and y 6) and inside the 22-cell village gate.
const HAMLET_RING_W: i32 = 19;
const HAMLET_RING_H: i32 = 13;

/// Hut anchors for a hamlet. All five sit in a quadrant: a hut over
/// either axis would stand on the cross-path and the gate behind it
/// would be unreachable.
const HAMLET_HUTS: &[(i32, i32)] = &[(-16, -8), (3, -8), (-16, 3), (11, -8), (3, 3)];

/// A planned settlement: every building in it, indexed by the slot it
/// stands in so a tile query is a lookup and not a scan.
pub struct TownPlan {
    ax: i32,
    ay: i32,
    sx0: i32,
    sy0: i32,
    sw: i32,
    sh: i32,
    slots: Vec<Option<Build>>,
    /// Buildings that belong to a pond rather than to the slot grid,
    /// with the jetty cells that reach them.
    water: Vec<Build>,
    jetty: Vec<(i32, i32)>,
    /// Paved cells that are not part of the street grid: the walk from a
    /// hamlet hut's door to the cross-path, and the run from a jetty's
    /// landfall inland. Sorted, because a tile query binary-searches it.
    walks: Vec<(i32, i32)>,
    pub n_total: u32,
    pub n_special: u32,
}

impl TownPlan {
    /// The building covering a *world* cell. The slot index is worked
    /// out in settlement-local coordinates, which is what the grid is
    /// laid out in.
    fn at(&self, x: i32, y: i32) -> Option<&Build> {
        let sx = (x - self.ax).div_euclid(HOUSE_SLOT_W);
        let sy = (y - self.ay).div_euclid(HOUSE_SLOT_H);
        if sx >= self.sx0 && sx < self.sx0 + self.sw && sy >= self.sy0 && sy < self.sy0 + self.sh {
            let i = ((sy - self.sy0) * self.sw + (sx - self.sx0)) as usize;
            if let Some(b) = self.slots[i].as_ref() {
                if b.contains(x, y) {
                    return Some(b);
                }
            }
        }
        self.water.iter().find(|b| b.contains(x, y))
    }

    fn walk(&self, x: i32, y: i32) -> bool {
        self.walks.binary_search(&(x, y)).is_ok()
    }

    fn is_jetty(&self, x: i32, y: i32) -> bool {
        self.jetty.binary_search(&(x, y)).is_ok()
    }

    /// Every building in the settlement. Used by the renderer's
    /// neighbour tests and by the tests that measure the mix.
    pub fn builds(&self) -> impl Iterator<Item = &Build> {
        self.slots
            .iter()
            .filter_map(|s| s.as_ref())
            .chain(self.water.iter())
    }
}

/// Which regular house a slot gets when it is not carrying a special.
fn regular_kind(h: u32) -> BuildKind {
    match h % 10 {
        0 | 1 | 2 => BuildKind::Cottage,
        3 | 4 => BuildKind::LHouse,
        5 | 6 => BuildKind::TwoStorey,
        7 | 8 => BuildKind::DirtHut,
        _ => BuildKind::Roman,
    }
}

/// Which special a slot gets. A fishing town's specials lean on the
/// water: a slot with a pond or the sea near it gets the trades that
/// want a shoreline, the rest get the civic buildings.
fn special_kind(h: u32, wet_near: bool) -> BuildKind {
    if wet_near {
        return match h % 6 {
            0 => BuildKind::Lighthouse,
            1 => BuildKind::Boathouse,
            2 => BuildKind::Warehouse,
            3 => BuildKind::RodShop,
            4 => BuildKind::FishingSchool,
            _ => BuildKind::Mill,
        };
    }
    match h % 18 {
        0 | 1 | 2 => BuildKind::Church,
        3 | 4 => BuildKind::Tavern,
        5 | 6 => BuildKind::MarketHall,
        7 | 8 => BuildKind::Warehouse,
        9 => BuildKind::Prison,
        10 | 11 => BuildKind::Watchtower,
        12 => BuildKind::Lighthouse,
        13 | 14 => BuildKind::Shrine,
        15 => BuildKind::Mill,
        16 => BuildKind::Boathouse,
        _ => BuildKind::Church,
    }
}

/// Door kind for a building. Most are homes; the shops stay at the old
/// rates so a town's economy still lays out differently each time.
fn build_door_tile(kind: BuildKind, h: u32) -> Tile {
    use BuildKind::*;
    match kind {
        Cottage | TwoStorey | LHouse => match h % 24 {
            0..=1 => Tile::DoorRod,
            2 => Tile::DoorSchool,
            _ => Tile::DoorHouse,
        },
        Tavern => Tile::DoorRod,
        // `DoorSchool` is the school's door and nothing else's. A church
        // used to carry it too, which meant the tile could not say what
        // the building was and the renderer had to guess.
        RodShop => Tile::DoorRod,
        FishingSchool => Tile::DoorSchool,
        _ => Tile::DoorHouse,
    }
}

/// The smelter and forge anchored to every procedural village's smith,
/// in settlement-local cells. They are written ahead of the settlement
/// layout in `surface_get`, so a doorstep or a walk laid over one would
/// be quietly replaced by a lump of non-walkable ironwork.
fn smith_station(dx: i32, dy: i32) -> bool {
    dx == 3 && (dy == -1 || dy == 1)
}

/// Footprint every slot that passed the survey is guaranteed to take.
const SMALLEST: [(i32, i32); 1] = [(3, 3)];

/// Which cells of a slot are wet, read once so the fit below can try
/// every footprint and offset without going back to the terrain. A slot
/// over a pond would otherwise cost thousands of noise lookups.
fn slot_wet(ox: i32, oy: i32, ax: i32, ay: i32, seed: u32) -> [bool; (HOUSE_SLOT_W * HOUSE_SLOT_H) as usize] {
    let mut w = [false; (HOUSE_SLOT_W * HOUSE_SLOT_H) as usize];
    for ly in 0..HOUSE_SLOT_H {
        for lx in 0..HOUSE_SLOT_W {
            w[(ly * HOUSE_SLOT_W + lx) as usize] =
                cached_water_body_at(ax + ox + lx, ay + oy + ly, seed);
        }
    }
    w
}

/// Try to stand a building of `kind` inside the slot whose top-left
/// settlement-local cell is `(ox, oy)`, dodging water, the reserved
/// cross-paths and the wall.
///
/// Returns the footprint as inclusive settlement-local bounds. Widest
/// footprint first, then each offset the slack allows, so a slot next to
/// a pond shrinks and shifts rather than standing empty.
#[allow(clippy::too_many_arguments)]
fn fit_build(
    kind: BuildKind,
    ox: i32,
    oy: i32,
    h: u32,
    in_hw: i32,
    in_hh: i32,
    wet: &[bool],
    ax: i32,
    ay: i32,
    seed: u32,
) -> Option<(i32, i32, i32, i32)> {
    // The last resort is the smallest footprint in the game. A slot that
    // survived the survey can take it, so every surviving slot builds
    // something - which is what makes the special quota and the one
    // smithy exact rather than approximate.
    for &(bw, bh) in kind.foots().iter().chain(SMALLEST.iter()) {
        let (slack_x, slack_y) = (HOUSE_SLOT_W - 2 - bw, HOUSE_SLOT_H - 2 - bh);
        if slack_x < 0 || slack_y < 0 {
            continue;
        }
        let rot_x = (h >> 4) as i32 % (slack_x + 1);
        let rot_y = (h >> 9) as i32 % (slack_y + 1);
        for jy in 0..=slack_y {
            for jx in 0..=slack_x {
                let lx0 = 1 + (rot_x + jx) % (slack_x + 1);
                let ly0 = 1 + (rot_y + jy) % (slack_y + 1);
                let (bx0, by0) = (ox + lx0, oy + ly0);
                let (bx1, by1) = (bx0 + bw - 1, by0 + bh - 1);
                if bx0 < -in_hw || bx1 > in_hw || by0 < -in_hh || by1 > in_hh {
                    continue;
                }
                // Clear of the reserved cross-paths, entirely on one
                // side of each. A plan that straddles them used to be
                // silently cut in half, and the renderer then recovered
                // the wrong rectangle from what was left.
                if !(bx0 > 1 || bx1 < -1) || !(by0 > 1 || by1 < -1) {
                    continue;
                }
                let dry = (0..bh).all(|k| {
                    (0..bw).all(|j| !wet[((ly0 + k) * HOUSE_SLOT_W + lx0 + j) as usize])
                });
                if !dry {
                    continue;
                }
                // The door faces south, so the cell in front of it has
                // to be ground the player can stand on: inside the
                // buildable zone rather than part of the curtain, and
                // dry. Without this a house backed onto the wall or
                // onto a pond had a door nobody could reach.
                let apron = by1 + 1;
                let col = bx0 + bw / 2;
                if apron > in_hh
                    || smith_station(col, apron)
                    || cached_water_body_at(ax + col, ay + apron, seed)
                {
                    continue;
                }
                return Some((bx0, by0, bx1, by1));
            }
        }
    }
    None
}

/// True if the slot has water in it, or sits far enough south to see
/// the sea. Decides whether a slot's special is a waterside trade.
fn wet_near(wet: &[bool], oy: i32, ay: i32) -> bool {
    wet.iter().any(|&w| w) || ay + oy + HOUSE_SLOT_H >= 0
}

/// Pave a walk from every building's doorstep back to the settlement's
/// cross-paths, and report which doorsteps could not be reached at all.
///
/// A street grid laid down blind is not enough. A pond can cut a lane in
/// half, a tree can stand on a doorstep, and either leaves a door nobody
/// can ever open - which is exactly what a settlement built by rolling
/// each tile on its own could not notice. So the plan works the routes
/// out itself, over the dry unbuilt ground it knows about, and paves
/// what it finds. Walkability stops being a thing we hope for.
///
/// `cross` is the settlement's own path network, which is laid whatever
/// the ground is doing and is therefore the one thing guaranteed
/// connected. `block` is anything the route may not pass through.
/// Coordinates in and out are settlement-local.
fn pave_walks(
    builds: &[(Build, (i32, i32))],
    rx: i32,
    ry: i32,
    cross: &dyn Fn(i32, i32) -> bool,
    block: &dyn Fn(i32, i32) -> bool,
) -> (Vec<(i32, i32)>, Vec<bool>) {
    let (sw, sh) = (rx * 2 + 1, ry * 2 + 1);
    let idx = |x: i32, y: i32| ((y + ry) * sw + (x + rx)) as usize;
    let mut prev = vec![i32::MIN; (sw * sh) as usize];
    let mut queue: Vec<(i32, i32)> = Vec::new();
    for y in -ry..=ry {
        for x in -rx..=rx {
            if cross(x, y) {
                prev[idx(x, y)] = -1; // a source
                queue.push((x, y));
            }
        }
    }
    let mut head = 0;
    while head < queue.len() {
        let (x, y) = queue[head];
        head += 1;
        for (ex, ey) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            let (nx, ny) = (x + ex, y + ey);
            if nx.abs() > rx || ny.abs() > ry {
                continue;
            }
            let i = idx(nx, ny);
            if prev[i] != i32::MIN || block(nx, ny) {
                continue;
            }
            prev[i] = idx(x, y) as i32;
            queue.push((nx, ny));
        }
    }
    let mut walks: Vec<(i32, i32)> = Vec::new();
    let mut ok = Vec::with_capacity(builds.len());
    for &(_, (tx, ty)) in builds {
        if tx.abs() > rx || ty.abs() > ry || prev[idx(tx, ty)] == i32::MIN {
            ok.push(false);
            continue;
        }
        ok.push(true);
        // Back along the tree to the first cell that was already a path.
        let (mut cx, mut cy) = (tx, ty);
        loop {
            let p = prev[idx(cx, cy)];
            if p < 0 {
                break;
            }
            walks.push((cx, cy));
            cx = p % sw - rx;
            cy = p / sw - ry;
        }
    }
    walks.sort_unstable();
    walks.dedup();
    (walks, ok)
}

/// Plan a procedural town: the slot grid, the mix of kinds in it, and
/// one fisherman's hut per pond inside the walls.
fn plan_town(ax: i32, ay: i32, vhash: u32, seed: u32) -> TownPlan {
    let (hw, hh) = town_half_extents(vhash);
    let tier = town_wall_tier(vhash);
    // Keep clear of the curtain *and* of the piers, which stand one cell
    // deeper than it.
    let inset = tier.thickness() + 1;
    let (in_hw, in_hh) = (hw - inset, hh - inset);
    let sx0 = (-(hw - 1)).div_euclid(HOUSE_SLOT_W);
    let sx1 = (hw - 1).div_euclid(HOUSE_SLOT_W);
    let sy0 = (-(hh - 1)).div_euclid(HOUSE_SLOT_H);
    let sy1 = (hh - 1).div_euclid(HOUSE_SLOT_H);
    let (sw, sh) = (sx1 - sx0 + 1, sy1 - sy0 + 1);

    // Pass one: which slots can carry anything at all. Order is
    // row-major and so is the quota walk below, which is what makes the
    // mix a function of the seed alone.
    type Cand = (usize, i32, i32, u32, [bool; (HOUSE_SLOT_W * HOUSE_SLOT_H) as usize]);
    let mut cand: Vec<Cand> = Vec::new();
    for sy in sy0..=sy1 {
        for sx in sx0..=sx1 {
            if sx == 0 && sy == 0 {
                continue;
            }
            let sh2 = hash2(sx, sy, vhash.wrapping_add(0xB0A7_5E11));
            // density gate - about 70% of slots host a building
            if sh2 % 10 < 3 {
                continue;
            }
            let (ox, oy) = (sx * HOUSE_SLOT_W, sy * HOUSE_SLOT_H);
            let wet = slot_wet(ox, oy, ax, ay, seed);
            // A slot that cannot take the smallest footprint in the game
            // is out of the survey entirely, rather than being counted
            // and then quietly failing to build.
            if fit_build(BuildKind::DirtHut, ox, oy, sh2, in_hw, in_hh, &wet, ax, ay, seed).is_none() {
                continue;
            }
            let i = ((sy - sy0) * sw + (sx - sx0)) as usize;
            cand.push((i, ox, oy, sh2, wet));
        }
    }

    // Pass two: ponds inside the walls. One hut each, found by a coarse
    // sweep rather than a flood fill - at this scale two wet cells a
    // dozen apart are different ponds for every purpose the player has.
    let mut water: Vec<Build> = Vec::new();
    let mut jetty: Vec<(i32, i32)> = Vec::new();
    let mut walks: Vec<(i32, i32)> = Vec::new();
    // Where each hut's jetty comes ashore, which is the cell the walk
    // inland has to start from.
    let mut hut_land: Vec<(i32, i32)> = Vec::new();
    let hut_cap = (cand.len() / 3).min(3);
    if hut_cap > 0 {
        let mut sites: Vec<(i32, i32)> = Vec::new();
        'sweep: for y in (-in_hh..=in_hh - 4).step_by(2) {
            for x in (-in_hw..=in_hw - 4).step_by(3) {
                // A hut wants three by three of open water with dry
                // land a short walk south of its door, so the jetty is
                // a jetty and not a causeway.
                let wet = (y..y + 3).all(|yy| {
                    (x..x + 3).all(|xx| cached_water_body_at(ax + xx, ay + yy, seed))
                });
                if !wet {
                    continue;
                }
                if sites
                    .iter()
                    .any(|&(sx, sy)| (sx - x).abs() + (sy - y).abs() < 16)
                {
                    continue;
                }
                // Off the reserved cross-paths: a hut parked on one
                // blocks the gate behind it.
                if !(x > 1 || x + 2 < -1) || !(y > 1 || y + 2 < -1) {
                    continue;
                }
                let door = (x + 1, y + 2);
                let mut run = Vec::new();
                let mut landed = false;
                for k in 1..=10 {
                    let cy = door.1 + k;
                    if cy > in_hh {
                        break;
                    }
                    if !cached_water_body_at(ax + door.0, ay + cy, seed) {
                        landed = true;
                        break;
                    }
                    run.push((door.0, cy));
                }
                if !landed {
                    continue;
                }
                sites.push((x, y));
                hut_land.push((door.0, door.1 + run.len() as i32 + 1));
                let key = hash2(ax + x, ay + y, seed.wrapping_add(0x51AB_1E55));
                water.push(Build {
                    kind: BuildKind::FishersHut,
                    x0: ax + x,
                    y0: ay + y,
                    x1: ax + x + 2,
                    y1: ay + y + 2,
                    door: (ax + door.0, ay + door.1),
                    door_tile: Tile::DoorHouse,
                    key,
                    var: key >> 8,
                });
                jetty.extend(run.into_iter().map(|(cx, cy)| (ax + cx, ay + cy)));
                if water.len() >= hut_cap {
                    break 'sweep;
                }
            }
        }
    }

    // Pass three: the mix. Specials are allocated first and spread
    // evenly through the row-major order, then the one smithy, then the
    // rest take regular housing. Allocating in that order is what makes
    // the quarter-of-a-city floor hold exactly rather than on average.
    let n_slot = cand.len();
    let n_total = n_slot + water.len();
    let want_special = if n_slot == 0 {
        0
    } else {
        // Thirty percent asked for, so the floor still holds after the
        // smithy and the huts dilute it.
        let w = (n_total * 3 + 9) / 10;
        w.max(1).min(n_slot.max(1) - usize::from(n_slot >= 2))
    };
    let rot = if n_slot > 0 {
        (vhash >> 7) as usize % n_slot
    } else {
        0
    };
    let mut is_special = vec![false; n_slot];
    for k in 0..want_special {
        let pos = if want_special == 0 {
            0
        } else {
            (k * n_slot) / want_special
        };
        is_special[(pos + rot) % n_slot] = true;
    }
    // The smithy goes in the slot nearest where the smith NPC stands,
    // which is three cells east of the well, so the forge and the man
    // who works it are not at opposite ends of town.
    let smith_slot = cand
        .iter()
        .enumerate()
        .filter(|&(k, _)| !is_special[k])
        .min_by_key(|(_, c)| (c.1 - 3).abs() + c.2.abs())
        .map(|(k, _)| k);

    let mut raised: Vec<(Build, (i32, i32))> = Vec::new();
    for (k, (_, ox, oy, sh2, wet)) in cand.iter().enumerate() {
        let (ox, oy, sh2) = (*ox, *oy, *sh2);
        let kind = if is_special[k] {
            special_kind(sh2 >> 14, wet_near(wet, oy, ay))
        } else if Some(k) == smith_slot {
            BuildKind::Blacksmith
        } else {
            regular_kind(sh2 >> 14)
        };
        let Some((bx0, by0, bx1, by1)) = fit_build(kind, ox, oy, sh2, in_hw, in_hh, wet, ax, ay, seed)
        else {
            continue;
        };
        // A Roman house whose plan shrank below seven cells cannot hold
        // a court; fall back to a cottage on the same footprint.
        let kind = if kind == BuildKind::Roman && bx1 - bx0 + 1 < 7 {
            BuildKind::Cottage
        } else {
            kind
        };
        let key = hash2(ax + bx0, ay + by0, seed.wrapping_add(0x8171_D005));
        let mut b = Build {
            kind,
            x0: ax + bx0,
            y0: ay + by0,
            x1: ax + bx1,
            y1: ay + by1,
            door: (0, 0),
            door_tile: build_door_tile(kind, key),
            key,
            var: key >> 11,
        };
        b.door = build_door(&b);
        // The cell in front of the door is what has to be reachable:
        // for a Roman house that is the street outside the court
        // entrance, which is the front of the plan either way.
        raised.push((b, (b.door.0 - ax, by1 + 1)));
    }
    let n_slot_raised = raised.len();
    for (b, t) in water.iter().zip(hut_land.iter()) {
        raised.push((*b, *t));
    }
    let builds_only: Vec<Build> = raised.iter().map(|r| r.0).collect();
    let is_wall = |dx: i32, dy: i32| {
        ring_wall_part(dx, dy, hw, hh, tier, 2, tier == WallTier::Castle).is_some()
            && !cached_water_body_at(ax + dx, ay + dy, seed)
    };
    let jetty_set: Vec<(i32, i32)> = jetty.iter().map(|&(x, y)| (x - ax, y - ay)).collect();
    let block = |dx: i32, dy: i32| {
        if jetty_set.contains(&(dx, dy)) {
            return false;
        }
        if cached_water_body_at(ax + dx, ay + dy, seed)
            || is_wall(dx, dy)
            || smith_station(dx, dy)
        {
            return true;
        }
        builds_only.iter().any(|b| {
            matches!(
                build_tile(b, ax + dx, ay + dy),
                Some(t) if t != Tile::Path
            )
        })
    };
    let cross = |dx: i32, dy: i32| {
        !smith_station(dx, dy)
            && ((dx.abs() <= 1 && dy.abs() <= hh - 1) || (dy.abs() <= 1 && dx.abs() <= hw - 1))
    };
    let (paved, ok) = pave_walks(&raised, hw, hh, &cross, &block);
    walks.extend(paved.into_iter().map(|(x, y)| (ax + x, ay + y)));

    let mut slots: Vec<Option<Build>> = vec![None; (sw * sh) as usize];
    let mut kept_water: Vec<Build> = Vec::new();
    let mut n_special = 0u32;
    let mut n_built = 0u32;
    let mut slot_k = 0usize;
    for (j, (b, _)) in raised.iter().enumerate() {
        if !ok[j] {
            continue;
        }
        if b.kind.is_special() {
            n_special += 1;
        }
        n_built += 1;
        if j < n_slot_raised {
            // `cand` and `raised` run in the same order, but a slot that
            // failed to fit left no entry, so walk `cand` forward to the
            // one this building came from.
            while slot_k < cand.len() {
                let c = &cand[slot_k];
                slot_k += 1;
                if b.x0 - ax >= c.1 && b.x0 - ax < c.1 + HOUSE_SLOT_W {
                    slots[c.0] = Some(*b);
                    break;
                }
            }
        } else {
            kept_water.push(*b);
        }
    }
    let water = kept_water;
    jetty.sort_unstable();
    walks.sort_unstable();
    TownPlan {
        ax,
        ay,
        sx0,
        sy0,
        sw,
        sh,
        slots,
        water,
        jetty,
        walks,
        n_total: n_built,
        n_special,
    }
}

/// Where a building's door goes. The front row for everything, except
/// the Roman house, whose door faces the court from the inner face of
/// the back range.
fn build_door(b: &Build) -> (i32, i32) {
    let (w, h) = (b.w(), b.h());
    if b.kind == BuildKind::Roman {
        return (b.x0 + w / 2, b.y0 + 1);
    }
    let mut dx = w / 2;
    if let Some((nx0, ny0, nx1, ny1)) = l_notch(b) {
        // Only matters for a notch that reaches the front row, which the
        // back-corner rule prevents; kept so a future variant that does
        // cannot put a door in thin air.
        if (nx0..=nx1).contains(&dx) && (ny0..=ny1).contains(&(h - 1)) {
            dx = if nx1 < w - 1 { nx1 + 1 } else { nx0 - 1 };
        }
    }
    (b.x0 + dx.clamp(0, w - 1), b.y0 + h - 1)
}

/// Plan a hamlet: a handful of huts round a well inside a log palisade.
fn plan_hamlet(ax: i32, ay: i32, vhash: u32, seed: u32) -> TownPlan {
    let count = 3 + ((vhash >> 22) % 3) as usize; // 3..=5
    let mut raised: Vec<(Build, (i32, i32))> = Vec::new();
    for (i, &(hx, hy)) in HAMLET_HUTS.iter().enumerate().take(count) {
        let sh2 = hash2(i as i32, 0, vhash.wrapping_add(0xC0FF_EE01));
        let kind = match sh2 % 5 {
            0 | 1 => BuildKind::DirtHut,
            2 | 3 => BuildKind::Cottage,
            _ => BuildKind::Shrine,
        };
        // Hut anchors are hand-placed, so the fit only has to dodge
        // water: shrink through the kind's footprints until one is dry.
        let mut placed = None;
        for &(bw, bh) in kind.foots().iter().chain(SMALLEST.iter()) {
            // A cell of daylight between neighbours, the same gap the
            // town's slot grid guarantees. Two huts sharing a wall read
            // as one building with two roofs.
            if raised.iter().any(|(o, _): &(Build, (i32, i32))| {
                o.x0 - ax <= hx + bw && hx <= o.x1 - ax + 1 && o.y0 - ay <= hy + bh && hy <= o.y1 - ay + 1
            }) {
                continue;
            }
            // Inside the palisade with a cell to spare, and clear of the
            // cross-paths that run out to the gates.
            if hx + bw - 1 > HAMLET_RING_W - 2 || hy + bh - 1 > HAMLET_RING_H - 2 {
                continue;
            }
            if !(hx > 1 || hx + bw - 1 < -1) || !(hy > 1 || hy + bh - 1 < -1) {
                continue;
            }
            let dry = (hy..hy + bh)
                .all(|y| (hx..hx + bw).all(|x| !cached_water_body_at(ax + x, ay + y, seed)));
            // Ground in front of the door, same rule as a town's slots.
            if dry && !cached_water_body_at(ax + hx + bw / 2, ay + hy + bh, seed) {
                placed = Some((bw, bh));
                break;
            }
        }
        let Some((bw, bh)) = placed else { continue };
        let key = hash2(ax + hx, ay + hy, seed.wrapping_add(0x8171_D005));
        let mut b = Build {
            kind,
            x0: ax + hx,
            y0: ay + hy,
            x1: ax + hx + bw - 1,
            y1: ay + hy + bh - 1,
            door: (0, 0),
            door_tile: Tile::DoorHouse,
            key,
            var: key >> 11,
        };
        b.door = build_door(&b);
        raised.push((b, (b.door.0 - ax, b.y1 - ay + 1)));
    }
    let builds_only: Vec<Build> = raised.iter().map(|r| r.0).collect();
    let block = |dx: i32, dy: i32| {
        if cached_water_body_at(ax + dx, ay + dy, seed)
            || ring_wall_part(
                dx,
                dy,
                HAMLET_RING_W,
                HAMLET_RING_H,
                WallTier::Palisade,
                1,
                false,
            )
            .is_some()
        {
            return true;
        }
        builds_only
            .iter()
            .any(|b| matches!(build_tile(b, ax + dx, ay + dy), Some(t) if t != Tile::Path))
    };
    let cross = |dx: i32, dy: i32| {
        (dx.abs() <= 1 && dy.abs() <= HAMLET_RING_H) || (dy.abs() <= 1 && dx.abs() <= HAMLET_RING_W)
    };
    let (paved, ok) = pave_walks(&raised, HAMLET_RING_W, HAMLET_RING_H, &cross, &block);
    let mut walks: Vec<(i32, i32)> = paved.into_iter().map(|(x, y)| (ax + x, ay + y)).collect();
    walks.sort_unstable();
    let mut water: Vec<Build> = Vec::new();
    let mut n_built = 0u32;
    for (j, (b, _)) in raised.iter().enumerate() {
        if ok[j] {
            water.push(*b);
            n_built += 1;
        }
    }
    TownPlan {
        ax,
        ay,
        sx0: 0,
        sy0: 0,
        sw: 0,
        sh: 0,
        slots: Vec::new(),
        water,
        jetty: Vec::new(),
        walks,
        n_total: n_built,
        n_special: 0,
    }
}

// One planned settlement per thread, keyed on its anchor. A town's plan
// costs a few hundred cached water lookups to build and every tile of
// the town then reads it, so it is worth keeping the last few around.
// Thread-local for the same reason the terrain caches are: the render
// fans out over rayon and a shared one would need a lock on the hot
// path.
const PLAN_CACHE: usize = 4;
thread_local! {
    static TOWN_PLANS: RefCell<Vec<(i32, i32, u32, std::rc::Rc<TownPlan>)>> =
        const { RefCell::new(Vec::new()) };
}

/// The plan for the settlement anchored at `(ax, ay)`, built on first
/// use and then reused.
pub fn settlement_plan(v: &PVillage, seed: u32) -> std::rc::Rc<TownPlan> {
    TOWN_PLANS.with(|c| {
        let mut c = c.borrow_mut();
        if let Some(k) = c
            .iter()
            .position(|e| e.0 == v.ax && e.1 == v.ay && e.2 == seed)
        {
            let hit = c[k].3.clone();
            // Most recently used to the front: a frame walks one town.
            let e = c.remove(k);
            c.insert(0, e);
            return hit;
        }
        let plan = std::rc::Rc::new(match v.kind {
            VillageKind::Hamlet => plan_hamlet(v.ax, v.ay, v.hash, seed),
            _ => plan_town(v.ax, v.ay, v.hash, seed),
        });
        c.insert(0, (v.ax, v.ay, seed, plan.clone()));
        c.truncate(PLAN_CACHE);
        plan
    })
}

/// The building standing at a world cell, for the renderer. Covers the
/// home village's hand-placed terrace, both procedural settlement
/// layouts and the lake village's huts, which between them account for
/// every `Roof` the surface ever writes.
pub fn build_at(x: i32, y: i32, seed: u32) -> Option<Build> {
    if in_village_zone(x, y) {
        return home_build_at(x, y);
    }
    // Same sweep order the tile query uses, or the renderer would raise
    // a building the world does not serve, or miss one it does.
    let mut out = [None; 9];
    let n = village_anchors_for(x, y, seed, &mut out);
    for v in out[..n].iter().flatten() {
        let (dx, dy) = (x - v.ax, y - v.ay);
        let b = if v.kind == VillageKind::Floating {
            floating_build_at(dx, dy, v.ax, v.ay, seed)
        } else {
            settlement_plan(v, seed).at(x, y).copied()
        };
        if b.is_some() {
            return b;
        }
        // This settlement has no building here, but if it writes
        // anything at all then the cell is its rampart or its paving and
        // the next settlement in the sweep never gets a look in. Saying
        // otherwise would have the renderer raise a building over a tile
        // that is not one.
        let t = match v.kind {
            VillageKind::Hamlet => hamlet_tile(dx, dy, v.hash, v.ax, v.ay, seed),
            VillageKind::Town => town_tile(dx, dy, v.hash, v.ax, v.ay, seed),
            VillageKind::Floating => floating_tile(dx, dy, v.hash),
        };
        if t.is_some() {
            return None;
        }
    }
    None
}

/// The home village, as one table of `(kind, x0, y0, x1, y1)`.
///
/// This used to be three tables: one for the renderer's `Build` records,
/// one for the tiles the world serves and one for the per-house palette
/// seed. They drifted, which is how the L-shaped house ended up with the
/// notch in its silhouette and not in its collision map. Now the table
/// is the only statement of the plan; the tiles come from `build_tile`
/// and the door from `build_door`, exactly as a procedural town's do, so
/// there is nothing left for the three to disagree about.
///
/// Kinds are placed rather than rolled: the player learns this town, so
/// the rod shop stays the rod shop and the school stays the school.
///
/// The plan. Every footprint used to be 5 wide by 3 deep, squashed that
/// way so a 2:1 glyph cell would make it look square; the isometric
/// view draws square ground, so the compensation only made every
/// building a squat box. Footprints here are square or nearly so, and
/// they vary, because they no longer have to agree.
///
/// Reading south to north:
///
/// - the quay yard just inside the south gate, where the player spawns
///   and the tutorial stands about, with the well in it;
/// - the high street running gate to gate across it;
/// - the rod shop and the fishing school either side of the spine's
///   mouth, so the two buildings the player has to learn are the two
///   you are looking at from the moment you spawn;
/// - the market square at the middle of the town, the market hall
///   standing in the middle of that, and buildings closing it on all
///   four sides;
/// - two more streets of housing north of the square, up to the north
///   gate.
const HOME_BUILDS: &[(BuildKind, i32, i32, i32, i32)] = &[
    // ---- the high street, either side of the quay yard -------------
    (BuildKind::Roman, -28, -11, -22, -3),
    (BuildKind::Blacksmith, -20, -10, -14, -3),
    (BuildKind::Warehouse, 12, -10, 18, -3),
    (BuildKind::Tavern, 20, -11, 26, -3),
    // ---- the head of the quay yard --------------------------------
    (BuildKind::RodShop, -11, -16, -5, -8),
    (BuildKind::FishingSchool, 5, -16, 11, -8),
    // ---- the market hall, dead centre of the square ---------------
    (BuildKind::MarketHall, -4, -33, 4, -25),
    // ---- the square's west and east sides -------------------------
    (BuildKind::Church, -28, -40, -21, -33),
    (BuildKind::TwoStorey, -28, -29, -21, -21),
    (BuildKind::Prison, 21, -40, 28, -33),
    (BuildKind::LHouse, 21, -29, 28, -21),
    // ---- the square's north side ----------------------------------
    (BuildKind::Cottage, -28, -50, -21, -44),
    (BuildKind::LHouse, -19, -50, -12, -44),
    (BuildKind::DirtHut, -9, -49, -4, -44),
    (BuildKind::Cottage, 4, -49, 9, -44),
    (BuildKind::TwoStorey, 12, -50, 19, -44),
    (BuildKind::Warehouse, 21, -50, 28, -44),
    // ---- the north street, up to the gate -------------------------
    (BuildKind::Cottage, -28, -60, -21, -54),
    (BuildKind::Roman, -19, -60, -12, -54),
    (BuildKind::Watchtower, -8, -57, -5, -54),
    (BuildKind::Mill, 5, -58, 9, -54),
    (BuildKind::LHouse, 12, -60, 19, -54),
    (BuildKind::Shrine, 22, -57, 25, -54),
];

/// Which door the home village's buildings get. Off the kind alone,
/// never rolled: a procedural town may hand a cottage a shop door to
/// vary its economy, but there is exactly one rod shop and one school
/// here and the player is being taught which is which.
fn home_door_tile(kind: BuildKind) -> Tile {
    match kind {
        BuildKind::RodShop => Tile::DoorRod,
        BuildKind::FishingSchool => Tile::DoorSchool,
        _ => Tile::DoorHouse,
    }
}

/// The home village's buildings, built from `HOME_BUILDS`.
fn home_build_at(x: i32, y: i32) -> Option<Build> {
    for &(kind, x0, y0, x1, y1) in HOME_BUILDS {
        if (x0..=x1).contains(&x) && (y0..=y1).contains(&y) {
            let key = hash2(x0, y0, 0x8171_D005);
            let mut b = Build {
                kind,
                x0,
                y0,
                x1,
                y1,
                door: (0, 0),
                door_tile: home_door_tile(kind),
                key,
                var: key >> 11,
            };
            b.door = build_door(&b);
            return Some(b);
        }
    }
    None
}

/// The lake village's huts, as buildings. They stand over open water, so
/// the renderer gives them the stilt form.
fn floating_build_at(dx: i32, dy: i32, ax: i32, ay: i32, _seed: u32) -> Option<Build> {
    for &(hx, hy, door) in FLOATING_HUTS {
        if (dx - hx).abs() <= 2 && (dy - hy).abs() <= 1 {
            let key = hash2(ax + hx, ay + hy, 0x8171_D005);
            return Some(Build {
                kind: BuildKind::FishersHut,
                x0: ax + hx - 2,
                y0: ay + hy - 1,
                x1: ax + hx + 2,
                y1: ay + hy + 1,
                door: (ax + hx, ay + hy + 1),
                door_tile: door,
                key,
                var: key >> 11,
            });
        }
    }
    None
}

fn town_tile(dx: i32, dy: i32, vhash: u32, ax: i32, ay: i32, seed: u32) -> Option<Tile> {
    let (hw, hh) = town_half_extents(vhash);
    let tier = town_wall_tier(vhash);
    // Perimeter. Gates five cells wide at the four cardinal midpoints so
    // the player walks through without ducking, and nothing where the
    // ring line runs over water: a rampart marching across a lake reads
    // as a mistake, and stopping at the shore reads as a shore.
    if let Some(_) = ring_wall_part(dx, dy, hw, hh, tier, 2, tier == WallTier::Castle) {
        if !cached_water_body_at(ax + dx, ay + dy, seed) {
            return Some(Tile::Wall);
        }
    }
    if dx.abs() < hw && dy.abs() < hh {
        let v = PVillage {
            ax,
            ay,
            kind: VillageKind::Town,
            hash: vhash,
        };
        let plan = settlement_plan(&v, seed);
        if let Some(b) = plan.at(ax + dx, ay + dy) {
            if let Some(t) = build_tile(b, ax + dx, ay + dy) {
                return Some(t);
            }
        }
        if plan.is_jetty(ax + dx, ay + dy) {
            return Some(Tile::Dock);
        }
        if plan.walk(ax + dx, ay + dy) {
            return Some(Tile::Path);
        }
    }
    if (dx, dy) == (0, 0) {
        return Some(Tile::Well);
    }
    // Main cross paths, run out *through* the gate rather than stopping
    // a cell short of it: the gate cell itself used to fall through to
    // whatever the terrain had put there, and a tree or a pond in a
    // gateway shuts the town.
    if dx.abs() <= 1 && (-hh..=hh).contains(&dy) {
        return Some(Tile::Path);
    }
    if dy.abs() <= 1 && (-hw..=hw).contains(&dx) {
        return Some(Tile::Path);
    }
    None
}

fn hamlet_tile(dx: i32, dy: i32, vhash: u32, ax: i32, ay: i32, seed: u32) -> Option<Tile> {
    let v = PVillage {
        ax,
        ay,
        kind: VillageKind::Hamlet,
        hash: vhash,
    };
    let plan = settlement_plan(&v, seed);
    if let Some(b) = plan.at(ax + dx, ay + dy) {
        if let Some(t) = build_tile(b, ax + dx, ay + dy) {
            return Some(t);
        }
    }
    // Log palisade with a one-cell gate on each axis, broken wherever the
    // ring line meets water.
    if ring_wall_part(dx, dy, HAMLET_RING_W, HAMLET_RING_H, WallTier::Palisade, 1, false).is_some()
        && !cached_water_body_at(ax + dx, ay + dy, seed)
    {
        return Some(Tile::Wall);
    }
    if (dx, dy) == (0, 0) {
        return Some(Tile::Well);
    }
    if plan.walk(ax + dx, ay + dy) && !cached_water_body_at(ax + dx, ay + dy, seed) {
        return Some(Tile::Path);
    }
    // Cross-paths run the whole way to the gates, or the palisade would
    // shut the hamlet.
    if dx.abs() <= 1 && (-HAMLET_RING_H..=HAMLET_RING_H).contains(&dy) {
        return Some(Tile::Path);
    }
    if dy.abs() <= 1 && (-HAMLET_RING_W..=HAMLET_RING_W).contains(&dx) {
        return Some(Tile::Path);
    }
    let _ = vhash;
    None
}

/// Lake-village layout. Wide central plaza + winding piers fanning out
/// to scattered hut clusters perched on the sea. Each pier is a straight
/// line from the plaza to its hut, perturbed perpendicular by perlin
/// noise · so two villages with the same anchor hash never lay out the
/// same way.
/// Hut anchors for the lake village, with the door each one carries.
/// Hoisted out of `floating_tile` so `build_at` can report them to the
/// renderer as buildings, which is how they end up on stilts.
const FLOATING_HUTS: &[(i32, i32, Tile)] = &[
    (-40, -14, Tile::DoorRod),
    (42, -10, Tile::DoorHouse),
    (-36, 16, Tile::DoorHouse),
    (38, 18, Tile::DoorSchool),
    (0, -28, Tile::DoorHouse),
    (-8, 30, Tile::DoorHouse),
    (-22, -6, Tile::DoorHouse),
    (24, 6, Tile::DoorHouse),
];

fn floating_tile(dx: i32, dy: i32, vhash: u32) -> Option<Tile> {
    // hut walls · 5 wide x 3 tall, door middle-bottom
    for &(hx, hy, door) in FLOATING_HUTS {
        let lx = dx - hx;
        let ly = dy - hy;
        if lx.abs() <= 2 && ly.abs() <= 1 {
            if (lx, ly) == (0, 1) {
                return Some(door);
            }
            if ly == -1 {
                return Some(Tile::Roof);
            }
            return Some(Tile::Wall);
        }
    }
    // central plaza
    if dx.abs() <= 5 && dy.abs() <= 5 {
        return Some(Tile::Dock);
    }
    // winding piers connecting plaza to each hut
    for &(hx, hy, _) in FLOATING_HUTS {
        if on_winding_pier(dx, dy, hx, hy, vhash) {
            return Some(Tile::Dock);
        }
    }
    None
}

/// True if (dx, dy) lies within ~1.5 cells of a winding pier from the
/// plaza (0,0) to (hx, hy). The pier follows the straight line, then
/// each point is perpendicular-shifted by a perlin sample so consecutive
/// piers wave gently around the bay.
fn on_winding_pier(dx: i32, dy: i32, hx: i32, hy: i32, vhash: u32) -> bool {
    let lx = hx as f32;
    let ly = hy as f32;
    let len2 = lx * lx + ly * ly;
    if len2 < 1.0 {
        return false;
    }
    // project (dx, dy) onto the pier's line
    let t = (dx as f32 * lx + dy as f32 * ly) / len2;
    if !(0.0..=1.0).contains(&t) {
        return false;
    }
    let px = lx * t;
    let py = ly * t;
    // perpendicular unit vector to the line direction
    let inv_len = 1.0 / len2.sqrt();
    let perp_x = -ly * inv_len;
    let perp_y = lx * inv_len;
    // perlin offset along the path · sample at the projected point so it
    // shifts smoothly as you walk the pier
    let n = value_noise_fractal(px as i32, py as i32, vhash ^ 0x71E_5A001, 0.08, 2);
    let off = n * 5.0; // ±5 cell wander
    let wp_x = px + perp_x * off;
    let wp_y = py + perp_y * off;
    let ddx = dx as f32 - wp_x;
    let ddy = dy as f32 - wp_y;
    ddx * ddx + ddy * ddy <= 2.25
}

/// Tiny ocean island generator. Carves sparse 5-tile sand plus signs in
/// deep water with a Chest at the center. Used by `surface_get` to seed
/// chest-bearing islets the player can sail out to once they have a boat.
///
/// Grid: every (cell_w × cell_h) region of ocean may host one island.
/// The anchor is jittered within the cell so islands aren't visibly aligned.
pub fn ocean_island_tile_at(x: i32, y: i32, seed: u32) -> Option<Tile> {
    // Don't sprout islands right under the pier or in the shore band.
    if y < 25 {
        return None;
    }
    const CELL_W: i32 = 70;
    const CELL_H: i32 = 35;
    let cx = x.div_euclid(CELL_W);
    let cy = y.div_euclid(CELL_H);
    let h = hash2(cx, cy, seed.wrapping_add(0x151A_DDDD));
    // ~1 island per 4 cells. With 70×35 cells that's ~one per ~10k tiles.
    if h % 4 != 0 {
        return None;
    }
    // Jitter the anchor inside the cell so islands don't tile in a grid.
    let ax = cx * CELL_W + (((h >> 8) & 0x3F) as i32) + 2;
    let ay = cy * CELL_H + (((h >> 14) & 0x1F) as i32) + 2;
    if ay < 25 {
        return None;
    }
    let dx = x - ax;
    let dy = y - ay;
    match (dx, dy) {
        (0, 0) => Some(Tile::Chest),
        (1, 0) | (-1, 0) | (0, 1) | (0, -1) => Some(Tile::Sand),
        _ => None,
    }
}

fn hash2(x: i32, y: i32, seed: u32) -> u32 {
    let mut h = seed.wrapping_add((x as u32).wrapping_mul(374_761_393));
    h = h.wrapping_add((y as u32).wrapping_mul(668_265_263));
    h ^= h >> 13;
    h = h.wrapping_mul(1_274_126_177);
    h ^ (h >> 16)
}

// --- multi-dimension helpers ---------------------------------------------

/// Sparse hash-noise: about one mine entrance per ~3000 surface tiles, only
/// outside the village zone and never inside water. The anchor cell becomes
/// the interactable MineEntrance; the 5 surrounding cells render as MineFrame.
fn is_mine_entrance_anchor(x: i32, y: i32, seed: u32) -> bool {
    // Hash test FIRST · only ~1/12000 cells pass it. The expensive water
    // / village / neighbor checks below run for a vanishingly small slice
    // of cells instead of all of them.
    let h = hash2(x, y, seed.wrapping_add(0xE17E_ED01));
    if h % 12000 != 7 {
        return false;
    }
    if y >= 4 {
        return false;
    }
    if in_village_zone(x, y) {
        return false;
    }
    if cached_water_body_at(x, y, seed) {
        return false;
    }
    // Also reject if any of the 5 frame cells (3 wide x 2 tall above the
    // anchor) would sit on water · that's how entrances were spawning
    // half-in-a-lake and the player couldn't reach them.
    for dx in -1..=1i32 {
        for dy in -1..=0i32 {
            if dx == 0 && dy == 0 {
                continue;
            }
            if cached_water_body_at(x + dx, y + dy, seed) {
                return false;
            }
        }
    }
    // And reject the southern approach lane too, so you can always walk
    // up to the entrance from the south.
    if cached_water_body_at(x, y + 1, seed) {
        return false;
    }
    // Underground openness check: the same (x, y) in the Mines dim must
    // sit in mostly-open cave, not buried inside a wall mass. Without this
    // the player drops in and immediately stares at pitch-black walls on
    // every side past the carved 3x3 pocket.
    if !cave_open_at(x, y, seed) {
        return false;
    }
    let mut open_neighbors = 0;
    for (dx, dy) in &[(-1, 0), (1, 0), (0, -1), (0, 1)] {
        if cave_open_at(x + dx, y + dy, seed) {
            open_neighbors += 1;
        }
    }
    if open_neighbors < 3 {
        return false;
    }
    true
}

/// Manhattan-distance scan to the nearest non-water tile, capped at 24.
/// Used by the fish picker (offshore weight bonus), boat depth gate,
/// HUD readout, and the Fog Sea routing. Cheap enough to run several
/// times per frame: expanding-ring over noise-driven tile lookups,
/// exits the moment it hits land.
// Direct-mapped thread-local cache for ocean_depth_at. The flood-search
// otherwise calls World::get() up to ~1000 times per water cell, and the
// player typically sees ~1500 water cells per frame · that was the entire
// frametime budget.
#[derive(Clone, Copy)]
struct DepthSlot {
    key: u64,
    depth: u32,
}
thread_local! {
    static DEPTH_CACHE: std::cell::RefCell<Vec<DepthSlot>> = std::cell::RefCell::new(
        vec![DepthSlot { key: EMPTY_KEY, depth: 0 }; CACHE_SIZE]
    );
}

pub fn ocean_depth_at(world: &World, x: i32, y: i32) -> u32 {
    // Keyed by (x, y, dim) · dim shifts which dispatch World::get runs.
    let key = pack_xy(x, y) ^ ((world.dim as u32 as u64) << 56);
    let idx = cache_index(key);
    if let Some(d) = DEPTH_CACHE.with(|c| {
        let c = c.borrow();
        let slot = c[idx];
        if slot.key == key {
            Some(slot.depth)
        } else {
            None
        }
    }) {
        return d;
    }
    let depth = ocean_depth_compute(world, x, y);
    DEPTH_CACHE.with(|c| {
        c.borrow_mut()[idx] = DepthSlot { key, depth };
    });
    depth
}

fn ocean_depth_compute(world: &World, x: i32, y: i32) -> u32 {
    let cap: i32 = 24;
    let is_water = |t: Tile| {
        matches!(
            t,
            Tile::Water
                | Tile::DeepWater
                | Tile::MineralWater
                | Tile::Seabed
                | Tile::Kelp
                | Tile::Anemone
                | Tile::Dock
        )
    };
    for r in 1..=cap {
        for dx in -r..=r {
            if !is_water(world.get_cached(x + dx, y - r)) {
                return r as u32;
            }
            if !is_water(world.get_cached(x + dx, y + r)) {
                return r as u32;
            }
        }
        for dy in (-r + 1)..r {
            if !is_water(world.get_cached(x - r, y + dy)) {
                return r as u32;
            }
            if !is_water(world.get_cached(x + r, y + dy)) {
                return r as u32;
            }
        }
    }
    cap as u32
}

/// Depth-darkened ocean tint. Shore stays the standard blue; each tile
/// of offshore depth blends in toward near-black; past `FOG_DEPTH` the
/// tile flips to the foggy ghost-water palette so the Fog Sea reads at
/// a glance.
pub const FOG_DEPTH: u32 = 32;
pub fn ocean_depth_color(depth: u32) -> ratatui::style::Color {
    use ratatui::style::Color;
    if depth >= FOG_DEPTH {
        // Cool foggy gray-violet for the Fog Sea.
        return Color::Rgb(28, 28, 44);
    }
    // Linear darken from (8, 22, 42) at depth 0 down toward (2, 4, 10) at
    // FOG_DEPTH. Stays in low-bg territory so glyphs still pop.
    let t = (depth as f32 / FOG_DEPTH as f32).clamp(0.0, 1.0);
    let r = (8.0 + (2.0 - 8.0) * t) as u8;
    let g = (22.0 + (4.0 - 22.0) * t) as u8;
    let b = (42.0 + (10.0 - 42.0) * t) as u8;
    Color::Rgb(r, g, b)
}

// ---- water hotspots ---------------------------------------------------
//
// Sparse 3-wide x 4-tall patches on the water surface that pulse with a
// spinner animation. Catching a fish whose bobber sits on a hotspot fires
// the +25% catch-speed bonus and skips the trash roll. Hotspot anchors
// are deterministic from the world seed so a player can spot one and
// throw at it deliberately.

pub const HOTSPOT_W: i32 = 4;
pub const HOTSPOT_H: i32 = 3;

/// Phase offsets that run clockwise around the 4x3 patch's outer ring,
/// then fold inward through the two inner cells. Drives the per-cell
/// spinner offset so the active glyph appears to spiral.
const HOTSPOT_PHASE: [[u8; 4]; 3] = [[0, 1, 2, 3], [9, 10, 11, 4], [8, 7, 6, 5]];

/// 16-cell windowing grid; one hotspot may anchor inside each cell.
const HOTSPOT_CELL_W: i32 = 28;
const HOTSPOT_CELL_H: i32 = 20;

/// If (x, y) sits inside an active hotspot, return its top-left anchor
/// and the (dx, dy) offset within the patch. Only checks the (cx-1, cy)
/// / (cx, cy) pair on each axis · anchors in (cx+1, *) or (*, cy+1)
/// can't extend left/up into the current cell, so those 5 neighbors are
/// always misses and the check skips them.
pub fn hotspot_at(x: i32, y: i32, seed: u32) -> Option<(i32, i32, i32, i32)> {
    let cx = x.div_euclid(HOTSPOT_CELL_W);
    let cy = y.div_euclid(HOTSPOT_CELL_H);
    for dcy in [-1i32, 0] {
        for dcx in [-1i32, 0] {
            let ccx = cx + dcx;
            let ccy = cy + dcy;
            let h = hash2(ccx, ccy, seed.wrapping_add(0xFEED_5EED));
            // Roughly 1 in 4 grid cells gets a hotspot. Sparse enough to
            // feel like a find, common enough to actually encounter.
            if h % 4 != 0 {
                continue;
            }
            let span_x = (HOTSPOT_CELL_W - HOTSPOT_W).max(1);
            let span_y = (HOTSPOT_CELL_H - HOTSPOT_H).max(1);
            let ox = ((h >> 4) as i32).rem_euclid(span_x);
            let oy = ((h >> 12) as i32).rem_euclid(span_y);
            let ax = ccx * HOTSPOT_CELL_W + ox;
            let ay = ccy * HOTSPOT_CELL_H + oy;
            let dx = x - ax;
            let dy = y - ay;
            if dx >= 0 && dx < HOTSPOT_W && dy >= 0 && dy < HOTSPOT_H {
                return Some((ax, ay, dx, dy));
            }
        }
    }
    None
}

pub fn is_hotspot(x: i32, y: i32, seed: u32) -> bool {
    hotspot_at(x, y, seed).is_some()
}

/// Pick the spinner glyph for one cell of a hotspot at this anim tick.
/// The same foreground color is reused from the underlying water style;
/// only the character changes so the hotspot blends with the water.
pub fn hotspot_glyph(dx: i32, dy: i32, tick: u64) -> char {
    let phase = HOTSPOT_PHASE[dy as usize][dx as usize] as u64;
    // 12-frame cycle so each cell takes its turn as the active spinner;
    // tick / 2 slows the wheel to ~10 frames/sec at 20 fps.
    let frame = (tick / 2 + phase) % 12;
    match frame {
        0 => '◉',
        1 => '◎',
        2 => '○',
        3 => '·',
        _ => '.',
    }
}

/// Region noise that marks "lakebed cave zones" · patches of the world
/// where the underground is mostly flooded. Cheap to evaluate (2 sines).
pub fn lakebed_region(x: i32, y: i32, seed: u32) -> bool {
    let fx = x as f32;
    let fy = y as f32;
    let s = (fx * 0.030 + fy * 0.040 + (seed as f32 * 0.0023)).sin();
    let t = (fx * 0.050 - fy * 0.027 + (seed as f32 * 0.0017)).cos();
    s + t > 1.2
}

/// A lakebed entrance: a wooden A-frame that sits on a lake island and
/// descends into flooded lakebed caves. Requirements:
///   - sparse hash gate (~1/1200 cells pass)
///   - anchor + 3x2 frame + southern approach all sit on island land
///     (grass or sand). Without this the frame dangles over water and
///     the entrance is unreachable.
///   - underground (x,y) must fall inside a lakebed_region so descending
///     opens flooded caves instead of dry stone.
pub fn is_lakebed_entrance_anchor(x: i32, y: i32, seed: u32) -> bool {
    let h = hash2(x, y, seed.wrapping_add(0x1A4E_BED0));
    if h % 1200 != 3 {
        return false;
    }
    if y >= 4 {
        return false;
    }
    if in_village_zone(x, y) {
        return false;
    }
    if !lakebed_region(x, y, seed) {
        return false;
    }
    let on_island = |x: i32, y: i32| -> bool {
        let i = cached_water_info(x, y, seed);
        i.island_grass || i.island_sand
    };
    if !on_island(x, y) {
        return false;
    }
    for dx in -1..=1i32 {
        for dy in -1..=0i32 {
            if dx == 0 && dy == 0 {
                continue;
            }
            if !on_island(x + dx, y + dy) {
                return false;
            }
        }
    }
    if !on_island(x, y + 1) {
        return false;
    }
    true
}

fn mine_entrance_tile_at(x: i32, y: i32, seed: u32) -> Option<Tile> {
    if is_mine_entrance_anchor(x, y, seed) || is_lakebed_entrance_anchor(x, y, seed) {
        return Some(Tile::MineEntrance);
    }
    // frame cells: anchor is at (ax, ay) with frame at the 5 cells of the
    // 3-wide, 2-tall box (excluding the anchor itself which is the opening).
    for dx in -1..=1i32 {
        for dy in -1..=0i32 {
            if dx == 0 && dy == 0 {
                continue;
            }
            if is_mine_entrance_anchor(x - dx, y - dy, seed)
                || is_lakebed_entrance_anchor(x - dx, y - dy, seed)
            {
                return Some(Tile::MineFrame);
            }
        }
    }
    // Rocky halo: surround the entrance with a stone outcrop so it looks
    // like a mineshaft cut into rock instead of standing in grass. Halo
    // is a 7x5 ellipse-ish area around the anchor, minus the frame cells.
    for dx in -3..=3i32 {
        for dy in -3..=1i32 {
            let in_frame = (-1..=1).contains(&dx) && (-1..=0).contains(&dy);
            if in_frame {
                continue;
            }
            // skip the cells directly south (player's approach lane)
            if dx.abs() <= 1 && dy == 1 {
                continue;
            }
            let ax = x - dx;
            let ay = y - dy;
            if is_mine_entrance_anchor(ax, ay, seed) {
                return Some(Tile::Rock);
            }
        }
    }
    None
}

/// Cellular cave noise: combines two coarse sines + jitter to carve organic
/// open/closed patches in the mines.
fn cave_open_at(x: i32, y: i32, seed: u32) -> bool {
    let fx = x as f32;
    let fy = y as f32;
    let s1 = (fx * 0.12 + fy * 0.09 + (seed as f32 * 0.0001)).sin();
    let s2 = (fx * 0.07 - fy * 0.11 + (seed as f32 * 0.0003)).sin();
    let s3 = (fx * 0.21 + fy * 0.17 + (seed as f32 * 0.0007)).sin();
    let v = s1 + s2 * 0.7 + s3 * 0.4;
    let jitter = (hash2(x, y, seed.wrapping_add(0xCAFE_5A1A)) as f32 / u32::MAX as f32) * 0.6 - 0.3;
    v + jitter > -0.2
}

/// True when (x,y) is a mines wall (closed) cell that touches at least one
/// open cell. Ores spawn only here so they hug the borders of wall masses.
fn is_mines_wall_margin(x: i32, y: i32, seed: u32) -> bool {
    if cave_open_at(x, y, seed) {
        return false;
    }
    for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
        if cave_open_at(x + dx, y + dy, seed) {
            return true;
        }
    }
    false
}

/// Same idea as `is_mines_wall_margin` but for the inferno's cave_open noise.
fn is_inferno_wall_margin(x: i32, y: i32, seed: u32) -> bool {
    if cave_open_at(x, y, seed) {
        return false;
    }
    for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
        if cave_open_at(x + dx, y + dy, seed) {
            return true;
        }
    }
    false
}

/// True when (x,y) is a wall cell with NO open neighbor in any of the 8
/// directions · i.e. fully buried inside a wall mass. Rendered pitch black
/// so the cave reads as solid stone instead of a sea of tiled hashes.
/// Water counts as air here: a neighbor that renders as water (lakebed
/// pools in the mines, hot-spring water spread by the 1-cell render
/// offset, etc.) means the player can see through to this wall, so don't
/// blank it out.
fn is_buried_wall(world: &World, x: i32, y: i32, seed: u32) -> bool {
    if cave_open_at(x, y, seed) {
        return false;
    }
    for dy in -1..=1i32 {
        for dx in -1..=1i32 {
            if dx == 0 && dy == 0 {
                continue;
            }
            let nx = x + dx;
            let ny = y + dy;
            if cave_open_at(nx, ny, seed) {
                return false;
            }
            if matches!(
                world.get(nx, ny),
                Tile::Water | Tile::MineralWater | Tile::DeepWater | Tile::Lava
            ) {
                return false;
            }
        }
    }
    true
}

fn mineral_pool_at(x: i32, y: i32, seed: u32) -> bool {
    let fx = x as f32;
    let fy = y as f32;
    let s = (fx * 0.18 + fy * 0.15 + (seed as f32 * 0.0011)).sin();
    let t = (fx * 0.09 - fy * 0.22 + (seed as f32 * 0.0013)).cos();
    s + t > 1.4
}

/// Lava pockets in the inferno: noticeably more common than mineral pools.
fn lava_pool_at(x: i32, y: i32, seed: u32) -> bool {
    let fx = x as f32;
    let fy = y as f32;
    let s = (fx * 0.14 + fy * 0.16 + (seed as f32 * 0.0019)).sin();
    let t = (fx * 0.11 - fy * 0.19 + (seed as f32 * 0.0023)).cos();
    s + t > 0.8
}

/// Sand bars under the ocean · rounded patches of light seabed in the deep.
fn seabed_patch_at(x: i32, y: i32, seed: u32) -> bool {
    let fx = x as f32;
    let fy = y as f32;
    let s = (fx * 0.04 + fy * 0.05 + (seed as f32 * 0.0017)).sin();
    let t = (fx * 0.08 - fy * 0.03 + (seed as f32 * 0.0021)).cos();
    s * 0.7 + t * 0.6 > 0.4
}

/// Coral: same 4-cell anchor system as trees, but on the seabed.
fn coral_at(x: i32, y: i32, seed: u32) -> Option<Tile> {
    for dx in -1..=1i32 {
        for dy in 0..=1i32 {
            let ax = x - dx;
            let ay = y - dy;
            if !is_coral_anchor(ax, ay, seed) {
                continue;
            }
            // anchor (dx=0, dy=0) is the trunk; dy=1 above is canopy
            if dx == 0 && dy == 0 {
                return Some(Tile::CoralTrunk);
            }
            if dy == 1 && dx.abs() <= 1 {
                return Some(Tile::CoralCanopy);
            }
        }
    }
    None
}

fn is_coral_anchor(x: i32, y: i32, seed: u32) -> bool {
    // grid-based winner-takes-cell selection so coral never overlaps.
    let gx = x.div_euclid(5);
    let gy = y.div_euclid(3);
    let base = gx * 5;
    let base_y = gy * 3;
    let mut best = u32::MAX;
    let mut best_xy = (base, base_y);
    for cx in base..base + 5 {
        for cy in base_y..base_y + 3 {
            let h = hash2(cx, cy, seed.wrapping_add(0xC0_5A_1A_1A));
            if h < best {
                best = h;
                best_xy = (cx, cy);
            }
        }
    }
    // sparse coral: only ~18% of grid cells actually grow a coral structure
    best_xy == (x, y) && (best % 100) < 18
}

fn village_oak_glyph(x: i32, y: i32) -> Option<(char, Style)> {
    for &(ax, ay) in VILLAGE_OAKS {
        let dx = x - ax;
        let dy = y - ay;
        let anchor_hash = hash2(ax, ay, 0xCACE_F00D);
        // trunk - paired [ ] stacked two rows tall; upper row darker so
        // the trunk reads as receding shadow under the canopy.
        if (dy == 0 || dy == -1) && (dx == 0 || dx == 1) {
            let g = if dx == 0 { '[' } else { ']' };
            let r = 145 + (anchor_hash % 25) as u8;
            let gc = 100 + (anchor_hash % 22) as u8;
            let b = 60 + (anchor_hash % 18) as u8;
            let (r, gc, b) = if dy == -1 {
                (
                    r.saturating_sub(45),
                    gc.saturating_sub(30),
                    b.saturating_sub(20),
                )
            } else {
                (r, gc, b)
            };
            return Some((
                g,
                Style::default()
                    .fg(Color::Rgb(r, gc, b))
                    .add_modifier(Modifier::BOLD),
            ));
        }
        // canopy cells get one of 4 leaf bases per-cell for variety
        let cell_hash = hash2(x, y, anchor_hash.wrapping_add(0x9AAA));
        let base = match cell_hash % 5 {
            0 => (95, 160, 85),  // bright green
            1 => (115, 145, 60), // yellow-green
            2 => (70, 130, 70),  // deep green
            3 => (135, 155, 70), // olive
            _ => (90, 145, 95),  // muted teal-green
        };
        // wide canopy
        if (dy == -2 || dy == -3) && (-2..=3).contains(&dx) {
            let g = match cell_hash % 6 {
                0 => '%',
                1 => '@',
                2 => '#',
                3 => '&',
                4 => '*',
                _ => 'o',
            };
            return Some(leaf_style(g, anchor_hash, base, x, y));
        }
        // top canopy
        if dy == -4 && (-1..=2).contains(&dx) {
            let g = match dx {
                -1 => '/',
                2 => '\\',
                _ => match cell_hash % 3 {
                    0 => '#',
                    1 => '%',
                    _ => '&',
                },
            };
            return Some(leaf_style(g, anchor_hash, base, x, y));
        }
    }
    None
}

fn tree_render(x: i32, y: i32, seed: u32) -> (char, Style) {
    let Some((ax, ay, sp, part)) = find_tree_anchor(x, y, seed) else {
        return (' ', Style::default());
    };
    let anchor_hash = hash2(ax, ay, seed.wrapping_add(0xAA55_AA55));
    match (sp, part) {
        (TreeSpecies::Round, TreePart::Trunk) => trunk_style(anchor_hash, '|'),
        (TreeSpecies::Round, TreePart::Canopy) => {
            // Per-cell roll over an extended glyph palette so the same
            // crown reads as a clump of mixed leaves rather than three
            // identical letters in a row.
            const CHARS: &[char] = &['8', '0', 'O', 'C', '(', ')', 'D'];
            let h = hash2(x, y, anchor_hash);
            let g = CHARS[(h as usize) % CHARS.len()];
            leaf_style(g, anchor_hash, (90, 145, 80), x, y)
        }
        (TreeSpecies::Pine, TreePart::Trunk) => trunk_style(anchor_hash, 'I'),
        (TreeSpecies::Pine, TreePart::Canopy) => {
            let dx = x - ax;
            let dy = y - ay;
            let g = if dy == -2 {
                '^'
            } else if dy == -1 {
                if dx == 0 {
                    'A'
                } else {
                    '/'
                }
            } else {
                '/'
            };
            leaf_style(g, anchor_hash, (70, 125, 75), x, y)
        }
        (TreeSpecies::Bush, _) => {
            let g = match anchor_hash % 3 {
                0 => 'o',
                1 => '*',
                _ => 'q',
            };
            leaf_style(g, anchor_hash, (115, 150, 85), x, y)
        }
        (TreeSpecies::BigOak, TreePart::Trunk) => {
            // 2-wide trunk: paired `[ ]` like the village oaks. Darker
            // bark so it reads as one of the bigger species in the forest.
            let dx = x - ax;
            let g = if dx == 0 { '[' } else { ']' };
            let r = 130 + (anchor_hash % 22) as u8;
            let gc = 85 + (anchor_hash % 18) as u8;
            let b = 55 + (anchor_hash % 14) as u8;
            (
                g,
                Style::default()
                    .fg(Color::Rgb(r, gc, b))
                    .add_modifier(Modifier::BOLD),
            )
        }
        (TreeSpecies::BigOak, TreePart::Canopy) => {
            let dx = x - ax;
            let dy = y - ay;
            // dy=-1 is the back-trunk row (walkable but trunk-looking).
            if dy == -1 {
                let g = if dx == 0 { '[' } else { ']' };
                let r = (130 + (anchor_hash % 22) as u8).saturating_sub(45);
                let gc = (85 + (anchor_hash % 18) as u8).saturating_sub(30);
                let b = (55 + (anchor_hash % 14) as u8).saturating_sub(20);
                return (
                    g,
                    Style::default()
                        .fg(Color::Rgb(r, gc, b))
                        .add_modifier(Modifier::BOLD),
                );
            }
            let cell_hash = hash2(x, y, anchor_hash.wrapping_add(0x9AAA));
            let g = match cell_hash % 6 {
                0 => '%',
                1 => '@',
                2 => '#',
                3 => '&',
                4 => '*',
                _ => 'o',
            };
            leaf_style(g, anchor_hash, (95, 155, 80), x, y)
        }
        (TreeSpecies::TallPine, TreePart::Trunk) => trunk_style(anchor_hash, 'I'),
        (TreeSpecies::TallPine, TreePart::Canopy) => {
            let dx = x - ax;
            let dy = y - ay;
            let g = if dy == -3 {
                '^'
            } else if dy == -2 {
                if dx == 0 {
                    'A'
                } else {
                    '/'
                }
            } else if dy == -1 {
                if dx == 0 {
                    'A'
                } else {
                    '/'
                }
            } else {
                '/'
            };
            leaf_style(g, anchor_hash, (65, 115, 70), x, y)
        }
    }
}

fn trunk_style(anchor_hash: u32, g: char) -> (char, Style) {
    let r = 130 + (anchor_hash % 30) as u8;
    let gc = 88 + (anchor_hash % 22) as u8;
    let b = 55 + (anchor_hash % 18) as u8;
    (
        g,
        Style::default()
            .fg(Color::Rgb(r, gc, b))
            .add_modifier(Modifier::BOLD),
    )
}

fn leaf_style(g: char, anchor_hash: u32, base: (u8, u8, u8), x: i32, y: i32) -> (char, Style) {
    let tint_r = (anchor_hash % 18) as i32 - 9;
    let tint_g = ((anchor_hash >> 8) % 18) as i32 - 9;
    let tint_b = ((anchor_hash >> 16) % 18) as i32 - 9;
    let base = (
        (base.0 as i32 + tint_r).clamp(0, 255) as u8,
        (base.1 as i32 + tint_g).clamp(0, 255) as u8,
        (base.2 as i32 + tint_b).clamp(0, 255) as u8,
    );
    (g, Style::default().fg(shade(base, x, y, 0xAA55_AA56, 10)))
}

fn rock_glyph(x: i32, y: i32) -> (char, Style) {
    let v = hash2(x, y, 0xF00D_F00D) % 2;
    let (g, base) = match v {
        0 => ('o', (121, 121, 121)),
        _ => ('O', (143, 143, 143)),
    };
    (g, Style::default().fg(shade(base, x, y, 0xF00D_F00D, 12)))
}

fn is_medium_rock_anchor(x: i32, y: i32, seed: u32, density: f32) -> bool {
    if in_village_zone(x, y) {
        return false;
    }
    if y >= 4 {
        return false;
    }
    if cached_water_body_at(x, y, seed) {
        return false;
    }
    let h = hash2(x, y, seed.wrapping_add(0xDEAF_BEAD)) as f32 / u32::MAX as f32;
    h < density
}

fn medium_rock_at(x: i32, y: i32, seed: u32, density: f32) -> bool {
    is_medium_rock_anchor(x, y, seed, density) || is_medium_rock_anchor(x - 1, y, seed, density)
}

fn medium_rock_glyph(x: i32, y: i32, seed: u32) -> (char, Style) {
    let p = biome_params(cached_biome_at(x, y, seed));
    let density = p.medium_rock;
    let (anchor_x, _) = if is_medium_rock_anchor(x, y, seed, density) {
        (x, y)
    } else {
        (x - 1, y)
    };
    let dx = x - anchor_x;
    let template = hash2(anchor_x, y, 0xC0DE_BABE) % 2;
    let g = match (template, dx) {
        (0, 0) => '[',
        (0, _) => ']',
        (_, 0) => '/',
        (_, _) => '\\',
    };
    let base = (130, 130, 130);
    (
        g,
        Style::default().fg(shade(base, anchor_x, y, 0xDEAF_BEAD, 10)),
    )
}

fn pebble_glyph(x: i32, y: i32) -> (char, Style) {
    let v = hash2(x, y, 0xABCD_1234) % 3;
    let g = match v {
        0 => '.',
        1 => ',',
        _ => '`',
    };
    (
        g,
        Style::default().fg(shade((127, 116, 99), x, y, 0xABCD_1234, 15)),
    )
}

fn flower_glyph(x: i32, y: i32) -> (char, Style) {
    let h = hash2(x, y, 0xFFEE_DD11) % 3;
    let color = match h {
        0 => Color::Rgb(198, 193, 165),
        1 => Color::Rgb(187, 165, 143),
        _ => Color::Rgb(176, 154, 165),
    };
    ('*', Style::default().fg(color))
}

fn big_rock_glyph(x: i32, y: i32, seed: u32) -> (char, Style) {
    let mut anchor = (0, 0);
    let mut found = false;
    'find: for dy in 0..2i32 {
        for dx in 0..2i32 {
            let ax = x - dx;
            let ay = y - dy;
            let density = biome_params(cached_biome_at(ax, ay, seed)).big_rock;
            if is_big_rock_anchor(ax, ay, seed, density) {
                anchor = (ax, ay);
                found = true;
                break 'find;
            }
        }
    }
    if !found {
        return ('#', Style::default().fg(Color::Rgb(120, 120, 120)));
    }
    let _ = (x, y);
    let g = '#';
    let shade = hash2(anchor.0, anchor.1, 0xCAFE_BABE) % 40;
    let base = 121 + shade as u8;
    (
        g,
        Style::default()
            .fg(Color::Rgb(base, base, base))
            .add_modifier(Modifier::BOLD),
    )
}

fn village_tile(x: i32, y: i32) -> Option<Tile> {
    // perimeter walls first - they may overlap house corners visually
    if let Some(t) = village_perimeter(x, y) {
        return Some(t);
    }

    // The buildings, straight off the one table. An L-shaped house's
    // notch and a Roman court come back as `None` and as paving
    // respectively, so the yard inside the plan reads as yard.
    if let Some(b) = home_build_at(x, y) {
        if let Some(t) = build_tile(&b, x, y) {
            return Some(t);
        }
    }

    // pier and well · pier sits over the path so the dock visibly extends
    // through the south gate instead of being masked by the corridor.
    if pier_cell(x, y) {
        return Some(Tile::Dock);
    }
    if (x, y) == (0, -1) {
        return Some(Tile::Well);
    }
    // hand-placed oaks
    if let Some(t) = village_oak_at(x, y) {
        return Some(t);
    }
    // lampposts and benches
    if let Some(t) = village_decor(x, y) {
        return Some(t);
    }
    // pathways inside the walls
    if village_path(x, y) {
        return Some(Tile::Path);
    }
    None
}

// Hand-placed oaks. Four stand on the market square, two at each end,
// which is what a town square has trees for: they break up a very large
// area of paving and give the strollers something to walk round. The
// rest fill the yards behind the high street. The canopy runs four rows
// north of the trunk and three columns east of it, so every anchor here
// is checked against the footprints by `village_oaks_stand_clear`.
const VILLAGE_OAKS: &[(i32, i32)] = &[
    (-14, -20),
    (-14, -26),
    (-14, -32),
    (12, -20),
    (12, -26),
    (12, -32),
];

fn village_oak_at(x: i32, y: i32) -> Option<Tile> {
    for &(ax, ay) in VILLAGE_OAKS {
        let dx = x - ax;
        let dy = y - ay;
        // Trunk: 2 wide, 2 tall. Only the *front* row (dy=0) actually
        // blocks the player; the row behind it (dy=-1) is tagged as
        // TreeCanopy so it's walkable, but `village_oak_glyph` still
        // renders the dark `[ ]` trunk visual there. Effect: the player
        // can step behind the trunk and look slightly hidden.
        if dy == 0 && (dx == 0 || dx == 1) {
            return Some(Tile::TreeTrunk);
        }
        if dy == -1 && (dx == 0 || dx == 1) {
            return Some(Tile::TreeCanopy);
        }
        // wide canopy: 5 wide, rows -2 and -3
        if (dy == -2 || dy == -3) && (-2..=3).contains(&dx) {
            return Some(Tile::TreeCanopy);
        }
        // top canopy: 3 wide, row -4
        if dy == -4 && (-1..=2).contains(&dx) {
            return Some(Tile::TreeCanopy);
        }
    }
    None
}

const VILLAGE_LAMPS: &[(i32, i32)] = &[
    // The quay yard, where the player spawns.
    (-8, 2),
    (8, 2),
    (-9, -6),
    (9, -6),
    // The spine, between the rod shop and the school.
    (-3, -12),
    (3, -12),
    // The market square: its four corners, then a pair on each side of
    // the hall so the stalls are lit from both ends of the aisle.
    (-13, -19),
    (13, -19),
    (-13, -39),
    (13, -39),
    (-6, -23),
    (6, -23),
    (-6, -35),
    (6, -35),
    // Street junctions, and the inside of each of the three gates.
    (-5, -52),
    (5, -52),
    (-3, -58),
    (3, -58),
    (-29, 0),
    (29, 0),
    (-20, 0),
    (20, 0),
];

const VILLAGE_BENCHES: &[(i32, i32)] = &[
    // Round the well in the quay yard.
    (-4, 0),
    (4, 0),
    (-4, 1),
    (4, 1),
    // Facing the market hall from both ends of the square.
    (-7, -22),
    (-6, -22),
    (6, -22),
    (7, -22),
    (-7, -36),
    (-6, -36),
    (6, -36),
    (7, -36),
];

// Market stalls: two aisles running up either flank of the hall and a
// row across each end of it, so the square is a market and not a very
// large yard with one building in it. Three cells apart, which leaves
// two clear cells between every pair for people to walk through - the
// stall itself blocks, and a solid row would wall the square in half.
const VILLAGE_STALLS: &[(i32, i32)] = &[
    // West aisle.
    (-8, -33),
    (-8, -31),
    (-8, -29),
    (-8, -27),
    (-8, -25),
    // East aisle.
    (8, -33),
    (8, -31),
    (8, -29),
    (8, -27),
    (8, -25),
    // South row, in front of the hall door.
    (-8, -21),
    (-5, -21),
    (-2, -21),
    (1, -21),
    (4, -21),
    (7, -21),
    // North row.
    (-8, -37),
    (-5, -37),
    (-2, -37),
    (1, -37),
    (4, -37),
    (7, -37),
];

fn village_decor(x: i32, y: i32) -> Option<Tile> {
    if VILLAGE_LAMPS.contains(&(x, y)) {
        return Some(Tile::Lamppost);
    }
    if VILLAGE_BENCHES.contains(&(x, y)) {
        return Some(Tile::Bench);
    }
    if VILLAGE_STALLS.contains(&(x, y)) {
        return Some(Tile::Stall);
    }
    None
}

/// True inside the market square's paving, which is where the crowd is.
/// The renderer reads this to put more strollers here than on an
/// ordinary street: a market with the same thin scatter of people as a
/// back lane is not a market.
pub fn in_market_square(x: i32, y: i32) -> bool {
    (MARKET_X0..=MARKET_X1).contains(&x) && (MARKET_Y0..=MARKET_Y1).contains(&y)
}

const MARKET_X0: i32 = -15;
const MARKET_X1: i32 = 15;
const MARKET_Y0: i32 = -40;
const MARKET_Y1: i32 = -17;

/// Which way a market stall faces, as a unit step in world cells.
///
/// A model that nobody turns faces south, because south is where the
/// camera is, and twenty-two stalls on a square all facing south are
/// twenty-two stalls showing the square their backs and selling to the
/// sea. So the answer is derived, in two parts.
///
/// First the rank. `VILLAGE_STALLS` is laid out as rows: two aisles up
/// either flank of the hall, three cells apart, and a row across each
/// end of it. A stall's nearest neighbour in the list says which way
/// its own row runs, and a stall faces *square across* its row - that
/// is what keeps a row of awnings parallel instead of each one skewed
/// at its own angle towards a point.
///
/// Then the side. Of the two ways across the row, the one that points
/// at the middle of the square is the one with a customer standing in
/// it. The window is three cells because the rows are two apart along
/// an aisle and three apart across an end, which is the only thing that
/// tells the corner stalls which row they are in.
pub fn stall_facing(x: i32, y: i32) -> (i32, i32) {
    let near = |along_x: bool| {
        VILLAGE_STALLS.iter().any(|&(sx, sy)| {
            if along_x {
                sy == y && sx != x && (sx - x).abs() <= 3
            } else {
                sx == x && sy != y && (sy - y).abs() <= 3
            }
        })
    };
    // Centre of the paved square this stall stands on. Every stall is
    // on the market square; anything that ever stands elsewhere keeps
    // the old southward facing rather than pointing at nothing.
    if !in_market_square(x, y) {
        return (0, 1);
    }
    let cx = (MARKET_X0 + MARKET_X1) as f32 * 0.5;
    let cy = (MARKET_Y0 + MARKET_Y1) as f32 * 0.5;
    // A row running along x is crossed along y, and the other way
    // about. With no neighbour at all, fall back to whichever axis the
    // middle of the square lies further along.
    let across_y = if near(true) {
        true
    } else if near(false) {
        false
    } else {
        (cy - y as f32).abs() >= (cx - x as f32).abs()
    };
    if across_y {
        (0, if cy >= y as f32 { 1 } else { -1 })
    } else {
        (if cx >= x as f32 { 1 } else { -1 }, 0)
    }
}

// Village wall geometry. Two cells thick all the way round, which is
// what the wall code reads as `Castle` tier.
//
//   y = TOP_SHADOW   outer face of the north run
//   y = TOP_EDGE     inner face of the north run
//   y in between     side columns, two each side, interior empty
//   y = BOT_CAP      inner face of the south run
//   y = BOT_EDGE     outer face of the south run
//
// The ring is square on purpose: 67 by 68 cells. It used to be 101 by
// 24, which read as a ribbon of houses rather than as a town, and a
// curtain you are meant to believe a guard patrols cannot be four times
// longer in one direction than the other. The south run is pinned at
// y = 4/5 because the shore is there, so all the growth is northward.
const WALL_L_OUT: i32 = -33;
const WALL_L_IN: i32 = -32;
const WALL_R_IN: i32 = 32;
const WALL_R_OUT: i32 = 33;
const WALL_TOP_SHADOW: i32 = -62;
const WALL_TOP_EDGE: i32 = -61;
const WALL_BOT_CAP: i32 = 4;
const WALL_BOT_EDGE: i32 = 5;

fn dock_gap_x(x: i32) -> bool {
    (-3..=4).contains(&x)
}

fn pier_cell(x: i32, y: i32) -> bool {
    // main column: extends north into the village fence at y=3,4 so the
    // pier visibly threads through the south gate rather than starting
    // flush with the wall.
    if (-3..=4).contains(&x) && (3..=12).contains(&y) {
        return true;
    }
    // left arm at far end - 3 tall
    if (-13..=-4).contains(&x) && (10..=12).contains(&y) {
        return true;
    }
    // right arm at far end - 3 tall
    if (5..=14).contains(&x) && (10..=12).contains(&y) {
        return true;
    }
    false
}

fn north_gate_x(x: i32) -> bool {
    (-3..=3).contains(&x)
}

// On the high street, so the road runs gate to gate. The side gates
// used to sit eight cells north of the only paving that reached them,
// which left two paved runs dead-ending into the curtain and two
// gateways you found by walking over grass.
fn side_gate_y(y: i32) -> bool {
    (-2..=2).contains(&y)
}

fn village_perimeter(x: i32, y: i32) -> Option<Tile> {
    let in_box_x = x >= WALL_L_OUT && x <= WALL_R_OUT;
    let in_side_y = y >= WALL_TOP_EDGE && y <= WALL_BOT_CAP;

    // top shadow row (no corners), skip north gate
    if y == WALL_TOP_SHADOW && x >= WALL_L_IN && x <= WALL_R_IN && !north_gate_x(x) {
        return Some(Tile::Wall);
    }
    // top edge row, skip north gate
    if y == WALL_TOP_EDGE && in_box_x && !north_gate_x(x) {
        return Some(Tile::Wall);
    }
    // side columns, skip east/west gates
    if in_side_y && (x == WALL_L_OUT || x == WALL_L_IN || x == WALL_R_IN || x == WALL_R_OUT) {
        if side_gate_y(y) {
            return None;
        }
        return Some(Tile::Wall);
    }
    // bottom cap and bottom edge skip dock gap
    if y == WALL_BOT_CAP && in_box_x && !dock_gap_x(x) {
        return Some(Tile::Wall);
    }
    if y == WALL_BOT_EDGE && in_box_x && !dock_gap_x(x) {
        return Some(Tile::Wall);
    }
    None
}

/// The home village's paving, as inclusive rectangles. One contiguous
/// network: every rectangle touches another, so there is no paved run
/// that dead-ends into the curtain and no door whose step is on grass
/// the paving never reached.
const VILLAGE_PAVING: &[(i32, i32, i32, i32)] = &[
    // The market square, at the middle of the town.
    (MARKET_X0, MARKET_Y0, MARKET_X1, MARKET_Y1),
    // The quay yard, just inside the south gate: the spawn, the well,
    // the benches and most of the tutorial.
    (-9, -7, 9, 3),
    // The spine, north gate to the dock, through both squares.
    (-3, -60, 3, 4),
    // The high street, side gate to side gate.
    (-31, -2, 31, 2),
    // The lane behind the high street's two rows of buildings. Stops
    // short of the rod shop and the school, which stand in the way.
    (-31, -14, -12, -12),
    (12, -14, 31, -12),
    // Roads down the market square's west and east sides.
    (-20, MARKET_Y0, -16, MARKET_Y1),
    (16, MARKET_Y0, 20, MARKET_Y1),
    // The two lanes serving the buildings that close the square east
    // and west, one north of each pair and one in front of it.
    (-31, -32, -16, -30),
    (16, -32, 31, -30),
    (-28, -20, -16, -18),
    (16, -20, 28, -18),
    // The road across the square's north side, which is also what the
    // row of houses behind it opens onto.
    (-31, -43, 31, -41),
    // The north lane, between that row and the last street of housing.
    (-31, -53, 31, -51),
    // Back lanes down both flanks, tying every cross lane to the high
    // street so the circuit closes.
    (-31, -59, -29, 2),
    (29, -59, 31, 2),
];

fn village_path(x: i32, y: i32) -> bool {
    VILLAGE_PAVING
        .iter()
        .any(|&(x0, y0, x1, y1)| (x0..=x1).contains(&x) && (y0..=y1).contains(&y))
}

/// A cell of carriageway: paving that is a *street* rather than the
/// open floor of a square.
///
/// The village was all one tile, `Path`, and a square and a lane
/// drawn with the same stones read as neither. A road is told from a
/// yard by its shape and nothing else: a long thin rectangle is a
/// street, a broad one is a square. Everything below falls out of
/// that, so the street network stays whatever the paving actually
/// says and cannot drift from it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoadCell {
    /// True where the carriageway runs along world x.
    pub along_x: bool,
    /// Centre line of the carriageway, in world cell coordinates. Half
    /// values are real: a four-wide street has its crown on a joint.
    pub mid: f32,
    /// Half the carriageway's width, in cells.
    pub half: f32,
    /// Where two streets cross. No ruts and no kerb: a junction is
    /// where every cart turns, so it is scoured flat and open on all
    /// four sides.
    pub junction: bool,
}

/// A rectangle of paving is a street if it is long and narrow, and the
/// floor of a square if it is not. Seven cells is the widest street in
/// the village (the spine through both squares) and eleven the
/// narrowest yard.
fn paving_is_road(r: (i32, i32, i32, i32)) -> bool {
    let (w, h) = ((r.2 - r.0 + 1), (r.3 - r.1 + 1));
    let (lo, hi) = (w.min(h), w.max(h));
    lo <= 7 && hi >= lo * 2
}

/// The carriageway at a world cell, or `None` on open paving and off
/// the paving entirely.
///
/// Where a street crosses a square the street wins: the roads down the
/// market square's flanks are inside the square's own rectangle, and
/// they are roads.
pub fn road_at(x: i32, y: i32) -> Option<RoadCell> {
    if !in_village_zone(x, y) {
        return None;
    }
    let mut best: Option<RoadCell> = None;
    let mut axes = 0u8;
    for &r in VILLAGE_PAVING {
        if !(r.0..=r.2).contains(&x) || !(r.1..=r.3).contains(&y) || !paving_is_road(r) {
            continue;
        }
        let (w, h) = ((r.2 - r.0 + 1), (r.3 - r.1 + 1));
        let along_x = w >= h;
        axes |= if along_x { 1 } else { 2 };
        let (mid, half) = if along_x {
            ((r.1 + r.3) as f32 * 0.5, h as f32 * 0.5)
        } else {
            ((r.0 + r.2) as f32 * 0.5, w as f32 * 0.5)
        };
        // The narrowest street covering the cell owns it. Where a lane
        // opens off a high street the lane's own crown is the one the
        // ruts should follow for the one cell they share.
        if best.map(|b| half < b.half).unwrap_or(true) {
            best = Some(RoadCell {
                along_x,
                mid,
                half,
                junction: false,
            });
        }
    }
    best.map(|b| RoadCell {
        junction: axes == 3,
        ..b
    })
}

/// Which sides of a road cell carry a kerb: the ones where the
/// carriageway meets something that is not paving at all.
///
/// Not every road edge. A street running into a square has no kerb on
/// that side, because the stones carry straight on; the kerb is the
/// line between the made road and the ground beside it, and that is
/// the line that says "road" at this scale.
///
/// Answered as `(low side, high side)` across the run, low meaning the
/// smaller world coordinate.
pub fn road_kerbs(x: i32, y: i32, r: &RoadCell) -> (bool, bool) {
    if r.junction {
        return (false, false);
    }
    let (lo, hi) = if r.along_x {
        ((x, y - 1), (x, y + 1))
    } else {
        ((x - 1, y), (x + 1, y))
    };
    let edge = |(cx, cy): (i32, i32)| !village_path(cx, cy);
    // Only the outermost cell of the carriageway can carry one: a kerb
    // in the middle of a road is a wall.
    let across = if r.along_x { y as f32 } else { x as f32 };
    (
        edge(lo) && across <= r.mid - r.half + 0.51,
        edge(hi) && across >= r.mid + r.half - 0.51,
    )
}

fn perimeter_glyph(x: i32, y: i32) -> Option<(char, Style)> {
    let style = || {
        Style::default()
            .fg(Color::Rgb(160, 130, 90))
            .add_modifier(Modifier::BOLD)
    };
    let g = match (x, y) {
        // top shadow row: only underscores
        (_, WALL_TOP_SHADOW) => '_',
        // top edge corners
        (WALL_L_OUT, WALL_TOP_EDGE) => '/',
        (WALL_R_OUT, WALL_TOP_EDGE) => '\\',
        (_, WALL_TOP_EDGE) => '_',
        // bottom cap: pipes in the wall-thickness columns, underscores between
        (WALL_L_OUT, WALL_BOT_CAP) | (WALL_L_IN, WALL_BOT_CAP) => '|',
        (WALL_R_IN, WALL_BOT_CAP) | (WALL_R_OUT, WALL_BOT_CAP) => '|',
        (_, WALL_BOT_CAP) => '_',
        // bottom edge corners
        (WALL_L_OUT, WALL_BOT_EDGE) => '\\',
        (WALL_R_OUT, WALL_BOT_EDGE) => '/',
        (_, WALL_BOT_EDGE) => '_',
        // side columns (everything else under perimeter)
        _ => '|',
    };
    Some((g, style()))
}

const WELL_CELL: i32 = 60;

fn well_at(x: i32, y: i32, seed: u32) -> bool {
    if in_village_zone(x, y) {
        return false;
    }
    if y >= 4 {
        return false;
    }
    if cached_water_body_at(x, y, seed) {
        return false;
    }
    let cx = x.div_euclid(WELL_CELL);
    let cy = y.div_euclid(WELL_CELL);
    let h = hash2(cx, cy, seed.wrapping_add(0xDEAD_BABE));
    // ~25% of WELL_CELL cells host a well
    if h % 4 != 0 {
        return false;
    }
    let ox = ((h >> 4) as i32).rem_euclid(WELL_CELL);
    let oy = ((h >> 12) as i32).rem_euclid(WELL_CELL);
    cx * WELL_CELL + ox == x && cy * WELL_CELL + oy == y
}

fn jitter(x: i32, y: i32, salt: u32, range: i32) -> i32 {
    let h = hash2(x, y, salt);
    (h as i32 % (range * 2 + 1)) - range
}

fn shade(base: (u8, u8, u8), x: i32, y: i32, salt: u32, range: i32) -> Color {
    let dr = jitter(x, y, salt, range);
    let dg = jitter(x, y, salt.wrapping_add(1), range);
    let db = jitter(x, y, salt.wrapping_add(2), range);
    Color::Rgb(
        (base.0 as i32 + dr).clamp(0, 255) as u8,
        (base.1 as i32 + dg).clamp(0, 255) as u8,
        (base.2 as i32 + db).clamp(0, 255) as u8,
    )
}

/// Signed wave height at a cell. Drives both the glyph choice and, more
/// importantly, the background: painting the swell into the cell
/// backgrounds is what turns a field of `~` and `-` into a surface that
/// visibly moves.
fn water_field(x: i32, y: i32, tick: u64) -> f32 {
    let t = tick as f32 * 0.012;
    let fx = x as f32;
    let fy = y as f32;
    let q_x = (fx * 0.13 + fy * 0.19 + t * 0.83).sin() * 4.0;
    let q_y = (fx * 0.17 - fy * 0.11 + t * 0.71).sin() * 3.5;
    let wx = fx + q_x;
    let wy = fy + q_y;
    let amp1 = 0.55 + 0.25 * (t * 0.21).sin();
    let amp2 = 0.40 + 0.20 * (t * 0.29 + 1.3).sin();
    let w1 = (wx * 0.43 + wy * 0.17 + t * 0.95).sin() * amp1;
    let w2 = (wx * 0.13 + wy * 0.61 + t * 0.78).sin() * amp2;
    let cell_jitter = (hash2(x, y, 0xA11_BABE) as f32 / u32::MAX as f32 - 0.5) * 0.9;
    w1 + w2 + cell_jitter
}

/// Ocean background for one cell: the depth colour lifted toward a crest
/// tone by the local wave height, with a slow diagonal swell rolling
/// across it. Amplitude is deliberately tiny - this is ambient motion,
/// so it should register as "the sea is alive" and never as flicker.
fn water_surface_bg(depth_bg: Color, x: i32, y: i32, tick: u64, h: f32) -> Color {
    let crest = ((h + 1.6) / 3.2).clamp(0.0, 1.0);
    // Long diagonal swell: bands of constant x+y drifting one cell every
    // 6 ticks, i.e. a full band every ~8 seconds at 20fps.
    let swell = crate::theme::band(crate::theme::diag_wave(x, y, tick, 26, 6), 0.75);
    let lift = crest * 0.52 + swell * 0.30;
    crate::theme::mix(depth_bg, crate::theme::mix(depth_bg, CREST_TONE, 0.52), lift)
}

/// Target colour a fully-lit wave crest blends toward.
const CREST_TONE: Color = Color::Rgb(58, 104, 150);

fn water_anim(x: i32, y: i32, tick: u64) -> (char, Style) {
    water_glyph(x, y, water_field(x, y, tick))
}

/// Glyph + foreground for a water cell at a given wave height. The
/// palette is deliberately narrow and low-contrast now that the swell
/// lives in the background: foreground glyphs are foam texture on top of
/// the surface, not the surface itself.
fn water_glyph(x: i32, y: i32, h: f32) -> (char, Style) {
    let (glyph, base) = if h > 1.25 {
        ('~', (132, 168, 196))
    } else if h > 0.65 {
        ('~', (96, 128, 158))
    } else if h > 0.05 {
        ('-', (72, 100, 128))
    } else if h > -0.65 {
        (' ', (56, 80, 108))
    } else if h > -1.2 {
        ('\u{00b7}', (48, 70, 96))
    } else {
        (' ', (40, 60, 85))
    };
    (
        glyph,
        Style::default().fg(shade(base, x, y, 0xA11_BABE, 6)),
    )
}

/// Colour of whatever covers open ground in a biome: grass in a meadow,
/// sand in a desert, lichen on a tundra. Brighter than `ground_base`,
/// which is the soil underneath it.
///
/// Lifted out of `grass_anim` because the isometric renderer has to
/// arrive at the same answer, and a second table over there would drift
/// away from this one the first time either view was retuned.
pub fn biome_cover(b: Biome) -> (u8, u8, u8) {
    match b {
        Biome::Meadow => (72, 116, 72),
        Biome::Forest => (50, 88, 55),
        Biome::Rocky => (105, 110, 77),
        Biome::Scrub => (121, 116, 83),
        Biome::Desert => (187, 160, 105),
        Biome::Tundra => (187, 193, 193),
        Biome::Swamp => (66, 83, 55),
    }
}

fn grass_anim(x: i32, y: i32, _tick: u64, biome: Biome) -> (char, Style) {
    let base = biome_cover(biome);
    ('.', Style::default().fg(shade(base, x, y, 0x6C00_6C00, 14)))
}

fn wall_glyph(x: i32, y: i32) -> (char, Style) {
    let v = hash2(x, y, 0x1A11_F00D) % 4;
    let g = match v {
        0 => '|',
        1 => 'H',
        2 => '|',
        _ => '#',
    };
    (
        g,
        Style::default()
            .fg(shade((125, 90, 55), x, y, 0x1A11_F00D, 12))
            .add_modifier(Modifier::BOLD),
    )
}

/// Per-house wall variants. The house's door coords seed the variant
/// so every house renders with a distinct style · timber, brick, stone,
/// adobe, driftwood, etc. Cell-level noise still adds within-house
/// variation; the house seed only picks the palette + glyph family.
fn wall_glyph_for_house(x: i32, y: i32, door: (i32, i32)) -> (char, Style) {
    const FAMILIES: &[(&[char], (u8, u8, u8))] = &[
        // 0 · warm timber (vertical planks)
        (&['|', 'I', '|', '|'], (140, 95, 55)),
        // 1 · brick + mortar
        (&['#', '=', '#', 'H'], (155, 85, 70)),
        // 2 · fieldstone (jumbled stones)
        (&['o', 'O', '@', '0'], (140, 130, 115)),
        // 3 · adobe/sandstone
        (&['#', '%', '#', '#'], (190, 150, 95)),
        // 4 · bleached driftwood
        (&['|', '/', '\\', '|'], (180, 165, 140)),
        // 5 · dark slate
        (&['H', 'M', 'H', '#'], (80, 90, 110)),
        // 6 · mossy green-tinted
        (&['#', 'V', 'Y', '#'], (95, 130, 80)),
        // 7 · whitewashed cottage
        (&['|', ':', '|', '|'], (215, 210, 195)),
    ];
    let h = hash2(door.0, door.1, 0x5E5E_C0DE);
    let fam = &FAMILIES[(h as usize) % FAMILIES.len()];
    let g = fam.0[(hash2(x, y, h.wrapping_add(0xC011_C011)) as usize) % fam.0.len()];
    (
        g,
        Style::default()
            .fg(shade(fam.1, x, y, h ^ 0x1A11_F00D, 12))
            .add_modifier(Modifier::BOLD),
    )
}

fn roof_glyph(x: i32, y: i32) -> (char, Style) {
    let v = hash2(x, y, 0x720F_720F) % 3;
    let g = match v {
        0 => '#',
        1 => '%',
        _ => '#',
    };
    (
        g,
        Style::default()
            .fg(shade((160, 75, 55), x, y, 0x720F_720F, 12))
            .add_modifier(Modifier::BOLD),
    )
}

/// Per-house roof palettes. Same seeding scheme as wall_glyph_for_house.
fn roof_glyph_for_house(x: i32, y: i32, door: (i32, i32)) -> (char, Style) {
    const PALETTES: &[(&[char], (u8, u8, u8))] = &[
        // 0 · red clay tile
        (&['#', '%', '#'], (170, 70, 50)),
        // 1 · grey shingle
        (&['#', '=', '#'], (110, 110, 120)),
        // 2 · slate blue
        (&['#', '~', '#'], (75, 95, 130)),
        // 3 · mossy green
        (&['%', '#', '%'], (90, 130, 70)),
        // 4 · straw thatch
        (&['/', '\\', '/'], (200, 165, 95)),
        // 5 · dark tar
        (&['#', '#', '%'], (55, 50, 55)),
        // 6 · sun-bleached cream
        (&['#', '%', '#'], (220, 200, 160)),
        // 7 · copper-green patina
        (&['~', '%', '#'], (95, 150, 130)),
    ];
    let h = hash2(door.0, door.1, 0x720F_720F);
    let pal = &PALETTES[(h as usize) % PALETTES.len()];
    let g = pal.0[(hash2(x, y, h.wrapping_add(0xA10B_C0DE)) as usize) % pal.0.len()];
    (
        g,
        Style::default()
            .fg(shade(pal.1, x, y, h, 12))
            .add_modifier(Modifier::BOLD),
    )
}

/// Chimney location for a house · picked by hashing the door coords,
/// always sitting on one of the roof cells. Returns true if (x, y) is
/// the chimney cell.
fn house_chimney_at(x: i32, y: i32, door: (i32, i32)) -> bool {
    // door.0 is the door's x; door.1 is door y. The roof line is y == ya
    // (the top of the house). We don't know ya precisely without scanning,
    // but every house's roof is at door.y - 4 .. door.y - 1 across the
    // known layouts. Pick a chimney offset within (-2..=+2) of the door
    // column, on a roof row two cells above the door.
    let h = hash2(door.0, door.1, 0xCD11_25E5);
    let off = ((h as i32) % 5) - 2; // -2..=2
    let chimney_y = door.1 - 2;
    x == door.0 + off && y == chimney_y
}

/// Chimney render: thin tall glyph with a tiny smoke wisp tinted by the
/// house's roof palette.
fn chimney_glyph(_x: i32, _y: i32, door: (i32, i32)) -> (char, Style) {
    let h = hash2(door.0, door.1, 0xCD11_25E5);
    let g = match h % 3 {
        0 => 'M',
        1 => 'I',
        _ => 'H',
    };
    let palette_h = hash2(door.0, door.1, 0x720F_720F);
    let (r, g_c, b): (u8, u8, u8) = match palette_h % 8 {
        0 => (110, 50, 40),
        1 => (80, 75, 85),
        2 => (60, 65, 85),
        3 => (70, 90, 55),
        4 => (130, 105, 65),
        5 => (50, 40, 45),
        6 => (150, 130, 105),
        _ => (70, 100, 85),
    };
    (
        g,
        Style::default()
            .fg(Color::Rgb(r, g_c, b))
            .add_modifier(Modifier::BOLD),
    )
}

/// Door-seed lookup for any house on the Surface. Returns the door's
/// (x, y) · stable per house · when (x, y) sits inside any home-village
/// or procedural-village hut. Used by render to give every house its
/// own wall + roof palette.
///
/// Early-outs aggressively: most surface tiles aren't in a house, so we
/// fast-fail before doing the village_anchor_for hash sweep.
pub fn house_seed_at(qx: i32, qy: i32, seed: u32) -> Option<(i32, i32)> {
    // Home-village houses, off the one table they are declared in.
    // This used to be a third copy of that table, and the three copies
    // disagreed.
    if let Some(b) = home_build_at(qx, qy) {
        return Some(b.door);
    }
    // Procedural villages · only relevant when qy is within reach of any
    // proc village. Anchors are at ay <= -8 with radius <= 35, so houses
    // can occupy roughly y in [ay-7, ay+7]. If qy is way south of that
    // (e.g. qy > 8 in the ocean), skip the anchor sweep.
    if qy > 8 {
        return None;
    }
    let v = village_anchor_for(qx, qy, seed)?;
    let dx = qx - v.ax;
    let dy = qy - v.ay;
    let huts: &[((i32, i32), (i32, i32), (i32, i32))] = match v.kind {
        VillageKind::Hamlet => &[
            ((-10, -7), (-6, -5), (-8, -5)),
            ((6, -7), (10, -5), (8, -5)),
            ((-2, 5), (2, 7), (0, 7)),
        ],
        VillageKind::Town => &[
            ((-15, -7), (-11, -5), (-13, -5)),
            ((-5, -7), (-1, -5), (-3, -5)),
            ((5, -7), (9, -5), (7, -5)),
            ((-9, 5), (-5, 7), (-7, 7)),
            ((5, 5), (9, 7), (7, 7)),
        ],
        VillageKind::Floating => &[
            ((-16, -1), (-12, 1), (-12, 1)),
            ((12, -1), (16, 1), (12, 1)),
            ((-1, -16), (1, -12), (0, -12)),
            ((-1, 12), (1, 16), (0, 12)),
        ],
    };
    for &((xa, ya), (xb, yb), (ddx, ddy)) in huts {
        if (xa..=xb).contains(&dx) && (ya..=yb).contains(&dy) {
            return Some((v.ax + ddx, v.ay + ddy));
        }
    }
    None
}

fn cactus_glyph(x: i32, y: i32) -> (char, Style) {
    let v = hash2(x, y, 0xCAC7_F00D) % 3;
    let g = match v {
        0 => 'Y',
        1 => 'T',
        _ => 'i',
    };
    (
        g,
        Style::default()
            .fg(shade((94, 132, 72), x, y, 0xCAC7_F00D, 10))
            .add_modifier(Modifier::BOLD),
    )
}

/// Two-row shore wave. `row`: 0 = sand row (upper), 1 = water row (lower).
/// Foam splashes spawn at random shore points at random intervals. Each splash
/// is a chaotic asymmetric blob of multiple foam glyphs in shades of white that
/// fade over ~22 ticks. Between splashes the shore is calm.
fn shore_anim(x: i32, row: i32, tick: u64) -> (char, Style) {
    if let Some(s) = shore_splash(x, row, tick) {
        return s;
    }
    // calm fallback
    if row == 1 {
        water_anim(x, 6, tick)
    } else {
        let g = match hash2(x, 0, 0x5A1D_5A1D) % 3 {
            0 => ',',
            1 => '.',
            _ => '`',
        };
        (
            g,
            Style::default().fg(shade((180, 165, 120), x, 0, 0x5A1D_5A1D, 14)),
        )
    }
}

fn shore_splash(x: i32, row: i32, tick: u64) -> Option<(char, Style)> {
    const SPAWN_EVERY: u64 = 18;
    const REACH: i32 = 4;
    // both rows light up on a splash; sand dies first so the foam reads as
    // a wave retreating into the water row.
    let lifetime: u64 = if row == 0 { 22 } else { 38 };

    let mut active: Option<(u64, i32, u32)> = None;
    let earliest = tick.saturating_sub(lifetime);
    let mut t = (earliest / SPAWN_EVERY) * SPAWN_EVERY;
    while t <= tick {
        for dx in -REACH..=REACH {
            let ax = x - dx;
            let h = hash2(ax, t as i32, 0xFA0A_FA0A);
            if h % 70 != 0 {
                continue;
            }
            let age = tick - t;
            if age > lifetime {
                continue;
            }
            // splash reach shrinks as it retreats (only the heart of the wave lingers)
            let max_reach = ((h >> 4) as i32 % 3 + 2).abs();
            let life_frac = age as f32 / lifetime as f32;
            let cur_reach = (max_reach as f32 * (1.0 - life_frac * 0.6)).round() as i32;
            if dx.abs() > cur_reach {
                continue;
            }
            if let Some((cur_t, _, _)) = active {
                if t < cur_t {
                    continue;
                }
            }
            active = Some((t, ax, h));
        }
        t = t.saturating_add(SPAWN_EVERY);
    }

    let (spawn_t, anchor_x, _anchor_hash) = active?;
    let age = tick - spawn_t;
    let intensity = 1.0 - (age as f32 / lifetime as f32);

    // glyph swap every 7 ticks per cell -> calmer roil
    let local_dx = x - anchor_x;
    let ch_hash = hash2(x.wrapping_add(local_dx * 7), (tick / 7) as i32, 0xCAFE_F00D);
    let glyph = match ch_hash % 8 {
        0 => '*',
        1 => 'o',
        2 => '.',
        3 => ',',
        4 => '`',
        5 => ':',
        6 => '\'',
        _ => '"',
    };

    let lum = (140.0 + intensity * 110.0).clamp(0.0, 255.0) as u8;
    let color = match ch_hash % 4 {
        0 => Color::Rgb(lum, lum, lum),
        1 => Color::Rgb(lum, lum.saturating_sub(8), lum.saturating_sub(20)),
        2 => Color::Rgb(lum.saturating_sub(15), lum.saturating_sub(8), lum),
        _ => Color::Rgb(lum, lum.saturating_sub(4), lum.saturating_sub(10)),
    };
    Some((
        glyph,
        Style::default().fg(color).add_modifier(Modifier::BOLD),
    ))
}

/// Cell offsets (relative to anchor at 0,0) of the 11 stones that make up
/// the 5w × 4h portal arch. Anchor sits at the bottom-center; player
/// approaches from (0, +1) and presses `f` to travel.
///
///     ╔═══╗     y=-3
///     ║   ║     y=-2
///     ║   ║     y=-1
///     ║ A ║     y= 0  (A = anchor)
const PORTAL_FRAME_OFFSETS: &[(i32, i32)] = &[
    (-2, -3),
    (-1, -3),
    (0, -3),
    (1, -3),
    (2, -3),
    (-2, -2),
    (2, -2),
    (-2, -1),
    (2, -1),
    (-2, 0),
    (2, 0),
];

/// Hash + biome candidate check for a procedural surface portal. Does NOT
/// validate the surrounding 5x4 footprint · that's `dim_portal_for`'s job
/// once we've decided the cell is a plausible anchor.
fn dim_portal_candidate(x: i32, y: i32, seed: u32) -> Option<Dimension> {
    if in_village_zone(x, y) {
        return None;
    }
    if y >= 4 {
        return None;
    }
    if cached_water_body_at(x, y, seed) {
        return None;
    }
    let b = cached_biome_at(x, y, seed);
    let h = hash2(x, y, seed.wrapping_add(0xD17F_02A1));
    if h % 45000 == 13 && matches!(b, Biome::Desert) {
        return Some(Dimension::Pyramid);
    }
    if h % 55000 == 23 && matches!(b, Biome::Desert | Biome::Scrub) {
        return Some(Dimension::HotSpring);
    }
    if h % 45000 == 17 && matches!(b, Biome::Tundra) {
        return Some(Dimension::Iceshelf);
    }
    if h % 50000 == 19 && matches!(b, Biome::Swamp) {
        return Some(Dimension::SwampCave);
    }
    if h % 60000 == 7 && matches!(b, Biome::Swamp) {
        return Some(Dimension::BogCathedral);
    }
    if h % 55000 == 31 && matches!(b, Biome::Meadow | Biome::Forest) {
        return Some(Dimension::MirrorLake);
    }
    if h % 80000 == 41 {
        return Some(Dimension::Crater);
    }
    if h % 105000 == 51 {
        return Some(Dimension::Colosseum);
    }
    None
}

/// Returns the destination dim if this surface cell is a portal anchor.
/// Sparse hash-gated per dim, with biome filters where it makes sense.
/// Procedural portals additionally require their full 5x4 stone-arch
/// footprint plus southern approach lane to sit on clear land · without
/// this the structure clips into water/villages. None for cells that
/// aren't a portal.
pub fn dim_portal_for(x: i32, y: i32, seed: u32) -> Option<Dimension> {
    // Bespoke first · these escape the village/water early-returns and
    // don't get a stone arch (they're flavor manholes / ocean rifts).
    if (x, y) == SEWER_PORTAL_XY {
        return Some(Dimension::Sewer);
    }
    if (x, y) == WRECKAGE_PORTAL_XY {
        return Some(Dimension::Wreckage);
    }
    let dest = dim_portal_candidate(x, y, seed)?;
    // Whole footprint must be on land, outside any village.
    for &(dx, dy) in PORTAL_FRAME_OFFSETS {
        let fx = x + dx;
        let fy = y + dy;
        if cached_water_body_at(fx, fy, seed) {
            return None;
        }
        if in_village_zone(fx, fy) {
            return None;
        }
        // And outside a procedural settlement. The frame is written
        // ahead of the settlement layout and blocks movement, so an arch
        // that happened to land in a gateway sealed the town: the gate
        // is five cells wide and the frame is five cells wide. The hash
        // gate above has already culled all but a handful of cells, so
        // the anchor sweep here is not on any hot path.
        if village_anchor_for(fx, fy, seed).is_some() {
            return None;
        }
    }
    // Player must be able to walk up to the anchor from the south.
    if cached_water_body_at(x, y + 1, seed) {
        return None;
    }
    Some(dest)
}

/// True if `(x, y)` is a procedural arch-style portal anchor · i.e. a
/// validated `dim_portal_for` hit that isn't one of the bespoke fixed
/// coords. Used by `portal_frame_at` so the bespoke manhole/wreckage
/// portals don't grow stone arches.
fn arched_portal_at(x: i32, y: i32, seed: u32) -> Option<Dimension> {
    if (x, y) == SEWER_PORTAL_XY || (x, y) == WRECKAGE_PORTAL_XY {
        return None;
    }
    dim_portal_for(x, y, seed)
}

/// If `(x, y)` is a frame stone of some arched portal, return the
/// destination dim and the cell's (dx, dy) offset from the anchor.
fn portal_frame_at(x: i32, y: i32, seed: u32) -> Option<(Dimension, i32, i32)> {
    for &(dx, dy) in PORTAL_FRAME_OFFSETS {
        if let Some(dest) = arched_portal_at(x - dx, y - dy, seed) {
            return Some((dest, dx, dy));
        }
    }
    None
}

fn portal_frame_color(dest: Dimension) -> Color {
    match dest {
        Dimension::Pyramid => Color::Rgb(190, 150, 90),
        Dimension::HotSpring => Color::Rgb(180, 140, 160),
        Dimension::Iceshelf => Color::Rgb(170, 205, 230),
        Dimension::SwampCave => Color::Rgb(95, 135, 85),
        Dimension::BogCathedral => Color::Rgb(115, 110, 135),
        Dimension::MirrorLake => Color::Rgb(195, 205, 230),
        Dimension::Crater => Color::Rgb(155, 130, 200),
        Dimension::Colosseum => Color::Rgb(220, 215, 200),
        _ => Color::Rgb(170, 160, 165),
    }
}

fn portal_frame_glyph(x: i32, y: i32, seed: u32) -> (char, Style) {
    let (dest, dx, dy) = match portal_frame_at(x, y, seed) {
        Some(t) => t,
        None => return ('#', Style::default().fg(Color::Rgb(150, 145, 140))),
    };
    let g = match (dx, dy) {
        (-2, -3) => '╔',
        (2, -3) => '╗',
        (_, -3) => '═',
        _ => '║',
    };
    (
        g,
        Style::default()
            .fg(portal_frame_color(dest))
            .add_modifier(Modifier::BOLD),
    )
}

// ---- specialty dim generators ---------------------------------------------
//
// Each `<dim>_get(x, y)` returns the tile at world-coords (x, y) inside that
// dim. Minimum-viable but distinct procedural layouts. Wall interiors
// render pitch black via the existing is_buried_wall logic in render_tile.

// ---- Labyrinth-of-rooms primitive -----------------------------------------
//
// Each macro cell (M × M) hosts one *anchor* placed at a hash-derived offset
// inside the cell. The anchor carries a recipe (shape kind + dimensions)
// so adjacent macro cells produce wildly different rooms · small squares
// next to long corridors next to round chambers next to tall halls.
// L-corridors connect every anchor to its right + lower neighbour so the
// whole labyrinth is reachable.

#[derive(Clone, Copy)]
pub(super) enum LabCell {
    /// Cell sits inside a room. `ax, ay` = room centre, `hash` = its recipe.
    Room { ax: i32, ay: i32, hash: u32 },
    /// Cell sits on a corridor between two anchors.
    Corridor,
    /// Cell is solid wall.
    Wall,
}

fn macro_anchor(mcx: i32, mcy: i32, macro_size: i32, seed: u32) -> (i32, i32, u32) {
    let h = hash2(mcx, mcy, seed.wrapping_add(0xA17C_8081));
    let usable = macro_size - 4; // keep anchors a bit away from cell edges
    let off_x = 2 + (h as i32).rem_euclid(usable);
    let off_y = 2 + ((h >> 8) as i32).rem_euclid(usable);
    (mcx * macro_size + off_x, mcy * macro_size + off_y, h)
}

/// Decode a recipe hash into a room shape. Returns
/// (half_width_in_world_cells, half_height_in_world_cells, is_round).
///
/// Terminal cells are ~2:1 tall, so for any shape that should *look*
/// square or round on screen the horizontal half-extent is twice the
/// vertical half-extent.
fn room_shape(h: u32, macro_size: i32) -> (i32, i32, bool) {
    let max_hw = macro_size - 2; // wide cap (we have lots of horizontal room)
    let max_hh = macro_size / 2 - 1; // half the cap vertically because cells are 2:1
    let kind = h % 6;
    let r1 = ((h >> 4) as i32).rem_euclid(5);
    let r2 = ((h >> 12) as i32).rem_euclid(4);
    match kind {
        // small square (8×4 .. 14×7 on screen)
        0 => ((8 + r1 * 2).min(max_hw), (3 + r2).min(max_hh), false),
        // long horizontal corridor (very wide, short)
        1 => ((max_hw).min(14 + r1 * 2), (1 + r2 / 2).min(max_hh), false),
        // tall vertical hall (narrow on screen but tall · needs ~6 world hw to look narrow-ish)
        2 => ((4 + r1).min(max_hw), (max_hh).min(7 + r2), false),
        // round room on screen · ellipse hw=2*hh in world coords
        3 => {
            let hh = (3 + r2).min(max_hh);
            ((hh * 2).min(max_hw), hh, true)
        }
        // big oval room (wider than tall on screen)
        4 => {
            let hh = (4 + r2).min(max_hh);
            ((hh * 3).min(max_hw), hh, true)
        }
        // tiny nook
        _ => ((4 + r1).min(max_hw), (2 + r2 / 2).min(max_hh), false),
    }
}

fn in_room_at(x: i32, y: i32, ax: i32, ay: i32, h: u32, macro_size: i32) -> bool {
    let (hw, hh, round) = room_shape(h, macro_size);
    let dx = (x - ax) as i64;
    let dy = (y - ay) as i64;
    if round {
        let hw = hw as i64;
        let hh = hh as i64;
        // ellipse: dx²·hh² + dy²·hw² <= hw²·hh²
        dx * dx * hh * hh + dy * dy * hw * hw <= hw * hw * hh * hh
    } else {
        dx.abs() <= hw as i64 && dy.abs() <= hh as i64
    }
}

/// L-shaped corridor from anchor (ax, ay) to (bx, by). Hash on the pair
/// decides whether the bend goes "horizontal first" or "vertical first".
fn on_l_corridor(x: i32, y: i32, ax: i32, ay: i32, bx: i32, by: i32, seed: u32) -> bool {
    let h_first = (hash2(ax + bx, ay + by, seed.wrapping_add(0xC0_47_E07A)) & 1) == 0;
    let (x0, x1) = (ax.min(bx), ax.max(bx));
    let (y0, y1) = (ay.min(by), ay.max(by));
    if h_first {
        if y == ay && x >= x0 && x <= x1 {
            return true;
        }
        if x == bx && y >= y0 && y <= y1 {
            return true;
        }
    } else {
        if x == ax && y >= y0 && y <= y1 {
            return true;
        }
        if y == by && x >= x0 && x <= x1 {
            return true;
        }
    }
    false
}

/// Resolve any cell into a labyrinth state (room, corridor, or wall).
/// Looks at the 3×3 macro neighbourhood so rooms whose footprint spills
/// into a neighbour macro cell still register.
fn labyrinth_cell(x: i32, y: i32, macro_size: i32, seed: u32) -> LabCell {
    let mcx = x.div_euclid(macro_size);
    let mcy = y.div_euclid(macro_size);
    // 1. room membership
    for dmcy in -1..=1i32 {
        for dmcx in -1..=1i32 {
            let mx = mcx + dmcx;
            let my = mcy + dmcy;
            let (ax, ay, h) = macro_anchor(mx, my, macro_size, seed);
            if in_room_at(x, y, ax, ay, h, macro_size) {
                return LabCell::Room { ax, ay, hash: h };
            }
        }
    }
    // 2. corridor membership: each anchor connects to its right + lower
    //    neighbour, so every pair of adjacent anchors gets exactly one
    //    L-corridor and the whole labyrinth stays reachable.
    for dmcy in -1..=1i32 {
        for dmcx in -1..=1i32 {
            let mx = mcx + dmcx;
            let my = mcy + dmcy;
            let (ax, ay, _) = macro_anchor(mx, my, macro_size, seed);
            let (rx, ry, _) = macro_anchor(mx + 1, my, macro_size, seed);
            if on_l_corridor(x, y, ax, ay, rx, ry, seed) {
                return LabCell::Corridor;
            }
            let (dx, dy, _) = macro_anchor(mx, my + 1, macro_size, seed);
            if on_l_corridor(x, y, ax, ay, dx, dy, seed) {
                return LabCell::Corridor;
            }
        }
    }
    LabCell::Wall
}

/// Sewer: brick chambers of every shape and size · small rectangular
/// cisterns, long horizontal aqueducts, tall vertical shafts, round
/// pump rooms · strung together by L-shaped maintenance corridors.
/// Bigger rooms get a small dark river in the centre; smaller ones
/// stay dry path.
fn sewer_get(x: i32, y: i32) -> Tile {
    const M: i32 = 22;
    const SEED: u32 = 0x5E_E5_5E_E5;
    match labyrinth_cell(x, y, M, SEED) {
        LabCell::Room { ax, ay, hash } => {
            let (hw, hh, _) = room_shape(hash, M);
            let dx = x - ax;
            let dy = y - ay;
            // Anything bigger than a tiny nook gets a river pool that
            // scales with the room: thin sliver in small rooms, broad
            // pool in the big halls.
            let pool_hw = (hw / 3).max(1);
            let pool_hh = (hh / 3).max(1);
            if hw >= 4 && dx.abs() <= pool_hw && dy.abs() <= pool_hh {
                return Tile::Water;
            }
            Tile::Path
        }
        LabCell::Corridor => Tile::Path,
        LabCell::Wall => Tile::Wall,
    }
}

/// Hot Spring: tiny natural cave overflowing with mineral water.
fn hot_spring_get(x: i32, y: i32, seed: u32) -> Tile {
    let hs = seed.wrapping_add(0x4075_5E5E);
    let open = cave_open_at(x, y, hs) || cave_open_at(x + 1, y, hs);
    if !open {
        return Tile::CaveWall;
    }
    let r = hash2(x, y, hs.wrapping_add(0xBA7E)) % 100;
    if r < 5 {
        return Tile::Stalagmite;
    }
    if r < 80 {
        Tile::MineralWater
    } else {
        Tile::CaveFloor
    }
}

/// Pyramid: tomb chambers of every shape · small antechambers, long
/// hieroglyph halls, round burial pits, tall granary shafts · buried in
/// sandstone. Bigger tombs get a sacred pool. Corridors are sand-floored
/// passages between chambers.
fn pyramid_get(x: i32, y: i32) -> Tile {
    const M: i32 = 24;
    const SEED: u32 = 0x5A04_F00D;
    match labyrinth_cell(x, y, M, SEED) {
        LabCell::Room { ax, ay, hash } => {
            let (hw, hh, _) = room_shape(hash, M);
            let dx = x - ax;
            let dy = y - ay;
            let pool_hw = (hw / 4).max(1);
            let pool_hh = (hh / 4).max(1);
            if hw >= 6 && dx.abs() <= pool_hw && dy.abs() <= pool_hh {
                return Tile::Water;
            }
            Tile::Sand
        }
        LabCell::Corridor => Tile::Sand,
        LabCell::Wall => Tile::Wall,
    }
}

/// Lakebed Caves: a fully flooded cavern. Open cells default to mineral
/// water; sparse stone islands give the player something to stand on
/// while casting. Stalactites accent dry margins; every surface lakebed
/// entrance projects through to a `MineExit` here, so the player always
/// climbs back to the exact island they descended from. Each exit gets
/// a 3x3 cave-floor pocket so they're not immediately walled or drowned.
fn lakebed_get(x: i32, y: i32, seed: u32) -> Tile {
    // Exits project through from the surface entrances · same (x, y).
    if is_lakebed_entrance_anchor(x, y, seed) {
        return Tile::MineExit;
    }
    for dx in -1..=1i32 {
        for dy in -1..=1i32 {
            if dx == 0 && dy == 0 {
                continue;
            }
            if is_lakebed_entrance_anchor(x + dx, y + dy, seed) {
                return Tile::CaveFloor;
            }
        }
    }
    let lb = seed.wrapping_add(0x1A4E_BED0);
    let open = cave_open_at(x, y, lb);
    let r = hash2(x, y, lb.wrapping_add(0xCAFE_C0DE)) % 1000;
    if !open {
        // Wall margins seed stalactites and the occasional pebbled rock,
        // but no ore · lakebed is a fishing dim, not a mining dim.
        if r < 60 {
            return Tile::Stalactite;
        }
        return Tile::CaveWall;
    }
    // Open cells: a stone island here and there, otherwise mineral water.
    if r < 25 {
        return Tile::Stalagmite;
    }
    if r < 60 {
        return Tile::CaveFloor;
    }
    if r < 75 {
        return Tile::Rock;
    }
    Tile::MineralWater
}

// ---- mountains -------------------------------------------------------
//
// Each river has a deterministic "source" mountain anchored a few hundred
// cells west of the world origin (the river then flows east across the
// map). The mountain is a spiky pyramid shape · its base is wider than
// its top, the top ~30% is rendered snow-capped. A single MountainEntrance
// sits at the base, leading to the MountainCave dim.

const MOUNTAIN_HALF_W: i32 = 18;
const MOUNTAIN_H: i32 = 24;

/// Source anchor for one river-spawning mountain. Returns the (ax, ay)
/// world coords of the *base* of the mountain · its peak sits at
/// (ax, ay - MOUNTAIN_H). Returns None if this band hosts no river.
fn mountain_anchor_for_band(band: i32, db: i32, seed: u32, spine: bool) -> Option<(i32, i32, u32)> {
    let salt = if spine { 0x5217_E001 } else { 0x812E_7100 };
    let modulus = if spine { 32 } else { 20 };
    let h = hash2(band + db, 0, seed.wrapping_add(salt));
    if h % modulus != 0 {
        return None;
    }
    let base_y = (band + db) * RIVER_BAND_H + ((h >> 4) as i32).rem_euclid(RIVER_BAND_H);
    // mountain anchor sits ~500 cells west of origin; base_x derived from
    // the river hash so each river has a different source location.
    let base_x = -550 - ((h >> 8) as i32).rem_euclid(200);
    Some((base_x, base_y, h))
}

/// Iterate every plausible mountain near (x, y) and return Some if (x, y)
/// is part of the spiky pyramid footprint. Pyramid shape: for vertical
/// offset dy from base (0 at base, MOUNTAIN_H at peak), the slab half-
/// width is MOUNTAIN_HALF_W * (1 - dy / MOUNTAIN_H) · then perlin-warped
/// so the edge is jagged.
pub fn mountain_at(x: i32, y: i32, seed: u32) -> Option<Tile> {
    let band = y.div_euclid(RIVER_BAND_H);
    for db in -2..=2 {
        for spine in [true, false] {
            let Some((ax, ay, h)) = mountain_anchor_for_band(band + db, 0, seed, spine) else {
                continue;
            };
            let dy = ay - y; // positive when y is above the base
            if !(0..=MOUNTAIN_H).contains(&dy) {
                continue;
            }
            let dx = x - ax;
            let progress = dy as f32 / MOUNTAIN_H as f32; // 0 at base, 1 at peak
            let base_w = MOUNTAIN_HALF_W as f32 * (1.0 - progress);
            // Warp the half-width by a perlin sweep so the silhouette has
            // jagged spikes rather than a clean triangle.
            let warp = value_noise_fractal(x, dy, h ^ 0xAB57_AF11, 0.18, 2) * 4.0;
            let half_w = (base_w + warp).max(0.0);
            if (dx.abs() as f32) > half_w {
                continue;
            }
            // entrance cell: middle of the base, one row above the base row
            if dx == 0 && dy == 1 {
                return Some(Tile::MountainEntrance);
            }
            // top 30% snow-capped
            if progress > 0.65 {
                return Some(Tile::MountainSnow);
            }
            return Some(Tile::Mountain);
        }
    }
    None
}

/// True at the cell that should be a Mountain Cave entrance. Echoes the
/// surface anchor so descending and re-emerging stay on the same coord.
pub fn is_mountain_cave_entrance(x: i32, y: i32, seed: u32) -> bool {
    matches!(mountain_at(x, y, seed), Some(Tile::MountainEntrance))
}

fn mountain_glyph(x: i32, y: i32, seed: u32, snow: bool) -> (char, Style) {
    let h = hash2(x, y, seed.wrapping_add(0xC0FF_EE99));
    let g = match h % 8 {
        0 | 1 => '^',
        2 => '/',
        3 => '\\',
        4 => '#',
        5 => 'A',
        _ => '/',
    };
    let style = if snow {
        let v = 230 + (h % 26) as u8;
        Style::default()
            .fg(Color::Rgb(v, v, v))
            .add_modifier(Modifier::BOLD)
    } else {
        let v = 110 + (h % 50) as u8;
        Style::default()
            .fg(Color::Rgb(v, v, v + 5))
            .add_modifier(Modifier::BOLD)
    };
    (g, style)
}

/// Mountain Cave: cold, glacial-meltwater dim reached by entering one of
/// the spiky mountain structures on the surface that anchor river
/// sources. Open cells are a mix of icy floor and meltwater pools; wall
/// cells include stalactites and the occasional cave-formed rock.
fn mountain_cave_get(x: i32, y: i32, seed: u32) -> Tile {
    if is_mountain_cave_entrance(x, y, seed) {
        return Tile::MineExit;
    }
    for dx in -1..=1i32 {
        for dy in -1..=1i32 {
            if dx == 0 && dy == 0 {
                continue;
            }
            if is_mountain_cave_entrance(x + dx, y + dy, seed) {
                return Tile::CaveFloor;
            }
        }
    }
    let mc = seed.wrapping_add(0x4081_5EED);
    let open = cave_open_at(x, y, mc);
    let r = hash2(x, y, mc.wrapping_add(0xC011_DEED)) % 1000;
    if !open {
        if r < 60 {
            return Tile::Stalactite;
        }
        return Tile::CaveWall;
    }
    if r < 30 {
        return Tile::Stalagmite;
    }
    if r < 90 {
        return Tile::CaveFloor;
    }
    if r < 110 {
        return Tile::Rock;
    }
    // Meltwater pools fill the rest · the same "MineralWater" type so
    // existing cave-water rendering and fishing both apply.
    Tile::MineralWater
}

/// Swamp Cave: dark cave with peat water and twisted roots.
fn swamp_cave_get(x: i32, y: i32, seed: u32) -> Tile {
    let sc = seed.wrapping_add(0x5AA9_0CA1);
    let open = cave_open_at(x, y, sc);
    if !open {
        return Tile::CaveWall;
    }
    let r = hash2(x, y, sc.wrapping_add(0x5EED_5EED)) % 100;
    if r < 8 {
        return Tile::TreeTrunk;
    }
    if r < 60 {
        return Tile::Water;
    }
    Tile::CaveFloor
}

/// Bog Cathedral: flooded chapels of varying scale · confessionals,
/// long naves, round rotundas, tall bell-shafts · joined by stone
/// causeways across dark altar water. Each chapel floods with water
/// around a central stone altar.
fn bog_cathedral_get(x: i32, y: i32) -> Tile {
    const M: i32 = 20;
    const SEED: u32 = 0x6074_C001;
    match labyrinth_cell(x, y, M, SEED) {
        LabCell::Room { ax, ay, hash } => {
            let (hw, hh, _) = room_shape(hash, M);
            let dx = x - ax;
            let dy = y - ay;
            let altar_hw = 1.max(hw / 4);
            let altar_hh = 1.max(hh / 4);
            // altar column at centre
            if dx.abs() <= altar_hw && dy.abs() <= altar_hh {
                return Tile::Wall;
            }
            // stone walkway cross from altar out to the room edges
            if dx == 0 || dy == 0 {
                return Tile::Path;
            }
            Tile::Water
        }
        LabCell::Corridor => Tile::Path,
        LabCell::Wall => Tile::Wall,
    }
}

/// Mirror Lake: an infinite archipelago of overlapping silver pools.
/// Two layered sine fields select pool / shore / grass per cell so the
/// player can walk endlessly past one pool to the next.
fn mirror_lake_get(x: i32, y: i32) -> Tile {
    let fx = x as f32;
    let fy = y as f32;
    let a = (fx * 0.07 + fy * 0.05).sin();
    let b = (fx * 0.04 - fy * 0.09).cos();
    let n = a + b;
    if n > 0.4 {
        Tile::MineralWater
    } else if n > 0.15 {
        Tile::Sand
    } else {
        Tile::Grass
    }
}

/// Iceshelf: flat snow with sparse fishing holes.
fn iceshelf_get(x: i32, y: i32, seed: u32) -> Tile {
    let h = hash2(x, y, seed.wrapping_add(0x01CE_5E1F));
    if h % 600 < 3 {
        return Tile::Water;
    }
    Tile::Sand
}

/// Wreckage: half-sunken hulls of every size drifting on an open teal
/// sea. The labyrinth's "rooms" are the hull interiors (varied shape +
/// orientation per anchor), and the "corridors" are deck-plank gangways
/// linking neighbouring hulls. Outside any hull/gangway is open water.
fn wreckage_get(x: i32, y: i32) -> Tile {
    const M: i32 = 26;
    const SEED: u32 = 0x8_0D_5_E_A1;
    match labyrinth_cell(x, y, M, SEED) {
        LabCell::Room { ax, ay, hash } => {
            let (hw, hh, _) = room_shape(hash, M);
            let dx = x - ax;
            let dy = y - ay;
            // hull perimeter
            let on_perim = (dx.abs() == hw && dy.abs() <= hh) || (dy.abs() == hh && dx.abs() <= hw);
            if on_perim {
                return Tile::Wall;
            }
            // central deck plank along the long axis
            if hw >= hh {
                if dy == 0 {
                    return Tile::Dock;
                }
            } else if dx == 0 {
                return Tile::Dock;
            }
            // ribs every few cells across the short axis
            if hw >= hh {
                if dx.rem_euclid(5) == 0 {
                    return Tile::Wall;
                }
            } else if dy.rem_euclid(3) == 0 {
                return Tile::Wall;
            }
            Tile::Water
        }
        LabCell::Corridor => Tile::Dock,
        LabCell::Wall => Tile::Water,
    }
}

/// Crater: cosmic basins scattered across a starlit plain. Rooms are
/// the basins themselves (varied shape · round impact craters, long
/// trenches, tiny pockmarks), each with a cosmic pool at the centre.
/// Corridors are starlit walkways between basins.
fn crater_get(x: i32, y: i32) -> Tile {
    const M: i32 = 22;
    const SEED: u32 = 0xC0_5A_77_E1;
    match labyrinth_cell(x, y, M, SEED) {
        LabCell::Room { ax, ay, hash } => {
            let (hw, hh, _) = room_shape(hash, M);
            let dx = x - ax;
            let dy = y - ay;
            let pool_hw = (hw / 2).max(1);
            let pool_hh = (hh / 2).max(1);
            // 2:1-aware ellipse for the pool itself
            let inside_pool = (dx as i64) * (dx as i64) * (pool_hh as i64) * (pool_hh as i64)
                + (dy as i64) * (dy as i64) * (pool_hw as i64) * (pool_hw as i64)
                <= (pool_hw as i64) * (pool_hw as i64) * (pool_hh as i64) * (pool_hh as i64);
            if inside_pool {
                return Tile::MineralWater;
            }
            // rocky shore around the pool
            let outer_hw = pool_hw + 1;
            let outer_hh = pool_hh + 1;
            if dx.abs() <= outer_hw && dy.abs() <= outer_hh {
                return Tile::Rock;
            }
            Tile::CaveFloor
        }
        LabCell::Corridor => Tile::CaveFloor,
        LabCell::Wall => Tile::CaveWall,
    }
}

/// Colosseum: marble amphitheatres of every scale · small training
/// rings, long colonnades, round arenas, tall vomitoria. Larger arenas
/// hold a flooded combat pit at their centre.
fn colosseum_get(x: i32, y: i32) -> Tile {
    const M: i32 = 24;
    const SEED: u32 = 0x0070_5A11;
    match labyrinth_cell(x, y, M, SEED) {
        LabCell::Room { ax, ay, hash } => {
            let (hw, hh, _) = room_shape(hash, M);
            let dx = x - ax;
            let dy = y - ay;
            let pit_hw = (hw / 3).max(1);
            let pit_hh = (hh / 3).max(1);
            if hw >= 6 && dx.abs() <= pit_hw && dy.abs() <= pit_hh {
                return Tile::Water;
            }
            Tile::Path
        }
        LabCell::Corridor => Tile::Path,
        LabCell::Wall => Tile::Wall,
    }
}

/// All Blue: pure open ocean. No clutter · every cell is fishable
/// DeepWater, and the pool dispatch decides what bites.
fn all_blue_get(_x: i32, _y: i32, _seed: u32) -> Tile {
    Tile::DeepWater
}

// ---- specialty-dim wall/floor glyphs --------------------------------------
// Per-dim variants of the generic Wall / Sand / Path renders. Each uses a
// distinct palette so the dim reads at a glance even when sharing the
// underlying tile enum.

// ---- Fishable-tile dark backgrounds --------------------------------------
//
// Every tile the player can fish in (water, deep water, mineral pools,
// lava, sewer rivers, etc.) gets a near-black background tinted toward
// its water hue so fishing spots are unmistakable at a glance. Per the
// spec, no channel may exceed #12 (18 decimal). Keep these values
// hand-picked so the bg complements the fg without competing with it.

fn with_fishable_bg(out: (char, Style), bg: Color) -> (char, Style) {
    (out.0, out.1.bg(bg))
}

fn water_bg_for(dim: Dimension) -> Color {
    match dim {
        Dimension::Sewer => Color::Rgb(4, 14, 4),
        Dimension::SwampCave => Color::Rgb(4, 10, 4),
        Dimension::Wreckage => Color::Rgb(4, 12, 14),
        Dimension::BogCathedral => Color::Rgb(8, 6, 14),
        Dimension::Pyramid => Color::Rgb(14, 10, 4),
        // Lakebed water: drowned cave deep · colder and bluer than the
        // surface ocean baseline so the flooded cavern feels submerged
        // rather than just dark.
        Dimension::Lakebed => Color::Rgb(2, 8, 22),
        _ => Color::Rgb(4, 6, 18),
    }
}

fn mineral_bg_for(dim: Dimension) -> Color {
    match dim {
        Dimension::HotSpring => Color::Rgb(14, 4, 4),
        Dimension::Crater => Color::Rgb(12, 4, 14),
        Dimension::MirrorLake => Color::Rgb(10, 12, 14),
        // Lakebed mineral water reads as deep aquamarine · the cave is
        // mostly water, so this is the dominant tile and deserves a
        // recognisable hue.
        Dimension::Lakebed => Color::Rgb(2, 16, 26),
        _ => Color::Rgb(4, 14, 18),
    }
}

// For the non-sewer dims: one defining hue per tile role (wall / floor /
// water), with small shade jitter for texture and an *occasional* tiny
// accent · never a competing secondary that would scatter the palette.

fn sandstone_wall_glyph(x: i32, y: i32) -> (char, Style) {
    let h = hash2(x, y, 0x5A04_57E0);
    let g = match h % 4 {
        0 => '#',
        1 => '%',
        2 => '8',
        _ => 'H',
    };
    let shade = 175 + (h % 30) as u8;
    (
        g,
        Style::default()
            .fg(Color::Rgb(shade, shade - 35, shade - 80))
            .add_modifier(Modifier::BOLD),
    )
}

fn wood_hull_glyph(x: i32, y: i32) -> (char, Style) {
    let h = hash2(x, y, 0x80D_517E1);
    let g = match h % 3 {
        0 => '|',
        1 => '#',
        _ => '=',
    };
    let shade = 95 + (h % 25) as u8;
    (
        g,
        Style::default()
            .fg(Color::Rgb(shade + 10, shade - 25, shade.saturating_sub(60)))
            .add_modifier(Modifier::BOLD),
    )
}

fn roman_wall_glyph(x: i32, y: i32) -> (char, Style) {
    let h = hash2(x, y, 0x0070_5A11);
    let g = match h % 4 {
        0 => '#',
        1 => 'H',
        2 => '%',
        _ => '8',
    };
    let shade = 220 + (h % 25) as u8;
    (
        g,
        Style::default()
            .fg(Color::Rgb(shade, shade, shade.saturating_sub(20)))
            .add_modifier(Modifier::BOLD),
    )
}

fn gothic_wall_glyph(x: i32, y: i32) -> (char, Style) {
    let h = hash2(x, y, 0x6074_1C00);
    let g = match h % 4 {
        0 => '#',
        1 => '%',
        2 => '|',
        _ => '+',
    };
    let shade = 95 + (h % 25) as u8;
    (
        g,
        Style::default()
            .fg(Color::Rgb(shade, shade - 10, shade + 5))
            .add_modifier(Modifier::BOLD),
    )
}

fn sewer_brick_glyph(x: i32, y: i32) -> (char, Style) {
    // KEEP-AS-IS: user has signed off on the sewer palette. Mostly dark
    // muddy brown brick (~80%), olive green mortar (~15%), rare cyan
    // rust pipe (~5%). Do NOT regularise this back to single-tone like
    // the other dims · they wanted the sewer to keep its triadic look.
    let h = hash2(x, y, 0x5E_EB_4_C00);
    let g = match h % 5 {
        0 => '%',
        1 => '=',
        2 => '|',
        _ => '#',
    };
    let bucket = (h >> 8) % 100;
    let shade = 75 + (h % 22) as u8;
    let style = if bucket < 5 {
        // cyan rust accent
        Style::default()
            .fg(Color::Rgb(50, 130, 145))
            .add_modifier(Modifier::BOLD)
    } else if bucket < 20 {
        // olive mortar
        Style::default()
            .fg(Color::Rgb(shade - 10, shade + 10, shade.saturating_sub(40)))
            .add_modifier(Modifier::BOLD)
    } else {
        // dominant: dark muddy brown brick
        Style::default()
            .fg(Color::Rgb(
                shade + 5,
                shade.saturating_sub(20),
                shade.saturating_sub(45),
            ))
            .add_modifier(Modifier::BOLD)
    };
    (g, style)
}

fn snow_glyph(x: i32, y: i32) -> (char, Style) {
    let h = hash2(x, y, 0x5_001_5_001);
    let g = match h % 4 {
        0 => '.',
        1 => ',',
        2 => '`',
        _ => ' ',
    };
    let shade = 215 + (h % 35) as u8;
    (g, Style::default().fg(Color::Rgb(shade, shade, 255)))
}

fn pyramid_sand_glyph(x: i32, y: i32) -> (char, Style) {
    let h = hash2(x, y, 0x5A04_FA90);
    let g = match h % 3 {
        0 => ',',
        1 => '.',
        _ => '`',
    };
    let shade = 210 + (h % 30) as u8;
    (
        g,
        Style::default().fg(Color::Rgb(shade, shade - 30, shade.saturating_sub(110))),
    )
}

fn roman_floor_glyph(x: i32, y: i32) -> (char, Style) {
    let h = hash2(x, y, 0x0070_5F10);
    let g = match h % 4 {
        0 => '.',
        1 => ',',
        2 => '_',
        _ => ':',
    };
    let shade = 200 + (h % 30) as u8;
    (
        g,
        Style::default().fg(Color::Rgb(shade, shade - 5, shade.saturating_sub(40))),
    )
}

fn sewer_walk_glyph(x: i32, y: i32) -> (char, Style) {
    // KEEP-AS-IS triadic palette like sewer_brick_glyph · user signed
    // off on the sewers.
    let h = hash2(x, y, 0x5E_EB_5_EE7);
    let g = match h % 4 {
        0 => '.',
        1 => ',',
        2 => ':',
        _ => '`',
    };
    let bucket = (h >> 8) % 100;
    let shade = 90 + (h % 25) as u8;
    let style = if bucket < 5 {
        // rare: cyan rust drip
        Style::default().fg(Color::Rgb(60, 130, 130))
    } else if bucket < 22 {
        // secondary: bright mossy green patch
        Style::default().fg(Color::Rgb(75, 110, 55))
    } else {
        // primary: dark sewer dust
        Style::default().fg(Color::Rgb(shade - 15, shade - 10, shade.saturating_sub(40)))
    };
    (g, style)
}

fn cathedral_floor_glyph(x: i32, y: i32) -> (char, Style) {
    let h = hash2(x, y, 0x6074_F100);
    let g = match h % 4 {
        0 => '.',
        1 => ',',
        2 => '_',
        _ => ':',
    };
    let shade = 130 + (h % 25) as u8;
    (
        g,
        Style::default().fg(Color::Rgb(shade, shade - 5, shade + 10)),
    )
}

// ---- Per-dim CaveWall / CaveFloor variants ---------------------------------

fn hot_spring_wall_glyph(x: i32, y: i32) -> (char, Style) {
    let h = hash2(x, y, 0x4075_5_AA1);
    let g = match h % 5 {
        0 => '#',
        1 => '%',
        2 => '&',
        3 => 'M',
        _ => '8',
    };
    let shade = 95 + (h % 35) as u8;
    let r = shade + 35;
    let gc = shade.saturating_sub(15);
    let b = shade.saturating_sub(20);
    (
        g,
        Style::default()
            .fg(Color::Rgb(r, gc, b))
            .add_modifier(Modifier::BOLD),
    )
}

fn hot_spring_floor_glyph(x: i32, y: i32) -> (char, Style) {
    let h = hash2(x, y, 0x4075_5F00);
    let g = match h % 5 {
        0 => '.',
        1 => ',',
        2 => '`',
        3 => ':',
        _ => ';',
    };
    let shade = 60 + (h % 22) as u8;
    (
        g,
        Style::default().fg(Color::Rgb(
            shade + 25,
            shade.saturating_sub(8),
            shade.saturating_sub(15),
        )),
    )
}

fn swamp_wall_glyph(x: i32, y: i32) -> (char, Style) {
    let h = hash2(x, y, 0x5AA9_5_AA1);
    let g = match h % 5 {
        0 => '#',
        1 => '%',
        2 => '@',
        3 => 'W',
        _ => '$',
    };
    let shade = 55 + (h % 28) as u8;
    let r = shade.saturating_sub(8);
    let gc = shade + 15;
    let b = shade.saturating_sub(20);
    (
        g,
        Style::default()
            .fg(Color::Rgb(r, gc, b))
            .add_modifier(Modifier::BOLD),
    )
}

fn swamp_floor_glyph(x: i32, y: i32) -> (char, Style) {
    let h = hash2(x, y, 0x5AA9_5F00);
    let g = match h % 4 {
        0 => '.',
        1 => ',',
        2 => ';',
        _ => ':',
    };
    let shade = 45 + (h % 18) as u8;
    (
        g,
        Style::default().fg(Color::Rgb(
            shade.saturating_sub(5),
            shade + 8,
            shade.saturating_sub(15),
        )),
    )
}

fn crater_wall_glyph(x: i32, y: i32) -> (char, Style) {
    let h = hash2(x, y, 0xC0_5A_71_E1);
    let g = match h % 5 {
        0 => '#',
        1 => '%',
        2 => '*',
        3 => '+',
        _ => 'M',
    };
    let shade = 65 + (h % 28) as u8;
    let r = shade + 20;
    let gc = shade.saturating_sub(10);
    let b = shade + 45;
    (
        g,
        Style::default()
            .fg(Color::Rgb(r, gc, b))
            .add_modifier(Modifier::BOLD),
    )
}

fn crater_floor_glyph(x: i32, y: i32) -> (char, Style) {
    let h = hash2(x, y, 0xC0_5A_72_F0);
    let g = match h % 5 {
        0 => '.',
        1 => ',',
        2 => '`',
        3 => '\'',
        _ => ':',
    };
    let shade = 30 + (h % 16) as u8;
    (
        g,
        Style::default().fg(Color::Rgb(shade + 10, shade.saturating_sub(2), shade + 25)),
    )
}

fn lakebed_floor_glyph(x: i32, y: i32) -> (char, Style) {
    // Pale silt + the occasional bubble. Cool blue-cyan tint over a near
    // black bg so the flooded cave reads as submerged limestone.
    let h = hash2(x, y, 0x1A_4E_BE_D1);
    let g = match h % 8 {
        0 => 'o',
        1 => '.',
        2 => ':',
        3 => ',',
        _ => '`',
    };
    let shade = 40 + (h % 18) as u8;
    (
        g,
        Style::default()
            .fg(Color::Rgb(shade.saturating_sub(8), shade + 4, shade + 20))
            .bg(Color::Rgb(2, 8, 22)),
    )
}

// ---- Per-dim Water tints --------------------------------------------------

/// Standard ocean wave field but recoloured per dim. Glyph follows the
/// same animated height as `water_anim`; only the palette changes.
fn tinted_water_glyph(x: i32, y: i32, tick: u64, ramp: &[(u8, u8, u8); 7]) -> (char, Style) {
    let t = tick as f32 * 0.04;
    let fx = x as f32;
    let fy = y as f32;
    let w1 = (fx * 0.30 + fy * 0.21 + t * 0.9).sin();
    let w2 = (fx * 0.18 - fy * 0.34 + t * 0.6).sin();
    let h = w1 + w2;
    let idx = if h > 1.6 {
        0
    } else if h > 0.8 {
        1
    } else if h > 0.2 {
        2
    } else if h > -0.3 {
        3
    } else if h > -0.9 {
        4
    } else if h > -1.5 {
        5
    } else {
        6
    };
    let glyph = match idx {
        0 | 1 | 2 => '~',
        3 => '-',
        4 => '_',
        5 => '.',
        _ => ',',
    };
    let (r, g, b) = ramp[idx];
    let mut style = Style::default().fg(Color::Rgb(r, g, b));
    if h > 0.8 {
        style = style.add_modifier(Modifier::BOLD);
    }
    (glyph, style)
}

fn sewer_water_glyph(x: i32, y: i32, tick: u64) -> (char, Style) {
    const R: [(u8, u8, u8); 7] = [
        (140, 165, 110),
        (110, 135, 85),
        (90, 115, 70),
        (70, 95, 55),
        (55, 75, 45),
        (40, 55, 35),
        (28, 40, 25),
    ];
    tinted_water_glyph(x, y, tick, &R)
}

fn swamp_water_glyph(x: i32, y: i32, tick: u64) -> (char, Style) {
    const R: [(u8, u8, u8); 7] = [
        (85, 95, 55),
        (70, 80, 45),
        (55, 65, 40),
        (45, 55, 35),
        (35, 45, 25),
        (25, 35, 20),
        (18, 28, 15),
    ];
    tinted_water_glyph(x, y, tick, &R)
}

fn wreckage_water_glyph(x: i32, y: i32, tick: u64) -> (char, Style) {
    const R: [(u8, u8, u8); 7] = [
        (95, 145, 145),
        (75, 120, 130),
        (55, 95, 115),
        (40, 80, 100),
        (30, 65, 85),
        (22, 50, 70),
        (15, 38, 55),
    ];
    tinted_water_glyph(x, y, tick, &R)
}

fn cathedral_water_glyph(x: i32, y: i32, tick: u64) -> (char, Style) {
    const R: [(u8, u8, u8); 7] = [
        (130, 110, 165),
        (105, 90, 140),
        (85, 75, 120),
        (70, 60, 105),
        (55, 50, 90),
        (40, 38, 70),
        (28, 28, 55),
    ];
    tinted_water_glyph(x, y, tick, &R)
}

fn tomb_pool_glyph(x: i32, y: i32, tick: u64) -> (char, Style) {
    const R: [(u8, u8, u8); 7] = [
        (210, 195, 130),
        (180, 160, 100),
        (150, 130, 75),
        (125, 105, 60),
        (100, 85, 50),
        (80, 65, 40),
        (60, 50, 30),
    ];
    tinted_water_glyph(x, y, tick, &R)
}

/// True when the cell is inside the spawn-village perimeter walls. The
/// village hides everything outside (and vice versa) so the player can't
/// see through stone.
pub fn village_inside(x: i32, y: i32) -> bool {
    x > WALL_L_OUT && x < WALL_R_OUT && y > WALL_TOP_EDGE && y < WALL_BOT_CAP
}

/// Spatial visibility mask: returns true if a cell at (wx, wy) should be
/// rendered from the player's vantage at (px, py). Only the village uses
/// this currently · the player can't see through perimeter walls in
/// either direction. The strip south of the village (y > WALL_BOT_EDGE,
/// the dock + ocean) is always visible from inside (south gate).
pub fn cell_visible_from(px: i32, py: i32, wx: i32, wy: i32) -> bool {
    let p_in = village_inside(px, py);
    let c_in = village_inside(wx, wy);
    if p_in == c_in {
        return true;
    }
    // Perimeter walls + their corner caps are always visible from either
    // side · they're the surface you're meant to look at, not an
    // obstruction.
    if village_perimeter(wx, wy).is_some() {
        return true;
    }
    // Player inside, cell outside: only the south strip (dock + ocean)
    // can be seen through the dock gap. Everything else blacks out.
    if p_in && wy > WALL_BOT_EDGE {
        return true;
    }
    // Player outside, cell inside: never visible.
    false
}

/// Generic buried-wall check: a wall cell with no walkable 4-neighbor is
/// "inside the wall" and renders pitch black. Applied to any Tile::Wall
/// in dims that use rectangular wall masses.
pub fn wall_buried(world: &World, x: i32, y: i32) -> bool {
    if !matches!(world.get(x, y), Tile::Wall) {
        return false;
    }
    for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
        let n = world.get(x + dx, y + dy);
        if n.walkable()
            || matches!(
                n,
                Tile::Water | Tile::MineralWater | Tile::DeepWater | Tile::Lava
            )
        {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every town within reach of the origin, for a handful of seeds.
    /// Enough towns that a rule only holding on average would show up.
    fn towns(seed: u32) -> Vec<PVillage> {
        villages_in_rect(-1400, -1800, 1400, -60, seed)
            .into_iter()
            .filter(|v| v.kind == VillageKind::Town)
            .collect()
    }

    const SEEDS: [u32; 8] = [0xDEAD_BEEF, 1, 7, 42, 1234, 99991, 0x5EED, 0xABCDEF];

    #[test]
    fn a_quarter_of_every_city_is_a_special_building() {
        let mut seen = 0;
        for seed in SEEDS {
            for v in towns(seed) {
                let plan = settlement_plan(&v, seed);
                seen += 1;
                assert!(plan.n_total > 0, "empty town at {:?}", (v.ax, v.ay));
                let got = plan.n_special as f32 / plan.n_total as f32;
                assert!(
                    got >= 0.25,
                    "town at {:?} seed {seed:#x}: {}/{} special = {got:.2}",
                    (v.ax, v.ay),
                    plan.n_special,
                    plan.n_total
                );
            }
        }
        assert!(seen > 20, "only {seen} towns surveyed");
    }

    #[test]
    fn a_city_with_a_smith_has_a_smithy() {
        // Every procedural village hosts a blacksmith NPC three cells
        // east of the well, so every town has to have the building.
        for seed in SEEDS {
            for v in towns(seed) {
                let plan = settlement_plan(&v, seed);
                if plan.n_total < 2 {
                    continue;
                }
                assert!(
                    plan.builds().any(|b| b.kind == BuildKind::Blacksmith),
                    "no smithy in the town at {:?} seed {seed:#x}",
                    (v.ax, v.ay)
                );
            }
        }
    }

    #[test]
    fn footprints_never_overlap() {
        for seed in SEEDS {
            for v in towns(seed) {
                let plan = settlement_plan(&v, seed);
                let bs: Vec<&Build> = plan.builds().collect();
                for (i, a) in bs.iter().enumerate() {
                    for b in &bs[i + 1..] {
                        let hit = a.x0 <= b.x1 && b.x0 <= a.x1 && a.y0 <= b.y1 && b.y0 <= a.y1;
                        assert!(
                            !hit,
                            "{:?} at {:?} overlaps {:?} at {:?}",
                            a.kind,
                            (a.x0, a.y0, a.x1, a.y1),
                            b.kind,
                            (b.x0, b.y0, b.x1, b.y1)
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn nothing_is_built_on_water() {
        for seed in SEEDS {
            for v in towns(seed) {
                for b in settlement_plan(&v, seed).builds() {
                    if b.kind == BuildKind::FishersHut {
                        continue; // the hut is the point
                    }
                    for y in b.y0..=b.y1 {
                        for x in b.x0..=b.x1 {
                            if build_tile(b, x, y).is_none() {
                                continue;
                            }
                            assert!(
                                !cached_water_body_at(x, y, seed),
                                "{:?} at {:?} stands in water",
                                b.kind,
                                (x, y)
                            );
                        }
                    }
                }
            }
        }
    }

    /// Walk out from the well over walkable ground and insist every door
    /// in the settlement is reachable. This is the test that catches a
    /// wall sealing a town, a tower across a gate, a building parked on
    /// the cross-path and a stilt hut with no jetty, all at once.
    fn doors_are_reachable(v: &PVillage, seed: u32) {
        let w = World::new(seed);
        let (hw, hh) = match v.kind {
            VillageKind::Town => town_half_extents(v.hash),
            _ => (HAMLET_RING_W, HAMLET_RING_H),
        };
        let (rx, ry) = (hw + 3, hh + 3);
        let (span_x, span_y) = (rx * 2 + 1, ry * 2 + 1);
        let idx = |dx: i32, dy: i32| ((dy + ry) * span_x + (dx + rx)) as usize;
        let mut seen = vec![false; (span_x * span_y) as usize];
        let mut queue = vec![(0i32, 0i32)];
        seen[idx(0, 0)] = true;
        while let Some((dx, dy)) = queue.pop() {
            for (ex, ey) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let (nx, ny) = (dx + ex, dy + ey);
                if nx.abs() > rx || ny.abs() > ry || seen[idx(nx, ny)] {
                    continue;
                }
                if !w.get(v.ax + nx, v.ay + ny).walkable() {
                    continue;
                }
                seen[idx(nx, ny)] = true;
                queue.push((nx, ny));
            }
        }
        for b in settlement_plan(v, seed).builds() {
            let (dx, dy) = (b.door.0 - v.ax, b.door.1 - v.ay);
            let open = [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().any(|&(ex, ey)| {
                let (nx, ny) = (dx + ex, dy + ey);
                nx.abs() <= rx && ny.abs() <= ry && seen[idx(nx, ny)]
            });
            assert!(
                open,
                "{:?} door at {:?} in the {:?} at {:?} seed {seed:#x} is walled in",
                b.kind,
                b.door,
                v.kind,
                (v.ax, v.ay)
            );
        }
        // A market hall is judged on its floor rather than on a door,
        // because it has no door. Most of it has to be ground the
        // player can walk in on, and what is not has to be a pier the
        // renderer puts a column on.
        for b in settlement_plan(v, seed).builds() {
            if b.kind != BuildKind::MarketHall {
                continue;
            }
            let mut open = 0;
            for y in b.y0..=b.y1 {
                for x in b.x0..=b.x1 {
                    let (dx, dy) = (x - v.ax, y - v.ay);
                    if dx.abs() > rx || dy.abs() > ry {
                        continue;
                    }
                    let pier = market_pier(b, x - b.x0, y - b.y0);
                    assert_eq!(
                        w.get(x, y).walkable(),
                        !pier,
                        "the market hall at {:?} has {:?} at {:?}, pier {pier}, seed {seed:#x}",
                        (b.x0, b.y0),
                        w.get(x, y),
                        (x, y)
                    );
                    if pier {
                        continue;
                    }
                    open += 1;
                    assert!(
                        seen[idx(dx, dy)],
                        "the market hall at {:?} has a floor cell at {:?} the player cannot \
                         reach, seed {seed:#x}",
                        (b.x0, b.y0),
                        (x, y)
                    );
                }
            }
            // More floor than piers. Not a tighter bound than that:
            // a slot can shrink a hall to three cells square, and
            // four corner piers is most of a plan that size.
            assert!(
                open * 2 > b.w() * b.h(),
                "the market hall at {:?} is {}x{} with only {open} cells of floor, seed {seed:#x}",
                (b.x0, b.y0),
                b.w(),
                b.h()
            );
        }
        // And the gates: the player has to be able to walk out of the
        // settlement, not just between its houses.
        for (gx, gy) in [(0, hh), (0, -hh), (hw, 0), (-hw, 0)] {
            assert!(
                seen[idx(gx, gy)],
                "the {:?} gate of {:?} at {:?} seed {seed:#x} is sealed",
                (gx, gy),
                v.kind,
                (v.ax, v.ay)
            );
        }
    }

    /// No procedural settlement may stand inside the home village.
    ///
    /// The exclusion used to be two literals chosen for a home village
    /// that ended at y -5. The village was later rebuilt as a square
    /// reaching y -62 and the literals were not revisited, so anchors
    /// between y -62 and -40 passed and a village generated inside the
    /// city. Sweeps every anchor cell that could reach the zone.
    #[test]
    fn no_village_generates_inside_the_home_village() {
        for seed in [0xDEAD_BEEFu32, 1, 7, 99, 0xFEED_FACE] {
            for ccy in -6..=2 {
                for ccx in -4..=4 {
                    let Some(v) = village_roll(ccx, ccy, seed) else {
                        continue;
                    };
                    let (rx, ry) = village_extent(v.kind, v.hash);
                    let hits_x = (v.ax - rx) <= HOME_HALF_W && (v.ax + rx) >= -HOME_HALF_W;
                    let hits_y = (v.ay - ry) <= HOME_Y1 && (v.ay + ry) >= HOME_Y0;
                    assert!(
                        !(hits_x && hits_y),
                        "seed {seed:#x}: {:?} at ({}, {}) with extent ({rx}, {ry}) \
                         overlaps the home village",
                        v.kind,
                        v.ax,
                        v.ay
                    );
                }
            }
        }
    }

    #[test]
    fn every_door_in_a_town_is_reachable() {
        for seed in SEEDS {
            for v in towns(seed) {
                doors_are_reachable(&v, seed);
            }
        }
    }

    #[test]
    fn every_door_in_a_hamlet_is_reachable() {
        for seed in SEEDS {
            for v in villages_in_rect(-1400, -1800, 1400, -60, seed)
                .into_iter()
                .filter(|v| v.kind == VillageKind::Hamlet)
            {
                doors_are_reachable(&v, seed);
            }
        }
    }

    /// A town wall has to have structure in it, and the structure has to
    /// stop short of the gates.
    #[test]
    fn walls_have_piers_and_open_gates() {
        for seed in SEEDS {
            for v in towns(seed) {
                let (hw, hh) = town_half_extents(v.hash);
                let tier = town_wall_tier(v.hash);
                let mut piers = 0;
                let mut panels = 0;
                for dx in -hw..=hw {
                    match ring_wall_part(dx, -hh, hw, hh, tier, 2, tier == WallTier::Castle)
                        .map(|c| c.part)
                    {
                        Some(WallPart::Pier) => piers += 1,
                        Some(WallPart::Panel) => panels += 1,
                        _ => {}
                    }
                }
                assert!(piers > 0 && panels > piers, "{tier:?} run: {piers} piers, {panels} panels");
                for d in -2..=2 {
                    assert!(
                        ring_wall_part(d, -hh, hw, hh, tier, 2, true).is_none(),
                        "north gate blocked at {d}"
                    );
                    assert!(
                        ring_wall_part(-hw, d, hw, hh, tier, 2, true).is_none(),
                        "west gate blocked at {d}"
                    );
                }
            }
        }
    }

    /// A turret is rendered geometry over cells the tiles already call
    /// wall. If one of its cells were open ground the player would walk
    /// into a solid-looking tower, and if one were a gateway the turret
    /// would appear to seal the village.
    #[test]
    fn village_turrets_are_wall() {
        for &(tx, ty) in VILLAGE_TURRETS {
            for (x, y) in [(tx, ty), (tx + 1, ty), (tx, ty + 1), (tx + 1, ty + 1)] {
                assert_eq!(
                    village_perimeter(x, y),
                    Some(Tile::Wall),
                    "turret at {:?} covers {:?}, which is not rampart",
                    (tx, ty),
                    (x, y)
                );
            }
        }
    }

    /// Every stall on the market square faces into it, and the cell it
    /// faces is somewhere a customer can actually stand.
    ///
    /// The bug this pins down is that an unturned model faces south,
    /// so the whole market used to serve the sea. "Into the square"
    /// here means the step in front of the counter is nearer the
    /// middle of the square than the stall is, and is paving rather
    /// than a wall of the hall.
    #[test]
    fn every_stall_faces_the_square() {
        let w = World::new(0xDEAD_BEEF);
        let cx = (MARKET_X0 + MARKET_X1) as f32 * 0.5;
        let cy = (MARKET_Y0 + MARKET_Y1) as f32 * 0.5;
        // Four stalls stand level with the middle of the square, so
        // facing it gains them nothing on that axis; what they must not
        // do is get further away.
        for &(x, y) in VILLAGE_STALLS {
            let (fx, fy) = stall_facing(x, y);
            assert_eq!(fx.abs() + fy.abs(), 1, "stall at {:?} faces nowhere", (x, y));
            let d0 = (x as f32 - cx).hypot(y as f32 - cy);
            let d1 = ((x + fx) as f32 - cx).hypot((y + fy) as f32 - cy);
            assert!(
                d1 <= d0,
                "stall at {:?} faces {:?}, away from the square",
                (x, y),
                (fx, fy)
            );
            // Paving as the plan lays it, not as the tile reads: a
            // bench or a lamppost standing on the square is still the
            // square, and one of the end stalls does face a bench.
            assert!(
                village_path(x + fx, y + fy),
                "stall at {:?} faces {:?}, which is {:?} and off the paving",
                (x, y),
                (x + fx, y + fy),
                w.get_cached(x + fx, y + fy).id_str()
            );
        }
    }

    /// The street network is streets, and the squares are not.
    ///
    /// `road_at` tells one from the other by shape alone, so the thing
    /// that can go wrong is a rectangle landing in the wrong bucket: a
    /// market square read as a very wide road would get ruts across
    /// the middle of it and kerbs round the outside.
    #[test]
    fn the_squares_are_not_roads() {
        // The two open yards.
        for (x, y) in [(0, -28), (-12, -36), (0, 0), (-7, -5)] {
            if let Some(r) = road_at(x, y) {
                // The spine and the high street do run through both
                // squares, so a cell is allowed to be road - but only
                // as part of a street narrow enough to be one.
                assert!(
                    r.half <= 3.5,
                    "{:?} is road with half-width {}",
                    (x, y),
                    r.half
                );
            }
        }
        // The high street, the spine and the north lane are.
        for (x, y) in [(-20, 0), (0, -10), (-6, -42), (-25, -52)] {
            let r = road_at(x, y).unwrap_or_else(|| panic!("{:?} is not road", (x, y)));
            assert!(r.half <= 3.5, "{:?} has half-width {}", (x, y), r.half);
        }
        // A kerb only ever stands on the outermost cell of a
        // carriageway, and only where the paving actually stops. One
        // in the middle of a road is a wall across it.
        for &(x0, y0, x1, y1) in VILLAGE_PAVING {
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let Some(r) = road_at(x, y) else { continue };
                    let (lo, hi) = road_kerbs(x, y, &r);
                    let across = if r.along_x { y as f32 } else { x as f32 };
                    let (a, b) = if r.along_x {
                        ((x, y - 1), (x, y + 1))
                    } else {
                        ((x - 1, y), (x + 1, y))
                    };
                    if lo {
                        assert!(across <= r.mid - r.half + 0.51, "kerb inside road at {:?}", (x, y));
                        assert!(!village_path(a.0, a.1), "kerb against paving at {:?}", (x, y));
                    }
                    if hi {
                        assert!(across >= r.mid + r.half - 0.51, "kerb inside road at {:?}", (x, y));
                        assert!(!village_path(b.0, b.1), "kerb against paving at {:?}", (x, y));
                    }
                }
            }
        }
    }

    /// A guard's beat is a stretch he can actually walk.
    ///
    /// Three things, and all three put a man somewhere he cannot
    /// stand: a beat that ran through a turret would march him into
    /// solid masonry, one that ran over a gateway would walk him off
    /// the end of the wall onto nothing, and one whose cells were not
    /// all walk of the same run would teleport him across the town.
    /// Checked over the whole home rampart, which is the only ring in
    /// the game whose layout is the same in every seed.
    #[test]
    fn a_wall_beat_stays_on_its_own_run() {
        let seed = 0xDEAD_BEEF;
        let mut seen = 0;
        for y in WALL_TOP_SHADOW..=WALL_BOT_EDGE {
            for x in WALL_L_OUT..=WALL_R_OUT {
                let Some(rc) = village_wall_at(x, y, seed) else {
                    continue;
                };
                let beat = wall_beat_at(x, y, seed);
                if rc.part == WallPart::Tower {
                    assert!(beat.is_none(), "turret at {:?} has a beat", (x, y));
                    continue;
                }
                let Some(beat) = beat else { continue };
                assert!(
                    beat.lo <= rc.along && rc.along <= beat.hi,
                    "{:?} is outside its own beat {beat:?}",
                    (x, y)
                );
                seen += 1;
                // Every cell of the beat is walk of the same run, so
                // the guard is over something at every step.
                for a in beat.lo..=beat.hi {
                    let (cx, cy) = if rc.along_x { (a, y) } else { (x, a) };
                    let c = village_wall_at(cx, cy, seed)
                        .unwrap_or_else(|| panic!("beat {beat:?} of {:?} covers open ground at {:?}", (x, y), (cx, cy)));
                    assert_ne!(
                        c.part,
                        WallPart::Tower,
                        "beat {beat:?} of {:?} runs through the turret at {:?}",
                        (x, y),
                        (cx, cy)
                    );
                    assert_eq!(
                        (c.along_x, c.out),
                        (rc.along_x, rc.out),
                        "beat {beat:?} of {:?} leaves its run at {:?}",
                        (x, y),
                        (cx, cy)
                    );
                }
            }
        }
        assert!(seen > 200, "only {seen} walk cells on the home rampart");
    }

    /// The home village's plan has to hold together as data before any
    /// of it is worth rendering. Four things, all of which have been
    /// broken by hand at some point: footprints that overlap, a door
    /// whose step is inside another building, a fitting or an NPC
    /// standing inside a wall, and a tree whose trunk is in a house.
    #[test]
    fn the_home_village_plan_holds_together() {
        let w = World::new(0xDEAD_BEEF);
        // No two footprints share a cell.
        for (i, a) in HOME_BUILDS.iter().enumerate() {
            for b in &HOME_BUILDS[i + 1..] {
                let hit = a.1 <= b.3 && b.1 <= a.3 && a.2 <= b.4 && b.2 <= a.4;
                assert!(!hit, "{:?} overlaps {:?}", a, b);
            }
        }
        // Every footprint is inside the curtain, and squarer than the
        // 5x3 every one of them used to be: nothing may be more than
        // twice as wide as it is deep, or the other way round.
        for &(kind, x0, y0, x1, y1) in HOME_BUILDS {
            assert!(
                x0 > WALL_L_IN && x1 < WALL_R_IN && y0 > WALL_TOP_EDGE && y1 < WALL_BOT_CAP,
                "{kind:?} at {:?} crosses the curtain",
                (x0, y0, x1, y1)
            );
            let (bw, bh) = (x1 - x0 + 1, y1 - y0 + 1);
            assert!(
                bw * 100 / bh <= 200 && bh * 100 / bw <= 200,
                "{kind:?} is {bw}x{bh}, which is still a squashed box"
            );
        }
        // Every door is a door, and the cell in front of it is ground
        // the player can stand on.
        for &(kind, x0, y0, _, _) in HOME_BUILDS {
            // The market hall is an open arcade and has no door: its
            // whole floor is walkable, so there is nothing to open.
            if kind == BuildKind::MarketHall {
                continue;
            }
            let b = home_build_at(x0, y0).expect("its own corner");
            let (dx, dy) = b.door;
            assert!(
                matches!(
                    w.get(dx, dy),
                    Tile::DoorHouse | Tile::DoorRod | Tile::DoorSchool
                ),
                "{kind:?}'s door at {:?} is {:?}",
                b.door,
                w.get(dx, dy)
            );
            assert!(
                w.get(dx, dy + 1).walkable(),
                "{kind:?}'s doorstep at {:?} is {:?}",
                (dx, dy + 1),
                w.get(dx, dy + 1)
            );
        }
        // The shops the tutorial names are still there, and still one
        // each: `DoorRod` and `DoorSchool` open the two menus, so a
        // second of either would be a second rod shop.
        let mut rods = Vec::new();
        let mut schools = Vec::new();
        for &(kind, x0, y0, _, _) in HOME_BUILDS {
            let b = home_build_at(x0, y0).unwrap();
            match b.door_tile {
                Tile::DoorRod => rods.push((kind, b.door)),
                Tile::DoorSchool => schools.push((kind, b.door)),
                _ => {}
            }
        }
        assert_eq!(rods.len(), 1, "rod shops: {rods:?}");
        assert_eq!(schools.len(), 1, "schools: {schools:?}");
        assert_eq!(rods[0].0, BuildKind::RodShop);
        assert_eq!(schools[0].0, BuildKind::FishingSchool);
        // Fittings and trees stand on open ground, not in masonry.
        for &(x, y) in VILLAGE_LAMPS
            .iter()
            .chain(VILLAGE_BENCHES)
            .chain(VILLAGE_STALLS)
            .chain(VILLAGE_OAKS)
        {
            assert!(
                home_build_at(x, y).is_none(),
                "the fitting at {:?} is inside a building",
                (x, y)
            );
        }
        // And every person in the village is somewhere a person can be.
        for n in crate::npc::npcs() {
            if n.dim != Dimension::Surface || !in_village_zone(n.x, n.y) {
                continue;
            }
            assert!(
                w.get(n.x, n.y).walkable(),
                "{} stands at {:?}, which is {:?}",
                n.name,
                (n.x, n.y),
                w.get(n.x, n.y)
            );
        }
        // The spawn, which is the one cell the game cannot start
        // without.
        let sp = crate::player::Player::spawn();
        assert!(
            w.get(sp.x, sp.y).walkable(),
            "the spawn at {:?} is {:?}",
            (sp.x, sp.y),
            w.get(sp.x, sp.y)
        );
    }

    /// The village's paving is one network, and every door opens onto
    /// it. Walks out from the spawn over walkable ground and insists on
    /// reaching every doorstep and all three gateways · the hand-placed
    /// twin of `every_door_in_a_town_is_reachable`, which only ever
    /// looked at procedural towns.
    #[test]
    fn every_door_in_the_home_village_is_reachable() {
        let w = World::new(0xDEAD_BEEF);
        let (x0, x1) = (WALL_L_OUT - 2, WALL_R_OUT + 2);
        let (y0, y1) = (WALL_TOP_SHADOW - 2, WALL_BOT_EDGE + 10);
        let span = x1 - x0 + 1;
        let idx = |x: i32, y: i32| ((y - y0) * span + (x - x0)) as usize;
        let mut seen = vec![false; (span * (y1 - y0 + 1)) as usize];
        let sp = crate::player::Player::spawn();
        let mut queue = vec![(sp.x, sp.y)];
        seen[idx(sp.x, sp.y)] = true;
        while let Some((x, y)) = queue.pop() {
            for (ex, ey) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let (nx, ny) = (x + ex, y + ey);
                if nx < x0 || nx > x1 || ny < y0 || ny > y1 || seen[idx(nx, ny)] {
                    continue;
                }
                if !w.get(nx, ny).walkable() {
                    continue;
                }
                seen[idx(nx, ny)] = true;
                queue.push((nx, ny));
            }
        }
        for &(kind, bx0, by0, _, _) in HOME_BUILDS {
            let b = home_build_at(bx0, by0).unwrap();
            // The hall at the centre of the square has no door and is
            // checked on its floor instead: most of it is ground the
            // player walks in on, and the rest is piers.
            if kind == BuildKind::MarketHall {
                let mut open = 0;
                for y in b.y0..=b.y1 {
                    for x in b.x0..=b.x1 {
                        let pier = market_pier(&b, x - b.x0, y - b.y0);
                        assert_eq!(
                            w.get(x, y).walkable(),
                            !pier,
                            "the market hall has {:?} at {:?}, pier {pier}",
                            w.get(x, y),
                            (x, y)
                        );
                        if pier {
                            continue;
                        }
                        open += 1;
                        assert!(
                            seen[idx(x, y)],
                            "the market hall's floor at {:?} is cut off",
                            (x, y)
                        );
                    }
                }
                assert!(
                    open * 2 > b.w() * b.h(),
                    "the market hall is {}x{} with only {open} cells of floor",
                    b.w(),
                    b.h()
                );
                continue;
            }
            let (dx, dy) = b.door;
            assert!(
                seen[idx(dx, dy + 1)],
                "{kind:?}'s door at {:?} is walled in",
                b.door
            );
        }
        // All four gateways, both cells of each: the curtain is two
        // thick, so a gate half open is a gate shut. Outside them is
        // open world and may hold a tree, which is not this test's
        // business.
        for (gx, gy) in [
            (0, WALL_TOP_SHADOW),
            (0, WALL_TOP_EDGE),
            (WALL_L_OUT, 0),
            (WALL_L_IN, 0),
            (WALL_R_IN, 0),
            (WALL_R_OUT, 0),
            (0, WALL_BOT_CAP),
            (0, WALL_BOT_EDGE),
        ] {
            assert!(seen[idx(gx, gy)], "the gate at {:?} is sealed", (gx, gy));
        }
        // And every paved cell: a paved run the player cannot reach is
        // a street drawn through a building.
        for &(px0, py0, px1, py1) in VILLAGE_PAVING {
            for y in py0..=py1 {
                for x in px0..=px1 {
                    if w.get(x, y) != Tile::Path {
                        continue;
                    }
                    assert!(seen[idx(x, y)], "the paving at {:?} is cut off", (x, y));
                }
            }
        }
    }

    /// Prints the home village as one character map, so the plan
    /// can be read as a plan.
    #[test]
    #[ignore]
    fn dump_map() {
        let w = World::new(0xDEAD_BEEF);
        for y in -80..=16 {
            let mut s = String::new();
            for x in -52..=52 {
                let t = w.get(x, y);
                s.push(match t {
                    Tile::Wall => '#',
                    Tile::Roof => '^',
                    Tile::DoorHouse => 'd',
                    Tile::DoorRod => 'R',
                    Tile::DoorSchool => 'S',
                    Tile::Path => '.',
                    Tile::Dock => '=',
                    Tile::Well => 'W',
                    Tile::Lamppost => 'l',
                    Tile::Bench => 'b',
                    Tile::Stall => 'n',
                    Tile::BathWater => 'o',
                    Tile::TreeTrunk => 'T',
                    Tile::TreeCanopy => 't',
                    Tile::Smelter => 'M',
                    Tile::Forge => 'F',
                    Tile::CookingPot => 'P',
                    Tile::BaitBench => 'B',
                    Tile::DimPortal => '@',
                    Tile::Water | Tile::DeepWater => '~',
                    Tile::Sand => ',',
                    _ => if t.walkable() { ' ' } else { 'X' },
                });
            }
            println!("{y:4} {s}");
        }
        let mut s = String::new();
        for x in -52..=52 { s.push(if x % 10 == 0 { '|' } else { ' ' }); }
        println!("     {s}");
    }

    /// A procedural turret has to sit entirely on its own ring, for the
    /// same reason, and the ring has to stay open at all four gates.
    #[test]
    fn town_turrets_are_wall() {
        for seed in SEEDS {
            for v in towns(seed) {
                let (hw, hh) = town_half_extents(v.hash);
                let tier = town_wall_tier(v.hash);
                if tier != WallTier::Castle {
                    continue;
                }
                for dx in -hw..=hw {
                    for dy in -hh..=hh {
                        let Some(c) = ring_wall_part(dx, dy, hw, hh, tier, 2, true) else {
                            continue;
                        };
                        let Some((tx, ty, tw, th)) = c.tower else {
                            continue;
                        };
                        for ox in 0..tw {
                            for oy in 0..th {
                                assert!(
                                    ring_wall_part(tx + ox, ty + oy, hw, hh, tier, 2, true)
                                        .is_some(),
                                    "turret {:?} of the town at {:?} overhangs open ground at {:?}",
                                    (tx, ty),
                                    (v.ax, v.ay),
                                    (tx + ox, ty + oy)
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    /// Every building kind the generator can roll has to appear
    /// somewhere, or a silhouette has been written and never shown.
    #[test]
    fn every_building_kind_gets_built() {
        use std::collections::HashSet;
        let mut seen: HashSet<&'static str> = HashSet::new();
        for seed in SEEDS {
            for v in villages_in_rect(-2000, -2600, 2000, -60, seed) {
                if v.kind == VillageKind::Floating {
                    seen.insert("FishersHut");
                    continue;
                }
                for b in settlement_plan(&v, seed).builds() {
                    seen.insert(match b.kind {
                        BuildKind::Cottage => "Cottage",
                        BuildKind::LHouse => "LHouse",
                        BuildKind::TwoStorey => "TwoStorey",
                        BuildKind::DirtHut => "DirtHut",
                        BuildKind::Roman => "Roman",
                        BuildKind::Blacksmith => "Blacksmith",
                        BuildKind::FishersHut => "FishersHut",
                        BuildKind::Church => "Church",
                        BuildKind::Prison => "Prison",
                        BuildKind::Lighthouse => "Lighthouse",
                        BuildKind::Warehouse => "Warehouse",
                        BuildKind::MarketHall => "MarketHall",
                        BuildKind::Watchtower => "Watchtower",
                        BuildKind::Mill => "Mill",
                        BuildKind::Boathouse => "Boathouse",
                        BuildKind::Tavern => "Tavern",
                        BuildKind::Shrine => "Shrine",
                        BuildKind::RodShop => "RodShop",
                        BuildKind::FishingSchool => "FishingSchool",
                    });
                }
            }
        }
        for want in [
            "Cottage", "LHouse", "TwoStorey", "DirtHut", "Roman", "Blacksmith", "FishersHut",
            "Church", "Prison", "Lighthouse", "Warehouse", "MarketHall", "Watchtower", "Mill",
            "Boathouse", "Tavern", "Shrine", "RodShop", "FishingSchool",
        ] {
            assert!(seen.contains(want), "{want} is never built; got {seen:?}");
        }
    }

    /// The tile mask and the plan must agree: what `build_at` reports is
    /// what the world actually serves, or the renderer raises a building
    /// where there is none.
    #[test]
    fn the_plan_and_the_tiles_agree() {
        for seed in [0xDEAD_BEEFu32, 42] {
            let w = World::new(seed);
            for v in towns(seed) {
                for b in settlement_plan(&v, seed).builds() {
                    for y in b.y0..=b.y1 {
                        for x in b.x0..=b.x1 {
                            let Some(want) = build_tile(b, x, y) else {
                                continue;
                            };
                            // `surface_get` puts portal frames and the
                            // smith's stations ahead of settlements, so
                            // they legitimately override a building cell.
                            if portal_frame_at(x, y, seed).is_some()
                                || dim_portal_for(x, y, seed).is_some()
                                || blacksmith_station_at(x, y, seed).is_some()
                            {
                                continue;
                            }
                            // Two settlements' gates can overlap and
                            // then the first one in the sweep owns the
                            // cell. What must hold is that `build_at`
                            // and the tile agree about who won, or the
                            // renderer raises a building the world does
                            // not serve.
                            if build_at(x, y, seed).map(|q| (q.x0, q.y0)) != Some((b.x0, b.y0)) {
                                continue;
                            }
                            assert_eq!(
                                w.get(x, y),
                                want,
                                "{:?} at {:?} expected {want:?}",
                                b.kind,
                                (x, y)
                            );
                        }
                    }
                }
            }
        }
    }

}
