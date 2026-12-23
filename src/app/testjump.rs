//! Test jumps: a one-key "set me up to test this" for every playtest
//! checklist entry (`testlist`), and the free-form debug commands.
//!
//! A setup is a list of `Step`s from a small kit: go next to the nearest
//! thing, set the hour or the weather, grant things, put the camp or the
//! cookbook into a state, open a menu. `table` maps checklist ids to
//! setups; `jump_for` falls back by section for ids it does not know.
//! See docs/context/test-jumps.md.

use super::*;
use crate::camp::Part;
use crate::weather::Weather;
use crate::world::{BuildKind as K, Dimension, PVillage, Tile, VillageKind, World};

// ---- the kit ------------------------------------------------------------

/// Something in the world to stand next to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Thing {
    /// A building of one of these kinds in a settlement of `min..=max`
    /// buildings. The player lands on its door step.
    Build(&'static [K], u32, u32),
    /// The `n`th distinct room layout of a kind, nearest first.
    Layout(K, u8),
    Well,
    Pyramid,
    Mine,
    Portal,
    /// The shore end of a lake village's causeway, facing out along it.
    LakeVillage,
    Bridge,
    Road(Bend),
    Shore,
    River,
    Tundra,
    /// Outside the palisade of a hamlet.
    Hamlet,
    /// Outside a stone-walled town.
    StoneTown,
    /// The well of a settlement of at least this many buildings.
    Village(u32),
    /// Open dry ground in the wild where a camp may be pitched.
    CampSite,
    /// The village kitchen (the town cooking pot).
    Kitchen,
    /// A merchant on a road.
    Merchant,
    /// A spot of the nearest farm, at the next time `FarmWhen` holds
    /// (the farm clock is moved forward to it).
    Farm(FarmSpot, Option<FarmWhen>),
}

/// Where at a farm.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum FarmSpot {
    /// On the track just outside the farm gate, facing in.
    Gate,
    /// The hut's door step.
    Hut,
    /// The crop store's step, facing the counter.
    Store,
    /// Beside a field in this state.
    Field(Grow),
}

/// What a field looks like.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Grow {
    Ripe,
    Growing,
    Fallow,
    Ploughed,
    Sown,
    Stubble,
}

/// A moment on the farm clock to move forward to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum FarmWhen {
    /// A farmer at one of these acts between these hours; the player
    /// lands beside him.
    Acts(&'static [Act], f32, f32),
    /// Heavy rain or a storm over the farm, at 10:00.
    Rain,
    /// The store holds a good stock, at 18:00.
    Stocked,
}

use crate::farms::life::Act;

/// `farmday <name>`: the acts each name looks for.
const FARM_ACTS: &[(&str, &[Act])] = &[
    ("feed", &[Act::Feed]),
    ("plough", &[Act::Plough]),
    ("harrow", &[Act::Harrow]),
    ("manure", &[Act::Manure]),
    ("poles", &[Act::Poles]),
    ("sow", &[Act::Broadcast, Act::Plant]),
    ("water", &[Act::Water]),
    ("fill", &[Act::Fill]),
    ("hoe", &[Act::Hoe]),
    ("harvest", &[Act::Scythe, Act::Dig, Act::Pick, Act::Cut, Act::Pull]),
    ("cart", &[Act::Stook, Act::Cart, Act::Deposit]),
    ("thresh", &[Act::Thresh]),
    ("rest", &[Act::Rest]),
    ("mend", &[Act::Mend]),
    ("shoo", &[Act::Shoo]),
    ("work", FIELD_WORK),
];

