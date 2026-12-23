//! Camp cooking: the ingredient table, the recipes by kitchen tier, the
//! kit of hands-on steps a recipe is cooked through, and grading.
//!
//! Pure rules. Input arrives as `Input`, time as seconds; the app glue
//! (`app/camp.rs`) feeds it and the renderer draws `Run::show`.
//! See docs/context/cooking.md.

use crate::camp::{Cook, Pose, Tempo, Vessel};
use crate::fish::FishDef;
use std::f32::consts::{PI, TAU};

// ---- ingredients -----------------------------------------------------

/// A family of fish a recipe will take any member of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    /// Small freshwater fish (difficulty 1 to 3).
    Panfish,
    /// Any pond, lake or river fish.
    Freshwater,
    /// Any ocean fish.
    Sea,
    /// Anything difficulty 5 and up.
    Trophy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Src {
    Fish(Class),
    /// One named species from the fishlist.
    Species(&'static str),
    /// Found while foraging (an `Item` in the Plants tab).
    Forage,
    /// Bought at a village kitchen's pantry, at this price.
    Staple(u64),
    /// A farm crop, carried as the `crop:<id>` stack a town's crop
    /// store hands out (`crate::crops`). `pantry` is what a village
    /// kitchen also sells it for, at two to four times the store's sale
    /// value (None: only farms supply it).
    Crop { pantry: Option<u64> },
}

#[derive(Clone, Copy, Debug)]
pub struct Ing {
    pub id: &'static str,
    pub name: &'static str,
    pub src: Src,
    /// Colour it gives a pot or a pan.
    pub rgb: [f32; 3],
    /// Value of one, for a dish's sell price.
    pub value: u64,
}

const fn ing(id: &'static str, name: &'static str, src: Src, rgb: [f32; 3], value: u64) -> Ing {
    Ing { id, name, src, rgb, value }
}

const fn crop(id: &'static str, rgb: [f32; 3], pantry: Option<u64>) -> Ing {
    Ing { id, name: id, src: Src::Crop { pantry }, rgb, value: 6 }
}

/// The one table every ingredient is defined in. Crop rows are
/// `crate::crops` ids (plus eggs and milk); their supply is
/// `app/camp.rs::crop_have`/`crop_take`.
pub const INGS: &[Ing] = &[
    // fish families
    ing("panfish", "any panfish", Src::Fish(Class::Panfish), [0.78, 0.74, 0.66], 16),
    ing("freshwater", "any freshwater fish", Src::Fish(Class::Freshwater), [0.80, 0.72, 0.62], 24),
    ing("sea", "any sea fish", Src::Fish(Class::Sea), [0.86, 0.80, 0.74], 32),
    ing("trophy", "a trophy fish (difficulty 5+)", Src::Fish(Class::Trophy), [0.84, 0.62, 0.52], 150),
    // species, kept from the old cookbook
    ing("common carp", "common carp", Src::Species("common carp"), [0.70, 0.60, 0.40], 0),
    ing("bluegill", "bluegill", Src::Species("bluegill"), [0.72, 0.70, 0.52], 0),
    ing("rainbow trout", "rainbow trout", Src::Species("rainbow trout"), [0.88, 0.62, 0.58], 0),
    ing("chinook salmon", "chinook salmon", Src::Species("chinook salmon"), [0.94, 0.52, 0.36], 0),
    ing("sockeye salmon", "sockeye salmon", Src::Species("sockeye salmon"), [0.92, 0.40, 0.30], 0),
    ing("channel catfish", "channel catfish", Src::Species("channel catfish"), [0.66, 0.60, 0.50], 0),
    ing("northern pike", "northern pike", Src::Species("northern pike"), [0.74, 0.72, 0.56], 0),
    ing("yellow perch", "yellow perch", Src::Species("yellow perch"), [0.86, 0.78, 0.46], 0),
    ing("lake sturgeon", "lake sturgeon", Src::Species("lake sturgeon"), [0.70, 0.66, 0.62], 0),
    ing("yellowfin tuna", "yellowfin tuna", Src::Species("yellowfin tuna"), [0.82, 0.36, 0.40], 0),
    ing("mahi-mahi", "mahi-mahi", Src::Species("mahi-mahi"), [0.90, 0.84, 0.60], 0),
    ing("red snapper", "red snapper", Src::Species("red snapper"), [0.92, 0.56, 0.50], 0),
    ing("anchovy", "anchovy", Src::Species("anchovy"), [0.62, 0.64, 0.66], 0),
    ing("american eel", "american eel", Src::Species("american eel"), [0.52, 0.48, 0.38], 0),
    ing("atlantic cod", "atlantic cod", Src::Species("atlantic cod"), [0.92, 0.90, 0.84], 0),
    ing("pollock", "pollock", Src::Species("pollock"), [0.90, 0.88, 0.82], 0),
    ing("pacific halibut", "pacific halibut", Src::Species("pacific halibut"), [0.94, 0.92, 0.86], 0),
    ing("bluefin tuna", "bluefin tuna", Src::Species("bluefin tuna"), [0.78, 0.26, 0.32], 0),
    ing("atlantic salmon", "atlantic salmon", Src::Species("atlantic salmon"), [0.96, 0.58, 0.42], 0),
    ing("coho salmon", "coho salmon", Src::Species("coho salmon"), [0.94, 0.50, 0.40], 0),
    ing("arctic char", "arctic char", Src::Species("arctic char"), [0.92, 0.60, 0.52], 0),
    ing("wraith herring", "wraith herring", Src::Species("wraith herring"), [0.72, 0.86, 0.90], 0),
    ing("fog-wraith eel", "fog-wraith eel", Src::Species("fog-wraith eel"), [0.78, 0.84, 0.88], 0),
    ing("spectral tuna", "spectral tuna", Src::Species("spectral tuna"), [0.70, 0.80, 0.94], 0),
    // forage (see `forage_find`)
    ing("wild herbs", "wild herbs", Src::Forage, [0.36, 0.56, 0.24], 8),
    ing("mushrooms", "mushrooms", Src::Forage, [0.60, 0.46, 0.32], 9),
    ing("wild berries", "wild berries", Src::Forage, [0.56, 0.16, 0.34], 8),
    ing("wild garlic", "wild garlic", Src::Forage, [0.90, 0.90, 0.80], 7),
    ing("hazelnuts", "hazelnuts", Src::Forage, [0.62, 0.44, 0.26], 7),
    ing("honeycomb", "honeycomb", Src::Forage, [0.96, 0.72, 0.22], 18),
    ing("seaweed", "seaweed", Src::Forage, [0.20, 0.40, 0.26], 5),
    ing("wildflower", "wildflower", Src::Forage, [0.92, 0.70, 0.80], 2),
    // pantry staples
    ing("salt", "salt", Src::Staple(4), [0.96, 0.96, 0.94], 4),
    ing("cooking oil", "cooking oil", Src::Staple(8), [0.94, 0.84, 0.40], 8),
    ing("flour", "flour", Src::Staple(6), [0.95, 0.92, 0.84], 6),
    ing("butter", "butter", Src::Staple(12), [0.98, 0.90, 0.56], 12),
    ing("sugar", "sugar", Src::Staple(8), [0.98, 0.97, 0.95], 8),
    ing("spice mix", "spice mix", Src::Staple(15), [0.74, 0.34, 0.16], 15),
    // crops, ids as in `crate::crops`
    crop("wheat", [0.88, 0.76, 0.42], None),
    crop("barley", [0.84, 0.74, 0.48], None),
    crop("corn", [0.98, 0.84, 0.30], Some(14)),
    crop("potato", [0.86, 0.76, 0.52], Some(10)),
    crop("carrot", [0.96, 0.52, 0.16], Some(10)),
    crop("cabbage", [0.62, 0.80, 0.46], None),
    crop("pumpkin", [0.96, 0.58, 0.14], None),
    crop("tomato", [0.90, 0.20, 0.14], Some(12)),
    crop("beans", [0.58, 0.32, 0.20], None),
    crop("turnip", [0.90, 0.86, 0.80], None),
    crop("onion", [0.90, 0.82, 0.64], Some(8)),
    crop("beet", [0.56, 0.10, 0.22], None),
    crop("lettuce", [0.52, 0.80, 0.36], None),
    crop("peas", [0.46, 0.74, 0.30], None),
    crop("rice", [0.96, 0.95, 0.90], Some(10)),
    crop("strawberry", [0.92, 0.16, 0.20], None),
    crop("melon", [0.70, 0.88, 0.46], None),
    crop("pepper", [0.86, 0.18, 0.10], None),
    crop("leek", [0.70, 0.86, 0.56], None),
    crop("oats", [0.88, 0.82, 0.60], None),
    crop("rye", [0.62, 0.54, 0.38], None),
    crop("millet", [0.80, 0.62, 0.30], None),
    crop("chickpea", [0.86, 0.74, 0.50], None),
    crop("radish", [0.88, 0.26, 0.32], None),
    crop("garlic", [0.92, 0.90, 0.84], None),
    crop("kale", [0.24, 0.40, 0.30], None),
    crop("sunflower", [0.36, 0.30, 0.22], None),
    crop("eggs", [0.98, 0.86, 0.40], Some(16)),
    crop("milk", [0.98, 0.98, 0.96], Some(12)),
];

pub fn ing_by(id: &str) -> Option<&'static Ing> {
    INGS.iter().find(|i| i.id == id)
}

