//! What a town's farm grows: each crop's look at every stage, how long
//! it takes, when and where it can go in, how it comes out of the
//! ground, and what a unit of it is worth.
//!
//! Pure data. `farms` decides which field grows what and when; the
//! renderer (`iso::crops`) reads the colours and the form.

/// How the plant stands, which is what the renderer builds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    /// Grain: a dense sward of blades, heads on top when ripe.
    Cereal,
    /// Maize: tall stalks in single file, cobs and tassels.
    Maize,
    /// Rice: clumps standing in flooded soil.
    Paddy,
    /// Feathery or broad tops over a root you mostly cannot see.
    Root,
    /// Onion-like: upright tubes, the bulb showing at the foot.
    Bulb,
    /// A rosette of leaves closing into a head.
    Rosette,
    /// Runners on the ground with big fruit lying in them.
    Vine,
    /// A low bushy plant, fruit hanging in it.
    Bush,
    /// Climbers up a pole or a string.
    Pole,
    /// One tall stem with a big flower head.
    Tall,
    /// Fine upright stems with small flowers.
    Flax,
    /// Low mounded plants with berries.
    Berry,
}

/// Rotation group: a field moves through these in turn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    Grain,
    Legume,
    Root,
    Leaf,
    Fruit,
    Fibre,
}

/// How a crop is taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reap {
    /// Mown with a scythe and set up in stooks.
    Scythe,
    /// Forked out of the ground.
    Dig,
    /// Picked into a basket.
    Pick,
    /// Cut at the stalk with a knife.
    Cut,
    /// Pulled by hand.
    Pull,
}

// Season mask bits.
pub const SPRING: u8 = 1;
pub const SUMMER: u8 = 2;
pub const AUTUMN: u8 = 4;
pub const WINTER: u8 = 8;
// Climate mask bits.
pub const MILD: u8 = 1;
pub const HOT: u8 = 2;
pub const COLD: u8 = 4;
pub const WET: u8 = 8;

#[derive(Debug)]
pub struct Crop {
    pub id: &'static str,
    pub name: &'static str,
    pub family: Family,
    pub form: Form,
    pub reap: Reap,
    /// Game days from sowing to ripe.
    pub grow: u8,
    pub seasons: u8,
    pub climate: u8,
    /// Foliage while growing.
    pub leaf: [f32; 3],
    /// Foliage when ripe (grain goes gold, a bean goes on green).
    pub ripe: [f32; 3],
    /// The part you eat or the flower: head, fruit, bloom.
    pub fruit: [f32; 3],
    /// Height when ripe, tiles.
    pub tall: f32,
    /// Units a tile yields, in tenths.
    pub yield10: u8,
    /// Sell value of one unit, valu.
    pub value: u64,
    /// Bait effect when hooked on: (effect, magnitude, pool pull tag).
    pub bait: (&'static str, f32, &'static str),
    pub blurb: &'static str,
}

const fn c(r: f32, g: f32, b: f32) -> [f32; 3] {
    [r, g, b]
}