/// Every act a farmer does out on the fields.
const FIELD_WORK: &[Act] = &[
    Act::Manure,
    Act::Plough,
    Act::Harrow,
    Act::Poles,
    Act::Broadcast,
    Act::Plant,
    Act::Water,
    Act::Hoe,
    Act::Scythe,
    Act::Dig,
    Act::Pick,
    Act::Cut,
    Act::Pull,
    Act::Stook,
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Bend {
    Straight,
    Bend,
    Junction,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Menu {
    Camp,
    Pds,
    Debug,
    /// The crop store menu of the farm `Go` found.
    Store,
}

/// One step of a setup.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Step {
    Go(Thing),
    /// Walk into the building `Go` found.
    Enter,
    /// The next time the clock reads this hour (fractions are minutes).
    Hour(f32),
    Weather(Weather),
    Days(u32),
    Money(u64),
    Wood(u32),
    Item(&'static str, u32),
    Ingot(&'static str, u32),
    /// Cheap edible fish.
    Fish(u32),
    Bait(u32),
    /// Own the camp set, packed, at these shelter, kitchen, P.D.S. tiers.
    Kit([u8; 3]),
    /// No camp set, so the village cook will make one (tiers kept).
    Unkit,
    /// The camp pitched where the player stands, every piece up.
    Camp([u8; 3]),
    /// Ingredients for a recipe, then the cookbook open on it.
    Cook(&'static str),
    Ingredients(&'static str),
    Open(Menu),
    /// Walking speed back to normal.
    NormalSpeed,
    /// Indoors: walk up to the first piece of this kind and use it.
    Use(crate::interior::Furn),
    /// Exactly this many crop store memberships, none of them at the
    /// farm `Go` found (cancelling or joining the nearest others).
    Members(u8),
    /// A member of the farm `Go` found, paid for this week.
    JoinHere,
    /// Not a member of the farm `Go` found.
    Unjoin,
    /// A member of the farm `Go` found, paid only up to this many weeks
    /// ago: 1 owes this week, 2 lapses at the next tick.
    Overdue(i64),
}

/// A named list of steps: one variant of an entry's jump.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Setup {
    pub label: &'static str,
    pub steps: &'static [Step],
}

/// What the jump key does for an entry.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Jump {
    Go(&'static [Setup]),
    /// Nothing to set up, and why.
    Nothing(&'static str),
}

const fn s(label: &'static str, steps: &'static [Step]) -> Setup {
    Setup { label, steps }
}

use Step::*;
use Thing::*;

const HOUSES: &[K] = &[K::Cottage, K::LHouse, K::TwoStorey, K::DirtHut, K::FishersHut];
const ANY: u32 = u32::MAX;

/// Every checklist id this file knows. An id the checklist has that is
/// missing here fails `every_checklist_entry_has_a_jump`.
pub(crate) fn table(id: &str) -> Option<Jump> {
    // Setups are consts, so the table costs nothing to consult.
    macro_rules! j {
        ($v:expr) => {{
            const V: &[Setup] = $v;
            Some(Jump::Go(V))
        }};
    }
    match id {
        // ---- People ----
        "ppl-look" => j!(&[s("a town of 6+ at noon", &[Go(Village(6)), Hour(12.0), Weather(Weather::Clear)])]),
        "ppl-dress" => j!(&[
            s("a town of 14+ at 11:00", &[Go(Village(14)), Hour(11.0), Weather(Weather::Clear)]),
            s("a merchant on a road", &[Go(Merchant), Hour(11.0)]),
        ]),
        "ppl-me" => j!(&[
            s("noon, clear, where you are", &[Hour(12.0), Weather(Weather::Clear)]),
            s("in a town crowd at noon", &[Go(Village(6)), Hour(12.0)]),
        ]),
        "ppl-click" => j!(&[s("a town of 6+ at noon", &[Go(Village(6)), Hour(12.0)])]),
        "ppl-homes" => j!(&[
            s("a town of 6+ at noon", &[Go(Village(6)), Hour(12.0)]),
            s("a town of 6+ at 22:00", &[Go(Village(6)), Hour(22.0)]),
        ]),
        "ppl-road" => j!(&[
            s("a merchant on a road", &[Go(Merchant), Hour(11.0), Money(500)]),
            s("a bridge at noon", &[Go(Bridge), Hour(12.0)]),
        ]),
        // ---- Interiors ----
        "in-enter" => j!(&[
            s("cottage door step, noon", &[Go(Build(&[K::Cottage], 0, ANY)), Hour(12.0)]),
            s("L-house door step, noon", &[Go(Build(&[K::LHouse], 0, ANY)), Hour(12.0)]),
            s("two-storey door step, noon", &[Go(Build(&[K::TwoStorey], 0, ANY)), Hour(12.0)]),
            s("dirt hut door step, noon", &[Go(Build(&[K::DirtHut], 0, ANY)), Hour(12.0)]),
            s("fisher hut door step, noon", &[Go(Build(&[K::FishersHut], 0, ANY)), Hour(12.0)]),
        ]),
        "in-move" => j!(&[s("inside the nearest house, noon", &[Go(Build(HOUSES, 0, ANY)), Hour(12.0), Enter])]),
        "in-design" => j!(&[
            s("inside a cottage", &[Go(Build(&[K::Cottage], 0, ANY)), Hour(12.0), Enter]),
            s("inside an L-house", &[Go(Build(&[K::LHouse], 0, ANY)), Hour(12.0), Enter]),
            s("inside a two-storey", &[Go(Build(&[K::TwoStorey], 0, ANY)), Hour(12.0), Enter]),
        ]),
        "in-use" => j!(&[s("inside a two-storey, noon", &[Go(Build(&[K::TwoStorey], 0, ANY)), Hour(12.0), Enter])]),
        "in-folk" => j!(&[
            s("inside a cottage at 23:00 (in bed)", &[Go(Build(&[K::Cottage], 0, ANY)), Hour(23.0), Enter]),
            s("inside a cottage at 12:00 (table)", &[Go(Build(&[K::Cottage], 0, ANY)), Hour(12.0), Enter]),
            s("inside a cottage at 16:00 (hearth)", &[Go(Build(&[K::Cottage], 0, ANY)), Hour(16.0), Enter]),
        ]),
        "in-night" => j!(&[s("inside a cottage at 23:00", &[Go(Build(&[K::Cottage], 0, ANY)), Hour(23.0), Enter])]),
        "in-blur" => j!(&[s("inside a house in a town, noon", &[Go(Build(HOUSES, 6, ANY)), Hour(12.0), Enter])]),
        "in-church" => j!(&[
            s("church in a 14+ town, 9:00 (organ, service)", &[Go(Build(&[K::Church], 14, ANY)), Hour(9.0)]),
            s("church in a town under 14, 9:00 (harmonium)", &[Go(Build(&[K::Church], 0, 13)), Hour(9.0)]),
            s("church in a 14+ town, 14:00 (empty)", &[Go(Build(&[K::Church], 14, ANY)), Hour(14.0)]),
        ]),
        "in-shrine" => j!(&[s("shrine, noon", &[Go(Build(&[K::Shrine], 0, ANY)), Hour(12.0)])]),
        "in-roman" => j!(&[s("Roman house, noon", &[Go(Build(&[K::Roman], 0, ANY)), Hour(12.0)])]),
        "in-warehouse" => j!(&[s("warehouse, noon", &[Go(Build(&[K::Warehouse], 0, ANY)), Hour(12.0)])]),
        "in-boathouse" => j!(&[s("boathouse, noon", &[Go(Build(&[K::Boathouse], 0, ANY)), Hour(12.0)])]),
        "in-prison" => j!(&[
            s("prison, noon", &[Go(Build(&[K::Prison], 0, ANY)), Hour(12.0)]),
            s("prison, 23:00 (a guard asleep)", &[Go(Build(&[K::Prison], 0, ANY)), Hour(23.0)]),
        ]),
        "in-tower" => j!(&[s("watchtower, noon", &[Go(Build(&[K::Watchtower], 0, ANY)), Hour(12.0)])]),
        "in-lighthouse" => j!(&[
            s("lighthouse, 12:00 (keeper asleep)", &[Go(Build(&[K::Lighthouse], 0, ANY)), Hour(12.0)]),
            s("lighthouse, 21:00 (keeper up)", &[Go(Build(&[K::Lighthouse], 0, ANY)), Hour(21.0)]),
        ]),
        "ppl-walk" => j!(&[
            s("a straight road, noon (walk along it)", &[Go(Road(Bend::Straight)), Hour(12.0), NormalSpeed]),
            s("a town of 6+, noon (villagers walking)", &[Go(Village(6)), Hour(12.0), NormalSpeed]),
        ]),
        "in-smithy" => j!(&[
            s("smithy, 10:00 (smith at the anvil)", &[Go(Build(&[K::Blacksmith], 0, ANY)), Hour(10.0)]),
            s("smithy, 22:00 (forge glow)", &[Go(Build(&[K::Blacksmith], 0, ANY)), Hour(22.0)]),
        ]),
        "in-tavern" => j!(&[
            s("tavern, 20:00 (full house)", &[Go(Build(&[K::Tavern], 0, ANY)), Hour(20.0)]),
            s("tavern, 13:00", &[Go(Build(&[K::Tavern], 0, ANY)), Hour(13.0)]),
            s("inside, walking to the bar (the keeper's rods)", &[Go(Build(&[K::Tavern], 0, ANY)), Hour(19.0), Money(2000), Enter, Use(crate::interior::Furn::Bar)]),
        ]),
        // ---- fishing trade ----
        "in-rodshop" => j!(&[
            s("inside the rod shop, 11:00 (shopkeeper)", &[Go(Build(&[K::RodShop], 0, ANY)), Hour(11.0), Money(2000), Enter]),
            s("inside, walking to the counter (the rods)", &[Go(Build(&[K::RodShop], 0, ANY)), Hour(11.0), Money(2000), Enter, Use(crate::interior::Furn::ShopCounter)]),
            s("inside the rod shop, 22:00 (closed, counter serves)", &[Go(Build(&[K::RodShop], 0, ANY)), Hour(22.0), Enter]),
        ]),
        "in-school" => j!(&[
            s("inside the school, 10:00 (class in)", &[Go(Build(&[K::FishingSchool], 0, ANY)), Hour(10.0), Money(2000), Enter]),
            s("inside, walking to the desk (lessons)", &[Go(Build(&[K::FishingSchool], 0, ANY)), Hour(10.0), Money(2000), Enter, Use(crate::interior::Furn::TeachDesk)]),
            s("inside the school, 18:00 (teacher alone)", &[Go(Build(&[K::FishingSchool], 0, ANY)), Hour(18.0), Enter]),
        ]),
        "in-mill" => j!(&[
            s("mill, 10:00 (miller at the stones)", &[Go(Build(&[K::Mill], 0, ANY)), Hour(10.0)]),
            s("inside the mill, 12:00 (miller at his desk)", &[Go(Build(&[K::Mill], 0, ANY)), Hour(12.0), Enter]),
            s("inside the mill, 22:00", &[Go(Build(&[K::Mill], 0, ANY)), Hour(22.0), Enter]),
        ]),
        "in-sense" => j!(&[
            s("inside a cottage, noon", &[Go(Build(&[K::Cottage], 0, ANY)), Hour(12.0), Enter]),
            s("inside an L-house, noon", &[Go(Build(&[K::LHouse], 0, ANY)), Hour(12.0), Enter]),
            s("inside a two-storey, noon", &[Go(Build(&[K::TwoStorey], 0, ANY)), Hour(12.0), Enter]),
        ]),
        "in-floors" => j!(&[
            s("inside a cottage (boards, flags), noon", &[Go(Build(&[K::Cottage], 0, ANY)), Hour(12.0), Enter]),
            s("inside a dirt hut (earth), noon", &[Go(Build(&[K::DirtHut], 0, ANY)), Hour(12.0), Enter]),
        ]),
        "in-lights" => j!(&[
            s("inside a cottage, 22:00 (lamps lit)", &[Go(Build(&[K::Cottage], 0, ANY)), Hour(22.0), Enter]),
            s("inside a cottage, noon (sill plants)", &[Go(Build(&[K::Cottage], 0, ANY)), Hour(12.0), Enter]),
        ]),
        "in-highlight" => j!(&[s("inside a two-storey, noon", &[Go(Build(&[K::TwoStorey], 0, ANY)), Hour(12.0), Enter])]),
        "in-house-vary" => j!(&[
            s("cottage, layout 1", &[Go(Layout(K::Cottage, 0)), Hour(12.0), Enter]),
            s("cottage, layout 2", &[Go(Layout(K::Cottage, 1)), Hour(12.0), Enter]),
            s("cottage, layout 3", &[Go(Layout(K::Cottage, 2)), Hour(12.0), Enter]),
            s("cottage, layout 4", &[Go(Layout(K::Cottage, 3)), Hour(12.0), Enter]),
            s("L-house, layout 1", &[Go(Layout(K::LHouse, 0)), Hour(12.0), Enter]),
            s("L-house, layout 2", &[Go(Layout(K::LHouse, 1)), Hour(12.0), Enter]),
            s("L-house, layout 3", &[Go(Layout(K::LHouse, 2)), Hour(12.0), Enter]),
            s("L-house, layout 4", &[Go(Layout(K::LHouse, 3)), Hour(12.0), Enter]),
            s("two-storey, layout 1", &[Go(Layout(K::TwoStorey, 0)), Hour(12.0), Enter]),
            s("two-storey, layout 2", &[Go(Layout(K::TwoStorey, 1)), Hour(12.0), Enter]),
            s("two-storey, layout 3", &[Go(Layout(K::TwoStorey, 2)), Hour(12.0), Enter]),
            s("two-storey, layout 4", &[Go(Layout(K::TwoStorey, 3)), Hour(12.0), Enter]),
        ]),
        "in-house-dress" => j!(&[
            s("two-storey in a 14+ town (rich)", &[Go(Build(&[K::TwoStorey, K::LHouse], 14, ANY)), Hour(19.0), Enter]),
            s("cottage in a hamlet (poor)", &[Go(Build(&[K::Cottage, K::DirtHut], 0, 5)), Hour(19.0), Enter]),
        ]),
        // ---- Roads ----
        "rd-sparse" => j!(&[
            s("a straight road, noon", &[Go(Road(Bend::Straight)), Hour(12.0)]),
            s("outside a hamlet, noon", &[Go(Hamlet), Hour(12.0)]),
        ]),
        "rd-follow" => j!(&[
            s("on a straight road, facing along it", &[Go(Road(Bend::Straight)), Hour(12.0)]),
            s("at a road bend", &[Go(Road(Bend::Bend)), Hour(12.0)]),
            s("at a road junction", &[Go(Road(Bend::Junction)), Hour(12.0)]),
        ]),
        "rd-speed" => j!(&[s("on a straight road, normal speed", &[Go(Road(Bend::Straight)), Hour(12.0), NormalSpeed])]),
        "rd-lake" => j!(&[s("shore end of a lake village causeway", &[Go(LakeVillage), Hour(12.0)])]),
        "rd-walk-centre" => j!(&[
            s("a straight road, noon (click far along it)", &[Go(Road(Bend::Straight)), Hour(12.0), NormalSpeed]),
            s("a road bend, noon (click round it)", &[Go(Road(Bend::Bend)), Hour(12.0), NormalSpeed]),
            s("a road junction, noon (walk through the fork)", &[Go(Road(Bend::Junction)), Hour(12.0), NormalSpeed]),
        ]),
        "rd-dry" => j!(&[
            s("the nearest bridge and the road onto it, noon", &[Go(Bridge), Hour(12.0)]),
            s("a lake village causeway landing, noon", &[Go(LakeVillage), Hour(12.0)]),
            s("a road junction (any notch?)", &[Go(Road(Bend::Junction)), Hour(12.0)]),
        ]),
        // ---- World ----
        "w-pyramid" => j!(&[s("the nearest pyramid, noon", &[Go(Pyramid), Hour(12.0), Weather(Weather::Clear)])]),
        "w-rare" => j!(&[s("the nearest mine", &[Go(Mine), Hour(12.0)]), s("the nearest portal", &[Go(Portal), Hour(12.0)])]),
        "w-apart" => j!(&[
            s("the nearest village well", &[Go(Well), Hour(12.0)]),
            s("the nearest mine", &[Go(Mine), Hour(12.0)]),
            s("the nearest portal", &[Go(Portal), Hour(12.0)]),
        ]),
        "w-church" => j!(&[
            s("the nearest church", &[Go(Build(&[K::Church], 0, ANY)), Hour(12.0)]),
            s("the nearest shrine", &[Go(Build(&[K::Shrine], 0, ANY)), Hour(12.0)]),
        ]),
        "w-dry" => j!(&[s("a town of 6+", &[Go(Village(6)), Hour(12.0)]), s("outside a hamlet", &[Go(Hamlet), Hour(12.0)])]),
        "w-fence-join" => j!(&[
            s("a road bend with its fence, noon", &[Go(Road(Bend::Bend)), Hour(12.0)]),
            s("a hamlet palisade at dusk (no bright slots)", &[Go(Hamlet), Hour(18.5)]),
        ]),
        "w-shore" => j!(&[
            s("a lake village shore, noon", &[Go(LakeVillage), Hour(12.0)]),
            s("a river bank at the nearest bridge", &[Go(Bridge), Hour(12.0)]),
            s("the same bank at dusk", &[Go(Bridge), Hour(18.5)]),
        ]),
        "w-bridge-style" => j!(&[
            s("the nearest bridge, noon", &[Go(Bridge), Hour(12.0)]),
            s("the nearest bridge, dusk", &[Go(Bridge), Hour(18.5)]),
        ]),
        "w-roofs" => j!(&[
            s("an L-house (roof bend), noon", &[Go(Build(&[K::LHouse], 0, ANY)), Hour(12.0)]),
            s("a church, noon", &[Go(Build(&[K::Church], 0, ANY)), Hour(12.0)]),
        ]),
        "w-tundra" => j!(&[s("the tundra, noon", &[Go(Tundra), Hour(12.0)]), s("the tundra, 22:00", &[Go(Tundra), Hour(22.0)])]),
        "w-mill" => j!(&[s("a windmill, noon", &[Go(Build(&[K::Mill], 0, ANY)), Hour(12.0), Weather(Weather::Windy)])]),
        // ---- Animals ----
        "an-shadow" => j!(&[
            s("open country at 11:00", &[Go(CampSite), Hour(11.0), Weather(Weather::Clear)]),
            s("open country at 23:00", &[Go(CampSite), Hour(23.0), Weather(Weather::Clear)]),
        ]),
        "an-birds" => j!(&[s("open country at 10:00", &[Go(CampSite), Hour(10.0), Weather(Weather::Clear)])]),
        "an-pop" => j!(&[
            s("open country (rabbits, flocks), noon", &[Go(CampSite), Hour(12.0), Weather(Weather::Clear)]),
            s("the tundra (deer, foxes), noon", &[Go(Tundra), Hour(12.0), Weather(Weather::Clear)]),
        ]),
        // ---- Camping ----
        "c-craft" => j!(&[s(
            "village kitchen, no kit, 150$V 12 wood 6 pebbles",
            &[Go(Kitchen), Hour(12.0), Unkit, Money(150), Wood(12), Item("pebble", 6), Open(Menu::Camp)],
        )]),
        "c-place" => j!(&[
            s("a valid camp site, kit packed", &[Go(CampSite), Kit([1, 1, 1]), Open(Menu::Camp)]),
            s("near a town (refused), kit packed", &[Go(Village(1)), Kit([1, 1, 1]), Open(Menu::Camp)]),
        ]),
        "c-build" => j!(&[
            s("camp site, Hay Bed set, menu open", &[Go(CampSite), Hour(12.0), Kit([1, 1, 1]), Open(Menu::Camp)]),
            s("camp site, top tiers (long build)", &[Go(CampSite), Hour(12.0), Kit([3, 4, 3]), Open(Menu::Camp)]),
        ]),
        "c-pack" => j!(&[s("a camp fully up, menu open", &[Go(CampSite), Hour(12.0), Camp([2, 2, 2]), Open(Menu::Camp)])]),
        "c-sleep" => j!(&[
            s("Hay Bed, clear night (sleeps)", &[Go(CampSite), Hour(22.0), Weather(Weather::Clear), Camp([1, 1, 1]), Open(Menu::Camp)]),
            s("Hay Bed, rain (refused, fire out)", &[Go(CampSite), Hour(22.0), Weather(Weather::Rain), Camp([1, 1, 1]), Open(Menu::Camp)]),
            s("Tent, rain (sleeps)", &[Go(CampSite), Hour(22.0), Weather(Weather::Rain), Camp([2, 1, 1]), Open(Menu::Camp)]),
            s("Tent, thunderstorm (refused)", &[Go(CampSite), Hour(22.0), Weather(Weather::Thunderstorm), Camp([2, 1, 1]), Open(Menu::Camp)]),
            s("Reinforced Tent, thunderstorm", &[Go(CampSite), Hour(22.0), Weather(Weather::Thunderstorm), Camp([3, 1, 1]), Open(Menu::Camp)]),
        ]),
        "c-pds" => j!(&[
            s("Pouch up, things to stow", &[Go(CampSite), Camp([1, 1, 1]), Fish(3), Wood(10), Item("pebble", 5), Open(Menu::Pds)]),
            s("Barrel up, things to stow", &[Go(CampSite), Camp([1, 1, 2]), Fish(3), Wood(10), Item("pebble", 5), Open(Menu::Pds)]),
            s("Big Chest up, things to stow", &[Go(CampSite), Camp([1, 1, 3]), Fish(3), Wood(10), Item("pebble", 5), Open(Menu::Pds)]),
        ]),
        "c-up" => j!(&[s(
            "kit packed at tier 1, every upgrade paid for",
            &[
                Kit([1, 1, 1]),
                Money(10_000),
                Wood(250),
                Item("pebble", 40),
                Item("wildflower", 8),
                Ingot("iron", 20),
                Ingot("copper", 6),
                Ingot("silver", 6),
                Ingot("gold", 4),
                Open(Menu::Camp),
            ],
        )]),
        "c-look" => j!(&[
            s("top-tier camp at noon", &[Go(CampSite), Hour(12.0), Weather(Weather::Clear), Camp([3, 4, 3])]),
            s("top-tier camp at 22:00 (fire glow)", &[Go(CampSite), Hour(22.0), Weather(Weather::Clear), Camp([3, 4, 3])]),
            s("Hay Bed camp at 22:00", &[Go(CampSite), Hour(22.0), Weather(Weather::Clear), Camp([1, 1, 1])]),
        ]),
        "c-zoom" => j!(&[s("camp site, kit packed, menu open (pitch to build)", &[Go(CampSite), Hour(12.0), Kit([2, 2, 2]), Open(Menu::Camp)])]),
        // ---- Cooking ----
        "k-roast" => j!(&[s(
            "campfire camp, a panfish, cookbook on Stick-Roast",
            &[Go(CampSite), Hour(12.0), Weather(Weather::Clear), Camp([1, 1, 1]), Cook("stick-panfish")],
        )]),
        "k-chop" => j!(&[s(
            "pot camp, cookbook on Carp Stew (chop, stir)",
            &[Go(CampSite), Hour(12.0), Weather(Weather::Clear), Camp([1, 2, 1]), Cook("carp-stew")],
        )]),
        "k-zoom" => j!(&[
            s("pot camp at noon, Carp Stew", &[Go(CampSite), Hour(12.0), Weather(Weather::Clear), Camp([1, 2, 1]), Cook("carp-stew")]),
            s("pot camp at 22:00, Carp Stew", &[Go(CampSite), Hour(22.0), Weather(Weather::Clear), Camp([1, 2, 1]), Cook("carp-stew")]),
        ]),
        "k-keys" => j!(&[s(
            "pot camp, cookbook on Catfish Stew (stir 5)",
            &[Go(CampSite), Hour(12.0), Weather(Weather::Clear), Camp([1, 2, 1]), Cook("catfish-stew")],
        )]),
        "k-flow" => j!(&[
            s("field kitchen, Mahi-Mahi Tacos", &[Go(CampSite), Hour(12.0), Weather(Weather::Clear), Camp([1, 3, 1]), Cook("mahi-tacos")]),
            s("camp oven, American Eel Pie", &[Go(CampSite), Hour(12.0), Weather(Weather::Clear), Camp([1, 4, 1]), Cook("eel-pie")]),
        ]),
        "k-grade" => j!(&[s(
            "campfire camp, Stick-Roast for three",
            &[
                Go(CampSite),
                Hour(12.0),
                Weather(Weather::Clear),
                Camp([1, 1, 1]),
                Ingredients("stick-panfish"),
                Ingredients("stick-panfish"),
                Cook("stick-panfish"),
            ],
        )]),
        "k-book" => j!(&[
            s("campfire camp, cookbook (tiers locked)", &[Go(CampSite), Camp([1, 1, 1]), Cook("stick-panfish")]),
            s("oven camp, cookbook (all open)", &[Go(CampSite), Camp([1, 4, 1]), Cook("stick-panfish")]),
        ]),
        // ---- Other ----
        "m-click" => j!(&[s("a town of 6+ at noon", &[Go(Village(6)), Hour(12.0)])]),
        "m-debug" => j!(&[s("open the debug console", &[Open(Menu::Debug)])]),
        // ---- Farms ----
        // A farm moment (`FarmWhen`) moves the clock forward to it, so
        // these setups add no `Hour` after it.
        "fm-find" => j!(&[
            s("the nearest farm gate, noon", &[Go(Farm(FarmSpot::Gate, None)), Hour(12.0)]),
            s("the nearest farm hut door, noon", &[Go(Farm(FarmSpot::Hut, None)), Hour(12.0)]),
        ]),
        "fm-rows" => j!(&[
            s("beside a ripe field (now or a later noon)", &[Go(Farm(FarmSpot::Field(Grow::Ripe), None))]),
            s("beside a growing field", &[Go(Farm(FarmSpot::Field(Grow::Growing), None))]),
            s("beside a sown field", &[Go(Farm(FarmSpot::Field(Grow::Sown), None))]),
            s("beside a ploughed field", &[Go(Farm(FarmSpot::Field(Grow::Ploughed), None))]),
            s("beside stubble", &[Go(Farm(FarmSpot::Field(Grow::Stubble), None))]),
            s("beside a fallow field", &[Go(Farm(FarmSpot::Field(Grow::Fallow), None))]),
        ]),
        "fm-day" => j!(&[
            s("dawn: the farmer feeding the beasts", &[Go(Farm(FarmSpot::Gate, Some(FarmWhen::Acts(&[Act::Feed], 4.5, 8.5))))]),
            s("mid-morning: the farmer at field work", &[Go(Farm(FarmSpot::Gate, Some(FarmWhen::Acts(FIELD_WORK, 8.5, 11.5))))]),
            s("midday: the farmer resting on the bench", &[Go(Farm(FarmSpot::Gate, Some(FarmWhen::Acts(&[Act::Rest], 11.0, 15.0))))]),
            s("evening: feed and the bench", &[Go(Farm(FarmSpot::Gate, Some(FarmWhen::Acts(&[Act::Feed, Act::Rest], 16.5, 21.0))))]),
        ]),
        "fm-plough" => j!(&[
            s("a ploughing day, beside the ox", &[Go(Farm(FarmSpot::Gate, Some(FarmWhen::Acts(&[Act::Plough], 5.0, 20.0))))]),
            s("a harrowing day", &[Go(Farm(FarmSpot::Gate, Some(FarmWhen::Acts(&[Act::Harrow], 5.0, 20.0))))]),
        ]),
        "fm-water" => j!(&[
            s("sowing broadcast or planting out", &[Go(Farm(FarmSpot::Gate, Some(FarmWhen::Acts(&[Act::Broadcast, Act::Plant], 5.0, 20.0))))]),
            s("watering", &[Go(Farm(FarmSpot::Gate, Some(FarmWhen::Acts(&[Act::Water], 5.0, 20.0))))]),
            s("refilling the can at the butt", &[Go(Farm(FarmSpot::Gate, Some(FarmWhen::Acts(&[Act::Fill], 5.0, 20.0))))]),
        ]),
        "fm-rain" => j!(&[
            s("next heavy-rain day, at the gate, 10:00", &[Go(Farm(FarmSpot::Gate, Some(FarmWhen::Rain)))]),
            s("next heavy-rain day, inside the hut", &[Go(Farm(FarmSpot::Hut, Some(FarmWhen::Rain))), Enter]),
        ]),
        "fm-hut" => j!(&[
            s("inside the farm hut at 23:00 (asleep)", &[Go(Farm(FarmSpot::Hut, None)), Hour(23.0), Enter]),
            s("inside the farm hut at 13:00", &[Go(Farm(FarmSpot::Hut, None)), Hour(13.0), Enter]),
            s("inside on a heavy-rain day", &[Go(Farm(FarmSpot::Hut, Some(FarmWhen::Rain))), Enter]),
        ]),
        "fm-store" => j!(&[
            s("a stocked crop store, menu open", &[Go(Farm(FarmSpot::Store, Some(FarmWhen::Stocked))), Open(Menu::Store)]),
            s("the harvest coming in (cart, unload)", &[Go(Farm(FarmSpot::Store, Some(FarmWhen::Acts(&[Act::Cart, Act::Deposit], 5.0, 21.0))))]),
            s("the crop store as it is now", &[Go(Farm(FarmSpot::Store, None)), Open(Menu::Store)]),
        ]),
        "fm-join" => j!(&[
            s("a store, not a member, 1000$V", &[Go(Farm(FarmSpot::Store, Some(FarmWhen::Stocked))), Unjoin, Money(1000), Open(Menu::Store)]),
            s("a stocked store, paid-up member", &[Go(Farm(FarmSpot::Store, Some(FarmWhen::Stocked))), JoinHere, Open(Menu::Store)]),
        ]),
        "fm-cap" => j!(&[
            s("4 other stores joined: this is the 5th", &[Go(Farm(FarmSpot::Store, None)), Money(5000), Members(4), Open(Menu::Store)]),
            s("5 other stores joined: a 6th is refused", &[Go(Farm(FarmSpot::Store, None)), Money(5000), Members(5), Open(Menu::Store)]),
        ]),
        "fm-lapse" => j!(&[
            s("a member owing this week (notice next tick)", &[Go(Farm(FarmSpot::Store, None)), Overdue(1)]),
            s("a member two weeks unpaid (lapses next tick)", &[Go(Farm(FarmSpot::Store, None)), Overdue(2)]),
        ]),
        "fm-cook" => j!(&[
            s("pot camp, oats and milk, cookbook on Farmhouse Porridge", &[Go(CampSite), Hour(12.0), Weather(Weather::Clear), Camp([1, 2, 1]), Cook("oat-porridge")]),
            s("a stocked store as a member (take crops)", &[Go(Farm(FarmSpot::Store, Some(FarmWhen::Stocked))), JoinHere, Open(Menu::Store)]),
            s("on a farm field with the kit (pitch refused)", &[Go(Farm(FarmSpot::Field(Grow::Growing), None)), Kit([1, 1, 1]), Open(Menu::Camp)]),
        ]),
        "fm-rough" => j!(&[
            s("the farm gate, noon", &[Go(Farm(FarmSpot::Gate, None)), Hour(12.0)]),
            s("harrowing (no ox drawn)", &[Go(Farm(FarmSpot::Gate, Some(FarmWhen::Acts(&[Act::Harrow], 5.0, 20.0))))]),
            s("the farmer shooing birds", &[Go(Farm(FarmSpot::Gate, Some(FarmWhen::Acts(&[Act::Shoo], 5.0, 20.0))))]),
        ]),
        "m-lag" => Some(Jump::Nothing("nothing to set up: play, walk far, quit normally")),
        // ---- Menus ----
        "mn-popup" | "mn-mouse" => j!(&[
            s("camp site, camp menu open", &[Go(CampSite), Hour(12.0), Kit([1, 1, 1]), Open(Menu::Camp)]),
            s("inside a tavern at noon (talk to the keeper)", &[Go(Build(&[K::Tavern], 0, ANY)), Hour(12.0), Enter]),
        ]),
        "mn-live" => j!(&[s("a town of 6+ at noon (open a menu, watch)", &[Go(Village(6)), Hour(12.0), Weather(Weather::Clear)])]),
        "mn-talk" => j!(&[
            s("a town of 6+ at noon", &[Go(Village(6)), Hour(12.0), Weather(Weather::Clear)]),
            s("inside a tavern at noon (keeper)", &[Go(Build(&[K::Tavern], 0, ANY)), Hour(12.0), Enter]),
            s("inside a church at 9:00 (priest)", &[Go(Build(&[K::Church], 0, ANY)), Hour(9.0), Enter]),
        ]),
        "mn-keys" => Some(Jump::Nothing("nothing to set up: press the menu keys anywhere")),
        "mn-palette" => Some(Jump::Nothing("nothing to set up: press : anywhere")),
        "mn-small" => Some(Jump::Nothing("nothing to set up: shrink the terminal")),
        _ => None,
    }
}

/// The jump for an entry, with a fallback by section for ids `table`
/// does not know yet.
pub(crate) fn jump_for(id: &str, section: &str) -> Jump {
    const CAMPING: &[Setup] = &[s("a camp site, kit packed", &[Go(CampSite), Kit([1, 1, 1]), Open(Menu::Camp)])];
    const COOKING: &[Setup] = &[s("campfire camp, cookbook", &[Go(CampSite), Camp([1, 1, 1]), Cook("stick-panfish")])];
    const PEOPLE: &[Setup] = &[s("a town of 6+ at noon", &[Go(Village(6)), Hour(12.0)])];
    table(id).unwrap_or(match section {
        "Interiors" => Jump::Nothing("no jump yet for this interior (try :tp <kind>)"),
        "Camping" => Jump::Go(CAMPING),
        "Cooking" => Jump::Go(COOKING),
        "People" => Jump::Go(PEOPLE),
        _ => Jump::Nothing("no jump yet for this entry"),
    })
}

/// The rail's line for an entry's jump: what the next press does.
pub(crate) fn hint(id: &str, section: &str, variant: usize) -> String {
    match jump_for(id, section) {
        Jump::Nothing(why) => format!("F11: {why}"),
        Jump::Go(v) => {
            let k = variant % v.len();
            if v.len() > 1 {
                format!("[go] F11: {} ({}/{})", v[k].label, k + 1, v.len())
            } else {
                format!("[go] F11: {}", v[k].label)
            }
        }
    }
}

// ---- runtime state ----------------------------------------------------

/// Debug state for this session. Never saved.
#[derive(Default)]
pub(crate) struct State {
    /// The free-form commands answer: set by the secret command.
    pub unlocked: bool,
    /// Walking speed multiplier, 1 when unset.
    speed: Option<f32>,
    pub noclip: bool,
    /// Console: cook without ingredients or kitchen tier.
    pub free_cook: bool,
    /// Console: kit tier for "build a camp here", and the picked recipe.
    pub camp_tier: u8,
    pub recipe: usize,
    /// Where the last jump started: `back` returns here.
    back: Option<(Dimension, i32, i32)>,
    pending: Option<Pending>,
}

struct Pending {
    rx: std::sync::mpsc::Receiver<Result<Found, String>>,
    steps: Vec<Step>,
    label: String,
}

impl State {
    pub fn speed(&self) -> f32 {
        self.speed.unwrap_or(1.0)
    }
}

/// What a finder found: where to stand, which way to face, a name.
#[derive(Clone, Debug, Default)]
pub(crate) struct Found {
    pub stand: (i32, i32),
    pub face: (i32, i32),
    /// The thing itself, for the adjacency check.
    pub at: (i32, i32),
    pub what: String,
    pub build: Option<crate::world::Build>,
    /// A farm: its town, the farm-clock minute to move to, and the
    /// towns of the nearest other farms (for `Members`).
    pub town: Option<(i32, i32)>,
    pub minute: Option<f64>,
    pub others: Vec<(i32, i32)>,
}

// ---- finders ------------------------------------------------------------

/// Tiles of the square ring at Chebyshev radius `r`, every `st`th.
fn ring(c: (i32, i32), r: i32, st: i32) -> Vec<(i32, i32)> {
    let mut v = Vec::new();
    if r == 0 {
        v.push(c);
        return v;
    }
    let st = st.max(1) as usize;
    for i in (-r..=r).step_by(st) {
        v.push((c.0 + i, c.1 - r));
        v.push((c.0 + i, c.1 + r));
    }
    for i in (-r + st as i32..r).step_by(st) {
        v.push((c.0 - r, c.1 + i));
        v.push((c.0 + r, c.1 + i));
    }
    v
}

fn cheb(a: (i32, i32), b: (i32, i32)) -> i32 {
    (a.0 - b.0).abs().max((a.1 - b.1).abs())
}

fn toward(from: (i32, i32), to: (i32, i32)) -> (i32, i32) {
    match ((to.0 - from.0).signum(), (to.1 - from.1).signum()) {
        (0, 0) => (0, 1),
        f => f,
    }
}

/// A tile the player can stand on: open ground and nobody fixed on it.
pub(crate) fn standable(w: &World, x: i32, y: i32) -> bool {
    w.get_cached(x, y).walkable() && crate::npc::npc_at_dim(x, y, Dimension::Surface, w.seed).is_none()
}

/// The nearest standable tile to `p` within `r`.
fn stand_near(w: &World, p: (i32, i32), r: i32) -> Option<(i32, i32)> {
    (0..=r).flat_map(|k| ring(p, k, 1)).find(|&(x, y)| standable(w, x, y))
}

fn found(w: &World, at: (i32, i32), near: (i32, i32), what: String) -> Result<Found, String> {
    let stand = stand_near(w, near, 6).ok_or_else(|| format!("{what}: no ground to stand on beside it"))?;
    Ok(Found { stand, face: toward(stand, at), at, what, build: None, ..Default::default() })
}

/// A settlement to search: the home village or a procedural one.
#[derive(Clone, Copy)]
struct Site {
    anchor: (i32, i32),
    v: Option<PVillage>,
}

impl Site {
    fn name(&self) -> String {
        match self.v {
            None => "the home village".into(),
            Some(v) => crate::world::village_name(v.hash),
        }
    }
    fn kind(&self) -> Option<VillageKind> {
        self.v.map(|v| v.kind)
    }
    fn well(&self) -> (i32, i32) {
        match self.v {
            None => (0, -1),
            Some(v) => (v.ax, v.ay),
        }
    }
    fn builds(&self, seed: u32) -> Vec<crate::world::Build> {
        match self.v {
            Some(v) if v.kind == VillageKind::Floating => Vec::new(),
            Some(v) => crate::world::settlement_plan(&v, seed).builds().copied().collect(),
            None => {
                let mut out: Vec<crate::world::Build> = Vec::new();
                let (hw, y0, y1) = (crate::world::HOME_HALF_W, crate::world::HOME_Y0, crate::world::HOME_Y1);
                for y in y0..=y1 {
                    for x in -hw..=hw {
                        if let Some(b) = crate::world::build_at(x, y, seed) {
                            if !out.iter().any(|o| o.door == b.door) {
                                out.push(b);
                            }
                        }
                    }
                }
                out
            }
        }
    }
    fn size(&self, seed: u32) -> u32 {
        match self.v {
            Some(v) if v.kind == VillageKind::Floating => 0,
            Some(v) => {
                let p = crate::world::settlement_plan(&v, seed);
                p.n_total.max(p.builds().count() as u32)
            }
            None => crate::world::settlement_size_at(0, -28, seed),
        }
    }
}

/// Settlement search radii, tiles. The last one is the cap.
const SITE_STEPS: [i32; 4] = [240, 480, 960, 1500];

/// The first settlement, nearest first, for which `f` gives something.
fn nearest_site<T>(from: (i32, i32), seed: u32, mut f: impl FnMut(&Site) -> Option<T>) -> Option<T> {
    let mut seen = std::collections::HashSet::new();
    let home = Site { anchor: (0, -28), v: None };
    for r in SITE_STEPS {
        let mut sites: Vec<Site> = crate::world::villages_in_rect(from.0 - r, from.1 - r, from.0 + r, from.1 + r, seed)
            .into_iter()
            .map(|v| Site { anchor: (v.ax, v.ay), v: Some(v) })
            .collect();
        sites.push(home);
        sites.retain(|s| cheb(s.anchor, from) <= r && seen.insert(s.anchor));
        sites.sort_by_key(|s| cheb(s.anchor, from));
        for s in &sites {
            if let Some(t) = f(s) {
                return Some(t);
            }
        }
    }
    None
}

fn kind_name(k: K) -> String {
    match k {
        K::LHouse => "L-house".into(),
        K::TwoStorey => "two-storey house".into(),
        K::DirtHut => "dirt hut".into(),
        K::FishersHut => "fisher hut".into(),
        K::Blacksmith => "smithy".into(),
        K::Mill => "windmill".into(),
        K::MarketHall => "market hall".into(),
        K::RodShop => "rod shop".into(),
        K::FishingSchool => "fishing school".into(),
        K::Roman => "Roman house".into(),
        K::FarmHut => "farm hut".into(),
        K::CropStore => "crop store".into(),
        k => format!("{k:?}").to_lowercase(),
    }
}

/// The door step of a building: the tile outside its door.
fn door_step(w: &World, b: &crate::world::Build) -> Option<(i32, i32)> {
    let (dx, dy) = b.door;
    let inside = |x: i32, y: i32| x >= b.x0 && x <= b.x1 && y >= b.y0 && y <= b.y1;
    [(dx, dy + 1), (dx, dy - 1), (dx + 1, dy), (dx - 1, dy)]
        .into_iter()
        .find(|&(x, y)| !inside(x, y) && standable(w, x, y))
        .or_else(|| stand_near(w, (dx, dy + 1), 4))
}

fn at_build(w: &World, b: crate::world::Build, site: &Site, size: u32) -> Option<Found> {
    let stand = door_step(w, &b)?;
    Some(Found {
        stand,
        face: toward(stand, b.door),
        at: b.door,
        what: format!("{} in {} ({size} buildings)", kind_name(b.kind), site.name()),
        build: Some(b),
        ..Default::default()
    })
}

/// Find the nearest `t` to `from`. Pure over the world and its seed, so
/// it can run on another thread.
pub(crate) fn find(w: &World, from: (i32, i32), t: Thing, tick: u64) -> Result<Found, String> {
    find_at(w, from, t, tick, 0.0, 0)
}

/// `find`, for a farm also given the farm clock now (minutes) and how
/// many other farms to list for `Members`.
pub(crate) fn find_at(w: &World, from: (i32, i32), t: Thing, tick: u64, now: f64, others: usize) -> Result<Found, String> {
    let _sp = crate::spike::scope("testjump find", 50.0).what(|| format!("{t:?}"));
    let seed = w.seed;
    match t {
        Build(kinds, lo, hi) => nearest_site(from, seed, |site| {
            if site.kind() == Some(VillageKind::Floating) {
                return None;
            }
            let size = site.size(seed);
            if size < lo || size > hi {
                return None;
            }
            let mut bs: Vec<_> = site.builds(seed).into_iter().filter(|b| kinds.contains(&b.kind)).collect();
            bs.sort_by_key(|b| cheb(b.door, from));
            bs.into_iter().find_map(|b| at_build(w, b, site, size))
        })
        .ok_or_else(|| {
            let what = kinds.iter().map(|k| kind_name(*k)).collect::<Vec<_>>().join(" or ");
            let size = match (lo, hi) {
                (0, ANY) => String::new(),
                (lo, ANY) => format!(" in a settlement of {lo}+ buildings"),
                (0, hi) => format!(" in a settlement under {} buildings", hi + 1),
                (lo, hi) => format!(" in a settlement of {lo} to {hi} buildings"),
            };
            format!("No {what}{size} within {} tiles.", SITE_STEPS[3])
        }),
        Layout(kind, n) => {
            let mut sigs: Vec<String> = Vec::new();
            let mut looked = 0;
            let mut last = None;
            let hit = nearest_site(from, seed, |site| {
                if looked >= 48 {
                    return Some(None);
                }
                let size = site.size(seed);
                let mut bs: Vec<_> = site.builds(seed).into_iter().filter(|b| b.kind == kind && crate::interior::enterable(b)).collect();
                bs.sort_by_key(|b| cheb(b.door, from));
                for b in bs {
                    looked += 1;
                    let Some(plan) = crate::interior::plan_for(w, &b) else { continue };
                    let mut rooms: Vec<String> = plan.rooms.iter().map(|r| format!("{:?}", r.purpose)).collect();
                    rooms.sort();
                    let sig = rooms.join(",");
                    if sigs.contains(&sig) {
                        continue;
                    }
                    sigs.push(sig.clone());
                    let f = at_build(w, b, site, size).map(|mut f| {
                        f.what = format!("{} (rooms: {})", f.what, sig.to_lowercase().replace(',', ", "));
                        f
                    });
                    if sigs.len() > n as usize {
                        return Some(f);
                    }
                    last = f;
                }
                None
            });
            match hit.flatten().or(last) {
                Some(f) => Ok(f),
                None => Err(format!("No enterable {} nearby.", kind_name(kind))),
            }
        }
        Well => nearest_site(from, seed, |site| {
            if site.kind() == Some(VillageKind::Floating) {
                return None;
            }
            let a = site.well();
            let at = (0..=2).flat_map(|k| ring(a, k, 1)).find(|&(x, y)| w.get_cached(x, y) == Tile::Well).unwrap_or(a);
            found(w, at, (at.0, at.1 + 1), format!("the well of {}", site.name())).ok()
        })
        .ok_or_else(|| "No village well nearby.".into()),
        Village(min) => nearest_site(from, seed, |site| {
            if site.kind() == Some(VillageKind::Floating) {
                return None;
            }
            let size = site.size(seed);
            if size < min {
                return None;
            }
            let a = site.well();
            found(w, a, (a.0, a.1 + 2), format!("{} ({size} buildings)", site.name())).ok()
        })
        .ok_or_else(|| format!("No settlement of {min}+ buildings within {} tiles.", SITE_STEPS[3])),
        LakeVillage => nearest_site(from, seed, |site| {
            let v = site.v.filter(|v| v.kind == VillageKind::Floating)?;
            let c = crate::world::causeway_of(&v, seed)?;
            let land = c.land[0];
            let stand = stand_near(w, land, 3)?;
            Some(Found {
                stand,
                face: (-c.dir.0.signum(), -c.dir.1.signum()),
                at: land,
                what: format!("the causeway to {}", site.name()),
                build: None,
                ..Default::default()
            })
        })
        .ok_or_else(|| "No lake village with a causeway nearby.".into()),
        Hamlet | StoneTown => {
            let want = |s: &Site| match t {
                Hamlet => s.kind() == Some(VillageKind::Hamlet),
                _ => s.kind() == Some(VillageKind::Town),
            };
            nearest_site(from, seed, |site| {
                if !want(site) {
                    return None;
                }
                let a = site.anchor;
                let wall = |p: (i32, i32)| crate::world::village_wall_at(p.0, p.1, seed);
                // Out from the well to the wall, south first, off the
                // middle line too since a gate may stand on it; then out
                // past the wall to open ground.
                for dir in [(0i32, 1i32), (0, -1), (1, 0), (-1, 0)] {
                    for off in [0, 4, -4, 8, -8] {
                        let base = (a.0 + dir.1.abs() * off, a.1 + dir.0.abs() * off);
                        let at = |k: i32| (base.0 + dir.0 * k, base.1 + dir.1 * k);
                        let Some((k, cell)) = (0..70).find_map(|k| wall(at(k)).map(|c| (k, c))) else { continue };
                        if t == StoneTown && cell.tier != crate::world::WallTier::Stone {
                            return None;
                        }
                        let past = (k + 1..k + 14).find(|&j| wall(at(j)).is_none()).unwrap_or(k + 6);
                        let out = at(past + 2);
                        let stand = (0..=5).flat_map(|r| ring(out, r, 1)).find(|&p| standable(w, p.0, p.1) && wall(p).is_none() && cheb(p, a) > cheb(at(k), a))?;
                        return Some(Found {
                            stand,
                            face: (-dir.0, -dir.1),
                            at: at(k),
                            what: format!("outside the {} of {}", if t == Hamlet { "palisade" } else { "stone wall" }, site.name()),
                            build: None,
                            ..Default::default()
                        });
                    }
                }
                None
            })
            .ok_or_else(|| if t == Hamlet { "No walled hamlet nearby.".into() } else { "No stone-walled town nearby.".into() })
        }
        Kitchen => {
            let pot = (-10, -28);
            let stand = ring(pot, 1, 1).into_iter().find(|&(x, y)| standable(w, x, y)).ok_or("The village kitchen has no free side.")?;
            Ok(Found { stand, face: toward(stand, pot), at: pot, what: "the village kitchen".into(), build: None, ..Default::default() })
        }
        Pyramid | Mine | Portal => {
            let hit = |x: i32, y: i32| match t {
                Pyramid => crate::world::dim_portal_for(x, y, seed) == Some(Dimension::Pyramid),
                Mine => crate::world::is_mine_entrance_anchor(x, y, seed),
                _ => crate::world::dim_portal_for(x, y, seed).is_some_and(|d| d != Dimension::Pyramid),
            };
            let name = |x: i32, y: i32| match t {
                Pyramid => "the pyramid".to_string(),
                Mine => "a mine entrance".to_string(),
                _ => format!("a portal to {}", crate::world::dim_portal_for(x, y, seed).map(|d| d.label()).unwrap_or("?")),
            };
            const CAP: i32 = 3000;
            for r in 0..CAP {
                for (x, y) in ring(from, r, 1) {
                    if y < 4 && hit(x, y) {
                        return found(w, (x, y), (x, y + 2), name(x, y));
                    }
                }
            }
            Err(format!("No {} within {CAP} tiles.", match t { Pyramid => "pyramid", Mine => "mine", _ => "portal" }))
        }
        Bridge => {
            for r in [64, 160, 400, 1000] {
                let mut bs = crate::hydro::bridges_near(from.0 - r, from.1 - r, from.0 + r, from.1 + r, seed);
                bs.retain(|b| !b.broken && crate::world::hydro_at(b.x, b.y, seed).deck());
                bs.sort_by_key(|b| cheb((b.x, b.y), from));
                for b in bs {
                    let end = if b.ew { (b.x - b.hl - 1, b.y) } else { (b.x, b.y - b.hl - 1) };
                    if let Some(stand) = stand_near(w, end, 3) {
                        return Ok(Found { stand, face: toward(stand, (b.x, b.y)), at: (b.x, b.y), what: "a bridge".into(), build: None, ..Default::default() });
                    }
                }
            }
            Err("No bridge within 1000 tiles.".into())
        }
        Road(bend) => find_road(w, from, bend),
        Shore => {
            for r in [80, 160, 320, 640, 1200] {
                let Some((ax, ay, rx, ry, _)) = crate::world::lake_in_rect(from.0 - r, from.1 - r, from.0 + r, from.1 + r, seed) else { continue };
                for (dx, dy) in [(0, 1), (1, 0), (-1, 0), (0, -1)] {
                    let reach = rx.max(ry) + 12;
                    let mut wet = None;
                    for k in 0..reach {
                        let (x, y) = (ax + dx * k, ay + dy * k);
                        let water = w.get_cached(x, y) == Tile::Water;
                        if water {
                            wet = Some((x, y));
                        } else if let Some(at) = wet {
                            if standable(w, x, y) && !crate::world::hydro_at(at.0, at.1, seed).river() {
                                return Ok(Found { stand: (x, y), face: (-dx, -dy), at, what: "a lake shore".into(), build: None, ..Default::default() });
                            }
                        }
                    }
                }
            }
            Err("No lake shore within 1200 tiles.".into())
        }
        River => {
            for r in (0..1500).step_by(8) {
                for (x, y) in ring(from, r, 8) {
                    if !crate::world::hydro_at(x, y, seed).river() {
                        continue;
                    }
                    for k in 0..=14 {
                        for p in ring((x, y), k, 1) {
                            if !standable(w, p.0, p.1) {
                                continue;
                            }
                            let wet = ring(p, 1, 1).into_iter().find(|&(qx, qy)| w.get_cached(qx, qy) == Tile::Water && crate::world::hydro_at(qx, qy, seed).river());
                            if let Some(at) = wet {
                                return Ok(Found { stand: p, face: toward(p, at), at, what: "a river bank".into(), build: None, ..Default::default() });
                            }
                        }
                    }
                }
            }
            Err("No river within 1500 tiles.".into())
        }
        Tundra => {
            let tundra = |x: i32, y: i32| crate::world::cached_biome_at(x, y, seed) == crate::world::Biome::Tundra;
            for r in (0..2500).step_by(16) {
                for (x, y) in ring(from, r, 16) {
                    if !tundra(x, y) {
                        continue;
                    }
                    let deep = (-2..=2).all(|i| (-2..=2).all(|j| tundra(x + i * 4, y + j * 4)));
                    if !deep {
                        continue;
                    }
                    let stand = (0..=8).flat_map(|k| ring((x, y), k, 1)).find(|&(a, b)| standable(w, a, b) && tundra(a, b));
                    if let Some(stand) = stand {
                        return Ok(Found { stand, face: (0, 1), at: stand, what: "the tundra".into(), build: None, ..Default::default() });
                    }
                }
            }
            Err("No tundra within 2500 tiles.".into())
        }
        CampSite => {
            let g = WildGround(w);
            for r in (0..600).step_by(3) {
                for (x, y) in ring(from, r, 3) {
                    if crate::camp::check_site(&g, x, y).is_ok() {
                        return Ok(Found { stand: (x, y), face: (0, -1), at: (x, y), what: "open ground in the wild".into(), build: None, ..Default::default() });
                    }
                }
            }
            Err("No camp site within 600 tiles.".into())
        }
        Merchant => find_merchant(w, from, tick),
        Farm(spot, when) => find_farm(w, from, spot, when, now, others),
    }
}

// ---- farms ----------------------------------------------------------------

type FarmRef = std::sync::Arc<crate::farms::Farm>;

/// The farm of a settlement, by its anchor.
pub(crate) fn farm_by_town(town: (i32, i32), seed: u32) -> Option<FarmRef> {
    crate::world::villages_in_rect(town.0, town.1, town.0, town.1, seed)
        .iter()
        .find(|v| (v.ax, v.ay) == town)
        .and_then(|v| crate::farms::farm_of(v, seed))
}

const FARM_DAY: f64 = crate::farms::life::DAY;
/// Days ahead a farm moment is looked for.
const FARM_DAYS: i64 = 42;

fn grow_is(g: Grow, s: crate::farms::life::Stage) -> bool {
    use crate::farms::life::Stage as S;
    match g {
        Grow::Ripe => matches!(s, S::Ripe),
        Grow::Growing => matches!(s, S::Growing(_)),
        Grow::Fallow => matches!(s, S::Fallow(_)),
        Grow::Ploughed => matches!(s, S::Ploughed | S::Harrowed | S::Manured),
        Grow::Sown => matches!(s, S::Sown),
        Grow::Stubble => matches!(s, S::Stubble | S::Cut { .. }),
    }
}

/// A standable tile near `p` off the crops: a headland, the yard or
/// outside the fence, nearest first; any standable tile failing that.
fn beside_farm(w: &World, farm: &crate::farms::Farm, p: (i32, i32), r: i32) -> Option<(i32, i32)> {
    use crate::farms::Cell;
    let tiles: Vec<(i32, i32)> = (1..=r).flat_map(|k| ring(p, k, 1)).collect();
    let open = |q: &(i32, i32)| standable(w, q.0, q.1);
    tiles
        .iter()
        .copied()
        .find(|q| open(q) && matches!(farm.cell(q.0, q.1), Some(Cell::Grass | Cell::Walk) | None))
        .or_else(|| tiles.iter().copied().find(open))
}

fn spot_name(s: FarmSpot) -> &'static str {
    match s {
        FarmSpot::Gate => "gate",
        FarmSpot::Hut => "hut",
        FarmSpot::Store => "crop store",
        FarmSpot::Field(Grow::Ripe) => "ripe field",
        FarmSpot::Field(Grow::Growing) => "growing field",
        FarmSpot::Field(Grow::Fallow) => "fallow field",
        FarmSpot::Field(Grow::Ploughed) => "ploughed field",
        FarmSpot::Field(Grow::Sown) => "sown field",
        FarmSpot::Field(Grow::Stubble) => "stubble field",
    }
}

/// Where to stand for a spot of a farm, and the minute it holds from
/// (`None`: now).
fn farm_spot(w: &World, farm: &crate::farms::Farm, spot: FarmSpot, now: f64) -> Option<(Found, Option<f64>)> {
    let seed = w.seed;
    let mk = |stand: (i32, i32), at: (i32, i32)| Found { stand, face: toward(stand, at), at, ..Default::default() };
    match spot {
        FarmSpot::Gate => {
            let stand = farm.track_path.iter().skip(1).copied().find(|p| standable(w, p.0, p.1)).or_else(|| stand_near(w, farm.gate, 3))?;
            Some((mk(stand, farm.gate), None))
        }
        FarmSpot::Hut => {
            let stand = door_step(w, &farm.hut)?;
            Some((Found { build: Some(farm.hut), ..mk(stand, farm.hut.door) }, None))
        }
        FarmSpot::Store => {
            let s = farm.store_step;
            let stand = if standable(w, s.0, s.1) { s } else { stand_near(w, s, 2)? };
            Some((mk(stand, farm.store.door), None))
        }
        FarmSpot::Field(g) => {
            let day0 = (now / FARM_DAY).floor() as i64;
            let times = std::iter::once(now).chain((day0 + 1..day0 + FARM_DAYS).map(|d| d as f64 * FARM_DAY + 12.0 * 60.0));
            for t in times {
                for (fi, f) in farm.fields.iter().enumerate() {
                    if f.order.is_empty() {
                        continue;
                    }
                    let i = f.order.len() / 2;
                    if !grow_is(g, crate::farms::life::look(farm, fi, i, t, seed).stage) {
                        continue;
                    }
                    let tile = f.order[i];
                    // The headland nearest the middle of the field.
                    let edge = f.order.iter().copied().min_by_key(|p| beside_farm(w, farm, *p, 1).map_or(i32::MAX, |_| cheb(*p, tile)))?;
                    let Some(stand) = beside_farm(w, farm, edge, 3) else { continue };
                    return Some((mk(stand, edge), (t > now).then_some(t)));
                }
            }
            None
        }
    }
}

/// The next moment `when` holds on a farm: the minute, and for a
/// farmer's act where to stand beside him and what he is at.
fn farm_when(w: &World, farm: &crate::farms::Farm, when: FarmWhen, now: f64) -> Option<(f64, Option<((i32, i32), (i32, i32), &'static str)>)> {
    let seed = w.seed;
    let day0 = (now / FARM_DAY).floor() as i64;
    for d in day0..day0 + FARM_DAYS {
        let base = d as f64 * FARM_DAY;
        match when {
            FarmWhen::Acts(acts, lo, hi) => {
                let plan = crate::farms::life::day_plan(farm, d, seed);
                for (k, segs) in plan.farmers.iter().enumerate() {
                    for s in segs {
                        if !acts.contains(&s.act) || s.t0 < lo as f64 * 60.0 || s.t0 > hi as f64 * 60.0 {
                            continue;
                        }
                        let m = base + s.t0 + ((s.t1 - s.t0) * 0.25).min(10.0);
                        if m <= now {
                            continue;
                        }
                        let Some(pose) = crate::farms::life::farmer_at(farm, k as u8, m, seed) else { continue };
                        if let Some(stand) = beside_farm(w, farm, pose.tile, 4) {
                            return Some((m, Some((stand, pose.tile, s.act.words()))));
                        }
                    }
                }
            }
            FarmWhen::Rain => {
                let plan = crate::farms::life::day_plan(farm, d, seed);
                let m = (base + 10.0 * 60.0).max(now);
                if (plan.rain >= 0.8 || plan.storm) && m < base + 20.0 * 60.0 {
                    return Some((m, None));
                }
            }
            FarmWhen::Stocked => {
                let m = (base + 18.0 * 60.0).max(now);
                let n: u32 = crate::farms::life::deposited(farm, m, seed).iter().map(|e| e.1).sum();
                if n >= 15 {
                    return Some((m, None));
                }
            }
        }
    }
    None
}

fn find_farm(w: &World, from: (i32, i32), spot: FarmSpot, when: Option<FarmWhen>, now: f64, others: usize) -> Result<Found, String> {
    let seed = w.seed;
    let mut tried = 0;
    let hit = nearest_site(from, seed, |site| {
        let v = site.v?;
        if tried >= 6 {
            return Some(None);
        }
        let farm = crate::farms::farm_of(&v, seed)?;
        tried += 1;
        let (mut f, mut minute) = farm_spot(w, &farm, spot, now)?;
        let mut doing = String::new();
        if let Some(when) = when {
            let (m, act) = farm_when(w, &farm, when, minute.unwrap_or(now))?;
            minute = (m > now).then_some(m);
            if let Some((stand, at, words)) = act {
                f = Found { stand, face: toward(stand, at), at, build: f.build, ..Default::default() };
                doing = format!(", the farmer {words}");
            }
        }
        let when_s = match minute {
            Some(m) => format!(" on farm day {} at {}", (m / FARM_DAY).floor() as i64, hhmm(((m % FARM_DAY) / 60.0) as f32)),
            None => String::new(),
        };
        f.what = format!("the {} of {}'s farm{doing}{when_s}", spot_name(spot), farm.name());
        f.town = Some(farm.town);
        f.minute = minute;
        Some(Some(f))
    });
    let mut f = match hit.flatten() {
        Some(f) => f,
        None => {
            let w = match when {
                Some(FarmWhen::Acts(a, ..)) => format!(" with a farmer {} in the next {FARM_DAYS} days", a.first().map_or("at work", |a| a.words())),
                Some(FarmWhen::Rain) => format!(" with heavy rain in the next {FARM_DAYS} days"),
                Some(FarmWhen::Stocked) => format!(" with a stocked store in the next {FARM_DAYS} days"),
                None => String::new(),
            };
            return Err(format!("No farm {} nearby{w}.", spot_name(spot)));
        }
    };
    if others > 0 {
        let town = f.town.unwrap_or(from);
        let mut list = Vec::new();
        nearest_site(town, seed, |site| {
            let v = site.v?;
            if (v.ax, v.ay) == town {
                return None;
            }
            crate::farms::farm_of(&v, seed)?;
            list.push((v.ax, v.ay));
            (list.len() >= others).then_some(())
        });
        f.others = list;
    }
    Ok(f)
}

/// `camp::Ground` over a world alone, for the search thread. The app's
/// own check runs again on the spot it returns.
struct WildGround<'a>(&'a World);

impl crate::camp::Ground for WildGround<'_> {
    fn tile(&self, x: i32, y: i32) -> Tile {
        self.0.get_cached(x, y)
    }
    fn road(&self, x: i32, y: i32) -> bool {
        crate::roads::road_tile(x, y, self.0.seed) == Some(Tile::Path)
    }
    fn near_settlement(&self, x: i32, y: i32, margin: i32) -> bool {
        !crate::world::settlements_near(x, y, margin, self.0.seed).is_empty()
    }
    fn occupied(&self, x: i32, y: i32) -> bool {
        self.0.person_on(x, y).is_some() || crate::npc::npc_at_dim(x, y, Dimension::Surface, self.0.seed).is_some()
    }
    fn farm(&self, x: i32, y: i32) -> bool {
        crate::farms::farms_near(x, y, self.0.seed).any(|f| f.claims(x, y, 0))
    }
}

/// Points along every way near `from`, nearest first, with the turn of
/// the road there (radians over about 8 tiles) and its heading.
fn road_points(from: (i32, i32), r: i32, seed: u32) -> Vec<((i32, i32), f32, (f32, f32), u32)> {
    let ways = crate::roads::ways_near(from.0 - r, from.1 - r, from.0 + r, from.1 + r, seed);
    let mut out = Vec::new();
    for way in &ways {
        let p = &way.pts;
        if p.len() < 3 {
            continue;
        }
        let mut len = vec![0.0f32; p.len()];
        for i in 1..p.len() {
            len[i] = len[i - 1] + ((p[i].0 - p[i - 1].0).powi(2) + (p[i].1 - p[i - 1].1).powi(2)).sqrt();
        }
        for i in 0..p.len() {
            let a = (0..i).rev().find(|&k| len[i] - len[k] >= 4.0);
            let b = (i + 1..p.len()).find(|&k| len[k] - len[i] >= 4.0);
            let (Some(a), Some(b)) = (a, b) else { continue };
            let h1 = (p[i].0 - p[a].0, p[i].1 - p[a].1);
            let h2 = (p[b].0 - p[i].0, p[b].1 - p[i].1);
            let turn = (h1.1.atan2(h1.0) - h2.1.atan2(h2.0)).abs();
            let turn = turn.min(std::f32::consts::TAU - turn);
            let tile = (p[i].0.round() as i32, p[i].1.round() as i32);
            out.push((tile, turn, h2, way.id));
        }
    }
    out.sort_by_key(|(t, ..)| cheb(*t, from));
    out
}

fn find_road(w: &World, from: (i32, i32), bend: Bend) -> Result<Found, String> {
    let seed = w.seed;
    for r in [64, 160, 400, 900] {
        let pts = road_points(from, r, seed);
        for (k, &(tile, turn, head, id)) in pts.iter().enumerate() {
            if k > 4000 {
                break;
            }
            let ok = match bend {
                Bend::Straight => turn < 0.06,
                Bend::Bend => turn > 0.6,
                Bend::Junction => pts.iter().any(|&(t2, _, _, id2)| id2 != id && cheb(t2, tile) <= 1),
            };
            if !ok || !standable(w, tile.0, tile.1) || crate::roads::road_tile(tile.0, tile.1, seed) != Some(Tile::Path) {
                continue;
            }
            let face = (head.0.round() as i32, head.1.round() as i32);
            let what = match bend {
                Bend::Straight => "a straight road",
                Bend::Bend => "a bend in the road",
                Bend::Junction => "a road junction",
            };
            return Ok(Found { stand: tile, face: if face == (0, 0) { (0, 1) } else { face }, at: tile, what: what.into(), build: None, ..Default::default() });
        }
    }
    Err("No such road within 900 tiles.".into())
}

fn find_merchant(w: &World, from: (i32, i32), tick: u64) -> Result<Found, String> {
    use crate::wayfarer::Kind;
    let near = |people: &[crate::wayfarer::Walker]| {
        people.iter().filter(|p| p.kind == Kind::Merchant && p.fig == 0).min_by_key(|p| cheb(p.tile, from)).map(|p| p.tile)
    };
    let mut hit = near(&w.people);
    if hit.is_none() {
        // Nobody about: sample the road traffic at points out along the
        // roads, nearest first.
        let mut tried: Vec<(i32, i32)> = Vec::new();
        'out: for r in [160, 400, 900] {
            for (tile, ..) in road_points(from, r, w.seed) {
                if tried.len() >= 40 {
                    break 'out;
                }
                if tried.iter().any(|t| cheb(*t, tile) < 48) {
                    continue;
                }
                tried.push(tile);
                if let Some(t) = near(&crate::wayfarer::sample(w, tile, tick)) {
                    hit = Some(t);
                    break 'out;
                }
            }
        }
    }
    let at = hit.ok_or("No merchant on the roads nearby.")?;
    let stand = (1..=4).flat_map(|k| ring(at, k, 1)).find(|&(x, y)| standable(w, x, y)).ok_or("No ground beside the merchant.")?;
    Ok(Found { stand, face: toward(stand, at), at, what: "a merchant on the road".into(), build: None, ..Default::default() })
}

// ---- the app side -------------------------------------------------------

/// Names `tp <thing>` knows.
const THINGS: &[(&str, Thing)] = &[
    ("church", Build(&[K::Church], 0, ANY)),
    ("organ", Build(&[K::Church], 14, ANY)),
    ("chapel", Build(&[K::Church], 0, 13)),
    ("shrine", Build(&[K::Shrine], 0, ANY)),
    ("cottage", Build(&[K::Cottage], 0, ANY)),
    ("lhouse", Build(&[K::LHouse], 0, ANY)),
    ("twostorey", Build(&[K::TwoStorey], 0, ANY)),
    ("hut", Build(&[K::DirtHut], 0, ANY)),
    ("fisherhut", Build(&[K::FishersHut], 0, ANY)),
    ("house", Build(HOUSES, 0, ANY)),
    ("tavern", Build(&[K::Tavern], 0, ANY)),
    ("smithy", Build(&[K::Blacksmith], 0, ANY)),
    ("mill", Build(&[K::Mill], 0, ANY)),
    ("windmill", Build(&[K::Mill], 0, ANY)),
    ("prison", Build(&[K::Prison], 0, ANY)),
    ("lighthouse", Build(&[K::Lighthouse], 0, ANY)),
    ("watchtower", Build(&[K::Watchtower], 0, ANY)),
    ("warehouse", Build(&[K::Warehouse], 0, ANY)),
    ("boathouse", Build(&[K::Boathouse], 0, ANY)),
    ("roman", Build(&[K::Roman], 0, ANY)),
    ("market", Build(&[K::MarketHall], 0, ANY)),
    ("rodshop", Build(&[K::RodShop], 0, ANY)),
    ("school", Build(&[K::FishingSchool], 0, ANY)),
    ("pyramid", Pyramid),
    ("mine", Mine),
    ("portal", Portal),
    ("well", Well),
    ("lakevillage", LakeVillage),
    ("causeway", LakeVillage),
    ("bridge", Bridge),
    ("road", Road(Bend::Straight)),
    ("bend", Road(Bend::Bend)),
    ("junction", Road(Bend::Junction)),
    ("lake", Shore),
    ("shore", Shore),
    ("river", River),
    ("tundra", Tundra),
    ("hamlet", Hamlet),
    ("town", StoneTown),
    ("village", Village(1)),
    ("city", Village(14)),
    ("camp", CampSite),
    ("wild", CampSite),
    ("kitchen", Kitchen),
    ("merchant", Merchant),
    ("farm", Farm(FarmSpot::Gate, None)),
    ("farmhut", Farm(FarmSpot::Hut, None)),
    ("cropstore", Farm(FarmSpot::Store, None)),
];

fn parse_hour(s: &str) -> Option<f32> {
    match s {
        "dawn" => return Some(6.0),
        "morning" => return Some(8.0),
        "noon" | "day" => return Some(12.0),
        "dusk" | "evening" => return Some(19.5),
        "night" => return Some(23.0),
        "midnight" => return Some(0.0),
        _ => {}
    }
    let (h, m) = match s.split_once(':') {
        Some((h, m)) => (h.parse::<f32>().ok()?, m.parse::<f32>().ok()?),
        None => (s.parse::<f32>().ok()?, 0.0),
    };
    ((0.0..24.0).contains(&h) && (0.0..60.0).contains(&m)).then_some(h + m / 60.0)
}

fn hhmm(h: f32) -> String {
    let m = (h * 60.0).round() as u32 % 1440;
    format!("{}:{:02}", m / 60, m % 60)
}

/// The free-form commands, by first word.
const CMDS: &[&str] = &["tp", "time", "weather", "day", "give", "money", "camp", "cook", "speed", "noclip", "where", "back", "jump", "dhelp", "farmday", "member"];

/// Whether a command line is one of ours. `camp` and `cook` alone are
/// the game's own menus, so they only count with arguments.
pub(crate) fn is_cmd(cmd: &str) -> bool {
    let mut w = cmd.split_whitespace();
    let Some(first) = w.next() else { return false };
    let args = w.next().is_some();
    CMDS.contains(&first) && (args || !matches!(first, "camp" | "cook" | "tp" | "give" | "money" | "jump" | "farmday" | "member"))
}

impl App {
    // ---- keys and the rail --------------------------------------------

    /// F11 runs the selected checklist entry's jump, Shift+F11 goes back.
    /// Hooked atop `handle_key` while the rail is showing.
    pub(crate) fn jump_key(&mut self, key: KeyEvent) -> bool {
        if cfg!(feature = "demo") {
            return false;
        }
        let shift = key.modifiers.contains(crossterm::event::KeyModifiers::SHIFT);
        match key.code {
            KeyCode::F(11) if shift => self.jump_back(),
            KeyCode::F(23) => self.jump_back(),
            KeyCode::F(11) if self.testlist.shown() => self.jump_selected(),
            _ => return false,
        }
        true
    }

    /// Run the selected entry's next variant.
    pub(crate) fn jump_selected(&mut self) {
        let (id, section, v) = self.testlist.selected();
        match jump_for(id, section) {
            Jump::Nothing(why) => self.narrator.say(format!("[{id}] {why}.")),
            Jump::Go(setups) => {
                let k = v % setups.len();
                self.testlist.next_variant(setups.len());
                if id == "m-debug" {
                    self.jump.unlocked = true;
                }
                self.run_steps(setups[k].steps.to_vec(), format!("[{id}] {}", setups[k].label));
            }
        }
    }

    /// Once a tick: a [go] click on the rail, and a search finishing.
    pub(crate) fn tick_jump(&mut self) {
        if self.testlist.take_go() {
            self.jump_selected();
        }
        self.jump_poll();
    }

    // ---- running a setup ----------------------------------------------

    /// Close whatever is open and stop whatever is running, so a jump
    /// lands in a plain overworld.
    fn jump_settle(&mut self) {
        self.menu = None;
        self.camp_halt();
        if self.cast.is_some() {
            self.cancel_cast();
        }
        if self.indoors.is_some() {
            self.leave_now();
        }
        self.fade = None;
        self.indoor_folk.clear();
        self.cancel_walk();
        self.pending_click = None;
        self.held_dir = None;
        if !matches!(self.scene, Scene::Overworld) {
            self.scene = Scene::Overworld;
        }
    }

    /// Run a list of steps; a `Go` is searched for first, on another
    /// thread, and the rest applied once it is found.
    pub(crate) fn run_steps(&mut self, steps: Vec<Step>, label: String) {
        if self.jump.pending.is_some() {
            self.narrator.say("Still looking for the last one...");
            return;
        }
        self.jump_settle();
        crate::weather::pin(None);
        let go = steps.iter().find_map(|s| if let Go(t) = s { Some(*t) } else { None });
        let Some(t) = go else {
            self.apply_steps(&steps, None, &label);
            return;
        };
        let from = if self.world.dim == Dimension::Surface { (self.player.x, self.player.y) } else { (0, 2) };
        let world = self.world.snapshot();
        let tick = self.anim_tick;
        let now = self.farm_clock();
        let others = steps.iter().map(|s| if let Members(n) = s { *n as usize } else { 0 }).max().unwrap_or(0);
        let (tx, rx) = std::sync::mpsc::channel();
        let work = move || {
            let _ = tx.send(find_at(&world, from, t, tick, now, others));
        };
        if cfg!(test) {
            work();
        } else {
            self.narrator.say(format!("{label}: looking..."));
            std::thread::spawn(work);
        }
        self.jump.pending = Some(Pending { rx, steps, label });
        self.jump_poll();
    }

    fn jump_poll(&mut self) {
        let Some(p) = self.jump.pending.as_ref() else { return };
        let res = match p.rx.try_recv() {
            Ok(r) => r,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(_) => Err("The search died.".into()),
        };
        let p = self.jump.pending.take().unwrap();
        match res {
            Ok(f) => {
                self.jump_settle();
                self.apply_steps(&p.steps, Some(f), &p.label);
            }
            Err(e) => self.narrator.say(format!("{}: {e}", p.label)),
        }
    }

    /// Put the player on `to`, remembering where they were.
    fn jump_to(&mut self, to: (i32, i32), face: (i32, i32)) {
        self.jump.back = Some((self.world.dim, self.player.x, self.player.y));
        self.world.dim = Dimension::Surface;
        self.player.on_boat = false;
        self.player.x = to.0;
        self.player.y = to.1;
        self.player.facing = face;
        self.step_from = None;
        self.step_tick = None;
        self.snap_player_to_walkable();
        self.mark_seen_around_player();
        self.check_biome_change();
    }

    fn apply_steps(&mut self, steps: &[Step], found: Option<Found>, label: &str) {
        let mut did: Vec<String> = Vec::new();
        let mut got: Vec<String> = Vec::new();
        for st in steps {
            match *st {
                Go(t) => {
                    let Some(f) = found.as_ref() else { continue };
                    let mut stand = f.stand;
                    if t == CampSite && !self.camp_site_ok(stand.0, stand.1) {
                        // The thread could not see people or finds.
                        let alt = (1..=8).flat_map(|k| ring(f.stand, k, 1)).find(|&(x, y)| self.camp_site_ok(x, y));
                        match alt {
                            Some(a) => stand = a,
                            None => {
                                self.narrator.say(format!("{label}: the camp site found is taken. Try again."));
                                return;
                            }
                        }
                    }
                    self.jump_to(stand, f.face);
                    if let Some(m) = f.minute {
                        self.set_farm_minute(m);
                    }
                    did.push(format!("{} at {},{}", f.what, stand.0, stand.1));
                }
                Use(kind) => {
                    let k = self.indoors.as_ref().and_then(|i| i.plan.items.iter().position(|it| it.kind == kind));
                    match k {
                        Some(k) => {
                            self.indoor_click(super::indoors::Hit::Item(k));
                            did.push(format!("walking up to the {kind:?} to use it").to_lowercase());
                        }
                        None => did.push(format!("(no {kind:?} here)").to_lowercase()),
                    }
                }
                Members(n) => {
                    let line = self.set_members(n as usize, found.as_ref());
                    got.push(line);
                }
                JoinHere | Unjoin | Overdue(_) => {
                    let line = self.farm_membership(*st, found.as_ref());
                    did.push(line);
                }
                Enter => {
                    let b = found.as_ref().and_then(|f| f.build).filter(crate::interior::enterable);
                    match b {
                        Some(b) if self.enter(b) => did.push("in through the door".into()),
                        _ => did.push("(no interior to walk into)".into()),
                    }
                }
                Hour(h) => {
                    self.set_hour(h);
                    did.push(hhmm(h));
                }
                Weather(w) => {
                    crate::weather::pin(Some(w));
                    did.push(w.value().to_lowercase());
                }
                Days(n) => {
                    self.saved_play_secs += n as u64 * 24 * 360;
                    did.push(format!("+{n} day{}", if n == 1 { "" } else { "s" }));
                }
                Money(n) => {
                    self.player.valu = self.player.valu.saturating_add(n);
                    got.push(format!("{n}$V"));
                }
                Wood(n) => {
                    self.player.wood += n;
                    got.push(format!("{n} wood"));
                }
                Item(name, n) => {
                    self.give_item(name, n);
                    got.push(format!("{n} {name}"));
                }
                Ingot(name, n) => {
                    *self.player.ingots.entry(name.to_string()).or_insert(0) += n;
                    got.push(format!("{n} {name} ingot"));
                }
                Fish(n) => {
                    let k = self.give_fish(n);
                    got.push(format!("{k} fish"));
                }
                Bait(n) => {
                    self.player.bait.add("earthworm", n);
                    got.push(format!("{n} earthworm"));
                }
                Kit(t) => {
                    self.set_kit(t);
                    self.camp.pitch = None;
                    did.push(format!("camp set packed ({})", tiers_line(t)));
                }
                Unkit => {
                    self.camp.owned = false;
                    self.camp.pitch = None;
                    did.push("camp set taken away (tiers and P.D.S. kept)".into());
                }
                Camp(t) => {
                    self.set_kit(t);
                    self.pitch_built(self.player.x, self.player.y);
                    did.push(format!("camp up ({})", tiers_line(t)));
                }
                Ingredients(id) => {
                    got.extend(self.give_ingredients(id));
                }
                Cook(id) => {
                    got.extend(self.give_ingredients(id));
                    if let Some(p) = self.camp.pitch.as_mut() {
                        p.doused = false;
                    }
                    if let Some(i) = crate::cooking::index_of(id) {
                        if let Some((cx, cy)) = self.camp.pitch.as_ref().map(|p| (p.x, p.y)) {
                            self.player.x = cx;
                            self.player.y = cy;
                        }
                        self.camp_cookbook_at(i);
                        did.push(format!("cookbook on {}", crate::cooking::RECIPES[i].name));
                    }
                }
                Open(m) => match m {
                    Menu::Camp => {
                        let k = self.is_near_cooking_pot();
                        self.open_camp_menu(false, k);
                    }
                    Menu::Pds => {
                        let at = self.camp.pitch.as_ref().map(|p| (p.x + Part::Storage.offset().0, p.y + Part::Storage.offset().1));
                        if let Some((x, y)) = at {
                            self.camp_interact(x, y);
                        }
                    }
                    Menu::Debug => {
                        self.jump.unlocked = true;
                        self.scene = Scene::Debug { cursor: 0 };
                        self.mode = Mode::Insert;
                        did.push("debug console open, commands unlocked".into());
                    }
                    Menu::Store => match found.as_ref().filter(|f| f.town.is_some()) {
                        Some(f) => self.open_crop_store(f.at.0, f.at.1),
                        None => did.push("(no crop store to open)".into()),
                    },
                },
                NormalSpeed => {
                    self.jump.speed = None;
                    did.push("normal speed".into());
                }
            }
        }
        let mut line = format!("{label}: {}", if did.is_empty() { "done".to_string() } else { did.join(", ") });
        if !got.is_empty() {
            line.push_str(&format!(". Granted: {}", got.join(", ")));
        }
        if found.is_some() {
            line.push_str(". Shift+F11 or :back returns");
        }
        line.push('.');
        self.narrator.say(line);
    }

    // ---- the kit's effects --------------------------------------------

    /// Forward to the next time the clock reads `h`.
    pub(crate) fn set_hour(&mut self, h: f32) {
        let now = crate::gametime::game_minutes(self.total_play_secs()) % 1440;
        let want = ((h.rem_euclid(24.0) * 60.0).round() as u64) % 1440;
        let ahead = (want + 1440 - now) % 1440;
        self.saved_play_secs += ahead * 6;
    }

    fn give_item(&mut self, name: &str, n: u32) {
        use crate::item::{Category, Item};
        let cat = match name {
            "pebble" => Category::Mineral,
            _ => Category::Plant,
        };
        for _ in 0..n {
            self.player.items.push(Item { name: name.to_string(), category: cat, description: "From the debug tools.".into() });
        }
    }

    /// Cheap edible panfish, for roasting and stowing. Returns how many.
    fn give_fish(&mut self, n: u32) -> u32 {
        let pick = crate::fishlist::fish()
            .iter()
            .filter(|f| crate::cooking::in_class(f, crate::cooking::Class::Panfish))
            .min_by_key(|f| f.sell_price());
        let Some(f) = pick else { return 0 };
        for _ in 0..n {
            self.player.inventory.push(f);
        }
        n
    }

    /// Everything a recipe takes, once. Returns what was given.
    fn give_ingredients(&mut self, id: &str) -> Vec<String> {
        use crate::cooking::Src;
        let mut got = Vec::new();
        let Some(r) = crate::cooking::recipe(id) else { return got };
        for (ing, n) in r.ings {
            let Some(i) = crate::cooking::ing_by(ing) else { continue };
            match i.src {
                Src::Fish(_) | Src::Species(_) => {
                    let f = crate::fishlist::fish().iter().filter(|f| crate::cooking::fish_fits(i, f)).min_by_key(|f| f.sell_price());
                    if let Some(f) = f {
                        for _ in 0..*n {
                            self.player.inventory.push(f);
                        }
                        got.push(format!("{n} {}", f.name));
                    }
                }
                // Farm produce goes where a crop store puts it: the
                // `crop:<id>` stack.
                Src::Crop { .. } if crate::crops::item_ids().any(|c| c == i.id) => {
                    self.player.bait.add(&crate::crops::bait_id(i.id), *n);
                    got.push(format!("{n} {}", i.name));
                }
                Src::Forage | Src::Staple(_) | Src::Crop { .. } => {
                    self.give_item(i.id, *n);
                    got.push(format!("{n} {}", i.name));
                }
            }
        }
        got
    }

    fn set_kit(&mut self, t: [u8; 3]) {
        self.camp_halt();
        self.camp.owned = true;
        for p in Part::ALL {
            self.camp.tiers[p.idx()] = t[p.idx()].clamp(1, p.max_tier());
        }
    }

    /// The camp standing at (x, y), every piece up, the player at its
    /// centre. A camp pitched elsewhere is rolled up first.
    fn pitch_built(&mut self, x: i32, y: i32) {
        let mut built = [0.0f32; 3];
        for p in Part::ALL {
            built[p.idx()] = self.camp.phases(p) as f32;
        }
        self.camp.pitch = Some(crate::camp::Pitch { x, y, built, doused: false });
        self.player.x = x;
        self.player.y = y;
    }

    // ---- farms ----------------------------------------------------------

    /// Forward until the farm clock reads minute `m`. The game clock
    /// moves with it: they are the same play time.
    pub(crate) fn set_farm_minute(&mut self, m: f64) {
        let now = self.farm_clock();
        if m > now {
            self.saved_play_secs += ((m - now) * 6.0).ceil() as u64;
        }
    }

    fn found_farm(&self, f: Option<&Found>) -> Option<FarmRef> {
        farm_by_town(f?.town?, self.world.seed)
    }

    /// Exactly `n` memberships, none at the farm found: cancel that one
    /// and any beyond `n`, then join the nearest others, paying as usual.
    fn set_members(&mut self, n: usize, f: Option<&Found>) -> String {
        let seed = self.world.seed;
        let week = crate::farms::ledger::week_of(self.farm_clock());
        if let Some(t) = f.and_then(|f| f.town) {
            self.farm_ledger.cancel(t);
        }
        while self.farm_ledger.members.len() > n {
            self.farm_ledger.members.pop();
        }
        let mut joined = Vec::new();
        for town in f.map(|f| f.others.clone()).unwrap_or_default() {
            if self.farm_ledger.members.len() >= n {
                break;
            }
            let Some(farm) = farm_by_town(town, seed) else { continue };
            let mut valu = self.player.valu;
            if self.farm_ledger.join(&farm, week, &mut valu).is_ok() {
                self.player.valu = valu;
                joined.push(farm.name());
            }
        }
        format!(
            "{} memberships{}",
            self.farm_ledger.members.len(),
            if joined.is_empty() { String::new() } else { format!(" (joined {})", joined.join(", ")) }
        )
    }

    fn farm_membership(&mut self, st: Step, f: Option<&Found>) -> String {
        let Some(farm) = self.found_farm(f) else { return "(no farm)".into() };
        let week = crate::farms::ledger::week_of(self.farm_clock());
        let name = farm.name();
        match st {
            Unjoin => {
                self.farm_ledger.cancel(farm.town);
                format!("not a member at {name}")
            }
            JoinHere => {
                if self.farm_ledger.member(farm.town).is_none() && self.farm_ledger.members.len() >= crate::farms::ledger::MAX_MEMBERSHIPS {
                    self.farm_ledger.members.pop();
                }
                let mut free = u64::MAX / 2;
                let _ = self.farm_ledger.join(&farm, week, &mut free);
                format!("a paid-up member at {name} (fee waived)")
            }
            Overdue(k) => {
                if self.farm_ledger.member(farm.town).is_none() {
                    if self.farm_ledger.members.len() >= crate::farms::ledger::MAX_MEMBERSHIPS {
                        self.farm_ledger.members.pop();
                    }
                    self.farm_ledger.members.push(crate::farms::ledger::Membership { town: farm.town, name: name.clone(), paid_through: week, taken_week: week, taken: 0 });
                }
                if let Some(m) = self.farm_ledger.members.iter_mut().find(|m| m.town == farm.town) {
                    m.paid_through = week - k;
                }
                // The week's notices go out again on the next tick.
                self.farm_ledger.noticed_week = week - 1;
                match k {
                    1 => format!("this week's fee at {name} owed (notice next tick)"),
                    _ => format!("{name} unpaid for {k} weeks (lapses next tick)"),
                }
            }
            _ => String::new(),
        }
    }

    // ---- back -----------------------------------------------------------

    pub(crate) fn jump_back(&mut self) {
        let Some((dim, x, y)) = self.jump.back.take() else {
            self.narrator.say("No jump to go back from.");
            return;
        };
        self.jump_settle();
        self.world.dim = dim;
        self.player.x = x;
        self.player.y = y;
        self.step_from = None;
        self.step_tick = None;
        self.snap_player_to_walkable();
        self.mark_seen_around_player();
        self.check_biome_change();
        self.narrator.say(format!("Back to {x},{y}."));
    }

    // ---- the free-form commands -----------------------------------------

    /// One of `CMDS`, already matched by `is_cmd` and the gate.
    pub(crate) fn debug_cmd(&mut self, cmd: &str) {
        let words: Vec<&str> = cmd.split_whitespace().collect();
        let arg = |i: usize| words.get(i).copied().unwrap_or("");
        let say = |app: &mut App, s: String| app.narrator.say(s);
        match words[0] {
            "dhelp" => {
                say(self, "Debug: tp <x> <y> | tp <thing> | where | back | time <h[:mm]|noon|dusk|night> | weather <name|auto> | day [n]".into());
                say(self, "Debug: give <wood|pebble|fish|bait|iron|<ingredient>> [n] | money <n> | camp <shelter> <kitchen> <pds> | cook <recipe> | speed <x> | noclip | jump <checklist id> | farmday <act|rain|stocked> | member <n>".into());
                let names: Vec<&str> = THINGS.iter().map(|t| t.0).collect();
                say(self, format!("tp things: {}", names.join(" ")));
            }
            "tp" => {
                if let (Ok(x), Ok(y)) = (arg(1).parse::<i32>(), arg(2).parse::<i32>()) {
                    self.jump_settle();
                    self.jump_to((x, y), self.player.facing);
                    say(self, format!("Teleported to {},{}. :back returns.", self.player.x, self.player.y));
                    return;
                }
                let name = words[1..].join("").to_lowercase().replace(['-', '_'], "");
                match THINGS.iter().find(|(n, _)| *n == name) {
                    Some(&(n, t)) => self.run_steps(vec![Go(t)], format!("tp {n}")),
                    None => say(self, format!("tp: no '{name}'. Try :dhelp.")),
                }
            }
            "where" => {
                let (x, y) = (self.player.x, self.player.y);
                let seed = self.world.seed;
                let biome = crate::world::cached_biome_at(x, y, seed);
                let near = crate::world::settlements_near(x, y, 400, seed);
                let best = near.iter().min_by_key(|(a, _)| cheb(*a, (x, y)));
                let town = match best {
                    Some((a, _)) => {
                        let name = crate::world::location_name_at(a.0, a.1, seed).unwrap_or_else(|| "?".into());
                        format!("{name} at {},{} ({} tiles, {} buildings)", a.0, a.1, cheb(*a, (x, y)), crate::world::settlement_size_at(a.0, a.1, seed))
                    }
                    None => "none within 400".into(),
                };
                let tile = self.world.get_cached(x, y);
                say(self, format!("At {x},{y} in {} ({}), on {tile:?}. Nearest settlement: {town}. {}", self.world.dim.label(), biome.label(), hhmm(crate::gametime::hour_f(self.total_play_secs()))));
            }
            "back" => self.jump_back(),
            "time" => match parse_hour(arg(1)) {
                Some(h) => {
                    self.set_hour(h);
                    say(self, format!("Clock forward to {}.", hhmm(h)));
                }
                None => say(self, "time: give an hour, e.g. 9, 19:30, noon, dusk, night.".into()),
            },
            "weather" => match arg(1) {
                "auto" | "off" | "" => {
                    crate::weather::pin(None);
                    say(self, "Weather: the day's own again.".into());
                }
                "storm" => {
                    crate::weather::pin(Some(crate::weather::Weather::Thunderstorm));
                    say(self, "Weather pinned: thunderstorm.".into());
                }
                name => match crate::weather::by_name(&words[1..].join("")) {
                    Some(w) => {
                        crate::weather::pin(Some(w));
                        say(self, format!("Weather pinned: {}.", w.value().to_lowercase()));
                    }
                    None => say(self, format!("weather: no '{name}' (clear, cloudy, rain, snow, fog, windy, thunderstorm, auto).")),
                },
            },
            "day" => {
                let n: u32 = arg(1).trim_start_matches('+').parse().unwrap_or(1).clamp(1, 3650);
                self.apply_steps(&[Days(n)], None, "day");
            }
            "money" => {
                let n: u64 = arg(1).parse().unwrap_or(0);
                self.player.valu = self.player.valu.saturating_add(n);
                say(self, format!("Granted {n}$V."));
            }
            "give" => {
                let (name, n) = match words.last().and_then(|w| w.parse::<u32>().ok()) {
                    Some(n) if words.len() > 2 => (words[1..words.len() - 1].join(" "), n),
                    _ => (words[1..].join(" "), 1),
                };
                let n = n.min(999);
                let name = name.to_lowercase();
                let step = match name.trim_end_matches('s') {
                    "wood" | "log" => Wood(n),
                    "fish" => Fish(n),
                    "bait" | "earthworm" => Bait(n),
                    "money" | "valu" => Money(n as u64),
                    "pebble" => Item("pebble", n),
                    "wildflower" => Item("wildflower", n),
                    "iron" | "copper" | "silver" | "gold" => {
                        let ore = ["iron", "copper", "silver", "gold"].into_iter().find(|o| name.starts_with(o)).unwrap_or("iron");
                        Ingot(ore, n)
                    }
                    _ => match crate::cooking::INGS.iter().find(|i| i.id == name || i.name.eq_ignore_ascii_case(&name)) {
                        Some(i) if !matches!(i.src, crate::cooking::Src::Fish(_) | crate::cooking::Src::Species(_)) => Item(i.id, n),
                        _ => {
                            say(self, format!("give: no '{name}'. wood, pebble, wildflower, fish, bait, iron/copper/silver/gold, or a cooking ingredient."));
                            return;
                        }
                    },
                };
                self.apply_steps(&[step], None, "give");
            }
            "camp" => {
                let t: Vec<u8> = words[1..].iter().filter_map(|w| w.parse().ok()).collect();
                if t.len() != 3 {
                    say(self, "camp: three tiers, shelter kitchen P.D.S., e.g. camp 2 3 1.".into());
                    return;
                }
                let t = [t[0], t[1], t[2]];
                let here = self.camp.pitch.as_ref().map(|p| (p.x, p.y));
                match here {
                    Some((x, y)) => {
                        self.set_kit(t);
                        let (px, py) = (self.player.x, self.player.y);
                        self.pitch_built(x, y);
                        self.player.x = px;
                        self.player.y = py;
                        say(self, format!("Camp rebuilt at {x},{y}: {}.", tiers_line(t)));
                    }
                    None => {
                        self.set_kit(t);
                        say(self, format!("Camp set packed: {}.", tiers_line(t)));
                    }
                }
            }
            "cook" => {
                let want = words[1..].join(" ").to_lowercase();
                let r = crate::cooking::RECIPES.iter().find(|r| r.id == want || r.name.to_lowercase() == want).or_else(|| {
                    crate::cooking::RECIPES.iter().find(|r| r.id.starts_with(&want) || r.name.to_lowercase().contains(&want))
                });
                let Some(r) = r else {
                    say(self, format!("cook: no recipe '{want}'."));
                    return;
                };
                let near = self.camp.pitch.as_ref().is_some_and(|p| cheb((p.x, p.y), (self.player.x, self.player.y)) <= 3);
                let mut t = self.camp.tiers;
                t[Part::Kitchen.idx()] = t[Part::Kitchen.idx()].max(r.tier);
                let t = [t[0].max(1), t[1], t[2].max(1)];
                let label = format!("cook {}", r.name);
                if near {
                    let (x, y) = self.camp.pitch.as_ref().map(|p| (p.x, p.y)).unwrap();
                    self.jump_settle();
                    self.set_kit(t);
                    self.pitch_built(x, y);
                    self.apply_steps(&[Cook(r.id)], None, &label);
                } else {
                    self.run_steps(vec![Go(CampSite), Weather(crate::weather::Weather::Clear), Camp(t), Cook(r.id)], label);
                }
            }
            "speed" => {
                let m: f32 = arg(1).parse().unwrap_or(1.0);
                let m = m.clamp(0.25, 8.0);
                self.jump.speed = (m != 1.0).then_some(m);
                say(self, format!("Walking speed x{m} (a step a tick at most, about x3)."));
            }
            "noclip" => {
                self.jump.noclip = !self.jump.noclip;
                say(self, format!("Noclip {}.", if self.jump.noclip { "on: walk through anything" } else { "off" }));
            }
            "farmday" => {
                let want = arg(1).to_lowercase();
                let when = match want.as_str() {
                    "rain" => Some(FarmWhen::Rain),
                    "stocked" | "store" => Some(FarmWhen::Stocked),
                    w => FARM_ACTS.iter().find(|(n, _)| *n == w).map(|(_, a)| FarmWhen::Acts(a, 0.0, 24.0)),
                };
                match when {
                    Some(when) => self.run_steps(vec![Go(Farm(FarmSpot::Gate, Some(when)))], format!("farmday {want}")),
                    None => {
                        let names: Vec<&str> = FARM_ACTS.iter().map(|a| a.0).collect();
                        say(self, format!("farmday: one of {}, rain, stocked.", names.join(" ")));
                    }
                }
            }
            "member" => match arg(1).parse::<u8>() {
                Ok(n) if n as usize <= crate::farms::ledger::MAX_MEMBERSHIPS => {
                    self.run_steps(vec![Go(Farm(FarmSpot::Store, None)), Money(5000), Members(n), Open(Menu::Store)], format!("member {n}"))
                }
                _ => say(self, format!("member: 0 to {} other memberships.", crate::farms::ledger::MAX_MEMBERSHIPS)),
            },
            "jump" => {
                let id = arg(1);
                match self.testlist.select(id) {
                    true => self.jump_selected(),
                    false => say(self, format!("jump: no checklist entry '{id}'.")),
                }
            }
            _ => {}
        }
    }
}

fn tiers_line(t: [u8; 3]) -> String {
    Part::ALL
        .iter()
        .map(|p| p.tier(t[p.idx()].clamp(1, p.max_tier())).map(|x| x.name).unwrap_or("?"))
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests;