/// Fish that can go in a pan at all.
pub fn edible(f: &FishDef) -> bool {
    !f.unique && !f.joke && !f.fossilized
}

fn fresh(f: &FishDef) -> bool {
    f.waters.iter().any(|w| matches!(w.as_str(), "pond" | "lake" | "river" | "puddle"))
}

pub fn in_class(f: &FishDef, c: Class) -> bool {
    edible(f)
        && match c {
            Class::Panfish => fresh(f) && f.difficulty <= 3,
            Class::Freshwater => fresh(f),
            Class::Sea => f.waters.iter().any(|w| w == "ocean"),
            Class::Trophy => f.difficulty >= 5,
        }
}

/// Whether one fish satisfies an ingredient.
pub fn fish_fits(i: &Ing, f: &FishDef) -> bool {
    match i.src {
        Src::Fish(c) => in_class(f, c),
        Src::Species(n) => edible(f) && f.name.eq_ignore_ascii_case(n),
        _ => false,
    }
}

/// Wild ingredients foraging can turn up, by what was searched and the
/// biome. `forage` is the forage action's verb family.
pub fn forage_finds(tree: bool, flower: bool, biome: crate::world::Biome) -> &'static [(&'static str, f32)] {
    use crate::world::Biome as B;
    match (tree, flower, biome) {
        (_, true, _) => &[("wild herbs", 3.0), ("wild berries", 1.0), ("honeycomb", 0.3)],
        (true, _, B::Forest) => &[("mushrooms", 3.0), ("hazelnuts", 2.0), ("honeycomb", 0.6), ("wild garlic", 1.0)],
        (true, _, B::Swamp) => &[("mushrooms", 3.0), ("wild garlic", 1.5), ("wild herbs", 1.0)],
        (true, _, _) => &[("hazelnuts", 2.0), ("wild berries", 2.0), ("mushrooms", 1.0), ("wild herbs", 1.0)],
        (false, _, B::Desert) => &[("wild herbs", 1.0)],
        (false, _, _) => &[("wild garlic", 1.0), ("wild herbs", 1.0), ("seaweed", 0.6)],
    }
}

// ---- the step kit ----------------------------------------------------

/// One hands-on step. The kitchen tier decides which exist.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    /// A fish on a stick: turn it before the down side burns, lift it
    /// when both sides are golden.
    Roast,
    /// Keep the fire's heat in a band by fanning.
    Fan,
    /// Cut on the mark as the knife sweeps: `n` cuts.
    Chop(u8),
    /// Circle the mouse round the pot: `revs` turns in the sweet spot.
    Stir(u8),
    /// Hold to pour, let go on the line.
    Pour,
    /// Pan-fry `n` pieces: flip each at golden, plate it at golden.
    Flip(u8),
    /// Shake seasoning in, stop in the band.
    Season,
    /// Mash in rhythm (the build tempo model).
    Mash,
    /// Knead: alternate A and D in rhythm.
    Knead,
    /// Pull it from the oven at golden.
    Bake,
}

impl Step {
    /// Lowest kitchen tier that has the tools for it.
    pub fn tier(self) -> u8 {
        match self {
            Step::Roast | Step::Fan => 1,
            Step::Chop(_) | Step::Stir(_) | Step::Pour => 2,
            Step::Flip(_) | Step::Season | Step::Mash => 3,
            Step::Knead | Step::Bake => 4,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Step::Roast => "roast",
            Step::Fan => "fan the fire",
            Step::Chop(_) => "chop",
            Step::Stir(_) => "stir",
            Step::Pour => "pour",
            Step::Flip(_) => "fry and flip",
            Step::Season => "season",
            Step::Mash => "mash",
            Step::Knead => "knead",
            Step::Bake => "bake",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Step::Roast => "space/click: turn it; again when both sides are golden to lift it",
            Step::Fan => "tap space/click (or A) to fan; keep the heat in the band",
            Step::Chop(_) => "click (or space) as the knife crosses each mark",
            Step::Stir(_) => "circle the mouse round the pot (or tap A/D or left/right in turn), steady: not too slow, not too fast",
            Step::Pour => "hold click/space to pour, let go on the line",
            Step::Flip(_) => "space/click: flip at golden, again to plate it",
            Step::Season => "click/space to shake; stop inside the band",
            Step::Mash => "mash A in a steady rhythm",
            Step::Knead => "A D A D: push and fold, in rhythm",
            Step::Bake => "space/click: pull it out when it is golden",
        }
    }

    fn vessel(self) -> Vessel {
        match self {
            Step::Roast | Step::Fan => Vessel::Spit,
            Step::Chop(_) | Step::Knead => Vessel::Board,
            Step::Stir(_) | Step::Pour | Step::Mash => Vessel::Pot,
            Step::Flip(_) | Step::Season => Vessel::Pan,
            Step::Bake => Vessel::Oven,
        }
    }

    fn pose(self) -> Pose {
        match self {
            Step::Roast => Pose::Roast,
            Step::Fan => Pose::Fan,
            Step::Chop(_) => Pose::Chop,
            Step::Stir(_) => Pose::Stir,
            Step::Pour => Pose::Pour,
            Step::Flip(_) => Pose::Flip,
            Step::Season => Pose::Shake,
            Step::Mash => Pose::Mash,
            Step::Knead => Pose::Knead,
            Step::Bake => Pose::Crouch,
        }
    }
}

// ---- recipes ---------------------------------------------------------

#[derive(Clone, Copy, Debug)]
pub struct Recipe {
    /// Stable id. The first twenty are the old cookbook's.
    pub id: &'static str,
    pub name: &'static str,
    /// Kitchen tier needed: 1 campfire, 2 pot, 3 field kitchen, 4 oven.
    pub tier: u8,
    pub ings: &'static [(&'static str, u32)],
    pub steps: &'static [Step],
    /// Stat it boosts (`effects::Stat::key`), percent (flat points for
    /// `stamina_max`) and game hours, all at the Hearty grade.
    pub stat: &'static str,
    pub pct: f32,
    pub hours: f32,
    /// Stamina restored on eating, at Hearty.
    pub stamina: f32,
    pub blurb: &'static str,
}

use Step::*;

macro_rules! r {
    ($id:expr, $name:expr, $tier:expr, [$($i:expr => $n:expr),*], [$($s:expr),*], $stat:expr, $pct:expr, $h:expr, $st:expr, $b:expr) => {
        Recipe { id: $id, name: $name, tier: $tier, ings: &[$(($i, $n)),*], steps: &[$($s),*], stat: $stat, pct: $pct, hours: $h, stamina: $st, blurb: $b }
    };
}

