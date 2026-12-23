use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::Style,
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

// Every slot carries the seed it was computed for. Keyed on the cell
// alone, a thread that had served one world answered the next one's
// queries with the old world's biomes and water: a test sweeping several
// seeds read lakes from the wrong map, and so would a second save loaded
// into the same process.
#[derive(Clone, Copy)]
struct BiomeSlot {
    key: u64,
    seed: u32,
    biome: Biome,
}

#[derive(Clone, Copy)]
struct WaterSlot {
    key: u64,
    seed: u32,
    info: CellWaterInfo,
}

// "no entry" sentinel: u64::MAX as packed key. compute_packed never
// produces it for any real (i32, i32).
const EMPTY_KEY: u64 = u64::MAX;

thread_local! {
    static BIOME_CACHE: RefCell<Vec<BiomeSlot>> = RefCell::new(
        vec![BiomeSlot { key: EMPTY_KEY, seed: 0, biome: Biome::Meadow }; CACHE_SIZE]
    );
    static WATER_CACHE: RefCell<Vec<WaterSlot>> = RefCell::new(
        vec![WaterSlot { key: EMPTY_KEY, seed: 0, info: CellWaterInfo {
            in_water: false, island_grass: false, island_sand: false,
            in_ring: false, in_shore: false,
        } }; CACHE_SIZE]
    );
    /// Which settlement, if any, each anchor cell holds. Cells are
    /// 120 square, so a frame touches a handful of them and this is close to
    /// a free lookup; without it the overlap resolution would re-roll
    /// nine neighbours on every tile of a village.
    static VCELL_CACHE: RefCell<[VCellSlot; VCELL_CACHE_SIZE]> = const {
        RefCell::new([VCellSlot { key: EMPTY_KEY, seed: 0, v: None }; VCELL_CACHE_SIZE])
    };
    /// The raw roll per anchor cell. Choosing a waterside reads the
    /// lakes and the river skeleton, and every resolved cell asks for
    /// nine of these.
    static VROLL_CACHE: RefCell<[VCellSlot; VCELL_CACHE_SIZE]> = const {
        RefCell::new([VCellSlot { key: EMPTY_KEY, seed: 0, v: None }; VCELL_CACHE_SIZE])
    };
}

const VCELL_CACHE_SIZE: usize = 64;

#[derive(Clone, Copy)]
struct VCellSlot {
    key: u64,
    seed: u32,
    v: Option<PVillage>,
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
        if slot.key == key && slot.seed == seed {
            return slot.biome;
        }
        let biome = biome_at(x, y, seed);
        c[idx] = BiomeSlot { key, seed, biome };
        biome
    })
}

fn cached_water_info(x: i32, y: i32, seed: u32) -> CellWaterInfo {
    let key = pack_xy(x, y);
    let idx = cache_index(key);
    WATER_CACHE.with(|c| {
        let mut c = c.borrow_mut();
        let slot = &c[idx];
        if slot.key == key && slot.seed == seed {
            return slot.info;
        }
        let info = {
            let _s = crate::perf::AddScope::new(&crate::perf::WORLD_WATER_INFO_NS);
            compute_water_info(x, y, seed)
        };
        c[idx] = WaterSlot { key, seed, info };
        info
    })
}