/// Every crop. Order is the save format for nothing (crops are saved by
/// id), so it may be extended freely.
pub const CROPS: &[Crop] = &[
    // ---- grain ----------------------------------------------------------
    Crop { id: "wheat", name: "Wheat", family: Family::Grain, form: Form::Cereal, reap: Reap::Scythe, grow: 5, seasons: SPRING | SUMMER | WINTER, climate: MILD, leaf: c(0.30, 0.46, 0.20), ripe: c(0.74, 0.60, 0.28), fruit: c(0.82, 0.66, 0.30), tall: 0.55, yield10: 6, value: 4, bait: ("catch_speed", 0.03, "freshwater_surface"), blurb: "Golden wheat. Bread, if somebody mills it." },
    Crop { id: "barley", name: "Barley", family: Family::Grain, form: Form::Cereal, reap: Reap::Scythe, grow: 4, seasons: SPRING | SUMMER, climate: MILD | COLD, leaf: c(0.34, 0.48, 0.24), ripe: c(0.78, 0.68, 0.40), fruit: c(0.86, 0.76, 0.46), tall: 0.46, yield10: 6, value: 4, bait: ("catch_speed", 0.03, "freshwater_surface"), blurb: "Bearded barley. Malt for the tavern, mash for carp." },
    Crop { id: "oats", name: "Oats", family: Family::Grain, form: Form::Cereal, reap: Reap::Scythe, grow: 4, seasons: SPRING | SUMMER, climate: MILD | COLD, leaf: c(0.36, 0.50, 0.28), ripe: c(0.80, 0.74, 0.52), fruit: c(0.88, 0.82, 0.60), tall: 0.50, yield10: 6, value: 3, bait: ("catch_speed", 0.02, "freshwater_shaded"), blurb: "Loose-headed oats. Porridge, and a fine groundbait." },
    Crop { id: "rye", name: "Rye", family: Family::Grain, form: Form::Cereal, reap: Reap::Scythe, grow: 5, seasons: AUTUMN | WINTER | SPRING, climate: MILD | COLD, leaf: c(0.32, 0.44, 0.30), ripe: c(0.62, 0.56, 0.38), fruit: c(0.58, 0.50, 0.36), tall: 0.68, yield10: 5, value: 4, bait: ("catch_speed", 0.02, "river"), blurb: "Tall grey-gold rye. It stands the frost when wheat will not." },
    Crop { id: "millet", name: "Millet", family: Family::Grain, form: Form::Cereal, reap: Reap::Scythe, grow: 3, seasons: SPRING | SUMMER | AUTUMN, climate: HOT, leaf: c(0.40, 0.48, 0.22), ripe: c(0.70, 0.56, 0.30), fruit: c(0.66, 0.40, 0.22), tall: 0.62, yield10: 5, value: 4, bait: ("catch_speed", 0.03, "freshwater_surface"), blurb: "Drooping millet heads. Thrives where little else drinks." },
    Crop { id: "rice", name: "Rice", family: Family::Grain, form: Form::Paddy, reap: Reap::Scythe, grow: 5, seasons: SPRING | SUMMER | AUTUMN, climate: WET, leaf: c(0.32, 0.56, 0.26), ripe: c(0.76, 0.70, 0.38), fruit: c(0.84, 0.78, 0.48), tall: 0.48, yield10: 7, value: 5, bait: ("catch_speed", 0.04, "freshwater_shaded"), blurb: "Paddy rice, grown standing in water." },
    Crop { id: "corn", name: "Corn", family: Family::Grain, form: Form::Maize, reap: Reap::Pick, grow: 6, seasons: SUMMER | AUTUMN, climate: MILD | HOT, leaf: c(0.28, 0.50, 0.20), ripe: c(0.62, 0.58, 0.30), fruit: c(0.92, 0.78, 0.30), tall: 1.30, yield10: 4, value: 6, bait: ("rare_chance", 0.04, "freshwater_surface"), blurb: "Sweetcorn on the cob. A kernel on a hook is a carp's weakness." },
    // ---- legumes --------------------------------------------------------
    Crop { id: "beans", name: "Runner Beans", family: Family::Legume, form: Form::Pole, reap: Reap::Pick, grow: 4, seasons: SPRING | SUMMER, climate: MILD | WET, leaf: c(0.24, 0.46, 0.20), ripe: c(0.26, 0.44, 0.20), fruit: c(0.78, 0.22, 0.16), tall: 1.10, yield10: 5, value: 5, bait: ("catch_speed", 0.03, "river"), blurb: "Beans up their poles, scarlet flowers and long green pods." },
    Crop { id: "peas", name: "Peas", family: Family::Legume, form: Form::Bush, reap: Reap::Pick, grow: 3, seasons: SPRING | SUMMER, climate: MILD | COLD, leaf: c(0.40, 0.58, 0.32), ripe: c(0.42, 0.56, 0.32), fruit: c(0.52, 0.72, 0.34), tall: 0.40, yield10: 5, value: 4, bait: ("catch_speed", 0.03, "freshwater_surface"), blurb: "Sweet garden peas. Roach and bream adore them." },
    Crop { id: "chickpea", name: "Chickpeas", family: Family::Legume, form: Form::Bush, reap: Reap::Pull, grow: 4, seasons: SPRING | SUMMER | AUTUMN, climate: HOT, leaf: c(0.42, 0.52, 0.30), ripe: c(0.62, 0.56, 0.36), fruit: c(0.78, 0.66, 0.44), tall: 0.36, yield10: 5, value: 5, bait: ("catch_speed", 0.02, "freshwater_surface"), blurb: "Dry-country chickpeas, rattling in their pods." },
    // ---- roots ----------------------------------------------------------
    Crop { id: "potato", name: "Potatoes", family: Family::Root, form: Form::Bush, reap: Reap::Dig, grow: 5, seasons: SPRING | SUMMER | AUTUMN, climate: MILD | COLD, leaf: c(0.26, 0.44, 0.22), ripe: c(0.44, 0.42, 0.24), fruit: c(0.70, 0.58, 0.40), tall: 0.38, yield10: 9, value: 3, bait: ("catch_speed", 0.02, "river"), blurb: "Earthy potatoes. A boiled cube is an old carp trick." },
    Crop { id: "carrot", name: "Carrots", family: Family::Root, form: Form::Root, reap: Reap::Pull, grow: 4, seasons: SPRING | SUMMER | AUTUMN, climate: MILD | COLD, leaf: c(0.30, 0.56, 0.22), ripe: c(0.30, 0.52, 0.22), fruit: c(0.90, 0.46, 0.14), tall: 0.30, yield10: 8, value: 3, bait: ("catch_speed", 0.02, "freshwater_surface"), blurb: "Crisp orange carrots under feathery tops." },
    Crop { id: "beet", name: "Beetroot", family: Family::Root, form: Form::Root, reap: Reap::Pull, grow: 4, seasons: SPRING | SUMMER | AUTUMN, climate: MILD | COLD, leaf: c(0.26, 0.40, 0.22), ripe: c(0.40, 0.24, 0.24), fruit: c(0.52, 0.12, 0.22), tall: 0.30, yield10: 8, value: 3, bait: ("catch_speed", 0.02, "river"), blurb: "Deep red beets with red-veined leaves." },
    Crop { id: "turnip", name: "Turnips", family: Family::Root, form: Form::Root, reap: Reap::Pull, grow: 3, seasons: AUTUMN | WINTER | SPRING, climate: MILD | COLD, leaf: c(0.32, 0.50, 0.26), ripe: c(0.34, 0.50, 0.26), fruit: c(0.80, 0.70, 0.78), tall: 0.28, yield10: 8, value: 2, bait: ("catch_speed", 0.01, "river"), blurb: "Purple-shouldered turnips. Winter fare." },
    Crop { id: "radish", name: "Radishes", family: Family::Root, form: Form::Root, reap: Reap::Pull, grow: 2, seasons: SPRING | AUTUMN | WINTER, climate: MILD | COLD | WET, leaf: c(0.34, 0.54, 0.26), ripe: c(0.36, 0.52, 0.26), fruit: c(0.86, 0.22, 0.30), tall: 0.20, yield10: 7, value: 2, bait: ("catch_speed", 0.01, "freshwater_surface"), blurb: "Peppery little radishes, ready almost before they are sown." },
    // ---- alliums --------------------------------------------------------
    Crop { id: "onion", name: "Onions", family: Family::Root, form: Form::Bulb, reap: Reap::Pull, grow: 5, seasons: SPRING | SUMMER, climate: MILD | HOT, leaf: c(0.36, 0.52, 0.34), ripe: c(0.62, 0.58, 0.36), fruit: c(0.82, 0.62, 0.34), tall: 0.36, yield10: 7, value: 3, bait: ("catch_speed", 0.01, "saltwater"), blurb: "Golden onions, tops flopped over when they are ready." },
    Crop { id: "leek", name: "Leeks", family: Family::Leaf, form: Form::Bulb, reap: Reap::Pull, grow: 5, seasons: AUTUMN | WINTER, climate: MILD | COLD | WET, leaf: c(0.30, 0.48, 0.42), ripe: c(0.32, 0.48, 0.44), fruit: c(0.86, 0.88, 0.76), tall: 0.48, yield10: 6, value: 4, bait: ("catch_speed", 0.01, "river"), blurb: "Blue-green leeks standing to attention through the winter." },
    Crop { id: "garlic", name: "Garlic", family: Family::Root, form: Form::Bulb, reap: Reap::Pull, grow: 5, seasons: AUTUMN | WINTER | SPRING, climate: MILD | HOT, leaf: c(0.40, 0.54, 0.34), ripe: c(0.60, 0.56, 0.38), fruit: c(0.90, 0.88, 0.82), tall: 0.34, yield10: 5, value: 5, bait: ("rare_chance", 0.02, "freshwater_shaded"), blurb: "Pungent garlic. Catfish follow the smell for miles." },
    // ---- leaf -----------------------------------------------------------
    Crop { id: "cabbage", name: "Cabbages", family: Family::Leaf, form: Form::Rosette, reap: Reap::Cut, grow: 5, seasons: SPRING | SUMMER | AUTUMN | WINTER, climate: MILD | COLD | WET, leaf: c(0.36, 0.52, 0.40), ripe: c(0.48, 0.62, 0.44), fruit: c(0.62, 0.74, 0.52), tall: 0.36, yield10: 5, value: 4, bait: ("catch_speed", 0.01, "freshwater_surface"), blurb: "Fat round cabbages, tight as a fist." },
    Crop { id: "lettuce", name: "Lettuces", family: Family::Leaf, form: Form::Rosette, reap: Reap::Cut, grow: 2, seasons: SPRING | SUMMER | AUTUMN, climate: MILD | WET, leaf: c(0.46, 0.70, 0.30), ripe: c(0.50, 0.74, 0.32), fruit: c(0.60, 0.80, 0.38), tall: 0.22, yield10: 5, value: 3, bait: ("catch_speed", 0.01, "freshwater_surface"), blurb: "Bright butterhead lettuces." },
    Crop { id: "kale", name: "Kale", family: Family::Leaf, form: Form::Rosette, reap: Reap::Cut, grow: 4, seasons: AUTUMN | WINTER | SPRING, climate: MILD | COLD, leaf: c(0.20, 0.34, 0.26), ripe: c(0.22, 0.36, 0.30), fruit: c(0.26, 0.40, 0.34), tall: 0.46, yield10: 5, value: 3, bait: ("catch_speed", 0.01, "river"), blurb: "Curly dark kale that laughs at the frost." },
    // ---- fruit ----------------------------------------------------------
    Crop { id: "pumpkin", name: "Pumpkins", family: Family::Fruit, form: Form::Vine, reap: Reap::Cut, grow: 6, seasons: SUMMER | AUTUMN, climate: MILD | HOT, leaf: c(0.28, 0.48, 0.22), ripe: c(0.40, 0.46, 0.24), fruit: c(0.90, 0.50, 0.12), tall: 0.30, yield10: 3, value: 12, bait: ("rare_chance", 0.03, "freshwater_surface"), blurb: "Great orange pumpkins lolling in their vines." },
    Crop { id: "melon", name: "Melons", family: Family::Fruit, form: Form::Vine, reap: Reap::Cut, grow: 5, seasons: SUMMER, climate: HOT | MILD, leaf: c(0.30, 0.50, 0.22), ripe: c(0.36, 0.50, 0.24), fruit: c(0.46, 0.62, 0.26), tall: 0.26, yield10: 3, value: 10, bait: ("rare_chance", 0.03, "saltwater"), blurb: "Striped melons, warm from the sun." },
    Crop { id: "strawberry", name: "Strawberries", family: Family::Fruit, form: Form::Berry, reap: Reap::Pick, grow: 4, seasons: SPRING | SUMMER, climate: MILD, leaf: c(0.24, 0.48, 0.22), ripe: c(0.26, 0.48, 0.22), fruit: c(0.86, 0.14, 0.14), tall: 0.18, yield10: 6, value: 6, bait: ("rare_chance", 0.02, "freshwater_surface"), blurb: "Red strawberries tucked under their leaves on straw." },
    Crop { id: "tomato", name: "Tomatoes", family: Family::Fruit, form: Form::Bush, reap: Reap::Pick, grow: 5, seasons: SUMMER | AUTUMN, climate: MILD | HOT, leaf: c(0.24, 0.44, 0.18), ripe: c(0.28, 0.42, 0.18), fruit: c(0.86, 0.18, 0.12), tall: 0.62, yield10: 6, value: 5, bait: ("catch_speed", 0.02, "freshwater_surface"), blurb: "Tomatoes on canes, trusses going red one by one." },
    Crop { id: "pepper", name: "Peppers", family: Family::Fruit, form: Form::Bush, reap: Reap::Pick, grow: 5, seasons: SUMMER | AUTUMN, climate: HOT | MILD, leaf: c(0.22, 0.40, 0.16), ripe: c(0.24, 0.40, 0.16), fruit: c(0.88, 0.24, 0.10), tall: 0.42, yield10: 5, value: 6, bait: ("rare_chance", 0.02, "saltwater"), blurb: "Glossy peppers, green going scarlet." },
    // ---- fibre and the rest ---------------------------------------------
    Crop { id: "flax", name: "Flax", family: Family::Fibre, form: Form::Flax, reap: Reap::Pull, grow: 4, seasons: SPRING | SUMMER, climate: MILD | COLD | WET, leaf: c(0.40, 0.54, 0.34), ripe: c(0.66, 0.60, 0.40), fruit: c(0.44, 0.54, 0.90), tall: 0.58, yield10: 5, value: 5, bait: ("catch_speed", 0.01, "river"), blurb: "Blue-flowered flax. Linen, and the best fishing line there is." },
    Crop { id: "hops", name: "Hops", family: Family::Fibre, form: Form::Pole, reap: Reap::Pick, grow: 6, seasons: SUMMER | AUTUMN, climate: MILD, leaf: c(0.26, 0.48, 0.22), ripe: c(0.30, 0.48, 0.22), fruit: c(0.66, 0.78, 0.40), tall: 1.30, yield10: 4, value: 7, bait: ("xp_mult", 0.03, "river"), blurb: "Hop bines up their strings, cones pale and papery." },
    Crop { id: "sunflower", name: "Sunflowers", family: Family::Fibre, form: Form::Tall, reap: Reap::Cut, grow: 6, seasons: SUMMER | AUTUMN, climate: MILD | HOT, leaf: c(0.28, 0.48, 0.20), ripe: c(0.40, 0.42, 0.20), fruit: c(0.94, 0.74, 0.12), tall: 1.35, yield10: 3, value: 7, bait: ("catch_speed", 0.03, "freshwater_surface"), blurb: "Sunflowers taller than the farmer, all facing east." },
    Crop { id: "cotton", name: "Cotton", family: Family::Fibre, form: Form::Bush, reap: Reap::Pick, grow: 6, seasons: SUMMER | AUTUMN, climate: HOT, leaf: c(0.30, 0.42, 0.22), ripe: c(0.46, 0.38, 0.26), fruit: c(0.94, 0.93, 0.90), tall: 0.52, yield10: 4, value: 7, bait: ("catch_speed", 0.01, "freshwater_surface"), blurb: "Cotton bolls burst white on dry red stalks." },
];