pub const RECIPES: &[Recipe] = &[
    // The old cookbook, re-tiered. Order kept: save migration maps old
    // indices onto these ids.
    r!("carp-stew", "Carp Stew", 2, ["common carp" => 2, "onion" => 1], [Chop(3), Stir(4)], "sell", 6.0, 1.5, 50.0, "Pond carp slow-simmered with onion; fat pools on the surface."),
    r!("bluegill-fry", "Bluegill Fry", 3, ["bluegill" => 3, "cooking oil" => 1, "flour" => 1], [Season, Flip(3)], "bite", 8.0, 2.0, 50.0, "Three bluegills dusted and fried until the tails crackle."),
    r!("trout-soup", "Rainbow Trout Soup", 2, ["rainbow trout" => 2, "wild herbs" => 1], [Chop(2), Pour, Stir(3)], "sell", 6.0, 1.5, 60.0, "Rainbow trout in a clear river broth; the fish brings the colour."),
    r!("salmon-bowl", "Salmon Roe Bowl", 2, ["chinook salmon" => 1, "sockeye salmon" => 1, "rice" => 1], [Pour, Stir(3), Chop(3)], "sell", 8.0, 2.0, 80.0, "Twin-salmon roe over rice; crunchy in a boba way."),
    r!("catfish-stew", "Catfish Stew", 2, ["channel catfish" => 2, "potato" => 1], [Chop(4), Stir(5)], "stamina_regen", 10.0, 1.5, 70.0, "Slow-simmered with flakes of fried skin and potato."),
    r!("pike-grill", "Northern Pike Grill", 1, ["northern pike" => 1], [Fan, Roast], "bite", 5.0, 1.5, 60.0, "Charred black lines; the skin comes off cleanly."),
    r!("perch-platter", "Yellow Perch Platter", 3, ["yellow perch" => 3, "lettuce" => 1], [Flip(3), Season], "fish_speed", 8.0, 2.0, 55.0, "Laid on lettuce, the whole fish tender and charred."),
    r!("sturgeon-roast", "Sturgeon Roast", 4, ["lake sturgeon" => 1, "butter" => 1, "wild herbs" => 1], [Season, Bake], "rare", 10.0, 3.0, 130.0, "Evenly roasted, golden brown, basted twice."),
    r!("tuna-steak", "Yellowfin Tuna Steak", 3, ["yellowfin tuna" => 1, "salt" => 1, "spice mix" => 1], [Season, Flip(1)], "sell", 10.0, 2.0, 110.0, "Seared outside, magenta within."),
    r!("mahi-tacos", "Mahi-Mahi Tacos", 3, ["mahi-mahi" => 2, "flour" => 1, "tomato" => 1, "onion" => 1], [Chop(4), Flip(2), Season], "walk", 8.0, 2.0, 90.0, "Diced mahi in griddled wraps, with absurdly spicy flakes."),
    r!("snapper-bake", "Whole Snapper Bake", 4, ["red snapper" => 1, "wild herbs" => 1, "cooking oil" => 1], [Chop(3), Bake], "sell", 11.0, 3.0, 85.0, "So soft you cannot tell it is solid. Somehow pleasant."),
    r!("anchovy-toast", "Anchovy Toast", 4, ["anchovy" => 5, "flour" => 1, "butter" => 1], [Knead, Bake], "xp", 8.0, 2.5, 40.0, "Fresh camp bread under a row of salty little fish."),
    r!("eel-pie", "American Eel Pie", 4, ["american eel" => 2, "flour" => 1, "butter" => 1], [Chop(4), Knead, Bake], "luck", 6.0, 3.0, 75.0, "Slightly sweet; the eel is firm and the crust is not."),
    r!("cod-and-chips", "Cod and Chips", 3, ["atlantic cod" => 1, "pollock" => 1, "potato" => 1, "cooking oil" => 1], [Chop(5), Flip(2), Season], "stamina_regen", 14.0, 2.0, 70.0, "Proper chippy eats, a long way from any chippy."),
    r!("halibut-roast", "Halibut Roast", 4, ["pacific halibut" => 1, "butter" => 1, "wild garlic" => 1], [Season, Bake], "sell", 12.0, 3.0, 125.0, "A golden crust over white flakes. Remove the fins this time."),
    r!("carpaccio", "Tuna Carpaccio", 3, ["bluefin tuna" => 1, "cooking oil" => 1, "salt" => 1], [Chop(6), Season], "luck", 6.0, 2.0, 100.0, "Raw, and supposed to be. Sliced so thin the light gets through."),
    r!("smoked-salmon", "Smoked Salmon Plate", 4, ["atlantic salmon" => 1, "coho salmon" => 1, "salt" => 1], [Fan, Bake], "bite", 12.0, 3.0, 100.0, "Cold-smoked on the oven's smoke shelf. Tastes like the sea and a bonfire."),
    r!("char-grill", "Arctic Char Grill", 1, ["arctic char" => 1], [Fan, Roast], "sell", 4.0, 1.5, 70.0, "An arctic fish over a fire. Eat the contradiction."),
    r!("ghost-broth", "Ghost Broth", 2, ["wraith herring" => 3, "salt" => 1], [Pour, Stir(6)], "luck", 8.0, 2.0, 100.0, "A stew of ectoplasm, essentially. You cooked off all meat and bone."),
    r!("fog-stew", "Fog-Sea Stew", 2, ["fog-wraith eel" => 1, "spectral tuna" => 1, "wild herbs" => 1], [Chop(3), Stir(6)], "luck", 12.0, 2.0, 160.0, "There is just some steam left in the bowl. Inhale it, I guess."),
    // tier 1: campfire
    r!("stick-panfish", "Stick-Roast Panfish", 1, ["panfish" => 1], [Roast], "bite", 4.0, 1.0, 20.0, "A small fish on a green stick. The first meal of every camp."),
    r!("ember-trout", "Ember-Roast River Fish", 1, ["freshwater" => 1], [Fan, Roast], "fish_speed", 4.0, 1.0, 30.0, "Rolled in the edge of the embers until the skin blisters."),
    r!("salt-crust-sea", "Salt-Crust Sea Fish", 1, ["sea" => 1, "salt" => 1], [Fan, Roast], "sell", 3.0, 1.5, 30.0, "Packed in salt, cracked open at the fire like a parcel."),
    r!("spit-trophy", "Spit-Roast Trophy", 1, ["trophy" => 1], [Fan, Roast, Roast], "rare", 4.0, 2.0, 70.0, "A fish too big for one stick, turned slow on two."),
    r!("herb-skewer", "Herb Skewers", 1, ["panfish" => 2, "wild herbs" => 1], [Roast], "xp", 5.0, 1.0, 30.0, "Fish chunks threaded between sprigs; smells like a meadow on fire."),
    r!("mushroom-skewer", "Mushroom Skewers", 1, ["mushrooms" => 2, "wild garlic" => 1], [Roast], "stamina_regen", 8.0, 1.0, 25.0, "Caps and cloves, charred at the edges and soft in the middle."),
    r!("hedgerow-skewer", "Hedgerow Skewer", 1, ["freshwater" => 1, "mushrooms" => 1, "wild herbs" => 1], [Fan, Roast], "luck", 3.0, 1.5, 35.0, "Whatever the hedge and the river gave you, on one stick."),
    r!("ember-potatoes", "Ember Potatoes", 1, ["potato" => 2, "salt" => 1], [Fan, Roast], "stamina_max", 10.0, 2.0, 35.0, "Buried in the coals, dug out black, split open white."),
    r!("charred-corn", "Charred Corn", 1, ["corn" => 2, "butter" => 1], [Roast], "walk", 4.0, 1.0, 30.0, "Husks blackened, kernels sweet, butter everywhere."),
    r!("toasted-hazelnuts", "Toasted Hazelnuts", 1, ["hazelnuts" => 3], [Fan], "chop", 5.0, 1.0, 15.0, "Shaken over the fire in your hat. Wash the hat."),
    r!("berry-toast", "Fire-Blistered Berries", 1, ["wild berries" => 3], [Fan, Roast], "luck", 2.0, 1.0, 15.0, "Berries on a stick until they pop. Mind your chin."),
    r!("seaweed-crisp", "Seaweed Crisps", 1, ["seaweed" => 2, "salt" => 1], [Fan], "wood", 5.0, 1.0, 15.0, "Dried by the fire until they snap like paper."),
    // tier 2: cooking pot
    r!("fishers-chowder", "Fisher's Chowder", 2, ["freshwater" => 2, "potato" => 1, "milk" => 1], [Chop(3), Pour, Stir(5)], "fish_speed", 7.0, 1.5, 60.0, "Thick, pale and full of things you caught yourself."),
    r!("harbour-chowder", "Harbour Chowder", 2, ["sea" => 2, "onion" => 1, "milk" => 1], [Chop(3), Stir(5)], "sell", 6.0, 1.5, 60.0, "Sea fish and onion in cream. Tastes of a pier at dusk."),
    r!("mushroom-soup", "Wild Mushroom Soup", 2, ["mushrooms" => 3, "wild garlic" => 1, "butter" => 1], [Chop(4), Stir(4)], "stamina_regen", 12.0, 1.5, 45.0, "Earthy and brown and better than it looks."),
    r!("berry-compote", "Hedge Berry Compote", 2, ["wild berries" => 3, "sugar" => 1], [Pour, Stir(4)], "luck", 4.0, 2.0, 30.0, "Stewed down to a jam you eat with a spoon, straight from the pot."),
    r!("root-stew", "Root Stew", 2, ["carrot" => 1, "turnip" => 1, "potato" => 1, "salt" => 1], [Chop(5), Stir(5)], "stamina_max", 15.0, 2.0, 55.0, "Every root in the field, cut into the same size of lump."),
    r!("fireside-beans", "Fireside Beans", 2, ["beans" => 2, "tomato" => 1], [Fan, Pour, Stir(4)], "mine", 8.0, 1.5, 50.0, "Beans in red sauce. The traditional fuel of people who dig."),
    r!("morning-congee", "Morning Congee", 2, ["rice" => 1, "panfish" => 1, "wild herbs" => 1], [Pour, Stir(6)], "xp", 7.0, 1.5, 45.0, "Rice cooked to silk with a little fish. Eaten at dawn, ideally."),
    r!("kelp-broth", "Kelp Broth", 2, ["seaweed" => 2, "sea" => 1], [Chop(2), Pour, Stir(3)], "bite", 6.0, 1.5, 40.0, "Green, briny and supposedly very good for you."),
    r!("pea-soup", "Split Pea Soup", 2, ["peas" => 2, "leek" => 1], [Chop(3), Stir(5)], "wood", 8.0, 1.5, 45.0, "Thick enough to stand the ladle in. Woodcutters swear by it."),
    r!("pumpkin-soup", "Pumpkin Soup", 2, ["pumpkin" => 1, "onion" => 1, "butter" => 1], [Chop(4), Stir(4), Pour], "luck", 5.0, 2.0, 50.0, "Orange as the season it comes from."),
    // tier 3: field kitchen
    r!("panfish-cakes", "Panfish Cakes", 3, ["panfish" => 2, "potato" => 1, "flour" => 1], [Mash, Flip(3)], "double", 6.0, 2.0, 55.0, "Mashed, shaped and fried; crisp outside, soft in."),
    r!("griddled-sea", "Griddled Sea Fish", 3, ["sea" => 1, "butter" => 1, "wild herbs" => 1], [Season, Flip(1)], "rare", 7.0, 2.0, 50.0, "Butter-basted on the griddle, herbs pressed into the skin."),
    r!("garlic-mushrooms", "Garlic Mushrooms", 3, ["mushrooms" => 2, "wild garlic" => 1, "cooking oil" => 1], [Chop(3), Flip(2), Season], "chop", 9.0, 2.0, 40.0, "Sizzled until they squeak."),
    r!("smashed-potatoes", "Smashed Potatoes", 3, ["potato" => 2, "butter" => 1, "salt" => 1], [Mash, Season], "stamina_max", 20.0, 2.0, 55.0, "Smashed flat, crisped at the edges, buttered without restraint."),
    r!("field-omelette", "Field Omelette", 3, ["eggs" => 2, "mushrooms" => 1, "wild herbs" => 1], [Chop(3), Pour, Flip(1)], "xp", 9.0, 2.0, 50.0, "Folded over itself in one confident flip."),
    r!("griddle-pancakes", "Griddle Pancakes", 3, ["flour" => 1, "eggs" => 1, "milk" => 1, "wild berries" => 1], [Pour, Flip(3)], "walk", 7.0, 2.0, 50.0, "A short stack with berries bleeding purple into them."),
    r!("camp-fried-rice", "Camp Fried Rice", 3, ["rice" => 1, "eggs" => 1, "peas" => 1, "cooking oil" => 1], [Chop(2), Flip(2), Season], "luck", 6.0, 2.0, 60.0, "Tossed on the griddle until every grain is its own thing."),
    r!("pepper-fish", "Blistered Pepper Fish", 3, ["freshwater" => 1, "pepper" => 1, "cooking oil" => 1], [Chop(3), Flip(1), Season], "bite", 9.0, 2.0, 50.0, "Peppers blistered black, fish laid on top to steam in them."),
    // tier 4: camp oven and smoke shelf
    r!("camp-loaf", "Camp Loaf", 4, ["flour" => 2, "salt" => 1], [Knead, Bake], "stamina_regen", 16.0, 3.0, 50.0, "A round loaf with a crust you can knock on."),
    r!("fishers-pie", "Fisher's Pie", 4, ["freshwater" => 2, "potato" => 2, "milk" => 1], [Chop(3), Mash, Bake], "fish_speed", 12.0, 3.0, 100.0, "Fish in sauce under a mashed potato lid, browned in the dome."),
    r!("hedgerow-pie", "Hedgerow Pie", 4, ["wild berries" => 3, "flour" => 1, "butter" => 1, "sugar" => 1], [Knead, Bake], "luck", 8.0, 3.0, 60.0, "Purple filling escaping through every gap in the lattice."),
    r!("smoked-panfish", "Smoke-Shelf Panfish", 4, ["panfish" => 3, "salt" => 1], [Fan, Bake], "sell", 10.0, 3.0, 50.0, "Hung on the smoke shelf overnight. Keeps for a voyage."),
    r!("honey-cake", "Honey Cake", 4, ["flour" => 1, "honeycomb" => 1, "eggs" => 1], [Knead, Bake], "xp", 12.0, 3.0, 60.0, "Dense, golden and slightly sticky to the fingers."),
    r!("pumpkin-pie", "Pumpkin Pie", 4, ["pumpkin" => 1, "flour" => 1, "sugar" => 1, "eggs" => 1], [Mash, Knead, Bake], "wood", 12.0, 3.0, 70.0, "Spiced and set, with a crust that needed patience."),
    r!("stuffed-trophy", "Stuffed Trophy Bake", 4, ["trophy" => 1, "wild herbs" => 1, "onion" => 1, "butter" => 1], [Chop(4), Season, Bake], "rare", 14.0, 3.0, 140.0, "Your best catch, stuffed with herbs and baked whole. A feast for one."),
    r!("harbour-pie", "Harbour Pie", 4, ["sea" => 2, "leek" => 1, "flour" => 1, "butter" => 1], [Chop(3), Stir(3), Knead, Bake], "sell", 13.0, 3.0, 110.0, "Sea fish and leek under a crimped lid. Sailors would trade a map for it."),
    // farm crops, appended so saved cook counts keep their places
    r!("oat-porridge", "Farmhouse Porridge", 2, ["oats" => 2, "milk" => 1, "honeycomb" => 1], [Pour, Stir(4)], "stamina_regen", 10.0, 1.5, 40.0, "Oats from a town store, stirred until the spoon stands up."),
    r!("kale-and-garlic", "Kale and Garlic Greens", 3, ["kale" => 2, "garlic" => 1, "cooking oil" => 1], [Chop(3), Flip(1), Season], "chop", 8.0, 2.0, 40.0, "Dark leaves wilted down with a lot of garlic."),
    r!("rye-loaf", "Rye Loaf", 4, ["rye" => 2, "salt" => 1], [Knead, Bake], "wood", 14.0, 3.0, 55.0, "Dense, sour and dark. It keeps a woodcutter going till dusk."),
];