pub(crate) fn cached_water_body_at(x: i32, y: i32, seed: u32) -> bool {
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
            tree: 0.030,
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
            tree: 0.016,
            big_rock: 0.0,
            medium_rock: 0.0,
            rock: 0.022,
            pebble: 0.120,
            flower: 0.001,
            cactus: 0.0,
            puddle_bonus: 0.0,
        },
        Biome::Scrub => BiomeParams {
            tree: 0.020,
            big_rock: 0.0,
            medium_rock: 0.0,
            rock: 0.0010,
            pebble: 0.020,
            flower: 0.002,
            cactus: 0.0,
            puddle_bonus: 0.0,
        },
        Biome::Desert => BiomeParams {
            tree: 0.005,
            big_rock: 0.0,
            medium_rock: 0.0,
            rock: 0.0070,
            pebble: 0.110,
            flower: 0.0,
            cactus: 0.012,
            puddle_bonus: 0.0,
        },
        Biome::Tundra => BiomeParams {
            // Before `tundra_stand`, which bunches them into stands.
            tree: 0.055,
            big_rock: 0.0,
            medium_rock: 0.0,
            rock: 0.0070,
            pebble: 0.040,
            flower: 0.001,
            cactus: 0.0,
            puddle_bonus: 0.0,
        },
        Biome::Swamp => BiomeParams {
            tree: 0.065,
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

/// Climate noise frequency, per tile, on both axes.
const BIOME_FREQ: f32 = 0.0248;

pub fn biome_at(x: i32, y: i32, seed: u32) -> Biome {
    // Procedural villages always force their own provenance biome over
    // their footprint · so a desert town is desert throughout, never a
    // meadow patch in the middle.
    if let Some(b) = village_biome_override(x, y, seed) {
        return b;
    }
    // A floodplain is a swamp whatever the climate round it says: the
    // river makes its own wet ground. Broken up by noise so it has an
    // edge like a marsh and not like a buffer drawn round a line.
    if y < 3 {
        let m = crate::hydro::tile(x, y, seed).marsh;
        if m > 70 && m as f32 / 255.0 + 0.30 * value_noise_2d(x, y, seed ^ 0x3A45_11D0, 0.11) > 0.46 {
            return Biome::Swamp;
        }
    }
    // Frequencies halved → biomes roughly 2x larger in each dimension
    // (~4x the area). Player crosses fewer boundaries per session.
    // One frequency on both axes: x ran slower than y, a leftover of
    // stretching the world for 2:1 glyphs. Same patch area as before.
    let fx = x as f32 * BIOME_FREQ;
    let fy = y as f32 * BIOME_FREQ;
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
    let mut out = [None; 9];
    let n = village_anchors_for(x, y, seed, &mut out);
    // The settlement itself plus a ragged margin, not its whole tile
    // gate: the gate is a square up to 121 wide, and forcing it painted
    // a straight-edged desert (no trees) into the forest round a town.
    let wob = (2.5 * (value_noise_2d(x, y, seed ^ 0x7111_0B10, 0.21) + 1.0)) as i32;
    for v in out[..n].iter().flatten() {
        let (rx, ry) = match v.kind {
            VillageKind::Town => {
                let (hw, hh) = town_half_extents(v.hash);
                (hw + 2, hh + 2)
            }
            VillageKind::Hamlet => (HAMLET_RING + 2, HAMLET_RING + 2),
            VillageKind::Floating => (46, 46),
        };
        if (x - v.ax).abs() <= rx + wob && (y - v.ay).abs() <= ry + wob {
            // Sample biome at the village anchor (the no-recursion
            // variant) so the footprint shares its provenance biome.
            return Some(biome_at_noise(v.ax, v.ay, seed));
        }
    }
    None
}

/// Same as `biome_at` but does NOT consult the village override. Used by
/// village placement to pick a village's provenance biome.
pub fn biome_at_noise(x: i32, y: i32, seed: u32) -> Biome {
    let fx = x as f32 * BIOME_FREQ;
    let fy = y as f32 * BIOME_FREQ;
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
    /// the south and presses `f` to travel. Tint varies with the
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
    /// Low wooden fence on a country road's verge. Non-walkable.
    RoadFence,
    /// Fingerpost at a gate, a bridge end or a fork. Non-walkable; `x`
    /// reads where its fingers point (`roads::signpost_at`).
    Signpost,
    // --- farms (`farms`) ---
    /// Tilled farm ground: a crop row, a pen or a run. Walkable; what
    /// grows on it is `farms::life`'s, drawn by `iso::crops`.
    Field,
    /// Something standing on a farm: a rick, a butt, a scarecrow, the
    /// lean-to. Non-walkable.
    FarmProp,
    /// The crop store's counter. Non-walkable; `f` opens the store.
    CropBin,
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
                | Tile::Field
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
            Tile::RoadFence => "RoadFence",
            Tile::Signpost => "Signpost",
            Tile::Field => "Field",
            Tile::FarmProp => "FarmProp",
            Tile::CropBin => "CropBin",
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
    /// The people out and about at the current tick: travellers on the
    /// roads and residents about their villages. Stepped by the app,
    /// drawn by the renderer and found by the pick from this one list,
    /// so all three agree on who is on which tile. See `wayfarer`.
    pub people: std::sync::Arc<Vec<crate::wayfarer::Walker>>,
    /// The player's camp as drawn, published by the app each tick
    /// (`app/camp.rs`), read by `iso/camp.rs`.
    pub camp: std::sync::Arc<crate::camp::Show>,
    /// Game minutes since the start of play, as the farms read them:
    /// set by the app every tick (`farms::life`).
    pub farm_clock: f64,
    /// What the player took from each crop store, `(town, minute,
    /// units)`, for how full the renderer draws it.
    pub farm_taken: std::sync::Arc<Vec<((i32, i32), u64, u32)>>,
    /// The faceless wandering the Mines, as the app last stepped them,
    /// for the renderer (`iso/mine_life.rs`).
    pub faceless: std::sync::Arc<Vec<(i32, i32)>>,
    /// Season, set by the app every tick: what freezes (`ice_at`).
    pub season: crate::gametime::Season,
    /// Zero on the live world. On a `snapshot`, the cache generation it
    /// was taken at: once the live world moves on, this copy's view of
    /// chopped trees and chests may be stale, and it stops reading and
    /// writing the shared tile cache rather than poison it.
    frozen: u64,
}

/// The overworld's slot in the layout. Draws nothing itself: it stamps
/// the kitty sentinel so the post-frame scan finds whatever the panels
/// left uncovered, and the bitmap is placed there.
pub struct WorldSurface;

impl Widget for WorldSurface {
    fn render(self, area: Rect, buf: &mut Buffer) {
        if area.width == 0 || area.height == 0 {
            return;
        }
        crate::kitty::set_world_rect(area.x, area.y, area.width, area.height);
        for y in area.top()..area.bottom() {
            for x in area.left()..area.right() {
                buf[(x, y)]
                    .set_char(' ')
                    .set_style(Style::default().bg(crate::kitty::SENTINEL));
            }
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

/// The seed is folded in so two worlds in one process (a second save,
/// the tests) never read each other's tiles.
fn get_full_key(x: i32, y: i32, dim: Dimension, seed: u32) -> u64 {
    pack_xy(x, y) ^ ((dim as u64) << 60) ^ (seed as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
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
pub fn world_get_gen() -> u64 {
    GET_GEN.load(std::sync::atomic::Ordering::Relaxed)
}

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
// word is folded into the frame's scene key so a change of light redraws.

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
        // light would change the scene key and rebuild the canvas on
        // every frame. 64 steps per channel is finer than the eye can
        // follow at these brightnesses.
        (raw / 64) * 64
    };
    let packed = (chan(tint.0) << 32) | (chan(tint.1) << 16) | chan(tint.2);
    LIGHT_MUL.store(packed, std::sync::atomic::Ordering::Relaxed);
}

/// Short tag identifying the current light, folded into the scene key.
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

// ---- ground tint ------------------------------------------------------
//
// Soil colour under every biome, read by the isometric ground pass.

/// Base ground tint per dimension / biome. Deliberately low-luma: this is
/// soil, not paint.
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

impl World {
    pub fn new(seed: u32) -> Self {
        Self {
            seed,
            dim: Dimension::Surface,
            chopped: std::collections::HashMap::new(),
            opened_chests: std::collections::HashSet::new(),
            people: Default::default(),
            camp: Default::default(),
            farm_clock: 0.0,
            farm_taken: Default::default(),
            faceless: Default::default(),
            season: crate::gametime::Season::Spring,
            frozen: 0,
        }
    }

    /// Frozen water the player walks on: a Water tile on the surface
    /// where `ice_water_at` holds for the current season.
    pub fn ice_at(&self, x: i32, y: i32) -> bool {
        self.dim == Dimension::Surface
            && self.get_cached(x, y) == Tile::Water
            && ice_water_at(x, y, self.seed, self.season)
    }

    /// The person standing on a tile, if any: see `people`.
    pub fn person_on(&self, x: i32, y: i32) -> Option<crate::wayfarer::Walker> {
        crate::wayfarer::Wayfarers::at(&self.people, x, y)
    }

    /// A copy for another thread to read while this one plays on. See
    /// `frozen`.
    pub fn snapshot(&self) -> World {
        World {
            seed: self.seed,
            dim: self.dim,
            chopped: self.chopped.clone(),
            opened_chests: self.opened_chests.clone(),
            people: self.people.clone(),
            camp: self.camp.clone(),
            farm_clock: self.farm_clock,
            farm_taken: self.farm_taken.clone(),
            faceless: self.faceless.clone(),
            season: self.season,
            frozen: GET_GEN.load(std::sync::atomic::Ordering::Relaxed) & 0xFF_FFFF,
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

    /// A felled tree's stump stands here: a trunk cell of a tree that is
    /// chopped and not yet grown back.
    pub fn stump_at(&self, x: i32, y: i32) -> bool {
        if self.chopped.is_empty() || self.dim != Dimension::Surface || in_village_zone(x, y) {
            return false;
        }
        [(x, y), (x - 1, y)].into_iter().any(|(ax, ay)| {
            self.chopped.contains_key(&(ax, ay))
                && self.is_tree_chopped(ax, ay)
                && matches!(find_tree_anchor(x, y, self.seed), Some((fx, fy, _, TreePart::Trunk)) if (fx, fy) == (ax, ay))
        })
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
        let key_full = get_full_key(x, y, self.dim, self.seed);
        let idx = get_cache_index(key_full);
        let cache = get_cache();
        let slot = cache[idx].load(Ordering::Relaxed);
        let gen_now = GET_GEN.load(Ordering::Relaxed) & 0xFF_FFFF;
        if self.frozen != 0 && self.frozen != gen_now {
            return self.get(x, y);
        }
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
            && (self.dim != Dimension::Surface || crate::roads::road_clear(x, y, self.seed) >= 2.8)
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
        if causeway_at(x, y, self.seed) {
            return Tile::Dock;
        }
        // Farms, outside the walls (`farms`).
        if let Some(t) = crate::farms::tile_at(x, y, self.seed) {
            return t;
        }
        // Mountains anchor at river sources west of origin. Their footprint
        // blocks movement except for the MountainEntrance cell at the base.
        if let Some(t) = mountain_at(x, y, self.seed) {
            return t;
        }
        let ht = hydro_at(x, y, self.seed);
        if ht.deck() {
            return Tile::Dock;
        }
        if ht.approach() && !ht.water() {
            return Tile::Path;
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
            // A river mouth cuts the beach.
            if hydro_at(x, y, self.seed).river() {
                return Tile::Water;
            }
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
        if let Some(t) = crate::roads::road_tile(x, y, self.seed) {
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
            // Nothing that blocks stands on a road's verge.
            if crate::roads::road_clear(x, y, self.seed) < 2.8 {
                return if well_at(x, y, self.seed) { Tile::Well } else { Tile::Grass };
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
            if biome == Biome::Tundra {
                if let Some(t) = tundra_stone(x, y, self.seed) {
                    return t;
                }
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
    r < density && crate::roads::road_clear(x, y, seed) >= 3.8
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
// its density roll. Square on square ground; it was 6 by 3 for 2:1 glyphs.
const TREE_GRID_W: i32 = 4;
const TREE_GRID_H: i32 = 4;

// Ring trees are gated by an extra coarse quantization so a lake gets a
// sparse handful of perimeter trees, not a continuous wall. Was 8 by 3.
const RING_PATCH_W: i32 = 5;
const RING_PATCH_H: i32 = 5;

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
            // The gaps between shore stands keep the land's own woods,
            // thinned, so a settlement by a lake is not on a bare plain.
            return base * 0.6;
        }
        return 0.85;
    }
    base
}

thread_local! {
    static CLEARINGS: RefCell<std::collections::HashMap<(u32, i32, i32), std::rc::Rc<Vec<(i32, i32)>>>> =
        RefCell::new(std::collections::HashMap::new());
}

/// Entrances (mines, portals) in a 64x64 chunk, found by the cheap hash
/// gates the generators already use, then confirmed. Cached per chunk.
fn entrance_anchors(cx: i32, cy: i32, seed: u32) -> std::rc::Rc<Vec<(i32, i32)>> {
    CLEARINGS.with(|c| {
        if let Some(v) = c.borrow().get(&(seed, cx, cy)) {
            return v.clone();
        }
        let mut found = Vec::new();
        for y in (cy * 64).max(-1000)..(cy * 64 + 64).min(4) {
            for x in cx * 64..cx * 64 + 64 {
                let hm = hash2(x, y, seed.wrapping_add(0xE17E_ED01)) % 12000 == 7;
                let h = hash2(x, y, seed.wrapping_add(0xD17F_02A1));
                let hp = matches!(
                    (h % 45000, h % 55000, h % 50000, h % 60000, h % 80000, h % 105000),
                    (13 | 17, _, _, _, _, _)
                        | (_, 23 | 31, _, _, _, _)
                        | (_, _, 19, _, _, _)
                        | (_, _, _, 7, _, _)
                        | (_, _, _, _, 41, _)
                        | (_, _, _, _, _, 51)
                );
                if (hm && is_mine_entrance_anchor(x, y, seed))
                    || (hp && dim_portal_for(x, y, seed).is_some())
                {
                    found.push((x, y));
                }
            }
        }
        let v = std::rc::Rc::new(found);
        c.borrow_mut().insert((seed, cx, cy), v.clone());
        v
    })
}

/// True if a clearing round an entrance has taken the tree at (x, y).
///
/// The clearing is not a disc: its radius wanders with the bearing from
/// the entrance (two phases of low-order waves seeded by the anchor), is
/// bare inside 70% of it, and thins to nothing over the next 55%, with
/// the odd straggler left standing in the bare part.
pub fn entrance_anchors_pub(cx: i32, cy: i32, seed: u32) -> std::rc::Rc<Vec<(i32, i32)>> {
    entrance_anchors(cx, cy, seed)
}

pub fn biome_at_pub(x: i32, y: i32, seed: u32) -> Biome {
    cached_biome_at(x, y, seed)
}

fn tree_cleared(x: i32, y: i32, seed: u32) -> bool {
    if crate::roads::clears_tree(x, y, seed) || crate::farms::clears(x, y, seed) {
        return true;
    }
    const REACH: i32 = 14;
    for cy in (y - REACH).div_euclid(64)..=(y + REACH).div_euclid(64) {
        for cx in (x - REACH).div_euclid(64)..=(x + REACH).div_euclid(64) {
            for &(ax, ay) in entrance_anchors(cx, cy, seed).iter() {
                let (dx, dy) = ((x - ax) as f32, (y - ay) as f32);
                let d = (dx * dx + dy * dy).sqrt();
                if d > REACH as f32 {
                    continue;
                }
                let h = hash2(ax, ay, seed.wrapping_add(0xC1EA_0001));
                let (p1, p2, p3) = (
                    (h & 0xFF) as f32 * 0.0246,
                    ((h >> 8) & 0xFF) as f32 * 0.0246,
                    ((h >> 16) & 0xFF) as f32 * 0.0246,
                );
                let th = dy.atan2(dx);
                let r = 6.0
                    + 1.9 * (2.0 * th + p1).sin()
                    + 1.4 * (3.0 * th + p2).sin()
                    + 0.8 * (5.0 * th + p3).sin()
                    + 2.0 * (hash2(x / 3, y / 3, h) % 100) as f32 / 100.0 * 0.5;
                let roll = (hash2(x, y, h ^ 0x57A6) % 1000) as f32 / 1000.0;
                if d < r * 0.7 {
                    if roll > 0.04 {
                        return true;
                    }
                } else if d < r * 1.25 {
                    let keep = (d - r * 0.7) / (r * 0.55);
                    if roll > keep {
                        return true;
                    }
                }
            }
        }
    }
    false
}

/// Tree density an anchor at (x, y) rolls against.
fn tree_density(x: i32, y: i32, seed: u32) -> f32 {
    let b = cached_biome_at(x, y, seed);
    let d = biome_params(b).tree;
    if b == Biome::Tundra {
        d * tundra_stand(x, y, seed)
    } else {
        d * grove(x, y, seed, b)
    }
}

/// Groves and clearings: a coarse noise read once per tree grid cell
/// (so the one-per-cell rule holds) scales the biome's density between
/// an open floor and a dense stand. Open country gets copses, a wood
/// gets glades. See docs/context/vegetation.md.
fn grove(x: i32, y: i32, seed: u32, b: Biome) -> f32 {
    let (gx, gy) = (x.div_euclid(TREE_GRID_W), y.div_euclid(TREE_GRID_H));
    let n = value_noise_2d(gx * TREE_GRID_W + 2, gy * TREE_GRID_H + 2, seed ^ 0x6A0F_E5D1, 0.075);
    // (floor, gain, noise threshold): density is floor + gain * ramp.
    let (lo, gain, t0) = match b {
        Biome::Forest => (0.65, 1.00, -0.35),
        Biome::Swamp => (0.50, 1.30, -0.30),
        Biome::Meadow => (0.30, 3.00, 0.0),
        Biome::Rocky => (0.35, 3.00, 0.0),
        // Savanna: acacia clumps on open grass, never quite bare.
        Biome::Scrub => (0.45, 2.60, 0.0),
        Biome::Desert => (0.0, 5.00, 0.18),
        Biome::Tundra => (1.0, 0.0, 0.0),
    };
    lo + gain * ((n - t0) / 0.40).clamp(0.0, 1.0)
}

/// Whether a tree trunk tile is a berry bush: lingonberry and crowberry
/// on the tundra, bramble and blueberry elsewhere. Read by the renderer
/// for the model and by foraging for the harvest, so the two agree.
pub fn berry_bush_at(x: i32, y: i32, seed: u32) -> bool {
    let pct = match cached_biome_at(x, y, seed) {
        Biome::Meadow => 24,
        Biome::Forest => 12,
        Biome::Scrub => 20,
        Biome::Tundra => 26,
        Biome::Swamp => 14,
        Biome::Rocky => 12,
        Biome::Desert => 0,
    };
    hash2(x, y, seed.wrapping_add(0xBE44_7B05)) % 100 < pct
}

/// Tundra trees grow in loose stands with open ground between. Read once
/// per tree grid cell, so every candidate in a cell rolls against the
/// same density and the one-per-cell rule still holds.
fn tundra_stand(x: i32, y: i32, seed: u32) -> f32 {
    let (gx, gy) = (x.div_euclid(TREE_GRID_W), y.div_euclid(TREE_GRID_H));
    let n = value_noise_2d(gx * TREE_GRID_W + 2, gy * TREE_GRID_H + 2, seed ^ 0x7D2A_5101, 0.06);
    0.10 + 2.5 * ((n + 0.08) / 0.45).clamp(0.0, 1.0)
}

/// Loose stone on open tundra: frost-shattered fields where a coarse
/// noise runs high, and the odd erratic boulder dropped anywhere.
fn tundra_stone(x: i32, y: i32, seed: u32) -> Option<Tile> {
    let r = hash2(x, y, seed.wrapping_add(0x7D2A_5102)) as f32 / u32::MAX as f32;
    if r < 0.0024 {
        return Some(Tile::MediumRock);
    }
    let field = value_noise_2d(x, y, seed ^ 0x7D2A_5103, 0.085);
    let p = 0.10 * ((field - 0.30) / 0.40).clamp(0.0, 1.0);
    (r < p).then_some(Tile::Rock)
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
    if my_density <= 0.0 || tree_cleared(x, y, seed) {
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
            // The roll first: the clearings are the dearer test.
            let other_roll = tree_roll(cx, cy, seed);
            if other_roll < other_density && other_roll < my_roll && !tree_cleared(cx, cy, seed) {
                return false; // someone in this grid cell beats me
            }
        }
    }
    true
}

// Square: the world was once twice as wide as tall, to suit a terminal
// cell, and its lakes were squashed to match. Tiles are square now.
const WATER_CELL_W: i32 = 30;
const WATER_CELL_H: i32 = 26;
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
pub(crate) fn value_noise_2d(x: i32, y: i32, seed: u32, freq: f32) -> f32 {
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

/// True when a lake would reach into the home village. The only thing a
/// lake steps aside for: settlements choose their ground by the lakes,
/// so a lake that also moved for them would be a cycle.
fn lake_hits_home(ax: i32, ay: i32, rx: i32, ry: i32) -> bool {
    let home_radius = 56; // a touch beyond the outer wall (50)
    let lake_reach = rx.max(ry);
    ax.abs() <= home_radius + lake_reach && ay.abs() <= 20 + lake_reach
}

// ---- rivers -----------------------------------------------------------
//
// The rivers themselves are in `crate::hydro`: a drainage network that
// runs through the lakes and down to the sea. What is here is how the
// rest of the world asks about it.

/// Kept for the mountains, which were once spaced by the river bands.
const RIVER_BAND_H: i32 = 60;

pub struct RiverHit;

/// A river does not run through a walled settlement: the course is bent
/// round them, and this catches what is left. Standing water is kept a
/// few cells further off, so no marsh pool sits in a gateway.
fn river_blocked(x: i32, y: i32, seed: u32, still: bool) -> bool {
    if in_village_zone(x, y) {
        return true;
    }
    let pad = if still { 5 } else { 2 };
    let mut out = [None; 9];
    let n = village_anchors_for(x, y, seed, &mut out);
    out[..n].iter().flatten().any(|v| {
        if v.kind == VillageKind::Floating {
            return false;
        }
        let (ex, ey) = village_extent(v.kind, v.hash);
        (x - v.ax).abs() <= ex + pad && (y - v.ay).abs() <= ey + pad
    })
}

/// The hydrography at a surface tile, with settlements cut out of it.
pub fn hydro_at(x: i32, y: i32, seed: u32) -> crate::hydro::HTile {
    let t = crate::hydro::tile(x, y, seed);
    if (t.water() || t.bridge != 0) && river_blocked(x, y, seed, !t.river() && t.bridge == 0) {
        return crate::hydro::HTile { marsh: t.marsh, ..Default::default() };
    }
    t
}

/// A bridge deck tile as movement sees it: where it sits on its span.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Deck {
    ew: bool,
    k: i32,
    hl: i32,
    /// The span's centre on lane 0: one key per bridge.
    key: (i32, i32),
}

impl Deck {
    /// Whether a step of (dx, dy) off this tile leaves through the end of
    /// the span rather than over a rail.
    fn exits(&self, dx: i32, dy: i32) -> bool {
        let (along, across) = if self.ew { (dx, dy) } else { (dy, dx) };
        across == 0 && along != 0 && self.k.abs() == self.hl && (self.hl == 0 || along == self.k.signum())
    }
}

/// The deck under (x, y), if the player would stand on one there.
pub fn deck_at(w: &World, x: i32, y: i32) -> Option<Deck> {
    if w.dim != Dimension::Surface || w.get_cached(x, y) != Tile::Dock {
        return None;
    }
    let h = hydro_at(x, y, w.seed);
    if !h.deck() {
        return None;
    }
    let ew = h.bridge & crate::hydro::BRIDGE_EW != 0;
    let (k, j) = (h.bk as i32, h.bj as i32);
    let key = if ew { (x - k, y - j) } else { (x - j, y - k) };
    Some(Deck { ew, k, hl: h.bhl as i32, key })
}

/// Which bridge a deck tile belongs to: the span's centre on lane 0, one
/// name per bridge. `None` off a deck.
pub fn deck_key(w: &World, x: i32, y: i32) -> Option<(i32, i32)> {
    deck_at(w, x, y).map(|d| d.key)
}

/// One orthogonal step between two tiles, as far as bridges care: deck
/// to deck of the same span, or on and off through an end.
fn deck_edge_ok(a: Option<Deck>, b: Option<Deck>, dx: i32, dy: i32) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => a.key == b.key && a.ew == b.ew,
        (Some(a), None) => a.exits(dx, dy),
        (None, Some(b)) => b.exits(-dx, -dy),
    }
}

/// Whether a step of (dx, dy) from (x, y) keeps to a bridge's rails: a
/// deck is entered and left only at its ends, never over the side, and a
/// diagonal has to be both of its orthogonal halves either way round.
/// Walkability is the caller's; this only adds the rails.
pub fn bridge_step_ok(w: &World, x: i32, y: i32, dx: i32, dy: i32) -> bool {
    let (nx, ny) = (x + dx, y + dy);
    // Fast path: decks are rare, and every deck is a Dock tile.
    if w.dim != Dimension::Surface || (w.get_cached(x, y) != Tile::Dock && w.get_cached(nx, ny) != Tile::Dock) {
        return true;
    }
    let (a, b) = (deck_at(w, x, y), deck_at(w, nx, ny));
    if dx == 0 || dy == 0 {
        return deck_edge_ok(a, b, dx, dy);
    }
    if a.is_none() && b.is_none() {
        return true;
    }
    let (c1, c2) = (deck_at(w, nx, y), deck_at(w, x, ny));
    deck_edge_ok(a, c1, dx, 0) && deck_edge_ok(c1, b, 0, dy) && deck_edge_ok(a, c2, 0, dy) && deck_edge_ok(c2, b, dx, 0)
}

/// True when (x, y) is flowing river water.
pub fn river_at(x: i32, y: i32, seed: u32) -> Option<RiverHit> {
    hydro_at(x, y, seed).river().then_some(RiverHit)
}

/// What a river goes round that is there before any river is: the home
/// village and the mountains. The river skeleton reads only these.
pub(crate) fn fixed_obstacles(x0: i32, y0: i32, x1: i32, y1: i32, seed: u32) -> Vec<crate::hydro::Obstacle> {
    use crate::hydro::Obstacle;
    let mut out = Vec::new();
    // The home village.
    let home = Obstacle::round(0.0, (HOME_Y0 + HOME_Y1) as f32 * 0.5, 54.0);
    if (x0 as f32) < home.x + home.r * 3.0 && (x1 as f32) > home.x - home.r * 3.0 && (y1 as f32) > home.y - home.r * 3.0 {
        out.push(home);
    }
    for band in (y0 - 40).div_euclid(RIVER_BAND_H) - 1..=(y1 + 40).div_euclid(RIVER_BAND_H) + 1 {
        for spine in [true, false] {
            if let Some((ax, ay, _)) = mountain_anchor_for_band(band, 0, seed, spine) {
                if ax >= x0 - 60 && ax <= x1 + 60 {
                    out.push(Obstacle::round(ax as f32, (ay - MOUNTAIN_H / 2) as f32, 24.0));
                }
            }
        }
    }
    out
}

/// Everything a river course goes round: the fixed obstacles and every
/// walled settlement, as the box its walls stand in.
pub(crate) fn hydro_obstacles(x0: i32, y0: i32, x1: i32, y1: i32, seed: u32) -> Vec<crate::hydro::Obstacle> {
    let mut out = fixed_obstacles(x0, y0, x1, y1, seed);
    for ccy in (y0 - 60).div_euclid(PV_CELL)..=(y1 + 60).div_euclid(PV_CELL) {
        for ccx in (x0 - 60).div_euclid(PV_CELL)..=(x1 + 60).div_euclid(PV_CELL) {
            let Some(v) = village_in_cell(ccx, ccy, seed) else {
                continue;
            };
            if matches!(v.kind, VillageKind::Floating) {
                continue;
            }
            let (ex, ey) = village_extent(v.kind, v.hash);
            out.push(crate::hydro::Obstacle::settlement(v.ax as f32, v.ay as f32, (ex + 1) as f32, (ey + 1) as f32));
        }
    }
    out
}

/// One procedural lake, before anything has asked whether it is allowed.
#[derive(Clone, Copy)]
struct Lake {
    ax: i32,
    ay: i32,
    rx: i32,
    ry: i32,
    kind: LakeKind,
    h: u32,
}

fn lake_roll(ccx: i32, ccy: i32, seed: u32) -> Option<Lake> {
    let h = hash2(ccx, ccy, seed.wrapping_add(0xF00D_BEEF));
    if h % 14 != 0 {
        return None;
    }
    let ox = ((h >> 4) as i32).rem_euclid(WATER_CELL_W);
    let oy = ((h >> 12) as i32).rem_euclid(WATER_CELL_H);
    let (ax, ay) = (ccx * WATER_CELL_W + ox, ccy * WATER_CELL_H + oy);
    // Six size classes, all near round except the one that is long on
    // purpose. Nothing may reach past the three-cell sweep that finds
    // it, shore noise included.
    let class = (h >> 20) % 24;
    let (rx, ry, kind): (i32, i32, LakeKind) = match class {
        0..=5 => (4, 3, LakeKind::Puddle),
        6..=14 => (10, 8, LakeKind::Pond),
        15..=19 => (22, 18, LakeKind::Lake),
        20..=21 => (44, 22, LakeKind::LongLake),
        22 => (54, 42, LakeKind::HugeLake),
        _ => (76, 60, LakeKind::Sea),
    };
    if ay + ry >= 5 {
        return None;
    }
    Some(Lake { ax, ay, rx, ry, kind, h })
}

/// The biggest real lake anchored in a rectangle: its anchor, radii and
/// how much it adds to a river's basin.
pub(crate) fn lake_in_rect(x0: i32, y0: i32, x1: i32, y1: i32, seed: u32) -> Option<(i32, i32, i32, i32, u32)> {
    let mut best: Option<(i32, i32, i32, i32, u32)> = None;
    for ccy in y0.div_euclid(WATER_CELL_H)..=(y1 - 1).div_euclid(WATER_CELL_H) {
        for ccx in x0.div_euclid(WATER_CELL_W)..=(x1 - 1).div_euclid(WATER_CELL_W) {
            let Some(l) = lake_roll(ccx, ccy, seed) else {
                continue;
            };
            let rank = match l.kind {
                LakeKind::Puddle => continue,
                LakeKind::Pond => 1,
                // Enough on its own to start a channel: a lake has an
                // outflow.
                LakeKind::Lake | LakeKind::LongLake => 5,
                LakeKind::HugeLake => 6,
                LakeKind::Sea => 8,
            };
            if !(x0..x1).contains(&l.ax) || !(y0..y1).contains(&l.ay) {
                continue;
            }
            if best.is_some_and(|b| b.2 >= l.rx) || lake_hits_home(l.ax, l.ay, l.rx, l.ry) {
                continue;
            }
            best = Some((l.ax, l.ay, l.rx, l.ry, rank));
        }
    }
    best
}

/// What water stands at a tile, for the road audits: 0 none, 1 river,
/// 2 lake, 3 small (a puddle, a pond, a marsh pool or an oxbow), 4 a
/// lake village's own water, 5 the sea.
#[cfg(test)]
pub(crate) fn water_kind_at(x: i32, y: i32, seed: u32) -> u8 {
    if y >= 6 {
        return 5;
    }
    let ht = hydro_at(x, y, seed);
    if ht.river() {
        return 1;
    }
    if ht.still() {
        return 3;
    }
    let (mut all, mut big) = (CellWaterInfo::default(), CellWaterInfo::default());
    natural_lake_info(x, y, seed, 0, &mut all);
    natural_lake_info(x, y, seed, 11, &mut big);
    match (big.in_water, all.in_water, compute_lake_info(x, y, seed).in_water) {
        (true, _, _) => 2,
        (false, true, _) => 3,
        (false, false, true) => 4,
        _ => 0,
    }
}

/// Standing water of a lake, a pond or a settlement's own, rivers aside.
pub(crate) fn lake_at(x: i32, y: i32, seed: u32) -> bool {
    compute_lake_info(x, y, seed).in_water
}

/// Climate temperature noise, -1..1: the `temp` term of `biome_at_noise`.
/// Under -0.55 is tundra.
pub fn climate_temp(x: i32, y: i32, seed: u32) -> f32 {
    let fx = x as f32 * BIOME_FREQ;
    let fy = y as f32 * BIOME_FREQ;
    let s = (seed as f32) * 0.00007;
    let wx = fx + (fx * 0.42 + fy * 0.31 + s).sin() * 3.5;
    let wy = fy + (fx * 0.33 - fy * 0.47 + s * 1.3).sin() * 3.5;
    (wx * 0.18 + wy * 0.07 + s).sin()
}

/// Cold margin round the tundra whose still water freezes in winter.
const WINTER_ICE_TEMP: f32 = -0.30;

/// Whether still water at (x, y) is frozen over: lakes, ponds and marsh
/// pools in the tundra all year, and in the cold margin in winter. Rivers
/// (unless carried through a lake) and the sea stay open. Does not check
/// the tile: see `World::ice_at`.
pub fn ice_water_at(x: i32, y: i32, seed: u32, season: crate::gametime::Season) -> bool {
    if y >= 5 {
        return false;
    }
    let cold = match cached_biome_at(x, y, seed) {
        Biome::Tundra => true,
        Biome::Desert => false,
        _ => season == crate::gametime::Season::Winter && climate_temp(x, y, seed) < WINTER_ICE_TEMP,
    };
    if !cold {
        return false;
    }
    let h = hydro_at(x, y, seed);
    if h.river() {
        return lake_at(x, y, seed);
    }
    h.still() || lake_at(x, y, seed)
}

/// A lake tile on the bank, `(water, land beside it)`, in `want` climate:
/// tundra, the cold margin, or temperate (neither). For tests.
#[cfg(test)]
pub(crate) fn find_bank_lake(w: &World, want: Biome, margin: bool) -> Option<((i32, i32), (i32, i32))> {
    let seed = w.seed;
    for r in (8i32..1600).step_by(6) {
        for i in (-r..=r).step_by(3) {
            for (x, y) in [(i, -r), (-r, -i.abs()), (r, -i.abs())] {
                if cached_biome_at(x, y, seed) != want
                    || (climate_temp(x, y, seed) < WINTER_ICE_TEMP) != margin
                    || w.get(x, y) != Tile::Water
                    || !lake_at(x, y, seed)
                    || hydro_at(x, y, seed).river()
                {
                    continue;
                }
                for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                    let l = (x + dx, y + dy);
                    if w.get(l.0, l.1).walkable() && crate::npc::npc_at_dim(l.0, l.1, w.dim, seed).is_none() {
                        return Some(((x, y), l));
                    }
                }
            }
        }
    }
    None
}

fn compute_water_info(x: i32, y: i32, seed: u32) -> CellWaterInfo {
    let mut info = compute_lake_info(x, y, seed);
    // A river runs through a lake as water, and leaves its islands be.
    if !info.in_water && hydro_at(x, y, seed).water() {
        info.in_water = true;
        info.in_ring = false;
    }
    info
}

fn compute_lake_info(x: i32, y: i32, seed: u32) -> CellWaterInfo {
    let mut info = CellWaterInfo::default();
    if in_village_zone(x, y) {
        return info;
    }
    if y >= 5 {
        return info;
    }
    // Floating towns sit in a big disc of water they force round
    // themselves. Towns used to force a pond inside their walls, with
    // stilt huts on it; a lake inside a land village read as a mistake.
    if let Some(v) = village_anchor_for(x, y, seed) {
        match v.kind {
            VillageKind::Floating => {
                // Lake villages sit on a Sea-sized body of water with a
                // perlin-warped shoreline. The forced footprint is much
                // larger than the old 24x18 disk so the village reads as
                // perched on open water with proper bays around it. Round
                // now; it was 80 by 32 for a glyph twice as tall as wide.
                let dxf = (x - v.ax) as f32 / FLOATING_R as f32;
                let dyf = (y - v.ay) as f32 / FLOATING_R as f32;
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
    natural_lake_info(x, y, seed, 0, &mut info);
    info
}

/// Radius of the lake village's forced water.
const FLOATING_R: i32 = 54;

/// A lake's two satellite ellipses: their offsets from the anchor and
/// their radii. Offsets go with the size of the body, so a pond and a
/// sea are lobed alike.
#[allow(clippy::type_complexity)]
fn lake_lobes(rx: i32, ry: i32, h: u32) -> ((i32, i32), (i32, i32), (i32, i32)) {
    let lobe = |sh: u32, r: i32| ((((h >> sh) & 0xF) as i32) - 8) * r / 16;
    (
        (lobe(24, rx), lobe(4, ry)),
        (lobe(16, rx), lobe(8, ry)),
        ((rx * 3 / 5).max(2), (ry * 3 / 5).max(2)),
    )
}

/// Whether `(x, y)` lies inside a land settlement, or within `pad` tiles
/// of its walls. Wild structures (mine heads, portals, wells) check it
/// so that none of them turns up in somebody's street.
pub(crate) fn in_settlement(x: i32, y: i32, pad: i32, seed: u32) -> bool {
    let (cx, cy) = (x.div_euclid(PV_CELL), y.div_euclid(PV_CELL));
    for dcy in -1..=1 {
        for dcx in -1..=1 {
            let Some(v) = village_in_cell(cx + dcx, cy + dcy, seed) else {
                continue;
            };
            if v.kind == VillageKind::Floating {
                continue;
            }
            let (rx, ry) = village_extent(v.kind, v.hash);
            if (x - v.ax).abs() <= rx + 1 + pad && (y - v.ay).abs() <= ry + 1 + pad {
                return true;
            }
        }
    }
    false
}

/// Whether a puddle reaches a walled settlement's footprint, the clear
/// ground in front of its walls included. Settlements are sited by
/// `lake_bounds` and stand back from anything bigger, but a puddle is
/// let in, and a puddle inside the walls is a lake in the village.
fn puddle_settled(l: &Lake, seed: u32) -> bool {
    let (x0, y0, x1, y1) = lake_bounds(l);
    let (cx, cy) = (l.ax.div_euclid(PV_CELL), l.ay.div_euclid(PV_CELL));
    for dcy in -1..=1 {
        for dcx in -1..=1 {
            let Some(v) = village_in_cell(cx + dcx, cy + dcy, seed) else {
                continue;
            };
            if v.kind == VillageKind::Floating {
                continue;
            }
            let (rx, ry) = village_extent(v.kind, v.hash);
            let (bx, by) = (rx + 1 + LAKE_GAP, ry + 1 + LAKE_GAP);
            if x0 <= v.ax + bx && x1 >= v.ax - bx && y0 <= v.ay + by && y1 >= v.ay - by {
                return true;
            }
        }
    }
    false
}

/// The lakes alone, without the water a settlement forces round itself.
/// Asks about settlements only to drop a puddle inside one's walls:
/// they choose their ground by `lake_roll`, so it cannot loop.
/// Bodies narrower than `min_r` are left out.
fn natural_lake_info(x: i32, y: i32, seed: u32, min_r: i32, info: &mut CellWaterInfo) {
    let cx = x.div_euclid(WATER_CELL_W);
    let cy = y.div_euclid(WATER_CELL_H);
    // Seas are big enough to span ~5 cells; widen the candidate sweep so
    // a sea anchored on the far side of a grid block still gets noticed.
    for dcy in -3..=3 {
        for dcx in -3..=3 {
            let ccx = cx + dcx;
            let ccy = cy + dcy;
            let Some(l) = lake_roll(ccx, ccy, seed) else {
                continue;
            };
            if l.rx < min_r {
                continue;
            }
            // Far cells can't reach this candidate · skip the heavy math.
            // Doubling the radius gives a safe bound that still rules out
            // most non-overlapping candidates.
            if (x - l.ax).abs() > l.rx * 2 || (y - l.ay).abs() > l.ry * 2 {
                continue;
            }
            if !lake_stands(&l, seed) {
                continue;
            }
            lake_tile(&l, x, y, info);
        }
    }
}

/// Whether a rolled lake is let stand: not on the home village, and no
/// puddle inside a settlement.
fn lake_stands(l: &Lake, seed: u32) -> bool {
    !lake_hits_home(l.ax, l.ay, l.rx, l.ry) && !(l.kind == LakeKind::Puddle && puddle_settled(l, seed))
}

/// What one lake makes of a tile, for `natural_lake_info`.
fn lake_tile(l: &Lake, x: i32, y: i32, info: &mut CellWaterInfo) {
    let Lake { ax, ay, rx, ry, kind, h } = *l;
    {
        {
            // Lobed shape: main ellipse plus two satellite ellipses at
            // small offsets so shorelines bulge and indent instead of
            // tracing a clean oval. The Sea variant adds a value-noise
            // warp on top so the shoreline winds rather than orbits.
            // Offsets go with the size of the body, so a pond and a sea
            // are lobed alike.
            let ((lobe1_dx, lobe1_dy), (lobe2_dx, lobe2_dy), (lobe_rx, lobe_ry)) = lake_lobes(rx, ry, h);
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
                    let ioy = ((h >> 8) as i32 % 10) - 5;
                    let i_ax = ax + iox;
                    let i_ay = ay + ioy;
                    let i_rx = 6;
                    let i_ry = 5;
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
                        let i_rx = 5 + ((ih >> 12) as i32 % 6);
                        let i_ry = 4 + ((ih >> 16) as i32 % 5);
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
}

/// `cached_water_body_at` over a box, for the road router: the lakes
/// that can reach the box are rolled once rather than for every tile.
/// Answers exactly as `cached_water_body_at` does.
pub(crate) struct WaterProbe {
    seed: u32,
    /// The lakes `natural_lake_info` would weigh anywhere in the box, with
    /// their cells, in its own order.
    lakes: Vec<(i32, i32, Lake)>,
    /// Lake villages near: round them the forced water is asked tile by
    /// tile.
    floats: Vec<(i32, i32)>,
}

impl WaterProbe {
    #[cfg(test)]
    pub(crate) fn new(x0: i32, y0: i32, x1: i32, y1: i32, seed: u32) -> WaterProbe {
        Self::with_floats(x0, y0, x1, y1, seed, None)
    }

    /// `floats`, when the caller already has them, is every lake village
    /// anchored within `2 * FLOATING_R` of the box (more do no harm).
    pub(crate) fn with_floats(x0: i32, y0: i32, x1: i32, y1: i32, seed: u32, floats: Option<Vec<(i32, i32)>>) -> WaterProbe {
        let mut lakes = Vec::new();
        for ccy in y0.div_euclid(WATER_CELL_H) - 3..=y1.div_euclid(WATER_CELL_H) + 3 {
            for ccx in x0.div_euclid(WATER_CELL_W) - 3..=x1.div_euclid(WATER_CELL_W) + 3 {
                if let Some(l) = lake_roll(ccx, ccy, seed) {
                    if lake_stands(&l, seed) {
                        lakes.push((ccx, ccy, l));
                    }
                }
            }
        }
        // The forced water reaches FLOATING_R and a little noise past it.
        let r = FLOATING_R * 2;
        if let Some(floats) = floats {
            return WaterProbe { seed, lakes, floats };
        }
        let mut floats = Vec::new();
        for ccy in (y0 - r).div_euclid(PV_CELL)..=(y1 + r).div_euclid(PV_CELL) {
            for ccx in (x0 - r).div_euclid(PV_CELL)..=(x1 + r).div_euclid(PV_CELL) {
                if let Some(v) = village_in_cell(ccx, ccy, seed) {
                    if v.kind == VillageKind::Floating && v.ax >= x0 - r && v.ax <= x1 + r && v.ay >= y0 - r && v.ay <= y1 + r {
                        floats.push((v.ax, v.ay));
                    }
                }
            }
        }
        WaterProbe { seed, lakes, floats }
    }

    pub(crate) fn wet(&self, x: i32, y: i32) -> bool {
        let r = FLOATING_R * 2;
        if self.floats.iter().any(|&(ax, ay)| (x - ax).abs() <= r && (y - ay).abs() <= r) {
            return cached_water_body_at(x, y, self.seed);
        }
        let mut info = CellWaterInfo::default();
        if !in_village_zone(x, y) && y < 5 {
            let (cx, cy) = (x.div_euclid(WATER_CELL_W), y.div_euclid(WATER_CELL_H));
            for (ccx, ccy, l) in &self.lakes {
                if (ccx - cx).abs() > 3 || (ccy - cy).abs() > 3 {
                    continue;
                }
                if (x - l.ax).abs() > l.rx * 2 || (y - l.ay).abs() > l.ry * 2 {
                    continue;
                }
                lake_tile(l, x, y, &mut info);
            }
        }
        info.in_water || hydro_at(x, y, self.seed).water()
    }

    /// Whether a probe for this box falls back on asking tile by tile.
    #[cfg(test)]
    pub(crate) fn is_slow(&self) -> bool {
        !self.floats.is_empty()
    }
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
            let local_density = tree_density(ax, ay, seed);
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
            let local_density = tree_density(ax, ay, seed);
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
            let density = tree_density(ax, ay, seed);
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
            let density = tree_density(ax, ay, seed);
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

/// One settlement roll per cell of this square grid. It was 160 by 80
/// when a glyph was twice as tall as it was wide; the ground is square
/// now. Wider than any settlement's gate, and wider than two lake
/// villages side by side, so the neighbouring cells are all a sweep
/// ever has to look at.
pub(crate) const PV_CELL: i32 = 120;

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
    let cx_min = x0.div_euclid(PV_CELL) - 1;
    let cx_max = x1.div_euclid(PV_CELL) + 1;
    let cy_min = y0.div_euclid(PV_CELL) - 1;
    let cy_max = y1.div_euclid(PV_CELL) + 1;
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

// The surface has no curios: its finds are `discoveries`, which do not
// block and which the old surface curios were folded into.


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
        Dimension::Surface => &[],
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

/// Settlements whose ground comes within `reach` of `(x, y)`, for the
/// villagers: a name every caller agrees on (the anchor; the origin for
/// the home village) and the box their buildings and streets fill.
pub fn settlements_near(x: i32, y: i32, reach: i32, seed: u32) -> Vec<((i32, i32), (i32, i32, i32, i32))> {
    let near = |b: (i32, i32, i32, i32)| x >= b.0 - reach && x <= b.2 + reach && y >= b.1 - reach && y <= b.3 + reach;
    let mut out = Vec::new();
    // The quay and the fishers on it are the home village's too.
    let home = (-HOME_HALF_W, HOME_Y0, HOME_HALF_W, 13);
    if near(home) {
        out.push(((0, 0), home));
    }
    let (cx, cy) = (x.div_euclid(PV_CELL), y.div_euclid(PV_CELL));
    let r = reach / PV_CELL + 1;
    for dcy in -r..=r {
        for dcx in -r..=r {
            let Some(v) = village_in_cell(cx + dcx, cy + dcy, seed) else { continue };
            let (ex, ey) = village_extent(v.kind, v.hash);
            let b = (v.ax - ex - 2, v.ay - ey - 2, v.ax + ex + 2, v.ay + ey + 2);
            if near(b) {
                out.push(((v.ax, v.ay), b));
            }
        }
    }
    out
}

/// Half-extents of the ground a settlement actually occupies, as
/// opposed to the gate its tile query answers inside. Used to decide
/// whether two of them are standing in each other.
pub(crate) fn village_extent(kind: VillageKind, h: u32) -> (i32, i32) {
    match kind {
        VillageKind::Hamlet => (HAMLET_RING, HAMLET_RING),
        VillageKind::Town => town_half_extents(h),
        // The lake village's forced water, shore warp included; the
        // piers stay well inside it.
        VillageKind::Floating => (FLOATING_R + 2, FLOATING_R + 2),
    }
}

/// Clear ground a walled settlement keeps between its wall and a lake.
const LAKE_GAP: i32 = 3;

/// Bounding box of a lake's water, lobes and shore warp included.
fn lake_bounds(l: &Lake) -> (i32, i32, i32, i32) {
    let ((l1x, l1y), (l2x, l2y), (lrx, lry)) = lake_lobes(l.rx, l.ry, l.h);
    let x0 = (-l.rx).min(l1x - lrx).min(l2x - lrx);
    let x1 = l.rx.max(l1x + lrx).max(l2x + lrx);
    let y0 = (-l.ry).min(l1y - lry).min(l2y - lry);
    let y1 = l.ry.max(l1y + lry).max(l2y + lry);
    // A sea's shore is warped by up to 0.3 of the normalised distance,
    // which reaches sqrt(1.3) of the radius.
    let k = if l.kind == LakeKind::Sea { 1.15 } else { 1.0 };
    let f = |v: i32| (v as f32 * k).round() as i32;
    (l.ax + f(x0) - 1, l.ay + f(y0) - 1, l.ax + f(x1) + 1, l.ay + f(y1) + 1)
}

/// Everything a settlement roll reads to choose its ground: the steps
/// above it in the order set out at `village_roll`, and nothing below.
struct Ground {
    /// Bounds of every lake that could reach the cell, and whether the
    /// body is big enough to be called a waterside.
    lakes: Vec<((i32, i32, i32, i32), bool)>,
    valleys: Vec<std::rc::Rc<crate::hydro::ValleyLine>>,
    mountains: Vec<(i32, i32, i32, i32)>,
}

impl Ground {
    fn survey(x0: i32, y0: i32, x1: i32, y1: i32, seed: u32) -> Ground {
        let mut lakes = Vec::new();
        // The largest body reaches 90 cells from its anchor.
        for ccy in (y0 - 100).div_euclid(WATER_CELL_H)..=(y1 + 100).div_euclid(WATER_CELL_H) {
            for ccx in (x0 - 100).div_euclid(WATER_CELL_W)..=(x1 + 100).div_euclid(WATER_CELL_W) {
                let Some(l) = lake_roll(ccx, ccy, seed) else {
                    continue;
                };
                if lake_hits_home(l.ax, l.ay, l.rx, l.ry) {
                    continue;
                }
                let b = lake_bounds(&l);
                if b.2 < x0 || b.0 > x1 || b.3 < y0 || b.1 > y1 {
                    continue;
                }
                lakes.push((b, l.kind != LakeKind::Puddle));
            }
        }
        let valleys = crate::hydro::valleys_near(x0, y0, x1, y1, seed);
        let mut mountains = Vec::new();
        for band in y0.div_euclid(RIVER_BAND_H) - 1..=y1.div_euclid(RIVER_BAND_H) + 1 {
            for spine in [true, false] {
                if let Some((ax, ay, _)) = mountain_anchor_for_band(band, 0, seed, spine) {
                    mountains.push((ax - MOUNTAIN_HALF_W - 4, ay - MOUNTAIN_H, ax + MOUNTAIN_HALF_W + 4, ay + 1));
                }
            }
        }
        Ground { lakes, valleys, mountains }
    }

    /// Can a settlement whose walls reach `(bx, by)` either side of
    /// `(ax, ay)` stand there?
    fn fits(&self, ax: i32, ay: i32, bx: i32, by: i32) -> bool {
        let hits = |b: (i32, i32, i32, i32), pad: i32| {
            ax - bx - pad <= b.2 && ax + bx + pad >= b.0 && ay - by - pad <= b.3 && ay + by + pad >= b.1
        };
        // Lakes stay where they are; a settlement stands back from any
        // big enough to drown a quarter of it. A puddle inside the
        // walls is the layout's business, and it copes.
        if self.lakes.iter().any(|&(b, big)| big && hits(b, LAKE_GAP)) {
            return false;
        }
        if self.mountains.iter().any(|&b| hits(b, 3)) {
            return false;
        }
        let (fx, fy, fbx, fby) = (ax as f32, ay as f32, bx as f32, by as f32);
        self.valleys.iter().all(|l| {
            l.pts.iter().all(|&(px, py, env)| {
                let dx = ((px - fx).abs() - fbx).max(0.0);
                let dy = ((py - fy).abs() - fby).max(0.0);
                let d = (dx * dx + dy * dy).sqrt();
                // Never astride a valley line: the course bends round
                // the walls, it does not wrap them.
                if d < 1.0 {
                    return false;
                }
                // Near its nodes a reach is not yet bent round anything
                // (its envelope is what scales the bend), so keep well
                // clear of where it meanders freely.
                env >= 0.95 || d >= crate::hydro::BANK + l.hw + 2.0 + 12.0 * env
            })
        })
    }
}

/// The settlement rolled for anchor cell `(ccx, ccy)`, before any
/// neighbour has a say.
///
/// Settlements stand beside water, the way real ones do: a roll looks
/// for a river bank, a lake shore or the coast inside its cell before it
/// settles for open country, and one in eight is an inland place on
/// purpose. So settlements read the water, while lakes and rivers also
/// make way for settlements, and the two must not chase each other. The
/// order, upstream first; each step reads only the steps above it, so
/// an answer never depends on which tile was asked about first:
///
/// 1. the coast, the home village and the mountains;
/// 2. lakes (`lake_roll`), which step aside for the home village only;
/// 3. the river skeleton (`hydro::valleys_near`): nodes, basins and the
///    valley line between nodes, before any course is meandered or bent;
/// 4. settlements: this roll, then `village_in_cell` between neighbours;
/// 5. river courses, oxbows and bridges, which bend round step 4 and put
///    a crossing by a riverside settlement;
/// 6. the tile queries: `hydro_at` and `compute_lake_info`.
fn village_roll(ccx: i32, ccy: i32, seed: u32) -> Option<PVillage> {
    let key = pack_xy(ccx, ccy);
    let idx = cache_index(key) & (VCELL_CACHE_SIZE - 1);
    if let Some(v) = VROLL_CACHE.with(|c| {
        let c = c.borrow();
        (c[idx].key == key && c[idx].seed == seed).then_some(c[idx].v)
    }) {
        return v;
    }
    let v = village_roll_uncached(ccx, ccy, seed);
    VROLL_CACHE.with(|c| c.borrow_mut()[idx] = VCellSlot { key, seed, v });
    v
}

fn village_roll_uncached(ccx: i32, ccy: i32, seed: u32) -> Option<PVillage> {
    let h = hash2(ccx, ccy, seed.wrapping_add(0xC17F_C17F));
    if h % 3 != 0 {
        return None;
    }
    let (x0, y0) = (ccx * PV_CELL, ccy * PV_CELL);
    if y0 > -8 {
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
    // The home village counts as a town for spacing.
    let clear = SETTLE_GAP[(rank_of(kind, h) as usize).max(HOME_RANK)];
    let (rx, ry) = village_extent(kind, h);
    let clear_of_home = |ax: i32, ay: i32| {
        !(ax.abs() <= HOME_HALF_W + rx + clear && ay - ry <= HOME_Y1 + clear && ay + ry >= HOME_Y0 - clear)
    };
    // Anchors stay in their own cell, or the neighbour sweeps would
    // miss them.
    let in_cell = |ax: i32, ay: i32| (x0..x0 + PV_CELL).contains(&ax) && (y0..y0 + PV_CELL).contains(&ay);
    let make = |ax: i32, ay: i32| PVillage { ax, ay, kind, hash: h };
    let (ox, oy) = (((h >> 4) as i32).rem_euclid(PV_CELL), ((h >> 12) as i32).rem_euclid(PV_CELL));
    if kind == VillageKind::Floating {
        // Makes its own water and stands on it.
        let (ax, ay) = (x0 + ox, y0 + oy);
        return (ay <= -8 && clear_of_home(ax, ay)).then(|| make(ax, ay));
    }
    // Walls and towers.
    let (bx, by) = (rx + 1, ry + 1);
    let ground = Ground::survey(x0 - 90, y0 - 90, x0 + PV_CELL + 90, y0 + PV_CELL + 90, seed);
    // On dry land: the south wall well short of the beach, and the
    // anchor north of the row the merchant lookups skip.
    let ok = |ax: i32, ay: i32| {
        in_cell(ax, ay) && ay <= -8 && ay + by <= 1 && clear_of_home(ax, ay) && ground.fits(ax, ay, bx, by)
    };
    let jit = |salt: u32, span: i32| (hash2(ccx, ccy, h ^ salt) % (2 * span.max(0) as u32 + 1)) as i32 - span.max(0);

    if hash2(ccx, ccy, seed ^ 0x1A7D_0001) % 8 != 0 {
        let mut sites: Vec<(u32, i32, i32)> = Vec::new();
        let mut push = |ax: i32, ay: i32| {
            if in_cell(ax, ay) {
                sites.push((hash2(ax, ay, h ^ 0x51E5_0001), ax, ay));
            }
        };
        // A river bank: the walls a bank's width and the channel's own
        // off the valley line, either side, which is where the course
        // ends up once it is bent round them.
        for l in &ground.valleys {
            let (nx, ny) = (-l.ey, l.ex);
            let off = bx as f32 * nx.abs() + by as f32 * ny.abs() + crate::hydro::BANK + l.hw + 1.0;
            for &(px, py, env) in l.pts.iter().step_by(3) {
                if env < 0.95 {
                    continue;
                }
                for s in [-1.0f32, 1.0] {
                    push((px + nx * s * off).round() as i32, (py + ny * s * off).round() as i32);
                }
            }
        }
        // A lake shore, on each of its four sides.
        for (k, &((lx0, ly0, lx1, ly1), big)) in ground.lakes.iter().enumerate() {
            if !big {
                continue;
            }
            let (cx, cy) = ((lx0 + lx1) / 2, (ly0 + ly1) / 2);
            let k = k as u32;
            let sy = jit(0x1A4E_0001 ^ k, ((ly1 - ly0) / 4).min(by / 2));
            let sx = jit(0x1A4E_0002 ^ k, ((lx1 - lx0) / 4).min(bx / 2));
            push(lx1 + LAKE_GAP + bx + 1, cy + sy);
            push(lx0 - LAKE_GAP - bx - 1, cy + sy);
            push(cx + sx, ly1 + LAKE_GAP + by + 1);
            push(cx + sx, ly0 - LAKE_GAP - by - 1);
        }
        // The coast: the south wall a few rows above the beach.
        let ay = 1 - by;
        for k in 0..5 {
            push(x0 + k * PV_CELL / 5 + (hash2(k, ccx, h ^ 0xC0A5_7001) % (PV_CELL as u32 / 5)) as i32, ay);
        }
        sites.sort_unstable();
        if let Some(&(_, ax, ay)) = sites.iter().find(|&&(_, ax, ay)| ok(ax, ay)) {
            return Some(make(ax, ay));
        }
    }
    // Open country, at the roll's own spot or a few others in the cell.
    for k in 0..16u32 {
        let (ax, ay) = if k == 0 {
            (x0 + ox, y0 + oy)
        } else {
            let g = hash2(ccx, ccy, h ^ 0x0F1E_1D00 ^ k);
            (x0 + (g % PV_CELL as u32) as i32, y0 + ((g >> 12) % PV_CELL as u32) as i32)
        };
        if ok(ax, ay) {
            return Some(make(ax, ay));
        }
    }
    None
}

/// Size rank of a settlement: hamlet 0, village 1 (palisade town or lake
/// village), town 2 (stone walls), city 3 (castle).
pub(crate) fn settlement_rank(v: &PVillage) -> u8 {
    rank_of(v.kind, v.hash)
}

fn rank_of(kind: VillageKind, h: u32) -> u8 {
    match kind {
        VillageKind::Hamlet => 0,
        VillageKind::Floating => 1,
        VillageKind::Town => match town_wall_tier(h) {
            WallTier::Palisade => 1,
            WallTier::Stone => 2,
            WallTier::Castle => 3,
        },
    }
}

/// Open ground a settlement of each rank keeps between its walls and
/// any other settlement's, wall to wall. A pair keeps the larger of the
/// two. Under `PV_CELL` less the widest pair of extents, so the two-cell
/// sweep in `village_in_cell` sees every rival.
const SETTLE_GAP: [i32; 4] = [36, 48, 64, 84];
const HOME_RANK: usize = 2;

/// Who keeps the ground when two settlements are too close: the larger,
/// then the larger raw hash. A total order on raw rolls, so both sides
/// agree and nothing recurses.
pub(crate) fn settlement_key(v: &PVillage) -> (u8, u32, i32, i32) {
    (settlement_rank(v), v.hash, v.ax, v.ay)
}

/// Whether two settlements stand closer than either's `SETTLE_GAP`:
/// Euclidean distance between their wall boxes.
fn too_close(a: &PVillage, b: &PVillage) -> bool {
    let (ax, ay) = village_extent(a.kind, a.hash);
    let (bx, by) = village_extent(b.kind, b.hash);
    let gx = ((a.ax - b.ax).abs() - ax - bx).max(0) as i64;
    let gy = ((a.ay - b.ay).abs() - ay - by).max(0) as i64;
    let g = SETTLE_GAP[settlement_rank(a).max(settlement_rank(b)) as usize] as i64;
    gx * gx + gy * gy < g * g
}

/// The settlement in anchor cell `(ccx, ccy)`, with crowding resolved.
///
/// Anchors are placed anywhere inside a 120-cell square, so two in
/// neighbouring cells can end up a handful of tiles apart. When two
/// rolls stand closer than `too_close` allows, the one with the larger
/// `settlement_key` keeps its ground and the other is not built. The
/// comparison is on the raw rolls and never on the resolved answer, so
/// it cannot recurse and both sides agree; a roll that lost to a
/// bigger one still clears its own smaller neighbours.
pub(crate) fn village_in_cell(ccx: i32, ccy: i32, seed: u32) -> Option<PVillage> {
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
    let k = settlement_key(&v);
    for dcy in -2..=2 {
        for dcx in -2..=2 {
            if (dcx, dcy) == (0, 0) {
                continue;
            }
            let Some(o) = village_roll(ccx + dcx, ccy + dcy, seed) else {
                continue;
            };
            if settlement_key(&o) > k && too_close(&v, &o) {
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
    let cx = x.div_euclid(PV_CELL);
    let cy = y.div_euclid(PV_CELL);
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
            // Past the walls by the margin `river_blocked` keeps standing
            // water back by.
            hw.max(hh) + 6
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
    // 60-cell reach and a huge town 38 - and taking only the first match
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
pub(crate) fn town_half_extents(vhash: u32) -> (i32, i32) {
    // 5 size buckets · tuned so the largest comfortably hosts 15-20
    // procedural houses while staying inside the village radius gate.
    // Sized to the slot grid rather than to round numbers. A footprint
    // sits inside a 9x9 slot and needs a cell of doorstep in front of
    // it, so a town less than about sixteen by ten has rows and columns
    // of slots that nothing can stand in, and the smallest bucket used
    // to come out with one or two houses in it or none at all.
    //
    // Square, at the old areas. They were near twice as wide as tall
    // (44 by 23 at the top) so they would look square in glyphs twice
    // as tall as wide; on square ground that is a long thin town.
    // Each radius is the smallest that gives its bucket one more column
    // of usable 9x9 slots: 8, 15, 24, 35 and 48 slots.
    let r = match (vhash >> 18) % 5 {
        0 => 14, // small
        1 => 17,
        2 => 23, // medium
        3 => 26,
        _ => 33, // huge
    };
    (r, r)
}

/// House slot grid for procedural settlements. Slot dimensions chosen so
/// the largest footprint (7x7) fits with a one-cell gap on each side,
/// leaving room for paths. Square; it was 10x7 for 2:1 glyphs.
const HOUSE_SLOT_W: i32 = 9;
const HOUSE_SLOT_H: i32 = 9;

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
    // ---- farms (`farms`) ----
    /// Low thatched farm hut in the yard beside a settlement's fields.
    FarmHut,
    /// The settlement's open-fronted crop store, by its gate.
    CropStore,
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
            Cottage | LHouse | TwoStorey | DirtHut | Roman | Blacksmith | FishersHut | FarmHut | CropStore
        )
    }

    /// Candidate footprints, widest first, so a slot that is partly wet
    /// or partly clipped can shrink instead of standing empty.
    fn foots(self) -> &'static [(i32, i32)] {
        use BuildKind::*;
        match self {
            // Square or nearly, at about the old areas. They were all
            // wider than deep (8x5 at the top) for 2:1 glyphs. A long
            // store or a boat shed is long by design and stays so.
            Cottage => &[(7, 6), (6, 6), (6, 5), (5, 4), (4, 4)],
            LHouse => &[(7, 7), (7, 6), (6, 6)],
            TwoStorey => &[(5, 5), (5, 4), (4, 4), (4, 3)],
            DirtHut => &[(4, 4), (4, 3), (3, 3)],
            // The courtyard needs a clear column from the street
            // entrance to the house door plus room for the bath beside
            // it, which does not fit under seven cells of width.
            Roman => &[(7, 7), (7, 6)],
            Blacksmith => &[(5, 5), (5, 4)],
            FishersHut => &[(3, 3)],
            Church => &[(7, 7), (7, 6)],
            Prison => &[(6, 6), (5, 5)],
            Lighthouse => &[(3, 3)],
            Warehouse => &[(7, 5), (7, 4), (6, 4)],
            MarketHall => &[(7, 7), (7, 6)],
            Watchtower => &[(3, 3)],
            Mill => &[(4, 4), (3, 3)],
            Boathouse => &[(6, 4), (5, 3)],
            Tavern => &[(6, 6), (6, 5), (5, 5)],
            Shrine => &[(3, 3)],
            RodShop => &[(6, 6), (6, 5), (5, 5)],
            // The rod on the ridge is as long as the ridge, so the
            // school needs a roof worth standing one on.
            FishingSchool => &[(7, 7), (7, 6), (6, 6)],
            FarmHut => &[(5, 4)],
            CropStore => &[(5, 4), (4, 3)],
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
pub(crate) fn town_wall_tier(vhash: u32) -> WallTier {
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
            HAMLET_RING,
            HAMLET_RING,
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
            VillageKind::Hamlet => (HAMLET_RING, HAMLET_RING),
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
            VillageKind::Hamlet => (HAMLET_RING, HAMLET_RING, 1, false),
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

/// Hamlet palisade ring, square. It was 19 by 13 with three huts in a
/// row, laid out for glyphs twice as tall as wide. Clears every hut (the
/// furthest reaches x -13 and y -12) and sits inside the 22-cell gate.
pub(crate) const HAMLET_RING: i32 = 16;

/// Hut anchors for a hamlet. All five sit in a quadrant: a hut over
/// either axis would stand on the cross-path and the gate behind it
/// would be unreachable. One in each quarter, then a small fifth in the
/// north-east corner by the cross-path, east of the second: with square
/// footprints the second is too deep to leave room south of it.
const HAMLET_HUTS: &[(i32, i32)] = &[(-13, -12), (3, -12), (-13, 3), (3, 3), (11, -6)];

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

/// How many of a special one settlement may hold. A town has one
/// church, one mill, one prison; the working buildings may come in
/// pairs.
fn special_cap(kind: BuildKind) -> usize {
    use BuildKind::*;
    match kind {
        Tavern | Warehouse | Watchtower | Boathouse => 2,
        _ => 1,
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
    let _sp = crate::spike::scope("town plan", 2.0).what(|| format!("({ax}, {ay})"));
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
    // Which walls look out over water a short way beyond them: west,
    // east, north, south. No water is let inside the walls, so the
    // waterside trades take the slots along these instead.
    let shore = {
        // `k` runs along the wall, `d` out from it.
        let side = |at: &dyn Fn(i32, i32) -> (i32, i32), len: i32, wall: i32| {
            (-len..=len).step_by(2).any(|k| {
                (wall + 2..=wall + 12).step_by(2).any(|d| {
                    let (x, y) = at(k, d);
                    cached_water_body_at(ax + x, ay + y, seed)
                })
            })
        };
        [
            side(&|k, d| (-d, k), hh, hw),
            side(&|k, d| (d, k), hh, hw),
            side(&|k, d| (k, -d), hw, hh),
            side(&|k, d| (k, d), hw, hh),
        ]
    };
    let shore_slot = |sx: i32, sy: i32| {
        (shore[0] && sx == sx0) || (shore[1] && sx == sx1) || (shore[2] && sy == sy0) || (shore[3] && sy == sy1)
    };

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
            for x in (-in_hw..=in_hw - 4).step_by(2) {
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
            // One church to a town. A kind that has reached its cap
            // passes the slot to the next kind in the roll, and when
            // every kind is spent the slot is a house.
            let wet_slot = wet_near(wet, oy, ay) || shore_slot(ox / HOUSE_SLOT_W, oy / HOUSE_SLOT_H);
            let room = |kind: BuildKind| raised.iter().filter(|r| r.0.kind == kind).count() < special_cap(kind);
            (0..18u32)
                .map(|t| special_kind((sh2 >> 14).wrapping_add(t), wet_slot))
                .chain((0..18u32).map(|t| special_kind((sh2 >> 14).wrapping_add(t), false)))
                .find(|&kind| room(kind))
                .unwrap_or_else(|| regular_kind(sh2 >> 14))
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
            // One shrine to a hamlet.
            _ if raised.iter().any(|r| r.0.kind == BuildKind::Shrine) => BuildKind::Cottage,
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
            if hx + bw - 1 > HAMLET_RING - 2 || hy + bh - 1 > HAMLET_RING - 2 {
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
                HAMLET_RING,
                HAMLET_RING,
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
        (dx.abs() <= 1 && dy.abs() <= HAMLET_RING) || (dy.abs() <= 1 && dx.abs() <= HAMLET_RING)
    };
    let (paved, ok) = pave_walks(&raised, HAMLET_RING, HAMLET_RING, &cross, &block);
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

// Planned settlements, keyed on anchor and seed. A plan costs tens of
// milliseconds and every tile of the town reads it, so it is built once
// for the whole process: the render fans out over rayon, and a cache
// per thread had every worker plan the same town for itself, and plan
// it again whenever more towns were in view than it had slots.
//
// Each thread keeps the few it used last, so the hot path takes no lock.
// Behind that is one shared map of once-cells: the map lock is held only
// to find the cell, and a second thread wanting a plan that is being
// built waits for it instead of building its own.
const PLAN_CACHE: usize = 12;
type PlanKey = (i32, i32, u32);
type PlanCell = std::sync::Arc<std::sync::OnceLock<std::sync::Arc<TownPlan>>>;
thread_local! {
    static TOWN_PLANS: RefCell<Vec<(PlanKey, std::sync::Arc<TownPlan>)>> =
        const { RefCell::new(Vec::new()) };
}
static SHARED_PLANS: std::sync::Mutex<Option<std::collections::HashMap<PlanKey, PlanCell>>> =
    std::sync::Mutex::new(None);

/// The plan for the settlement anchored at `(ax, ay)`, built on first
/// use and then reused.
pub fn settlement_plan(v: &PVillage, seed: u32) -> std::sync::Arc<TownPlan> {
    let key = (v.ax, v.ay, seed);
    let near = TOWN_PLANS.with(|c| {
        let mut c = c.borrow_mut();
        let k = c.iter().position(|e| e.0 == key)?;
        // Most recently used to the front: a frame walks one town.
        if k != 0 {
            let e = c.remove(k);
            c.insert(0, e);
        }
        Some(c[0].1.clone())
    });
    if let Some(hit) = near {
        return hit;
    }
    let cell: PlanCell = {
        let mut map = SHARED_PLANS.lock().unwrap();
        let map = map.get_or_insert_with(Default::default);
        if map.len() > 256 {
            map.clear();
        }
        map.entry(key).or_default().clone()
    };
    let plan = cell
        .get_or_init(|| {
            std::sync::Arc::new(match v.kind {
                VillageKind::Hamlet => plan_hamlet(v.ax, v.ay, v.hash, seed),
                _ => plan_town(v.ax, v.ay, v.hash, seed),
            })
        })
        .clone();
    TOWN_PLANS.with(|c| {
        let mut c = c.borrow_mut();
        c.insert(0, (key, plan.clone()));
        c.truncate(PLAN_CACHE);
    });
    plan
}

/// How many buildings the settlement round a world cell has: what an
/// interior reads to tell a hamlet's chapel from a town's church. Zero
/// outside any settlement.
pub fn settlement_size_at(x: i32, y: i32, seed: u32) -> u32 {
    if in_village_zone(x, y) {
        return HOME_BUILDS.len() as u32;
    }
    let mut out = [None; 9];
    let n = village_anchors_for(x, y, seed, &mut out);
    for v in out[..n].iter().flatten() {
        if v.kind == VillageKind::Floating {
            continue;
        }
        let p = settlement_plan(v, seed);
        if p.at(x, y).is_some() {
            return p.n_total.max(p.builds().count() as u32);
        }
    }
    0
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
    crate::farms::build_at(x, y, seed)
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
        if (-2..=1).contains(&(dx - hx)) && (-2..=1).contains(&(dy - hy)) {
            let key = hash2(ax + hx, ay + hy, 0x8171_D005);
            return Some(Build {
                kind: BuildKind::FishersHut,
                x0: ax + hx - 2,
                y0: ay + hy - 2,
                x1: ax + hx + 1,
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
    if ring_wall_part(dx, dy, HAMLET_RING, HAMLET_RING, WallTier::Palisade, 1, false).is_some()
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
    if dx.abs() <= 1 && (-HAMLET_RING..=HAMLET_RING).contains(&dy) {
        return Some(Tile::Path);
    }
    if dy.abs() <= 1 && (-HAMLET_RING..=HAMLET_RING).contains(&dx) {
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
    // hut walls · 4x4, door on the front row at w / 2 like any building.
    // They were 5 wide by 3 deep for 2:1 glyphs.
    for &(hx, hy, door) in FLOATING_HUTS {
        let lx = dx - hx;
        let ly = dy - hy;
        if (-2..=1).contains(&lx) && (-2..=1).contains(&ly) {
            if (lx, ly) == (0, 1) {
                return Some(door);
            }
            if ly == -2 {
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

/// True if (dx, dy) is on the boardwalk from the plaza to a hut: a
/// two-wide trunk straight along the plaza's axis, then a run along the
/// row in front of the hut's door. Right angles only; nobody builds a
/// diagonal pier on posts. The hash is kept in the signature for the
/// callers but the layout no longer wanders.
fn on_winding_pier(dx: i32, dy: i32, hx: i32, hy: i32, _vhash: u32) -> bool {
    let row = hy + 2;
    let (y0, y1) = (0.min(row), 0.max(row));
    let (x0, x1) = (0.min(hx), 0.max(hx));
    // Trunk down the plaza's centre line, two planks wide.
    let trunk = (-1..=0).contains(&dx) && (y0..=y1).contains(&dy);
    // Run to the hut along the row in front of its door.
    let run = (row - 1..=row).contains(&dy) && (x0..=x1).contains(&dx);
    // Stub up to the door, which sits on `hy + 1`.
    let stub = dx == hx && dy == hy + 1;
    trunk || run || stub
}

// ---- lake village causeways ----------------------------------------------
//
// A lake village stands in water it forces round itself, so without a
// way across it can only be reached by boat. Each one gets a boardwalk
// two planks wide, straight out from the edge of its own decking to the
// nearest shore with walkable ground behind it, and a road off the end
// of it (`roads::causeway_road`). Planned once per village and kept,
// like a town plan; the tile query only looks the answer up.

/// Most open water a causeway will cross.
const CAUSEWAY_MAX: i32 = 64;
/// Farthest a causeway tile stands from its village's anchor: the
/// outermost decking, then the crossing. Inside a `PV_CELL`, so the
/// neighbouring cells are all a sweep has to look at.
const CAUSEWAY_REACH: i32 = 52 + CAUSEWAY_MAX;
/// Lanes either side of the anchor a causeway may leave along.
const CAUSEWAY_LANES: i32 = 50;

/// A lake village's boardwalk to the shore.
pub(crate) struct Causeway {
    /// Plank tiles, sorted.
    tiles: Vec<(i32, i32)>,
    bbox: (i32, i32, i32, i32),
    /// The first dry tile of each of the two lanes.
    pub land: [(i32, i32); 2],
    /// Heading from the village out to the shore.
    pub dir: (i32, i32),
}

impl Causeway {
    fn has(&self, x: i32, y: i32) -> bool {
        let b = self.bbox;
        x >= b.0 && x <= b.2 && y >= b.1 && y <= b.3 && self.tiles.binary_search(&(x, y)).is_ok()
    }
}

/// Inside a walled settlement's footprint, or the clear ground before it.
fn in_land_settlement(x: i32, y: i32, seed: u32) -> bool {
    let (cx, cy) = (x.div_euclid(PV_CELL), y.div_euclid(PV_CELL));
    for dcy in -1..=1 {
        for dcx in -1..=1 {
            let Some(v) = village_in_cell(cx + dcx, cy + dcy, seed) else {
                continue;
            };
            if v.kind == VillageKind::Floating {
                continue;
            }
            let (rx, ry) = village_extent(v.kind, v.hash);
            if (x - v.ax).abs() <= rx + 1 + LAKE_GAP && (y - v.ay).abs() <= ry + 1 + LAKE_GAP {
                return true;
            }
        }
    }
    false
}

/// Open water a plank may stand in: lake, not a river or a bridge, not
/// an island's beach, and nobody else's building or jetty.
fn causeway_water_ok(x: i32, y: i32, seed: u32) -> bool {
    if y > 3 || in_village_zone(x, y) {
        return false;
    }
    let w = cached_water_info(x, y, seed);
    let ht = hydro_at(x, y, seed);
    w.in_water
        && !w.island_sand
        && !w.island_grass
        && ht.bridge == 0
        && !ht.water()
        && procedural_village_tile(x, y, seed).is_none()
}

/// Shore a causeway may come down on: dry mainland, off the beach, with
/// nothing standing on it that would shut the way.
fn causeway_land_ok(x: i32, y: i32, seed: u32) -> bool {
    if y > 2 || in_village_zone(x, y) {
        return false;
    }
    let w = cached_water_info(x, y, seed);
    let ht = hydro_at(x, y, seed);
    !w.in_water
        && !w.island_sand
        && !w.island_grass
        && !ht.water()
        && ht.bridge == 0
        && mountain_at(x, y, seed).is_none()
        && mine_entrance_tile_at(x, y, seed).is_none()
        && procedural_village_tile(x, y, seed).is_none()
        && dim_portal_for(x, y, seed).is_none()
        && portal_frame_at(x, y, seed).is_none()
        && !in_land_settlement(x, y, seed)
}

/// The shortest straight causeway from the village's decking to a shore
/// with walkable ground behind it. Surveyed cheaply by where each lane
/// first meets dry ground, then checked in order of length, ties to the
/// first heading and lane, so the answer is the seed's alone.
fn causeway_build(v: &PVillage, seed: u32) -> Option<Causeway> {
    let _sp = crate::spike::scope("causeway", 2.0).what(|| format!("({}, {})", v.ax, v.ay));
    const DIRS: [(i32, i32); 4] = [(0, -1), (0, 1), (-1, 0), (1, 0)];
    let at = |d: usize, t: i32, j: i32| {
        let (ex, ey) = DIRS[d];
        (v.ax + ex * t + ey.abs() * j, v.ay + ey * t + ex.abs() * j)
    };
    let lanes = (2 * CAUSEWAY_LANES + 2) as usize;
    // Per heading and lane: the outermost decking, if the lane ends on
    // planks rather than on a hut, and the first dry tile past it.
    let mut edge = vec![None; 4 * lanes];
    let mut dry = vec![None; 4 * lanes];
    for d in 0..4 {
        for (k, j) in (-CAUSEWAY_LANES..=CAUSEWAY_LANES + 1).enumerate() {
            let local = |t: i32| {
                let (x, y) = at(d, t, j);
                floating_tile(x - v.ax, y - v.ay, v.hash)
            };
            let Some(p) = (0..=village_gate(VillageKind::Floating, v.hash)).rev().find(|&t| local(t).is_some()) else {
                continue;
            };
            if local(p) != Some(Tile::Dock) {
                continue;
            }
            edge[d * lanes + k] = Some(p);
            dry[d * lanes + k] = (p + 1..=p + CAUSEWAY_MAX + 2).find(|&t| {
                let (x, y) = at(d, t, j);
                !cached_water_body_at(x, y, seed)
            });
        }
    }
    let mut cands: Vec<(i32, usize, usize)> = Vec::new();
    for d in 0..4 {
        for k in 0..lanes - 1 {
            let i = d * lanes + k;
            if let (Some(pa), Some(pb), Some(da), Some(db)) = (edge[i], edge[i + 1], dry[i], dry[i + 1]) {
                let len = da.max(db) - (pa.max(pb) + 1);
                if len <= CAUSEWAY_MAX {
                    cands.push((len, d, k));
                }
            }
        }
    }
    cands.sort_unstable();
    for &(_, d, k) in &cands {
        let i = d * lanes + k;
        let (pa, pb) = (edge[i].unwrap(), edge[i + 1].unwrap());
        let l = k as i32 - CAUSEWAY_LANES;
        let t0 = pa.max(pb) + 1;
        let mut tiles = Vec::new();
        let mut ok = (pa - pb).abs() <= 2;
        // Square the end off where one lane's decking stops a little
        // short; a long fill would be a second pier beside the first.
        for (j, p) in [(l, pa), (l + 1, pb)] {
            for t in p + 1..t0 {
                let (x, y) = at(d, t, j);
                ok &= causeway_water_ok(x, y, seed);
                tiles.push((x, y));
            }
        }
        let mut t = t0;
        let mut landed = None;
        while ok && t - t0 <= CAUSEWAY_MAX {
            let pair = [at(d, t, l), at(d, t, l + 1)];
            let wet = pair.map(|(x, y)| cached_water_body_at(x, y, seed));
            if wet == [false, false] {
                landed = Some(t);
                break;
            }
            for (n, &(x, y)) in pair.iter().enumerate() {
                if wet[n] {
                    ok &= causeway_water_ok(x, y, seed);
                    tiles.push((x, y));
                } else {
                    ok &= causeway_land_ok(x, y, seed);
                }
            }
            t += 1;
        }
        let Some(tl) = landed.filter(|_| ok) else {
            continue;
        };
        // Ground to walk on past the landing, not a strip of beach.
        if !(tl..tl + 5).all(|t| [at(d, t, l), at(d, t, l + 1)].iter().all(|&(x, y)| causeway_land_ok(x, y, seed))) {
            continue;
        }
        tiles.sort_unstable();
        let mut bbox = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
        for &(x, y) in &tiles {
            bbox = (bbox.0.min(x), bbox.1.min(y), bbox.2.max(x), bbox.3.max(y));
        }
        return Some(Causeway { tiles, bbox, land: [at(d, tl, l), at(d, tl, l + 1)], dir: DIRS[d] });
    }
    None
}

type CausewayMap = std::collections::HashMap<(u32, i32, i32), Option<std::sync::Arc<Causeway>>>;

thread_local! {
    static CAUSEWAY_RECENT: RefCell<[Option<((u32, i32, i32), Option<std::sync::Arc<Causeway>>)>; 4]> =
        const { RefCell::new([None, None, None, None]) };
}

/// A lake village's causeway, planned once and shared by every thread.
/// `None` for a village with no shore in reach.
pub(crate) fn causeway_of(v: &PVillage, seed: u32) -> Option<std::sync::Arc<Causeway>> {
    use std::sync::{Mutex, OnceLock, RwLock};
    static MAP: OnceLock<RwLock<CausewayMap>> = OnceLock::new();
    static BUILD: OnceLock<Mutex<()>> = OnceLock::new();
    let key = (seed, v.ax, v.ay);
    if let Some(c) = CAUSEWAY_RECENT.with(|r| r.borrow().iter().flatten().find(|e| e.0 == key).map(|e| e.1.clone())) {
        return c;
    }
    let map = MAP.get_or_init(|| RwLock::new(std::collections::HashMap::new()));
    let look = || map.read().unwrap().get(&key).cloned();
    let c = look().unwrap_or_else(|| {
        // One builder at a time: every render worker asks at once.
        let _g = BUILD.get_or_init(|| Mutex::new(())).lock().unwrap();
        if let Some(c) = look() {
            return c;
        }
        let c = causeway_build(v, seed).map(std::sync::Arc::new);
        let mut m = map.write().unwrap();
        if m.len() >= 4096 {
            m.clear();
        }
        m.entry(key).or_insert(c).clone()
    });
    CAUSEWAY_RECENT.with(|r| {
        let mut r = r.borrow_mut();
        r.rotate_right(1);
        r[0] = Some((key, c.clone()));
    });
    c
}

/// Whether a lake village's causeway crosses (x, y).
fn causeway_at(x: i32, y: i32, seed: u32) -> bool {
    // Planks only ever stand in water, and most of the world is dry.
    if y > 3 || !cached_water_body_at(x, y, seed) {
        return false;
    }
    let (cx, cy) = (x.div_euclid(PV_CELL), y.div_euclid(PV_CELL));
    for dcy in -1..=1 {
        for dcx in -1..=1 {
            let Some(v) = village_in_cell(cx + dcx, cy + dcy, seed) else {
                continue;
            };
            if v.kind != VillageKind::Floating || (x - v.ax).abs() > CAUSEWAY_REACH || (y - v.ay).abs() > CAUSEWAY_REACH {
                continue;
            }
            if causeway_of(&v, seed).is_some_and(|c| c.has(x, y)) {
                return true;
            }
        }
    }
    false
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
    // Square cells, at the old area: they were 70 by 35 for 2:1 glyphs.
    const CELL_W: i32 = 50;
    const CELL_H: i32 = 50;
    let cx = x.div_euclid(CELL_W);
    let cy = y.div_euclid(CELL_H);
    let h = hash2(cx, cy, seed.wrapping_add(0x151A_DDDD));
    // ~1 island per 4 cells. With 50x50 cells that's ~one per ~10k tiles.
    if h % 4 != 0 {
        return None;
    }
    // Jitter the anchor inside the cell so islands don't tile in a grid.
    let ax = cx * CELL_W + ((h >> 8) % (CELL_W as u32 - 4)) as i32 + 2;
    let ay = cy * CELL_H + ((h >> 16) % (CELL_H as u32 - 4)) as i32 + 2;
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

pub(crate) fn hash2(x: i32, y: i32, seed: u32) -> u32 {
    let mut h = seed.wrapping_add((x as u32).wrapping_mul(374_761_393));
    h = h.wrapping_add((y as u32).wrapping_mul(668_265_263));
    h ^= h >> 13;
    h = h.wrapping_mul(1_274_126_177);
    h ^ (h >> 16)
}

// --- multi-dimension helpers ---------------------------------------------

/// Sparse hash-noise: a mine entrance is a rare find, a few hundred tiles
/// from the next (the gate is a multiple of the old one, so the entrances
/// that survive stand where they always did), only
/// outside the village zone and never inside water. The anchor cell becomes
/// the interactable MineEntrance; the 5 surrounding cells render as MineFrame.
pub(crate) fn is_mine_entrance_anchor(x: i32, y: i32, seed: u32) -> bool {
    // Hash test FIRST · only ~1/48000 cells pass it. The expensive water
    // / village / neighbor checks below run for a vanishingly small slice
    // of cells instead of all of them.
    let h = hash2(x, y, seed.wrapping_add(0xE17E_ED01));
    if h % 48000 != 7 {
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
    let rank = |xx: i32, yy: i32| {
        let h = hash2(xx, yy, seed.wrapping_add(0xE17E_ED01));
        (h % 48000 == 7).then_some(h)
    };
    if in_settlement(x, y, 6, seed) {
        return false;
    }
    if outranked(x, y, MINE_APART, h, rank) {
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
    seed: u32,
    depth: u32,
}
thread_local! {
    static DEPTH_CACHE: std::cell::RefCell<Vec<DepthSlot>> = std::cell::RefCell::new(
        vec![DepthSlot { key: EMPTY_KEY, seed: 0, depth: 0 }; CACHE_SIZE]
    );
}

pub fn ocean_depth_at(world: &World, x: i32, y: i32) -> u32 {
    // Keyed by (x, y, dim) · dim shifts which dispatch World::get runs.
    let key = pack_xy(x, y) ^ ((world.dim as u32 as u64) << 56);
    let idx = cache_index(key);
    if let Some(d) = DEPTH_CACHE.with(|c| {
        let c = c.borrow();
        let slot = c[idx];
        if slot.key == key && slot.seed == world.seed {
            Some(slot.depth)
        } else {
            None
        }
    }) {
        return d;
    }
    let depth = ocean_depth_compute(world, x, y);
    DEPTH_CACHE.with(|c| {
        c.borrow_mut()[idx] = DepthSlot { key, seed: world.seed, depth };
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

// ---- water hotspots ---------------------------------------------------
//
// Sparse 4x4 patches on the water surface that pulse with a
// spinner animation. Catching a fish whose bobber sits on a hotspot fires
// the +25% catch-speed bonus and skips the trash roll. Hotspot anchors
// are deterministic from the world seed so a player can spot one and
// throw at it deliberately.

pub const HOTSPOT_W: i32 = 4;
pub const HOTSPOT_H: i32 = 4;

/// Windowing grid; one hotspot may anchor inside each cell. Square, and
/// sized so a hotspot covers the same share of water as the old 4x3
/// patch in a 28x20 cell.
const HOTSPOT_CELL_W: i32 = 27;
const HOTSPOT_CELL_H: i32 = 27;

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
///   - sparse hash gate (~1/3600 cells pass)
///   - anchor + 3x2 frame + southern approach all sit on island land
///     (grass or sand). Without this the frame dangles over water and
///     the entrance is unreachable.
///   - underground (x,y) must fall inside a lakebed_region so descending
///     opens flooded caves instead of dry stone.
pub fn is_lakebed_entrance_anchor(x: i32, y: i32, seed: u32) -> bool {
    let h = hash2(x, y, seed.wrapping_add(0x1A4E_BED0));
    if h % 3600 != 3 {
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
    let rank = |xx: i32, yy: i32| {
        let h = hash2(xx, yy, seed.wrapping_add(0x1A4E_BED0));
        (h % 3600 == 3).then_some(h)
    };
    if outranked(x, y, LAKEBED_APART, h, rank) {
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

pub(crate) fn mine_entrance_tile_at(x: i32, y: i32, seed: u32) -> Option<Tile> {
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
    h < density && crate::roads::road_clear(x, y, seed) >= 3.3
}

fn medium_rock_at(x: i32, y: i32, seed: u32, density: f32) -> bool {
    is_medium_rock_anchor(x, y, seed, density) || is_medium_rock_anchor(x - 1, y, seed, density)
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
const WELL_CELL: i32 = 60;

/// Least distance between two of the same thing standing in the wild.
/// Each is placed by its own sparse hash, and a hash does not know its
/// neighbours: left alone, two wells or two mine heads turn up side by
/// side often enough to look like a mistake.
const WELL_APART: i32 = 150;
const MINE_APART: i32 = 170;
const LAKEBED_APART: i32 = 120;
const PORTAL_APART: i32 = 220;

/// Whether another tile within `r` has a stronger claim to be the one
/// of its kind here. `claim` is the bare hash test of the kind, so the
/// answer is the same whichever of the two is asked first.
fn outranked(x: i32, y: i32, r: i32, mine: u32, claim: impl Fn(i32, i32) -> Option<u32>) -> bool {
    for yy in y - r..=y + r {
        for xx in x - r..=x + r {
            if (xx, yy) == (x, y) {
                continue;
            }
            if let Some(c) = claim(xx, yy) {
                if (c, xx, yy) < (mine, x, y) {
                    return true;
                }
            }
        }
    }
    false
}

/// The well a `WELL_CELL` cell would hold, and its rank.
fn well_site(cx: i32, cy: i32, seed: u32) -> Option<(i32, i32, u32)> {
    let h = hash2(cx, cy, seed.wrapping_add(0xDEAD_BABE));
    // ~25% of WELL_CELL cells host a well
    if h % 4 != 0 {
        return None;
    }
    let ox = ((h >> 4) as i32).rem_euclid(WELL_CELL);
    let oy = ((h >> 12) as i32).rem_euclid(WELL_CELL);
    Some((cx * WELL_CELL + ox, cy * WELL_CELL + oy, h))
}

pub(crate) fn well_at(x: i32, y: i32, seed: u32) -> bool {
    if in_village_zone(x, y) {
        return false;
    }
    if y >= 4 {
        return false;
    }
    let cx = x.div_euclid(WELL_CELL);
    let cy = y.div_euclid(WELL_CELL);
    let Some((wx, wy, h)) = well_site(cx, cy, seed) else {
        return false;
    };
    if (wx, wy) != (x, y) || cached_water_body_at(x, y, seed) {
        return false;
    }
    // A stronger well nearby takes the ground.
    let reach = WELL_APART / WELL_CELL + 1;
    for dy in -reach..=reach {
        for dx in -reach..=reach {
            if (dx, dy) == (0, 0) {
                continue;
            }
            if let Some((ox, oy, oh)) = well_site(cx + dx, cy + dy, seed) {
                if (ox - x).abs().max((oy - y).abs()) <= WELL_APART && (oh, ox, oy) < (h, x, y) {
                    return false;
                }
            }
        }
    }
    // Every settlement has a well in its square already.
    let r = 60;
    !villages_in_rect(x - r, y - r, x + r, y + r, seed)
        .iter()
        .any(|v| (v.ax - x).abs().max((v.ay - y).abs()) <= r)
}

/// Colour of whatever covers open ground in a biome: grass in a meadow,
/// sand in a desert, lichen on a tundra. Brighter than `ground_base`,
/// which is the soil underneath it.
///
/// Shared with the isometric renderer so there is one table to retune.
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
    let dest = dim_portal_roll(x, y, seed)?;
    let (m, rem) = portal_gate(dest)?;
    let salt = seed.wrapping_add(0xD17F_02A1);
    let rank = |xx: i32, yy: i32| {
        let h = hash2(xx, yy, salt);
        (h % m == rem).then_some(h)
    };
    if in_settlement(x, y, if dest == Dimension::Pyramid { 26 } else { 8 }, seed) {
        return None;
    }
    if outranked(x, y, PORTAL_APART, hash2(x, y, salt), rank) {
        return None;
    }
    Some(dest)
}

/// The hash gate of each arched portal: (modulus, remainder), as rolled
/// in `dim_portal_roll`.
fn portal_gate(d: Dimension) -> Option<(u32, u32)> {
    Some(match d {
        Dimension::Pyramid => (90000, 13),
        Dimension::HotSpring => (220000, 23),
        Dimension::Iceshelf => (180000, 17),
        Dimension::SwampCave => (200000, 19),
        Dimension::BogCathedral => (240000, 7),
        Dimension::MirrorLake => (220000, 31),
        Dimension::Crater => (320000, 41),
        Dimension::Colosseum => (420000, 51),
        _ => return None,
    })
}

fn dim_portal_roll(x: i32, y: i32, seed: u32) -> Option<Dimension> {
    // The hash first: all but a few tiles in a hundred thousand stop
    // here, before the water and biome lookups.
    let h = hash2(x, y, seed.wrapping_add(0xD17F_02A1));
    const GATES: [(u32, u32); 8] =
        [(90000, 13), (220000, 23), (180000, 17), (200000, 19), (240000, 7), (220000, 31), (320000, 41), (420000, 51)];
    if !GATES.iter().any(|&(m, r)| h % m == r) {
        return None;
    }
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
    if h % 90000 == 13 && matches!(b, Biome::Desert) {
        return Some(Dimension::Pyramid);
    }
    if h % 220000 == 23 && matches!(b, Biome::Desert | Biome::Scrub) {
        return Some(Dimension::HotSpring);
    }
    if h % 180000 == 17 && matches!(b, Biome::Tundra) {
        return Some(Dimension::Iceshelf);
    }
    if h % 200000 == 19 && matches!(b, Biome::Swamp) {
        return Some(Dimension::SwampCave);
    }
    if h % 240000 == 7 && matches!(b, Biome::Swamp) {
        return Some(Dimension::BogCathedral);
    }
    if h % 220000 == 31 && matches!(b, Biome::Meadow | Biome::Forest) {
        return Some(Dimension::MirrorLake);
    }
    if h % 320000 == 41 {
        return Some(Dimension::Crater);
    }
    if h % 420000 == 51 {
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
    let big = dest == Dimension::Pyramid;
    let offs: &[(i32, i32)] = if big { &[] } else { PORTAL_FRAME_OFFSETS };
    if big {
        for dy in -PYR_DEPTH..=0 {
            for dx in -PYR_HW..=PYR_HW {
                let (fx, fy) = (x + dx, y + dy);
                if cached_water_body_at(fx, fy, seed)
                    || in_village_zone(fx, fy)
                    || village_anchor_for(fx, fy, seed).is_some()
                {
                    return None;
                }
            }
        }
    }
    for &(dx, dy) in offs {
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

/// A pyramid is a monument: `2*PYR_HW+1` cells wide and `PYR_DEPTH+1`
/// deep, the anchor at the middle of its south edge. The walls are
/// `PortalFrame` cells like any other arch's, so it blocks the way.
pub const PYR_HW: i32 = 10;
pub const PYR_DEPTH: i32 = 20;

thread_local! {
    static PYRAMIDS: RefCell<std::collections::HashMap<(u32, i32, i32), std::rc::Rc<Vec<(i32, i32)>>>> =
        RefCell::new(std::collections::HashMap::new());
}

/// Validated pyramid anchors in a 64x64 chunk, found once per chunk by
/// a hash sweep that costs no more than the arch check did per cell.
fn pyramid_anchors(cx: i32, cy: i32, seed: u32) -> std::rc::Rc<Vec<(i32, i32)>> {
    PYRAMIDS.with(|c| {
        if let Some(v) = c.borrow().get(&(seed, cx, cy)) {
            return v.clone();
        }
        let mut found = Vec::new();
        for y in cy * 64..cy * 64 + 64 {
            for x in cx * 64..cx * 64 + 64 {
                if hash2(x, y, seed.wrapping_add(0xD17F_02A1)) % 45000 == 13
                    && dim_portal_for(x, y, seed) == Some(Dimension::Pyramid)
                {
                    found.push((x, y));
                }
            }
        }
        let v = std::rc::Rc::new(found);
        c.borrow_mut().insert((seed, cx, cy), v.clone());
        v
    })
}

/// Offset of `(x, y)` from the anchor of the pyramid covering it.
fn pyramid_frame_at(x: i32, y: i32, seed: u32) -> Option<(i32, i32)> {
    let (c0x, c1x) = ((x - PYR_HW).div_euclid(64), (x + PYR_HW).div_euclid(64));
    let (c0y, c1y) = (y.div_euclid(64), (y + PYR_DEPTH).div_euclid(64));
    for cy in c0y..=c1y {
        for cx in c0x..=c1x {
            for &(ax, ay) in pyramid_anchors(cx, cy, seed).iter() {
                let (dx, dy) = (x - ax, y - ay);
                if dx.abs() <= PYR_HW && (-PYR_DEPTH..=0).contains(&dy) {
                    return Some((dx, dy));
                }
            }
        }
    }
    None
}

/// If `(x, y)` is a frame stone of some arched portal, return the
/// destination dim and the cell's (dx, dy) offset from the anchor.
pub fn portal_frame_at(x: i32, y: i32, seed: u32) -> Option<(Dimension, i32, i32)> {
    if let Some((dx, dy)) = pyramid_frame_at(x, y, seed) {
        return Some((Dimension::Pyramid, dx, dy));
    }
    for &(dx, dy) in PORTAL_FRAME_OFFSETS {
        if let Some(dest) = arched_portal_at(x - dx, y - dy, seed) {
            return Some((dest, dx, dy));
        }
    }
    None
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
/// Tiles are square, so a square or round room has equal half-extents.
/// These were twice as wide as tall for 2:1 glyphs; the areas are kept.
fn room_shape(h: u32, macro_size: i32) -> (i32, i32, bool) {
    let max_hw = macro_size - 2; // the long gallery's cap
    let max_hh = macro_size - 2;
    let kind = h % 6;
    let r1 = ((h >> 4) as i32).rem_euclid(5);
    let r2 = ((h >> 12) as i32).rem_euclid(4);
    match kind {
        // square chamber
        0 => ((5 + r1).min(max_hw), (5 + r1).min(max_hh), false),
        // long east-west gallery, long by design
        1 => ((max_hw).min(14 + r1 * 2), (1 + r2 / 2).min(max_hh), false),
        // long north-south hall
        2 => ((3 + r1 / 2).min(max_hw), (max_hh).min(9 + r2), false),
        // round room
        3 => {
            let r = ((3 + r2) * 7 + 2) / 5;
            (r.min(max_hw), r.min(max_hh), true)
        }
        // big oval, half again as wide as deep
        4 => {
            let hh = ((4 + r2) * 7 + 2) / 5;
            ((hh * 3 / 2).min(max_hw), hh.min(max_hh), true)
        }
        // tiny nook
        _ => ((3 + r1 / 2).min(max_hw), (3 + r1 / 2).min(max_hh), false),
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
    mountain_cell(x, y, seed).map(|(t, _)| t)
}

/// Elevation of a mountain cell above the plain, in tile units, or
/// `None` off the massif. A smooth dome of distance-from-the-edge
/// (highest in the middle of the footprint) broken up by ridged noise,
/// so the renderer can lift it as terrain instead of stacking blocks.
pub fn mountain_elev(x: i32, y: i32, seed: u32) -> Option<f32> {
    mountain_cell(x, y, seed).map(|(_, e)| e)
}

/// Peak elevation, for colouring by height.
pub const MOUNTAIN_PEAK: f32 = 12.0;

fn mountain_cell(x: i32, y: i32, seed: u32) -> Option<(Tile, f32)> {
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
            // Distance to the nearest edge of the footprint, roughly.
            let d_side = (half_w - dx.abs() as f32) * 0.8 + 0.5;
            let d_base = dy as f32 + 0.5;
            let d_top = (MOUNTAIN_H - dy) as f32 * 0.7 + 0.5;
            let d = d_side.min(d_base).min(d_top);
            let dome = (d / 9.0).clamp(0.0, 1.0).powf(0.85);
            let n = value_noise_fractal(x, y, h ^ 0x3C7E_5EED, 0.16, 3);
            // Ridged: bright along the creases of the noise.
            let ridge = 1.0 - (n * 2.0).abs().min(1.0);
            let elev = (MOUNTAIN_PEAK * dome * (0.80 + 0.30 * n) + 1.6 * ridge * dome.sqrt()).max(0.4);
            let elev = elev.min(MOUNTAIN_PEAK + 1.0);
            // entrance cell: middle of the base, one row above the base row
            if dx == 0 && dy == 1 {
                return Some((Tile::MountainEntrance, elev));
            }
            // Snow lies above the snow line, which wanders with the noise.
            if elev > 7.4 + 1.5 * n {
                return Some((Tile::MountainSnow, elev));
            }
            return Some((Tile::Mountain, elev));
        }
    }
    None
}

/// True at the cell that should be a Mountain Cave entrance. Echoes the
/// surface anchor so descending and re-emerging stay on the same coord.
pub fn is_mountain_cave_entrance(x: i32, y: i32, seed: u32) -> bool {
    matches!(mountain_at(x, y, seed), Some(Tile::MountainEntrance))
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
            } else if dy.rem_euclid(5) == 0 {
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
            // the pool is the basin's shape at half the size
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

// For the non-sewer dims: one defining hue per tile role (wall / floor /
// water), with small shade jitter for texture and an *occasional* tiny
// accent · never a competing secondary that would scatter the palette.

// ---- Per-dim CaveWall / CaveFloor variants ---------------------------------

// ---- Per-dim Water tints --------------------------------------------------

#[cfg(test)]
mod tests {
    /// Tundra lakes are ice all year, cold-margin lakes in winter only,
    /// temperate lakes never; the tile itself stays Water either way.
    #[test]
    fn lakes_freeze_by_climate_and_season() {
        use super::*;
        use crate::gametime::Season;
        let mut w = World::new(0xDEAD_BEEF);
        let (tun, _) = find_bank_lake(&w, Biome::Tundra, true).expect("a tundra lake");
        let (mid, _) = find_bank_lake(&w, Biome::Meadow, false).expect("a meadow lake");
        for s in [Season::Spring, Season::Summer, Season::Autumn, Season::Winter] {
            w.season = s;
            assert!(w.ice_at(tun.0, tun.1), "tundra lake open in {s:?}");
            assert!(!w.ice_at(mid.0, mid.1), "temperate lake frozen in {s:?}");
            assert_eq!(w.get(tun.0, tun.1), Tile::Water);
        }
        let margin = [Biome::Meadow, Biome::Forest, Biome::Rocky, Biome::Swamp, Biome::Scrub]
            .into_iter()
            .find_map(|b| find_bank_lake(&w, b, true));
        if let Some((m, _)) = margin {
            w.season = Season::Winter;
            assert!(w.ice_at(m.0, m.1), "margin lake open in winter");
            w.season = Season::Summer;
            assert!(!w.ice_at(m.0, m.1), "margin lake frozen in summer");
        }
        w.dim = Dimension::Mines;
        assert!(!w.ice_at(tun.0, tun.1));
    }

    /// A settlement forces its provenance biome only over itself and a
    /// ragged margin: past that the land keeps its own biome, so a town
    /// in a forest is ringed by forest and trees (vegetation.md).
    #[test]
    fn town_biome_stops_at_its_margin() {
        let seed = 0xDEAD_BEEF;
        let (mut forest, mut trees, mut checked) = (0, 0, 0);
        let w = World::new(seed);
        for v in villages_in_rect(-1500, -1500, 1500, 0, seed) {
            let (rx, ry) = match v.kind {
                VillageKind::Town => {
                    let (hw, hh) = town_half_extents(v.hash);
                    (hw + 2, hh + 2)
                }
                VillageKind::Hamlet => (HAMLET_RING + 2, HAMLET_RING + 2),
                VillageKind::Floating => (46, 46),
            };
            for (x, y) in [(v.ax + rx + 6, v.ay), (v.ax - rx - 6, v.ay), (v.ax, v.ay - ry - 6), (v.ax + rx + 8, v.ay - ry - 8)] {
                if y >= 0 || village_anchors_for(x, y, seed, &mut [None; 9]) > 1 {
                    continue;
                }
                checked += 1;
                // The settlement's biome must not leak this far out. The
                // floodplain marsh is its own override, so swamp is moot.
                let vb = biome_at_noise(v.ax, v.ay, seed);
                let leak = vb != Biome::Swamp && biome_at(x, y, seed) == vb && biome_at_noise(x, y, seed) != vb;
                assert!(!leak, "{x},{y} near {:?} {},{} takes its {vb:?}", v.kind, v.ax, v.ay);
            }
            // Forest just outside the walls is wooded.
            for y in v.ay - ry - 14..=v.ay + ry + 14 {
                for x in v.ax - rx - 14..=v.ax + rx + 14 {
                    let out = (x - v.ax).abs() > rx + 5 || (y - v.ay).abs() > ry + 5;
                    if y < 0 && out && biome_at(x, y, seed) == Biome::Forest {
                        // Open land only: water, road verges and farms
                        // are meant to be bare.
                        let t = w.get(x, y);
                        let tree = matches!(t, Tile::TreeTrunk | Tile::TreeCanopy);
                        if tree || (t == Tile::Grass && !tree_cleared(x, y, seed)) {
                            forest += 1;
                            trees += tree as i32;
                        }
                    }
                }
            }
        }
        assert!(checked > 20, "too few settlements checked ({checked})");
        println!("forest round settlements: {trees}/{forest} tree tiles");
        // Same measure on forest far from any settlement, for scale.
        let (mut f2, mut t2) = (0, 0);
        for y in (-1400..-40).step_by(3) {
            for x in (-1400..1400).step_by(7) {
                if biome_at(x, y, seed) != Biome::Forest || village_anchors_for(x, y, seed, &mut [None; 9]) > 0 {
                    continue;
                }
                let t = w.get(x, y);
                let tree = matches!(t, Tile::TreeTrunk | Tile::TreeCanopy);
                if tree || (t == Tile::Grass && !tree_cleared(x, y, seed)) {
                    f2 += 1;
                    t2 += tree as i32;
                }
            }
        }
        println!("forest away from settlements: {t2}/{f2} tree tiles");
        // Near a settlement the woods may thin (roads, lakes, farms) but
        // not to a bare plain.
        assert!(f2 > 0 && trees as f32 / forest as f32 > 0.5 * t2 as f32 / f2 as f32, "forest round towns is bare: {trees}/{forest} vs {t2}/{f2}");
    }

    /// Every hut's door is reachable from the plaza over boardwalk by
    /// 4-connected steps only, and no plank hangs on a diagonal alone.
    #[test]
    fn floating_boardwalks_are_axis_aligned() {
        let walk = |dx: i32, dy: i32| {
            matches!(
                floating_tile(dx, dy, 7),
                Some(Tile::Dock | Tile::DoorHouse | Tile::DoorRod | Tile::DoorSchool)
            )
        };
        for &(hx, hy, _) in FLOATING_HUTS {
            let mut seen = std::collections::HashSet::new();
            let mut q = vec![(0, 0)];
            while let Some((x, y)) = q.pop() {
                if !seen.insert((x, y)) {
                    continue;
                }
                for (a, b) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                    if walk(x + a, y + b) {
                        q.push((x + a, y + b));
                    }
                }
            }
            assert!(seen.contains(&(hx, hy + 1)), "hut {hx},{hy} unreachable");
        }
        for y in -40..40 {
            for x in -50..50 {
                if floating_tile(x, y, 7) != Some(Tile::Dock) {
                    continue;
                }
                let orth = [(1, 0), (-1, 0), (0, 1), (0, -1)]
                    .iter()
                    .any(|&(a, b)| walk(x + a, y + b));
                assert!(orth, "plank at {x},{y} joined only diagonally");
            }
        }
    }

    /// A clearing round an entrance is irregular: the nearest standing
    /// tree is a different distance in different directions.
    #[test]
    fn a_clearing_is_not_a_circle() {
        let seed = 0xDEAD_BEEFu32;
        let mut found = None;
        'o: for cy in -16..0 {
            for cx in -40..40 {
                if let Some(&a) = entrance_anchors(cx, cy, seed).first() {
                    found = Some(a);
                    break 'o;
                }
            }
        }
        let (ax, ay) = found.expect("an entrance");
        let mut edge = Vec::new();
        for k in 0..16 {
            let th = k as f32 / 16.0 * std::f32::consts::TAU;
            let mut r = 0.0f32;
            while r < 14.0 {
                let (x, y) = (ax + (th.cos() * r) as i32, ay + (th.sin() * r) as i32);
                if !tree_cleared(x, y, seed) {
                    break;
                }
                r += 0.5;
            }
            edge.push(r);
        }
        let (lo, hi) = edge
            .iter()
            .fold((f32::MAX, 0.0f32), |(l, h), &r| (l.min(r), h.max(r)));
        assert!(hi - lo >= 2.0, "radii {edge:?}");
        assert!(lo >= 1.5, "radii {edge:?}");
    }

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
            _ => (HAMLET_RING, HAMLET_RING),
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
                        BuildKind::FarmHut => "FarmHut",
                        BuildKind::CropStore => "CropStore",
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

    /// Deck tiles in a sampled window that has every bridge kind in it.
    fn sample_decks(w: &World) -> Vec<(i32, i32, Deck)> {
        let mut out = Vec::new();
        for y in -800..0 {
            for x in -500..500 {
                if hydro_at(x, y, w.seed).deck() {
                    if let Some(d) = deck_at(w, x, y) {
                        out.push((x, y, d));
                    }
                }
            }
        }
        out
    }

    #[test]
    fn no_step_boards_a_bridge_over_its_rails() {
        use crate::hydro::*;
        let w = World::new(0xDEAD_BEEF);
        let decks = sample_decks(&w);
        let mut spans = std::collections::HashSet::new();
        let mut kinds = std::collections::HashSet::new();
        let mut ends = 0;
        for &(x, y, d) in &decks {
            let h = hydro_at(x, y, w.seed);
            spans.insert(d.key);
            kinds.insert(h.bridge & BRIDGE_KIND);
            let wide = if h.bridge & BRIDGE_KIND == BRIDGE_LOG { 1 } else { 2 };
            for (dx, dy) in [(0, -1), (0, 1), (-1, 0), (1, 0), (-1, -1), (1, -1), (-1, 1), (1, 1)] {
                let (nx, ny) = (x + dx, y + dy);
                if deck_at(&w, nx, ny).is_some_and(|n| n.key == d.key) {
                    continue;
                }
                let (along, across) = if d.ew { (dx, dy) } else { (dy, dx) };
                let out = d.k.abs() == d.hl && along != 0 && (d.hl == 0 || along == d.k.signum());
                // Off the end and in line with one of its lanes.
                let legal = out && (0..wide).contains(&(h.bj as i32 + across));
                for (ok, how) in [(bridge_step_ok(&w, x, y, dx, dy), "off"), (bridge_step_ok(&w, nx, ny, -dx, -dy), "onto")] {
                    assert!(!ok || legal, "stepped {how} the deck at ({x}, {y}) over its side via ({nx}, {ny})");
                }
                if out && across == 0 {
                    assert!(bridge_step_ok(&w, x, y, dx, dy) && bridge_step_ok(&w, nx, ny, -dx, -dy), "end of ({x}, {y}) shut");
                    ends += 1;
                }
            }
        }
        assert!(spans.len() >= 10 && kinds.len() == 3, "{} bridges, {} kinds", spans.len(), kinds.len());
        assert!(ends >= spans.len() * 2, "{ends} ends for {} bridges", spans.len());
    }

    /// The rails are only ever a wall at the side: from every deck tile the
    /// player can still walk off through an end, broken spans included.
    #[test]
    fn nobody_is_stranded_on_a_deck() {
        let w = World::new(0xDEAD_BEEF);
        let decks = sample_decks(&w);
        let mut stranded = Vec::new();
        for &(x, y, d) in &decks {
            let mut seen = std::collections::HashSet::from([(x, y)]);
            let mut q = vec![(x, y)];
            let mut free = false;
            'bfs: while let Some((cx, cy)) = q.pop() {
                for (dx, dy) in [(0, -1), (0, 1), (-1, 0), (1, 0)] {
                    let (nx, ny) = (cx + dx, cy + dy);
                    if !w.get_cached(nx, ny).walkable() || !bridge_step_ok(&w, cx, cy, dx, dy) {
                        continue;
                    }
                    match deck_at(&w, nx, ny) {
                        Some(n) if n.key == d.key => {
                            if seen.insert((nx, ny)) {
                                q.push((nx, ny));
                            }
                        }
                        _ => {
                            free = true;
                            break 'bfs;
                        }
                    }
                }
            }
            if !free {
                stranded.push((x, y));
            }
        }
        assert!(stranded.is_empty(), "no way off the deck from {stranded:?}");
        // Broken spans are in the sample, and their halves are what the
        // check above walked off.
        let broken = (-800..0).flat_map(|y| (-500..500).map(move |x| (x, y))).any(|(x, y)| {
            hydro_at(x, y, w.seed).bridge & crate::hydro::BRIDGE_GAP != 0
        });
        assert!(broken, "no broken bridge sampled");
    }

    /// Every bridge in a window, by kind, for finding one to look at.
    /// `FISHCLI_MAP=x0,y0,w,h` picks the window.
    #[test]
    #[ignore]
    fn list_bridges() {
        use crate::hydro::*;
        let seed = std::env::var("FISHCLI_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(0xDEAD_BEEF);
        let spec = std::env::var("FISHCLI_MAP").unwrap_or_else(|_| "-1200,-1600,2400,1600".into());
        let v: Vec<i32> = spec.split(',').map(|t| t.trim().parse().unwrap()).collect();
        let (x0, y0, w, h) = (v[0], v[1], v[2], v[3]);
        let c = CELL;
        for cy in y0.div_euclid(c)..=(y0 + h).div_euclid(c) {
            for cx in x0.div_euclid(c)..=(x0 + w).div_euclid(c) {
                for y in cy * c..(cy + 1) * c {
                    for x in cx * c..(cx + 1) * c {
                        let t = hydro_at(x, y, seed);
                        if t.bridge & BRIDGE_KIND != 0 && t.bk == 0 && t.bj == 0 {
                            let kind = ["", "log", "timber", "stone"][(t.bridge & BRIDGE_KIND) as usize];
                            let ew = if t.bridge & BRIDGE_EW != 0 { "ew" } else { "ns" };
                            let gap = if t.bridge & BRIDGE_GAP != 0 { " broken" } else { "" };
                            println!("BRIDGE {x},{y} {kind} {ew} hl={} hw={:.2}{gap}", t.bhl, t.hw);
                        }
                    }
                }
            }
        }
    }

    /// Open water nobody built: the sea, a river or its pools, a lake.
    /// A settlement's own forced pond does not count.
    /// Puddles and marsh pools are not a waterside.
    fn natural_water(x: i32, y: i32, seed: u32) -> bool {
        if y >= 6 || hydro_at(x, y, seed).river() {
            return true;
        }
        let mut info = CellWaterInfo::default();
        if y < 5 {
            natural_lake_info(x, y, seed, 10, &mut info);
        }
        info.in_water
    }

    /// How far a settlement's footprint is from open water, in tiles past
    /// its outermost wall, or `None` beyond `reach`.
    fn water_gap(v: &PVillage, seed: u32, reach: i32) -> Option<i32> {
        let (ex, ey) = village_extent(v.kind, v.hash);
        let (ex, ey) = (ex + 1, ey + 1);
        for k in 1..=reach {
            let (rx, ry) = (ex + k, ey + k);
            for y in -ry..=ry {
                for x in -rx..=rx {
                    if x.abs() != rx && y.abs() != ry {
                        continue;
                    }
                    if natural_water(v.ax + x, v.ay + y, seed) {
                        return Some(k);
                    }
                }
            }
        }
        None
    }

    /// Towns and hamlets for the waterside survey.
    fn walled(seed: u32) -> Vec<PVillage> {
        villages_in_rect(-1400, -1800, 1400, -60, seed)
            .into_iter()
            .filter(|v| v.kind != VillageKind::Floating)
            .collect()
    }

    /// Every cell the player can reach from a settlement's well without
    /// leaving a box 30 cells past its walls, indexed `(y + ry) * (2 rx +
    /// 1) + x + rx` in settlement-local cells; the box's half-extents;
    /// and how many of the walkable cells round the box's edge were
    /// reached out of how many there are. A river with no crossing near
    /// the gates halves the last.
    #[allow(clippy::type_complexity)]
    fn walk_out(v: &PVillage, seed: u32) -> (Vec<bool>, i32, i32, u32, u32) {
        let w = World::new(seed);
        let (ex, ey) = village_extent(v.kind, v.hash);
        let (rx, ry) = (ex + 30, ey + 30);
        let sw = rx * 2 + 1;
        let idx = |x: i32, y: i32| ((y + ry) * sw + (x + rx)) as usize;
        let mut seen = vec![false; (sw * (ry * 2 + 1)) as usize];
        let mut q = vec![(0i32, 0i32)];
        seen[idx(0, 0)] = true;
        while let Some((x, y)) = q.pop() {
            for (a, b) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let (nx, ny) = (x + a, y + b);
                if nx.abs() > rx || ny.abs() > ry || seen[idx(nx, ny)] || !w.get(v.ax + nx, v.ay + ny).walkable() {
                    continue;
                }
                seen[idx(nx, ny)] = true;
                q.push((nx, ny));
            }
        }
        let (mut got, mut open) = (0, 0);
        for y in -ry..=ry {
            for x in -rx..=rx {
                if (x.abs() == rx || y.abs() == ry) && w.get(v.ax + x, v.ay + y).walkable() {
                    open += 1;
                    got += u32::from(seen[idx(x, y)]);
                }
            }
        }
        (seen, rx, ry, got, open)
    }

    /// Settlements stand beside water: most towns and hamlets have a
    /// river, a lake or the sea within a short walk of their walls.
    #[test]
    fn most_settlements_stand_by_water() {
        use rayon::prelude::*;
        let all: Vec<(PVillage, u32)> =
            SEEDS.iter().flat_map(|&s| walled(s).into_iter().map(move |v| (v, s))).collect();
        let near = all
            .par_iter()
            .filter(|(v, s)| water_gap(v, *s, 12).is_some())
            .count();
        let share = near as f32 / all.len() as f32;
        assert!(all.len() > 400, "only {} settlements surveyed", all.len());
        assert!(share >= 0.75, "{near} of {} settlements by water ({share:.2})", all.len());
    }

    /// Where a settlement stands is a function of the seed alone: asked
    /// cold, in the opposite order, or after the rivers round it have
    /// been built, the answer is the same. A cycle between settlements
    /// and the water they choose would show up here.
    #[test]
    fn placement_ignores_query_order() {
        let seed = 0x5EED;
        let cells: Vec<(i32, i32)> = (-8..0).flat_map(|cy| (-6..6).map(move |cx| (cx, cy))).collect();
        let key = |v: Option<PVillage>| v.map(|v| (v.ax, v.ay, v.hash));
        let fwd = {
            let c = cells.clone();
            std::thread::spawn(move || c.iter().map(|&(x, y)| key(village_in_cell(x, y, seed))).collect::<Vec<_>>())
                .join()
                .unwrap()
        };
        let back = {
            let c = cells.clone();
            std::thread::spawn(move || {
                // Build river courses and lake water first, which ask
                // about settlements on their own account.
                for &(x, y) in c.iter().rev() {
                    let _ = hydro_at(x * PV_CELL + 60, y * PV_CELL + 60, seed);
                    let _ = lake_at(x * PV_CELL + 30, y * PV_CELL + 90, seed);
                }
                let mut v: Vec<_> = c.iter().rev().map(|&(x, y)| key(village_in_cell(x, y, seed))).collect();
                v.reverse();
                v
            })
            .join()
            .unwrap()
        };
        assert_eq!(fwd, back);
        assert!(fwd.iter().filter(|v| v.is_some()).count() > 10);
    }

    /// Beside the water and not in it: no building, wall or gate of a
    /// town or hamlet is water, and the player can walk from the well
    /// out past the walls into the country round it.
    #[test]
    fn settlements_are_dry_and_reachable() {
        use rayon::prelude::*;
        let all: Vec<(PVillage, u32)> = SEEDS[..4]
            .iter()
            .flat_map(|&s| walled(s).into_iter().map(move |v| (v, s)))
            .collect();
        assert!(all.len() > 150, "only {} settlements surveyed", all.len());
        all.par_iter().for_each(|&(v, seed)| {
            for b in settlement_plan(&v, seed).builds() {
                if b.kind == BuildKind::FishersHut {
                    continue; // stands on stilts on purpose
                }
                for y in b.y0..=b.y1 {
                    for x in b.x0..=b.x1 {
                        if build_tile(b, x, y).is_some() {
                            assert!(!cached_water_body_at(x, y, seed), "{:?} at {:?} stands in water", b.kind, (x, y));
                        }
                    }
                }
            }
            let (ex, ey) = village_extent(v.kind, v.hash);
            // The whole ring: a wall broken by water is a flooded wall.
            for y in -ey..=ey {
                for x in -ex..=ex {
                    if x.abs() != ex && y.abs() != ey {
                        continue;
                    }
                    assert!(
                        !natural_water(v.ax + x, v.ay + y, seed),
                        "the {:?} at {:?} seed {seed:#x} has water on its ring at {:?}",
                        v.kind,
                        (v.ax, v.ay),
                        (x, y)
                    );
                }
            }
            let (seen, rx, ry, got, open) = walk_out(&v, seed);
            let idx = |x: i32, y: i32| ((y + ry) * (rx * 2 + 1) + (x + rx)) as usize;
            // Out into the country, and into most of it: a settlement
            // on an island of land between two rivers with no crossing
            // fails this.
            assert!(
                got * 2 >= open && got > 0,
                "the {:?} at {:?} seed {seed:#x} reaches {got} of {open} cells round it",
                v.kind,
                (v.ax, v.ay)
            );
            for (gx, gy) in [(0, ey), (0, -ey), (ex, 0), (-ex, 0)] {
                assert!(
                    seen[idx(gx, gy)],
                    "the {:?} gate of the {:?} at {:?} seed {seed:#x} is shut",
                    (gx, gy),
                    v.kind,
                    (v.ax, v.ay)
                );
            }
        });
    }

    /// Prints the gap distribution. `cargo test -- --ignored --nocapture
    /// world::tests::waterside_report`.
    #[test]
    #[ignore]
    fn waterside_report() {
        let (mut n, mut near, mut cut, mut cutoff) = (0, 0, 0, 0);
        let mut hist = [0u32; 6];
        for seed in SEEDS {
            for v in walled(seed) {
                n += 1;
                let (ex, ey) = village_extent(v.kind, v.hash);
                let mut c = 0;
                for y in -ey - 2..=ey + 2 {
                    for x in -ex - 2..=ex + 2 {
                        if crate::hydro::tile(v.ax + x, v.ay + y, seed).river() {
                            c += 1;
                        }
                    }
                }
                if c > 0 {
                    cut += 1;
                }
                let (_, _, _, got, open) = walk_out(&v, seed);
                if open > 0 && got * 2 < open {
                    cutoff += 1;
                    println!("cut off: {:?} at {:?} seed {seed} reaches {got} of {open}", v.kind, (v.ax, v.ay));
                }
                let g = water_gap(&v, seed, 40);
                if g.is_some_and(|g| g <= 12) {
                    near += 1;
                }
                hist[match g {
                    Some(0..=4) => 0,
                    Some(5..=8) => 1,
                    Some(9..=12) => 2,
                    Some(13..=20) => 3,
                    Some(_) => 4,
                    None => 5,
                }] += 1;
            }
        }
        println!(
            "half cut off {cutoff}, river cut {cut}, settlements {n}, water within 12 tiles {near} ({:.1}%), gap <=4 {} <=8 {} <=12 {} <=20 {} <=40 {} none {}",
            near as f32 * 100.0 / n as f32,
            hist[0],
            hist[1],
            hist[2],
            hist[3],
            hist[4],
            hist[5]
        );
    }

    /// Uncached surface tile cost, ns a tile, over one block: a cold
    /// pass and then warm ones. `-- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn bench_surface_get() {
        let seed = 0xDEAD_BEEF;
        let w = World::new(seed);
        let spec = std::env::var("FISHCLI_MAP").unwrap_or_else(|_| "-100,-300,200,200".into());
        let v: Vec<i32> = spec.split(',').map(|t| t.trim().parse().unwrap()).collect();
        let (x0, y0, bw, bh) = (v[0], v[1], v[2], v[3]);
        for pass in 0..4 {
            let t = std::time::Instant::now();
            let mut k = 0u32;
            for y in y0..y0 + bh {
                for x in x0..x0 + bw {
                    k = k.wrapping_add(w.get(x, y) as u32);
                }
            }
            let ns = t.elapsed().as_secs_f64() * 1e9 / (bw * bh) as f64;
            eprintln!("BENCH pass {pass}: {ns:.0} ns/tile ({k})");
        }
    }

    /// A map of the surface, one pixel a tile, for looking at the
    /// hydrography. `FISHCLI_MAP=x0,y0,w,h` picks the window and
    /// `FISHCLI_DUMP` the directory the PPM goes to.
    #[test]
    #[ignore]
    fn dump_hydro_map() {
        use rayon::prelude::*;
        let seed = std::env::var("FISHCLI_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(0xDEAD_BEEF);
        let spec = std::env::var("FISHCLI_MAP").unwrap_or_else(|_| "-600,-900,1200,920".into());
        let v: Vec<i32> = spec.split(',').map(|t| t.trim().parse().unwrap()).collect();
        let (x0, y0, w, h) = (v[0], v[1], v[2], v[3]);
        let mut px = vec![0u8; (w * h * 3) as usize];
        px.par_chunks_mut((w * 3) as usize).enumerate().for_each(|(j, row)| {
            let wd = World::new(seed);
            let y = y0 + j as i32;
            for i in 0..w {
                let x = x0 + i;
                let t = wd.get(x, y);
                let ht = hydro_at(x, y, seed);
                let c: [u8; 3] = match t {
                    Tile::Water if ht.river() => {
                        // Hue by heading, so the direction can be read.
                        let a = ht.vz.atan2(ht.vx);
                        [40, (150.0 + 60.0 * a.cos()) as u8, (200.0 + 50.0 * a.sin()) as u8]
                    }
                    Tile::Water if ht.still() => [230, 60, 200],
                    Tile::Water if y >= 6 => [20, 50, 110],
                    Tile::Water => [50, 90, 190],
                    Tile::Dock => [200, 140, 60],
                    Tile::Sand => [215, 200, 140],
                    Tile::TreeTrunk | Tile::TreeCanopy => [30, 95, 40],
                    Tile::Mountain => [120, 120, 125],
                    Tile::MountainSnow => [235, 235, 240],
                    Tile::Path if crate::roads::track_at(x, y, seed).is_some() => [240, 205, 120],
                    Tile::Lamppost if crate::roads::track_at(x, y, seed).is_some() => [255, 240, 60],
                    Tile::RoadFence => [120, 60, 30],
                    Tile::Signpost => [255, 40, 40],
                    Tile::Field => [150, 110, 60],
                    Tile::FarmProp | Tile::CropBin => [250, 200, 90],
                    Tile::Wall | Tile::Roof | Tile::Path => [150, 110, 90],
                    _ => match cached_biome_at(x, y, seed) {
                        Biome::Swamp => [70, 95, 60],
                        Biome::Desert => [200, 180, 120],
                        Biome::Tundra => [200, 210, 215],
                        Biome::Forest => [70, 130, 60],
                        Biome::Scrub => [150, 150, 90],
                        Biome::Rocky => [140, 135, 125],
                        _ => [105, 160, 80],
                    },
                };
                row[i as usize * 3..i as usize * 3 + 3].copy_from_slice(&c);
            }
        });
        let dir = std::env::var("FISHCLI_DUMP").unwrap_or_else(|_| "/tmp".into());
        let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
        out.extend_from_slice(&px);
        std::fs::write(format!("{dir}/hydro.ppm"), out).unwrap();
    }
    /// Two of the same wild structure never stand close together.
    #[test]
    fn identical_structures_keep_their_distance() {
        for seed in [0xDEAD_BEEFu32, 7] {
            let (mut wells, mut mines, mut gates) = (Vec::new(), Vec::new(), Vec::new());
            for y in -1400..4 {
                for x in -1400..1400 {
                    if well_at(x, y, seed) {
                        wells.push((x, y));
                    }
                    if is_mine_entrance_anchor(x, y, seed) {
                        mines.push((x, y));
                    }
                    if let Some(d) = dim_portal_candidate(x, y, seed) {
                        gates.push((x, y, d));
                    }
                }
            }
            assert!(wells.len() > 5 && !mines.is_empty(), "seed {seed}: {} wells, {} mines", wells.len(), mines.len());
            let near = |a: (i32, i32), b: (i32, i32)| (a.0 - b.0).abs().max((a.1 - b.1).abs());
            for (i, a) in wells.iter().enumerate() {
                for b in &wells[i + 1..] {
                    assert!(near(*a, *b) > WELL_APART, "wells at {a:?} and {b:?}");
                }
            }
            for (i, a) in mines.iter().enumerate() {
                for b in &mines[i + 1..] {
                    assert!(near(*a, *b) > MINE_APART, "mines at {a:?} and {b:?}");
                }
            }
            for (i, a) in gates.iter().enumerate() {
                for b in &gates[i + 1..] {
                    assert!(a.2 != b.2 || near((a.0, a.1), (b.0, b.1)) > PORTAL_APART, "gates at {a:?} and {b:?}");
                }
            }
            println!("seed {seed}: {} wells, {} mines, {} gates in 2800x1400", wells.len(), mines.len(), gates.len());
        }
    }

}

#[cfg(test)]
mod land_settlement_water {
    use super::*;

    /// No lake tile and no lake hut inside a land settlement's walls, or
    /// in the clear ground in front of them: the town's own pond and its
    /// stilt huts are gone, puddles step aside, and a lake village keeps
    /// its distance.
    #[test]
    fn no_lake_inside_a_land_settlement() {
        use rayon::prelude::*;
        let all: Vec<(PVillage, u32)> = [1u32, 42]
            .iter()
            .flat_map(|&s| villages_in_rect(-3000, -3000, 3000, 0, s).into_iter().map(move |v| (v, s)))
            .collect();
        let land = all.iter().filter(|(v, _)| v.kind != VillageKind::Floating).count();
        assert!(land > 300, "only {land} land settlements surveyed");
        all.par_iter().filter(|(v, _)| v.kind != VillageKind::Floating).for_each(|&(v, seed)| {
            let (rx, ry) = village_extent(v.kind, v.hash);
            for b in settlement_plan(&v, seed).builds() {
                assert!(b.kind != BuildKind::FishersHut, "a lake hut at {:?} in the settlement at {:?}", (b.x0, b.y0), (v.ax, v.ay));
            }
            for y in v.ay - ry - 1..=v.ay + ry + 1 {
                for x in v.ax - rx - 1..=v.ax + rx + 1 {
                    assert!(!lake_at(x, y, seed), "lake water at {:?} in the settlement at {:?}, seed {seed}", (x, y), (v.ax, v.ay));
                    for o in &all {
                        if o.1 != seed || o.0.kind != VillageKind::Floating {
                            continue;
                        }
                        let (dx, dy) = (x - o.0.ax, y - o.0.ay);
                        assert!(
                            dx.abs() > village_gate(VillageKind::Floating, o.0.hash) || dy.abs() > village_gate(VillageKind::Floating, o.0.hash) || floating_tile(dx, dy, o.0.hash).is_none(),
                            "the lake village at {:?} reaches {:?}, inside the settlement at {:?}",
                            (o.0.ax, o.0.ay),
                            (x, y),
                            (v.ax, v.ay)
                        );
                    }
                }
            }
        });
    }
}

#[cfg(test)]
mod lake_village_causeways {
    use super::*;

    fn lake_villages(seed: u32) -> Vec<PVillage> {
        villages_in_rect(-2600, -2600, 2600, 0, seed).into_iter().filter(|v| v.kind == VillageKind::Floating).collect()
    }

    /// Walk from dry land past the causeway's shore end to the village's
    /// plaza, over walkable tiles and as the rails allow.
    fn walks_in(v: &PVillage, seed: u32) -> Result<(), String> {
        let c = causeway_of(v, seed).ok_or_else(|| format!("no causeway at {:?}", (v.ax, v.ay)))?;
        let w = World::new(seed);
        let (ex, ey) = c.dir;
        let start = (0..12)
            .map(|k| (c.land[0].0 + ex * k, c.land[0].1 + ey * k))
            .find(|&(x, y)| w.get(x, y).walkable() && !cached_water_body_at(x, y, seed))
            .ok_or_else(|| format!("nowhere to stand off {:?}", c.land[0]))?;
        let r = CAUSEWAY_REACH + 16;
        let span = (2 * r + 1) as usize;
        let idx = |x: i32, y: i32| ((y - v.ay + r) as usize) * span + (x - v.ax + r) as usize;
        let mut seen = vec![false; span * span];
        let mut q = std::collections::VecDeque::from([start]);
        seen[idx(start.0, start.1)] = true;
        while let Some((x, y)) = q.pop_front() {
            if (x, y) == (v.ax, v.ay) {
                return Ok(());
            }
            for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let (nx, ny) = (x + dx, y + dy);
                if (nx - v.ax).abs() > r || (ny - v.ay).abs() > r || seen[idx(nx, ny)] {
                    continue;
                }
                if !w.get(nx, ny).walkable() || !bridge_step_ok(&w, x, y, dx, dy) {
                    continue;
                }
                seen[idx(nx, ny)] = true;
                q.push_back((nx, ny));
            }
        }
        Err(format!("the plaza at {:?} is out of reach from {start:?}", (v.ax, v.ay)))
    }

    /// Every lake village can be walked to from the shore.
    #[test]
    fn every_lake_village_is_reachable_on_foot() {
        use rayon::prelude::*;
        let all: Vec<(PVillage, u32)> =
            [1u32, 42].iter().flat_map(|&s| lake_villages(s).into_iter().map(move |v| (v, s))).collect();
        assert!(all.len() > 40, "only {} lake villages surveyed", all.len());
        let bad: Vec<String> = all.par_iter().filter_map(|(v, s)| walks_in(v, *s).err()).collect();
        assert!(bad.is_empty(), "{} of {}: {bad:#?}", bad.len(), all.len());
    }

    /// The planks are the seed's alone: a fresh plan, and tile queries
    /// made in two different orders on two threads, agree.
    #[test]
    fn causeways_ignore_query_order() {
        let seed = 7;
        let vs: Vec<PVillage> = lake_villages(seed).into_iter().take(6).collect();
        assert!(vs.len() >= 4);
        let scan = |vs: Vec<PVillage>, rev: bool| {
            std::thread::spawn(move || {
                let mut out = Vec::new();
                for v in vs {
                    let r = CAUSEWAY_REACH;
                    let mut ys: Vec<i32> = (v.ay - r..=v.ay + r).collect();
                    let mut xs: Vec<i32> = (v.ax - r..=v.ax + r).collect();
                    if rev {
                        ys.reverse();
                        xs.reverse();
                    }
                    for &y in &ys {
                        for &x in &xs {
                            if causeway_at(x, y, seed) {
                                out.push((x, y));
                            }
                        }
                    }
                }
                out.sort_unstable();
                out.dedup();
                out
            })
            .join()
            .unwrap()
        };
        let a = scan(vs.clone(), false);
        let b = scan(vs.iter().rev().copied().collect(), true);
        assert!(!a.is_empty());
        assert_eq!(a, b);
        for v in &vs {
            let fresh = causeway_build(v, seed).map(|c| c.tiles);
            let cached = causeway_of(v, seed).map(|c| c.tiles.clone());
            assert_eq!(fresh, cached, "causeway at {:?}", (v.ax, v.ay));
        }
    }

    /// Where the causeways are, for `dump_view`.
    #[test]
    #[ignore]
    fn list_causeways() {
        let seed = std::env::var("FISHCLI_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(0xDEAD_BEEF);
        for v in lake_villages(seed).into_iter().take(12) {
            match causeway_of(&v, seed) {
                Some(c) => {
                    let (lx, ly) = c.land[0];
                    let signs: Vec<String> = (ly - 14..=ly + 14)
                        .flat_map(|y| (lx - 14..=lx + 14).map(move |x| (x, y)))
                        .filter_map(|(x, y)| crate::roads::signpost_at(x, y, seed))
                        .map(|s| format!("{:?}: {}", (s.x, s.y), crate::roads::sign_lines(&s).join(" ")))
                        .collect();
                    println!("{:?} land {:?} dir {:?} planks {} signs {signs:?}", (v.ax, v.ay), c.land[0], c.dir, c.tiles.len())
                }
                None => println!("{:?} none", (v.ax, v.ay)),
            }
        }
    }
    /// A settlement never holds two churches, or two of any landmark.
    #[test]
    fn a_town_has_one_church() {
        let mut towns = 0;
        for seed in [0xDEAD_BEEFu32, 7] {
            for v in villages_in_rect(-2500, -2500, 2500, 0, seed) {
                if v.kind == VillageKind::Floating {
                    continue;
                }
                let plan = settlement_plan(&v, seed);
                let mut n = std::collections::HashMap::new();
                for b in plan.builds() {
                    *n.entry(format!("{:?}", b.kind)).or_insert(0usize) += 1;
                }
                for (kind, cap) in [("Church", 1), ("Mill", 1), ("Prison", 1), ("Lighthouse", 1), ("MarketHall", 1), ("Shrine", 1), ("Tavern", 2)] {
                    let got = n.get(kind).copied().unwrap_or(0);
                    assert!(got <= cap, "{got} x {kind} at ({}, {}) seed {seed}", v.ax, v.ay);
                }
                towns += 1;
            }
        }
        assert!(towns > 50, "{towns} settlements");
    }

}

#[cfg(test)]
mod settlement_spacing {
    use super::*;

    /// Rank for the survey: hamlet 0, village 1 (small palisade town or
    /// lake village), town 2 (stone), city 3 (castle).
    fn tier(v: &PVillage) -> usize {
        match v.kind {
            VillageKind::Hamlet => 0,
            VillageKind::Floating => 1,
            VillageKind::Town => match town_wall_tier(v.hash) {
                WallTier::Palisade => 1,
                WallTier::Stone => 2,
                WallTier::Castle => 3,
            },
        }
    }

    /// The rule before spacing: only overlapping walls (+4) were
    /// resolved, larger raw hash winning, one cell around.
    fn old_in_cell(ccx: i32, ccy: i32, seed: u32) -> Option<PVillage> {
        let v = village_roll(ccx, ccy, seed)?;
        let (rx, ry) = village_extent(v.kind, v.hash);
        for dcy in -1..=1 {
            for dcx in -1..=1 {
                let Some(o) = village_roll(ccx + dcx, ccy + dcy, seed).filter(|_| (dcx, dcy) != (0, 0)) else {
                    continue;
                };
                let (ox, oy) = village_extent(o.kind, o.hash);
                if (o.hash, o.ax, o.ay) > (v.hash, v.ax, v.ay)
                    && (o.ax - v.ax).abs() <= rx + ox + 4
                    && (o.ay - v.ay).abs() <= ry + oy + 4
                {
                    return None;
                }
            }
        }
        Some(v)
    }

    fn survey(label: &str, seed: u32, vs: &[PVillage]) {
        let mut nn: Vec<(f32, i32, usize, usize)> = Vec::new();
        let mut tiers = [0usize; 4];
        for (i, a) in vs.iter().enumerate() {
            tiers[tier(a)] += 1;
            let (ax, ay) = village_extent(a.kind, a.hash);
            let mut best = (f32::MAX, i32::MAX, 0);
            for (j, b) in vs.iter().enumerate() {
                if i == j {
                    continue;
                }
                let (dx, dy) = ((a.ax - b.ax) as f32, (a.ay - b.ay) as f32);
                let d = (dx * dx + dy * dy).sqrt();
                let (bx, by) = village_extent(b.kind, b.hash);
                let gap = ((a.ax - b.ax).abs() - ax - bx).max((a.ay - b.ay).abs() - ay - by);
                if d < best.0 {
                    best = (d, gap, tier(b));
                }
            }
            nn.push((best.0, best.1, tier(a), best.2));
        }
        let mut d: Vec<f32> = nn.iter().map(|n| n.0).collect();
        d.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let mut g: Vec<i32> = nn.iter().map(|n| n.1).collect();
        g.sort();
        let q = |p: usize| d[(d.len() - 1) * p / 100];
        println!(
            "{label} seed {seed:#x}: n={} tiers(h/v/t/c)={tiers:?} nn dist min={:.0} p10={:.0} median={:.0}; wall gap min={} p10={} median={}",
            d.len(), d[0], q(10), q(50), g[0], g[(g.len() - 1) / 10], g[(g.len() - 1) / 2]
        );
        for t in 0..4 {
            let mut dt: Vec<f32> = nn.iter().filter(|n| n.2.max(n.3) == t).map(|n| n.0).collect();
            dt.sort_by(|a, b| a.partial_cmp(b).unwrap());
            if !dt.is_empty() {
                println!("  pairs led by tier {t}: n={} min={:.0} median={:.0}", dt.len(), dt[0], dt[dt.len() / 2]);
            }
        }
    }

    /// No two resolved settlements stand closer than `too_close`
    /// allows, and the two-cell sweep reaches every rival.
    #[test]
    fn settlements_keep_their_spacing() {
        let widest = FLOATING_R + 2;
        assert!(2 * widest + SETTLE_GAP[3] < 2 * PV_CELL, "sweep too short for SETTLE_GAP");
        for seed in [0xDEAD_BEEFu32, 7, 42] {
            let vs = villages_in_rect(-1400, -1800, 1400, -60, seed);
            assert!(vs.len() > 40, "{} settlements", vs.len());
            for (i, a) in vs.iter().enumerate() {
                for b in &vs[i + 1..] {
                    assert!(!too_close(a, b), "seed {seed:#x}: ({}, {}) and ({}, {})", a.ax, a.ay, b.ax, b.ay);
                }
            }
        }
    }

    /// Nearest-neighbour survey. Method: every settlement anchored in
    /// x -3000..3000, y -3000..-60 (`villages_in_rect`, resolved); for each,
    /// the Euclidean anchor distance to its nearest other settlement and
    /// the wall-to-wall gap (Chebyshev, extents subtracted).
    /// `cargo test --release spacing_survey -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn spacing_survey() {
        let inside = |v: &PVillage| (-3000..=3000).contains(&v.ax) && (-3000..=-60).contains(&v.ay);
        for seed in [0xDEAD_BEEFu32, 7, 42] {
            let (c0, c1) = ((-3000i32).div_euclid(PV_CELL), 3000i32.div_euclid(PV_CELL));
            let (r0, r1) = ((-3000i32).div_euclid(PV_CELL), (-60i32).div_euclid(PV_CELL));
            let mut old = Vec::new();
            for cy in r0..=r1 {
                for cx in c0..=c1 {
                    old.extend(old_in_cell(cx, cy, seed).filter(|v| inside(v)));
                }
            }
            survey("before", seed, &old);
            let new: Vec<PVillage> = villages_in_rect(-3000, -3000, 3000, -60, seed).into_iter().filter(|v| inside(v)).collect();
            survey("after", seed, &new);
        }
    }
}