/// Products of the farm's beasts that join the crop store with the
/// harvest. Ids are on the crop table's id space.
pub const EGGS: &str = "eggs";
pub const MILK: &str = "milk";

pub fn by_id(id: &str) -> Option<&'static Crop> {
    CROPS.iter().find(|c| c.id == id)
}

pub fn index(id: &str) -> Option<usize> {
    CROPS.iter().position(|c| c.id == id)
}

/// Display name of a store item: a crop, eggs or milk.
pub fn item_name(id: &str) -> &'static str {
    match id {
        EGGS => "Eggs",
        MILK => "Milk",
        _ => by_id(id).map(|c| c.name).unwrap_or("Produce"),
    }
}

/// One line about a store item.
pub fn item_blurb(id: &str) -> &'static str {
    match id {
        EGGS => "Brown eggs from the farm's hens. Roe-hungry fish nose at them.",
        MILK => "A crock of milk. Clouds the water, and some fish like that.",
        _ => by_id(id).map(|c| c.blurb).unwrap_or(""),
    }
}

/// Sell value of one unit of a store item.
pub fn item_value(id: &str) -> u64 {
    match id {
        EGGS => 3,
        MILK => 4,
        _ => by_id(id).map(|c| c.value).unwrap_or(0),
    }
}

/// Bait id a store item goes into the pack as.
pub fn bait_id(id: &str) -> String {
    format!("crop:{id}")
}