/// The old cookbook's ids by its index, for save migration.
pub const LEGACY: [&str; 20] = [
    "carp-stew", "bluegill-fry", "trout-soup", "salmon-bowl", "catfish-stew", "pike-grill", "perch-platter",
    "sturgeon-roast", "tuna-steak", "mahi-tacos", "snapper-bake", "anchovy-toast", "eel-pie", "cod-and-chips",
    "halibut-roast", "carpaccio", "smoked-salmon", "char-grill", "ghost-broth", "fog-stew",
];

pub fn recipe(id: &str) -> Option<&'static Recipe> {
    RECIPES.iter().find(|r| r.id == id)
}

pub fn index_of(id: &str) -> Option<usize> {
    RECIPES.iter().position(|r| r.id == id)
}

/// Whether a recipe uses a fish (named or by family).
pub fn uses_fish(r: &Recipe, f: &FishDef) -> bool {
    r.ings.iter().any(|(id, _)| ing_by(id).is_some_and(|i| fish_fits(i, f)))
}

/// Whether a recipe names this species (not just its family): what
/// discovers a recipe when the fish is first caught.
pub fn names_fish(r: &Recipe, f: &FishDef) -> bool {
    r.ings.iter().any(|(id, _)| ing_by(id).is_some_and(|i| matches!(i.src, Src::Species(_)) && fish_fits(i, f)))
}

/// Base sell value of a dish at the Hearty grade.
pub fn base_value(r: &Recipe) -> u64 {
    let raw: u64 = r
        .ings
        .iter()
        .map(|(id, n)| {
            let v = ing_by(id).map(|i| i.value).unwrap_or(5);
            let v = if v == 0 {
                crate::fishlist::fish().iter().find(|f| f.name.eq_ignore_ascii_case(id)).map(|f| f.sell_price()).unwrap_or(30)
            } else {
                v
            };
            v * *n as u64
        })
        .sum();
    raw * (14 + 2 * r.tier as u64) / 10
}

/// Mixed colour of a recipe's ingredients, for the pot.
pub fn colour(r: &Recipe) -> [f32; 3] {
    let mut c = [0.0; 3];
    let mut w = 0.0;
    for (id, n) in r.ings {
        if let Some(i) = ing_by(id) {
            for k in 0..3 {
                c[k] += i.rgb[k] * *n as f32;
            }
            w += *n as f32;
        }
    }
    if w == 0.0 {
        return [0.7, 0.6, 0.5];
    }
    c.map(|v| v / w)
}

// ---- grading ---------------------------------------------------------

pub struct Grade {
    pub name: &'static str,
    /// Lowest average step score that earns it.
    pub at: f32,
    /// Scales buff strength, stamina and sell value.
    pub mult: f32,
}

pub const GRADES: [Grade; 5] = [
    Grade { name: "Scorched", at: 0.0, mult: 0.5 },
    Grade { name: "Homely", at: 0.30, mult: 0.8 },
    Grade { name: "Hearty", at: 0.52, mult: 1.0 },
    Grade { name: "Golden", at: 0.72, mult: 1.25 },
    Grade { name: "Masterwork", at: 0.88, mult: 1.6 },
];

pub fn grade_for(score: f32) -> u8 {
    GRADES.iter().rposition(|g| score >= g.at).unwrap_or(0) as u8
}

// ---- input -----------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Input {
    /// Space press or a left click.
    Act,
    /// Space or the mouse button let go.
    Release,
    /// A letter key pressed.
    Key(char),
    /// A letter key repeating while held.
    Repeat(char),
    /// Pointer position, output pixels.
    Motion(f32, f32),
}

/// Angle swept round a pivot, from pointer samples that may be sparse
/// and as coarse as terminal cells. Unwraps across the +-PI seam and
/// ignores samples too near the pivot to have a direction, and jumps of
/// more than 0.8 PI, whose direction is a guess.
#[derive(Clone, Debug, Default)]
pub struct Sweep {
    pub pivot: (f32, f32),
    /// Samples nearer than this are ignored.
    pub dead: f32,
    last: Option<f32>,
    /// Signed radians swept.
    pub total: f32,
}

impl Sweep {
    pub fn new(pivot: (f32, f32), dead: f32) -> Self {
        Sweep { pivot, dead, ..Default::default() }
    }

    pub fn feed(&mut self, x: f32, y: f32) {
        let (dx, dy) = (x - self.pivot.0, y - self.pivot.1);
        if dx * dx + dy * dy < self.dead * self.dead {
            return;
        }
        let a = dy.atan2(dx);
        if let Some(l) = self.last {
            let mut d = a - l;
            while d > PI {
                d -= TAU;
            }
            while d <= -PI {
                d += TAU;
            }
            if d.abs() <= 0.8 * PI {
                self.total += d;
            }
        }
        self.last = Some(a);
    }

    pub fn revs(&self) -> f32 {
        self.total.abs() / TAU
    }
}

fn hash01(seed: u32, k: u32) -> f32 {
    let mut h = seed ^ k.wrapping_mul(0x9E37_79B9);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    (h & 0xFFFF) as f32 / 65535.0
}

/// Score a value against a band: 1 inside, falling to 0 `soft` outside.
pub fn band_score(v: f32, lo: f32, hi: f32, soft: f32) -> f32 {
    if v < lo {
        (1.0 - (lo - v) / soft).clamp(0.0, 1.0)
    } else if v > hi {
        (1.0 - (v - hi) / soft).clamp(0.0, 1.0)
    } else {
        1.0
    }
}

// ---- step state ------------------------------------------------------

/// Roast and Flip: something with two sides over heat.
#[derive(Clone, Debug)]
pub struct Turn {
    pub sides: [f32; 2],
    /// Side facing the heat.
    pub down: usize,
    pub heat: f32,
    rate: f32,
    pub lo: f32,
    pub hi: f32,
    burn: f32,
    /// Shown turn angle, eased toward `down * PI`.
    pub angle: f32,
    pieces: u8,
    scores: Vec<f32>,
    t: f32,
    per: f32,
}

impl Turn {
    fn new(rate: f32, pieces: u8, heat: f32, lo: f32, hi: f32, per: f32) -> Self {
        Turn { sides: [0.0; 2], down: 0, heat, rate, lo, hi, burn: 1.35, angle: 0.0, pieces, scores: Vec::new(), t: 0.0, per }
    }

    fn side(&self, d: f32) -> f32 {
        if d < self.lo {
            0.75 * (d / self.lo).powi(2)
        } else if d <= self.hi {
            1.0
        } else {
            0.8 * (1.0 - (d - self.hi) / (self.burn - self.hi)).clamp(0.0, 1.0)
        }
    }

    fn plate(&mut self) {
        let s = (self.side(self.sides[0]) + self.side(self.sides[1])) * 0.5;
        self.scores.push(s);
        self.sides = [0.0; 2];
        self.down = 0;
        self.t = 0.0;
    }

    fn act(&mut self) {
        if self.sides.iter().all(|&d| d >= self.lo) {
            self.plate();
        } else {
            self.down ^= 1;
        }
    }

    fn tick(&mut self, dt: f32) -> bool {
        self.t += dt;
        let flick = 0.85 + 0.3 * (self.t * 1.7).sin().abs();
        self.sides[self.down] += self.rate * self.heat * flick * dt;
        self.sides[self.down ^ 1] += self.rate * 0.06 * dt;
        let goal = self.down as f32 * PI;
        self.angle += (goal - self.angle) * (1.0 - (-dt * 12.0).exp());
        if self.sides[self.down] >= self.burn || self.t > self.per {
            self.plate();
        }
        self.scores.len() as u8 >= self.pieces
    }

    fn score(&self) -> f32 {
        self.scores.iter().sum::<f32>() / self.pieces.max(1) as f32
    }
}

#[derive(Clone, Debug)]
pub struct Fan {
    pub heat: f32,
    pub lo: f32,
    pub hi: f32,
    good: f32,
    t: f32,
    dur: f32,
}

impl Fan {
    fn act(&mut self) {
        self.heat = (self.heat + 0.10).min(1.1);
    }
    fn tick(&mut self, dt: f32) -> bool {
        self.t += dt;
        self.heat = (self.heat - 0.20 * dt).max(0.0);
        self.good += band_score(self.heat, self.lo, self.hi, 0.18) * dt;
        self.t >= self.dur
    }
    fn score(&self) -> f32 {
        (self.good / self.dur).clamp(0.0, 1.0)
    }
}

#[derive(Clone, Debug)]
pub struct Chop {
    pub n: u8,
    pub cuts: Vec<f32>,
    t: f32,
    since: f32,
    period: f32,
}