/// What a store item does on a hook: `(effect, magnitude, pool pull)`.
pub fn bait_of(id: &str) -> (&'static str, f32, &'static str) {
    match id {
        EGGS => ("rare_chance", 0.03, "river"),
        MILK => ("catch_speed", 0.02, ""),
        _ => by_id(id).map(|c| c.bait).unwrap_or(("catch_speed", 0.01, "")),
    }
}

/// Sell value of a `crop:` bait stack, for storage.
pub fn bait_value(bait: &str) -> u64 {
    bait.strip_prefix("crop:").map(item_value).unwrap_or(0)
}

/// Every store item id: the crops, then the beasts' produce.
pub fn item_ids() -> impl Iterator<Item = &'static str> {
    CROPS.iter().map(|c| c.id).chain([EGGS, MILK])
}

pub fn season_bit(s: crate::gametime::Season) -> u8 {
    use crate::gametime::Season;
    match s {
        Season::Spring => SPRING,
        Season::Summer => SUMMER,
        Season::Autumn => AUTUMN,
        Season::Winter => WINTER,
    }
}

pub fn climate_of(b: crate::world::Biome) -> u8 {
    use crate::world::Biome;
    match b {
        Biome::Desert => HOT,
        Biome::Scrub => HOT | MILD,
        Biome::Tundra => COLD,
        Biome::Rocky => MILD | COLD,
        Biome::Swamp => WET | MILD,
        Biome::Meadow | Biome::Forest => MILD,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wide_range_of_crops_each_its_own() {
        assert!(CROPS.len() >= 20, "{} crops", CROPS.len());
        let mut ids: Vec<&str> = CROPS.iter().map(|c| c.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), CROPS.len(), "duplicate crop ids");
        for c in CROPS {
            assert!((2..=6).contains(&c.grow), "{}: grows in {} days", c.id, c.grow);
            assert!(c.seasons != 0 && c.climate != 0 && c.value > 0 && c.yield10 > 0, "{}", c.id);
        }
        // Every climate and season has something to grow.
        for cl in [MILD, HOT, COLD, WET] {
            for s in [SPRING, SUMMER, AUTUMN, WINTER] {
                let n = CROPS.iter().filter(|c| c.climate & cl != 0 && c.seasons & s != 0).count();
                assert!(n >= 2 || (cl == HOT && s == WINTER) || (cl == WET && s == WINTER), "climate {cl} season {s}: {n} crops");
            }
        }
    }
}