impl Chop {
    /// Where the knife is across the ingredient, 0..1.
    pub fn knife(&self) -> f32 {
        0.5 - 0.5 * (TAU * self.t / self.period).cos()
    }
    /// Where the next cut should land.
    pub fn mark(&self) -> f32 {
        (self.cuts.len() as f32 + 1.0) / (self.n as f32 + 1.0)
    }
    fn act(&mut self) {
        let e = (self.knife() - self.mark()).abs();
        let s = if e < 0.05 {
            1.0
        } else if e < 0.12 {
            0.7
        } else {
            0.35
        };
        self.cuts.push(s);
        self.since = 0.0;
    }
    fn tick(&mut self, dt: f32) -> bool {
        self.t += dt;
        self.since += dt;
        if self.since > 4.0 {
            self.cuts.push(0.0);
            self.since = 0.0;
        }
        self.cuts.len() as u8 >= self.n
    }
    fn score(&self) -> f32 {
        self.cuts.iter().sum::<f32>() / self.n.max(1) as f32
    }
}

/// Sweet spot for stirring, turns a second.
pub const STIR_LO: f32 = 0.6;
pub const STIR_HI: f32 = 1.5;

#[derive(Clone, Debug)]
pub struct Stir {
    pub need: f32,
    pub sweep: Sweep,
    /// Smoothed turns per second.
    pub rate: f32,
    prev: f32,
    good: f32,
    t: f32,
    limit: f32,
    /// Keyboard stirring: the last of A/D (or the arrows) tapped.
    last_key: Option<char>,
}

/// A keyboard stir: each tap of the other key of A/D (or left/right)
/// turns the spoon a quarter round, so 2.4 to 6 alternating taps a
/// second is the sweet spot. The same key twice does nothing.
pub const STIR_KEY_TURN: f32 = TAU / 4.0;

impl Stir {
    fn key(&mut self, c: char) {
        if !matches!(c, 'a' | 'd') {
            return;
        }
        if self.last_key.is_some_and(|l| l != c) {
            self.sweep.total += STIR_KEY_TURN;
        }
        self.last_key = Some(c);
    }

    fn tick(&mut self, dt: f32) -> bool {
        self.t += dt;
        let r = self.sweep.revs();
        let inst = ((r - self.prev) / dt.max(1e-3)).max(0.0);
        self.prev = r;
        self.rate += (inst - self.rate) * (1.0 - (-dt / 0.35).exp());
        self.good += stir_score(self.rate) * dt;
        r >= self.need || self.t >= self.limit
    }
    fn score(&self) -> f32 {
        // Over the time a perfect stir would have taken, at least.
        (self.good / self.t.max(self.need / 1.0)).clamp(0.0, 1.0)
    }
}

/// How good a stirring speed is: 1 in the sweet spot; too slow catches
/// on the bottom, too fast slops over.
pub fn stir_score(rate: f32) -> f32 {
    if rate < STIR_LO {
        ((rate - 0.2) / (STIR_LO - 0.2)).clamp(0.0, 1.0)
    } else if rate <= STIR_HI {
        1.0
    } else {
        (1.0 - (rate - STIR_HI) / 1.0).clamp(0.0, 1.0)
    }
}

#[derive(Clone, Debug)]
pub struct Pour {
    pub level: f32,
    pub lo: f32,
    pub hi: f32,
    pub pouring: bool,
    ended: bool,
    t: f32,
}

impl Pour {
    fn act(&mut self) {
        // A second press with no release in between: the terminal does
        // not report releases, so presses toggle.
        if self.pouring {
            self.release();
        } else {
            self.pouring = true;
        }
    }
    fn release(&mut self) {
        if self.pouring {
            self.pouring = false;
            if self.level > 0.05 {
                self.ended = true;
            }
        }
    }
    fn tick(&mut self, dt: f32) -> bool {
        self.t += dt;
        if self.pouring {
            self.level += 0.30 * dt;
        }
        if self.level >= 1.0 {
            self.ended = true;
        }
        self.ended || self.t > 9.0
    }
    fn score(&self) -> f32 {
        if self.level <= 0.05 {
            return 0.0;
        }
        band_score(self.level, self.lo, self.hi, 0.25)
    }
}

#[derive(Clone, Debug)]
pub struct Season {
    pub amount: f32,
    pub lo: f32,
    pub hi: f32,
    pinches: u32,
    idle: f32,
    t: f32,
    seed: u32,
}

impl Season {
    fn act(&mut self) {
        self.amount += 0.07 + 0.06 * hash01(self.seed, self.pinches);
        self.pinches += 1;
        self.idle = 0.0;
    }
    fn tick(&mut self, dt: f32) -> bool {
        self.t += dt;
        self.idle += dt;
        (self.pinches > 0 && self.idle > 1.5) || self.t > 7.0 || self.amount > 1.2
    }
    fn score(&self) -> f32 {
        if self.pinches == 0 {
            return 0.0;
        }
        band_score(self.amount, self.lo, self.hi, 0.3).max(0.1)
    }
}

/// Mash and Knead: the camp build's tempo model.
#[derive(Clone, Debug)]
pub struct Mash {
    pub tempo: Tempo,
    pub work: f32,
    pub need: f32,
    alt: bool,
    last: Option<char>,
    sum: f32,
    active: f32,
    t: f32,
    now: f64,
}

impl Mash {
    fn key(&mut self, c: char, repeat: bool) {
        let ok = if self.alt { matches!(c, 'a' | 'd') } else { c == 'a' };
        if !ok {
            return;
        }
        if repeat || (self.alt && self.last == Some(c)) {
            self.tempo.hold(self.now);
        } else {
            self.tempo.tap(self.now);
        }
        self.last = Some(c);
    }
    fn tick(&mut self, now: f64, dt: f32) -> bool {
        self.now = now;
        self.t += dt;
        self.tempo.tick(now, dt);
        if self.tempo.beats > 0 {
            self.active += dt;
            self.sum += self.tempo.pace * dt;
        }
        self.work += self.tempo.speed() * dt * 0.9;
        self.work >= self.need || self.t > 12.0
    }
    fn score(&self) -> f32 {
        (self.sum / self.active.max(self.need / 0.9)).clamp(0.0, 1.0)
    }
}

#[derive(Clone, Debug)]
pub struct Bake {
    pub done: f32,
    rate: f32,
    pub lo: f32,
    pub hi: f32,
    pulled: Option<f32>,
}

impl Bake {
    fn tick(&mut self, dt: f32) -> bool {
        if self.pulled.is_none() {
            self.done += self.rate * dt;
            if self.done >= 1.35 {
                self.pulled = Some(0.0);
            }
        }
        self.pulled.is_some()
    }
    fn score(&self) -> f32 {
        self.pulled.unwrap_or(0.0)
    }
}

#[derive(Clone, Debug)]
pub enum State {
    Turn(Turn),
    Fan(Fan),
    Chop(Chop),
    Stir(Stir),
    Pour(Pour),
    Season(Season),
    Mash(Mash),
    Bake(Bake),
}

fn start(step: Step, seed: u32, heat: f32) -> State {
    let j = |k| hash01(seed, k);
    match step {
        Step::Roast => State::Turn(Turn::new(0.17, 1, heat, 0.72, 1.0, 22.0)),
        Step::Flip(n) => State::Turn(Turn::new(0.30, n, heat, 0.70, 0.95, 10.0)),
        Step::Fan => State::Fan(Fan { heat: 0.45, lo: 0.55, hi: 0.80, good: 0.0, t: 0.0, dur: 5.0 }),
        Step::Chop(n) => State::Chop(Chop { n, cuts: Vec::new(), t: 0.0, since: 0.0, period: 1.3 + 0.3 * j(1) }),
        Step::Stir(r) => State::Stir(Stir { need: r as f32, sweep: Sweep::new((0.0, 0.0), 12.0), rate: 0.0, prev: 0.0, good: 0.0, t: 0.0, limit: 6.0 + 2.5 * r as f32, last_key: None }),
        Step::Pour => {
            let lo = 0.55 + 0.15 * j(2);
            State::Pour(Pour { level: 0.0, lo, hi: lo + 0.14, pouring: false, ended: false, t: 0.0 })
        }
        Step::Season => {
            let lo = 0.45 + 0.15 * j(3);
            State::Season(Season { amount: 0.0, lo, hi: lo + 0.18, pinches: 0, idle: 0.0, t: 0.0, seed })
        }
        Step::Mash | Step::Knead => State::Mash(Mash {
            tempo: Tempo::default(),
            work: 0.0,
            need: 3.0,
            alt: step == Step::Knead,
            last: None,
            sum: 0.0,
            active: 0.0,
            t: 0.0,
            now: 0.0,
        }),
        Step::Bake => State::Bake(Bake { done: 0.0, rate: 0.10 + 0.05 * j(4), lo: 0.80, hi: 1.0, pulled: None }),
    }
}

impl State {
    fn input(&mut self, i: Input, now: f64) {
        match (self, i) {
            (State::Turn(s), Input::Act) => s.act(),
            (State::Fan(s), Input::Act | Input::Key('a')) => s.act(),
            (State::Chop(s), Input::Act) => s.act(),
            (State::Stir(s), Input::Motion(x, y)) => s.sweep.feed(x, y),
            (State::Stir(s), Input::Key(c)) => s.key(c),
            (State::Pour(s), Input::Act) => s.act(),
            (State::Pour(s), Input::Release) => s.release(),
            (State::Season(s), Input::Act) => s.act(),
            (State::Mash(s), Input::Key(c)) => {
                s.now = now;
                s.key(c, false)
            }
            (State::Mash(s), Input::Repeat(c)) => {
                s.now = now;
                s.key(c, true)
            }
            (State::Bake(s), Input::Act) => {
                if s.pulled.is_none() {
                    s.pulled = Some(band_score(s.done, s.lo, s.hi, 0.35));
                }
            }
            _ => {}
        }
    }

    fn tick(&mut self, now: f64, dt: f32) -> bool {
        match self {
            State::Turn(s) => s.tick(dt),
            State::Fan(s) => s.tick(dt),
            State::Chop(s) => s.tick(dt),
            State::Stir(s) => s.tick(dt),
            State::Pour(s) => s.tick(dt),
            State::Season(s) => s.tick(dt),
            State::Mash(s) => s.tick(now, dt),
            State::Bake(s) => s.tick(dt),
        }
    }

    pub fn score(&self) -> f32 {
        match self {
            State::Turn(s) => s.score(),
            State::Fan(s) => s.score(),
            State::Chop(s) => s.score(),
            State::Stir(s) => s.score(),
            State::Pour(s) => s.score(),
            State::Season(s) => s.score(),
            State::Mash(s) => s.score(),
            State::Bake(s) => s.score(),
        }
    }

    /// The HUD meter: value, the band to keep it in, and progress 0..1.
    pub fn meter(&self) -> (f32, (f32, f32), f32) {
        match self {
            State::Turn(s) => (s.sides[s.down] / 1.35, (s.lo / 1.35, s.hi / 1.35), s.scores.len() as f32 / s.pieces as f32),
            State::Fan(s) => (s.heat / 1.1, (s.lo / 1.1, s.hi / 1.1), s.t / s.dur),
            State::Chop(s) => (s.knife(), (s.mark() - 0.05, s.mark() + 0.05), s.cuts.len() as f32 / s.n as f32),
            State::Stir(s) => ((s.rate / 2.5).min(1.0), (STIR_LO / 2.5, STIR_HI / 2.5), (s.sweep.revs() / s.need).min(1.0)),
            State::Pour(s) => (s.level, (s.lo, s.hi), s.level),
            State::Season(s) => ((s.amount / 1.2).min(1.0), (s.lo / 1.2, s.hi / 1.2), (s.amount / s.hi).min(1.0)),
            State::Mash(s) => (s.tempo.pace, (0.8, 1.0), (s.work / s.need).min(1.0)),
            State::Bake(s) => (s.done / 1.35, (s.lo / 1.35, s.hi / 1.35), (s.done / s.hi).min(1.0)),
        }
    }
}

/// Seconds between one step and the next.
pub const GAP: f32 = 0.45;
/// Seconds the finished dish is held up.
pub const REVEAL: f32 = 2.4;

/// A recipe being cooked, from the first step to the reveal.
#[derive(Clone, Debug)]
pub struct Run {
    pub recipe: &'static Recipe,
    pub i: usize,
    pub state: State,
    pub scores: Vec<f32>,
    /// Counts down between steps.
    pub gap: f32,
    pub reveal: f32,
    pub finished: bool,
    seed: u32,
    heat: f32,
    pub t: f32,
    /// Pointer pivot for stirring, output pixels.
    pub pivot: (f32, f32),
}

impl Run {
    pub fn new(recipe: &'static Recipe, seed: u32) -> Self {
        let heat = 0.8;
        Run { recipe, i: 0, state: start(recipe.steps[0], seed, heat), scores: Vec::new(), gap: GAP, reveal: 0.0, finished: false, seed, heat, t: 0.0, pivot: (0.0, 0.0) }
    }

    pub fn step(&self) -> Step {
        self.recipe.steps[self.i.min(self.recipe.steps.len() - 1)]
    }

    pub fn revealing(&self) -> bool {
        self.scores.len() == self.recipe.steps.len()
    }

    pub fn set_pivot(&mut self, p: (f32, f32)) {
        self.pivot = p;
        if let State::Stir(s) = &mut self.state {
            s.sweep.pivot = p;
        }
    }

    pub fn input(&mut self, i: Input, now: f64) {
        if self.gap > 0.0 || self.revealing() {
            return;
        }
        self.state.input(i, now);
    }

    pub fn tick(&mut self, now: f64, dt: f32) {
        self.t += dt;
        if self.finished {
            return;
        }
        if self.revealing() {
            self.reveal += dt;
            self.finished = self.reveal >= REVEAL;
            return;
        }
        if self.gap > 0.0 {
            self.gap -= dt;
            return;
        }
        if self.state.tick(now, dt) {
            let s = self.state.score();
            // A well kept fire carries into whatever cooks on it next.
            if let State::Fan(f) = &self.state {
                self.heat = 0.6 + 0.5 * f.score();
            }
            self.scores.push(s);
            self.i += 1;
            if let Some(&next) = self.recipe.steps.get(self.i) {
                self.state = start(next, self.seed.wrapping_add(self.i as u32 * 7919), self.heat);
                self.set_pivot(self.pivot);
                self.gap = GAP;
            }
        }
    }

    pub fn score(&self) -> f32 {
        if self.scores.is_empty() {
            return 0.0;
        }
        self.scores.iter().sum::<f32>() / self.recipe.steps.len() as f32
    }

    pub fn grade(&self) -> u8 {
        grade_for(self.score())
    }

    pub fn pose(&self) -> Pose {
        if self.revealing() {
            Pose::Idle
        } else {
            self.step().pose()
        }
    }

    /// What the renderer draws at the fire.
    pub fn show(&self) -> Cook {
        let food = colour(self.recipe);
        let done_steps = self.scores.len() as f32 / self.recipe.steps.len() as f32;
        let mut c = Cook { vessel: self.step().vessel(), food, heat: self.heat.min(1.0), ..Default::default() };
        // The pot's contents darken toward the dish as the steps go by.
        let brown = [food[0] * 0.75, food[1] * 0.58, food[2] * 0.40];
        let k = done_steps * 0.6;
        c.food = [0, 1, 2].map(|i| food[i] + (brown[i] - food[i]) * k);
        c.level = 0.35 + 0.4 * done_steps;
        c.steam = 0.3 + 0.5 * done_steps;
        if self.revealing() {
            c.reveal = Some((c.food, (self.reveal / REVEAL).min(1.0)));
            c.steam = 1.0;
        } else if self.gap > 0.0 && self.i > 0 {
            // The last step's ingredient going in.
            let k = self.i % self.recipe.ings.len().max(1);
            let rgb = ing_by(self.recipe.ings[k].0).map(|i| i.rgb).unwrap_or(food);
            c.drop = Some((rgb, 1.0 - self.gap / GAP));
        }
        match &self.state {
            State::Turn(s) => {
                c.done = s.sides[0];
                c.done2 = s.sides[1];
                c.turn = s.angle;
                c.heat = s.heat.min(1.0);
            }
            State::Fan(s) => c.heat = s.heat.min(1.0),
            State::Chop(s) => c.cuts = s.cuts.len() as u8,
            State::Stir(s) => c.swirl = s.sweep.total,
            State::Pour(s) => c.level = 0.2 + 0.7 * s.level,
            State::Season(s) => c.done = s.amount,
            State::Mash(s) => c.swirl = s.work * 2.0,
            State::Bake(s) => c.done = s.done,
        }
        c
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_are_forty_plus_recipes_with_unique_ids() {
        assert!(RECIPES.len() >= 40, "{}", RECIPES.len());
        let mut ids: Vec<_> = RECIPES.iter().map(|r| r.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), RECIPES.len());
        for t in 1..=4 {
            assert!(RECIPES.iter().filter(|r| r.tier == t).count() >= 8, "tier {t}");
        }
    }

    #[test]
    fn every_ingredient_exists() {
        for r in RECIPES {
            for (id, n) in r.ings {
                assert!(*n > 0);
                let i = ing_by(id).unwrap_or_else(|| panic!("{}: no ingredient {id}", r.id));
                if let Src::Species(s) = i.src {
                    assert!(crate::fishlist::fish().iter().any(|f| f.name.eq_ignore_ascii_case(s)), "no fish {s}");
                }
            }
        }
        for c in [Class::Panfish, Class::Freshwater, Class::Sea, Class::Trophy] {
            assert!(crate::fishlist::fish().iter().any(|f| in_class(f, c)), "{c:?} is empty");
        }
    }

    #[test]
    fn steps_fit_their_kitchen_and_top_tier_cooks_all() {
        for r in RECIPES {
            assert!(!r.steps.is_empty(), "{}", r.id);
            assert!((1..=4).contains(&r.tier));
            for s in r.steps {
                assert!(s.tier() <= r.tier, "{} uses {:?} above its tier", r.id, s);
            }
            assert!(r.tier <= crate::camp::Part::Kitchen.max_tier());
            assert!(r.pct > 0.0 && r.hours > 0.0);
            assert!(crate::effects::Stat::ALL.iter().any(|s| s.key() == r.stat), "{} stat {}", r.id, r.stat);
        }
        assert_eq!(LEGACY.iter().filter(|id| recipe(id).is_some()).count(), 20);
    }

    #[test]
    fn legacy_recipes_keep_their_old_indices() {
        // Saves store cook counts by index; the old cookbook's twenty
        // come first, in its order.
        let ids: Vec<&str> = RECIPES[..20].iter().map(|r| r.id).collect();
        assert_eq!(ids, LEGACY.to_vec());
    }

    #[test]
    fn sweep_counts_coarse_circles_both_ways() {
        // A circle sampled at terminal-cell resolution (cells 9x18 px),
        // with only every third sample arriving.
        for dir in [1.0f32, -1.0] {
            let mut s = Sweep::new((100.0, 100.0), 8.0);
            let mut k = 0;
            for i in 0..=(3 * 48) {
                let a = dir * i as f32 / 48.0 * TAU;
                let (x, y) = (100.0 + 40.0 * a.cos(), 100.0 + 40.0 * a.sin());
                let (cx, cy) = ((x / 9.0).floor() * 9.0 + 4.5, (y / 18.0).floor() * 18.0 + 9.0);
                k += 1;
                if k % 3 == 0 {
                    s.feed(cx, cy);
                }
            }
            assert!((s.revs() - 3.0).abs() < 0.35, "dir {dir}: {}", s.revs());
            assert_eq!(s.total.signum(), dir);
        }
    }

    #[test]
    fn sweep_ignores_the_centre_and_wild_jumps() {
        let mut s = Sweep::new((0.0, 0.0), 10.0);
        s.feed(20.0, 0.0);
        s.feed(1.0, 1.0);
        s.feed(-20.0, 0.1);
        assert!(s.revs() < 0.05);
    }

    #[test]
    fn stir_sweet_spot() {
        assert_eq!(stir_score(1.0), 1.0);
        assert!(stir_score(0.25) < 0.2);
        assert!(stir_score(3.0) < 0.1);
        assert!(stir_score(0.45) > 0.0 && stir_score(0.45) < 1.0);
    }

    /// A/D tapped in turn stirs as well as the mouse does, at the
    /// right rhythm; mashing one key does nothing.
    #[test]
    fn stirring_by_keys_in_rhythm() {
        let stir = |hz: f32, keys: [char; 2]| {
            let mut st = start(Step::Stir(2), 1, 0.8);
            let (mut t, mut next, mut k) = (0.0f32, 0.0f32, 0);
            loop {
                if t >= next {
                    st.input(Input::Key(keys[k % 2]), t as f64);
                    k += 1;
                    next += 1.0 / hz;
                }
                if st.tick(t as f64, 0.01) {
                    break;
                }
                t += 0.01;
            }
            let State::Stir(s) = &st else { unreachable!() };
            (st.score(), s.sweep.revs(), t)
        };
        let (good, revs, t) = stir(4.0, ['a', 'd']);
        assert!(revs >= 2.0 && good > 0.8, "{good} {revs} in {t}s");
        let (slow, _, _) = stir(1.2, ['a', 'd']);
        assert!(slow < 0.4, "{slow}");
        let (_, none, _) = stir(4.0, ['a', 'a']);
        assert_eq!(none, 0.0);
    }

    #[test]
    fn chop_timing_windows() {
        let mut c = match start(Step::Chop(3), 1, 0.8) {
            State::Chop(c) => c,
            _ => unreachable!(),
        };
        // Wait until the knife is on the mark, then cut.
        let mut best = 1.0f32;
        for _ in 0..400 {
            c.tick(0.005);
            best = best.min((c.knife() - c.mark()).abs());
            if (c.knife() - c.mark()).abs() < 0.02 {
                break;
            }
        }
        c.act();
        assert_eq!(c.cuts[0], 1.0);
        // Cut far off the mark: ragged, but still a cut.
        while (c.knife() - c.mark()).abs() < 0.3 {
            c.tick(0.005);
        }
        c.act();
        assert_eq!(c.cuts[1], 0.35);
    }

    #[test]
    fn flip_timing_window() {
        let mut t = Turn::new(0.30, 1, 1.0, 0.70, 0.95, 10.0);
        while t.sides[0] < 0.8 {
            t.tick(0.01);
        }
        t.act();
        assert_eq!(t.down, 1);
        while t.sides[1] < 0.8 {
            t.tick(0.01);
        }
        t.act();
        assert!(t.score() > 0.95, "{}", t.score());
        // Left to burn.
        let mut t = Turn::new(0.30, 1, 1.0, 0.70, 0.95, 10.0);
        while !t.tick(0.01) {}
        assert!(t.score() < 0.3);
    }

    #[test]
    fn grade_thresholds() {
        assert_eq!(grade_for(0.0), 0);
        assert_eq!(grade_for(0.31), 1);
        assert_eq!(grade_for(0.6), 2);
        assert_eq!(grade_for(0.8), 3);
        assert_eq!(grade_for(0.95), 4);
        assert_eq!(GRADES[4].name, "Masterwork");
    }

    #[test]
    fn no_input_ends_scorched_for_every_recipe() {
        for r in RECIPES {
            let mut run = Run::new(r, 7);
            let mut now = 0.0;
            let mut n = 0;
            while !run.finished {
                run.tick(now, 0.05);
                now += 0.05;
                n += 1;
                assert!(n < 20 * 60 * 3, "{} hangs", r.id);
            }
            assert_eq!(run.grade(), 0, "{} graded {}", r.id, run.score());
        }
    }

    #[test]
    fn a_good_cook_grades_well() {
        // Campfire: fan to the band, then roast with good turns.
        let r = recipe("pike-grill").unwrap();
        let mut run = Run::new(r, 3);
        let mut now = 0.0f64;
        while !run.finished {
            match &run.state {
                State::Fan(f) if run.gap <= 0.0 && f.heat < 0.66 => run.input(Input::Act, now),
                State::Turn(t) if run.gap <= 0.0 && run.i == 1 && run.scores.len() == 1 => {
                    if t.sides[t.down] > 0.85 {
                        run.input(Input::Act, now);
                    }
                }
                _ => {}
            }
            run.tick(now, 0.02);
            now += 0.02;
        }
        assert!(run.grade() >= 3, "score {}", run.score());
    }
}
