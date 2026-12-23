//! Camping: the camp set, its three parts and their tiers, where a camp
//! may stand, the tap-tempo model that drives building it, the P.D.S.,
//! and what the renderer is told about all of it (`Show`).
//!
//! Pure game rules, no UI and no `App`: the glue lives in `app/camp.rs`
//! and the models in `iso/camp.rs`. See docs/context/camping.md.

use crate::weather::Weather;
use crate::world::Tile;
use serde::{Deserialize, Serialize};

// ---- parts and tiers -------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Part {
    Shelter,
    Kitchen,
    Storage,
}

impl Part {
    pub const ALL: [Part; 3] = [Part::Shelter, Part::Kitchen, Part::Storage];

    pub fn idx(self) -> usize {
        self as usize
    }

    pub fn label(self) -> &'static str {
        match self {
            Part::Shelter => "shelter",
            Part::Kitchen => "kitchen",
            Part::Storage => "P.D.S.",
        }
    }

    /// Where the piece stands relative to the camp centre, which is the
    /// tile the player works from. The camera looks up the (-1, -1)
    /// diagonal, so nothing stands on it next to the player: the shelter
    /// is behind the fire, the store to his left.
    pub fn offset(self) -> (i32, i32) {
        match self {
            Part::Shelter => (-1, -2),
            Part::Kitchen => (0, -1),
            Part::Storage => (-1, 0),
        }
    }

    pub fn tiers(self) -> &'static [Tier] {
        match self {
            Part::Shelter => SHELTER,
            Part::Kitchen => KITCHEN,
            Part::Storage => STORAGE,
        }
    }

    /// Tier `t` (1-based), if it exists.
    pub fn tier(self, t: u8) -> Option<&'static Tier> {
        (t >= 1).then(|| self.tiers().get(t as usize - 1)).flatten()
    }

    pub fn max_tier(self) -> u8 {
        self.tiers().len() as u8
    }
}

/// What a phase of building looks like on the character.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Pose {
    #[default]
    Idle,
    /// Swinging a mallet at a stake.
    Hammer,
    /// Hauling a pole or canvas up.
    Haul,
    /// Down on a knee at the ground: stacking stones, tucking hay.
    Crouch,
    /// Striking sparks off a flint.
    Strike,
    // Cooking poses.
    Roast,
    Fan,
    Chop,
    Stir,
    Pour,
    Flip,
    Shake,
    Mash,
    Knead,
}

/// One phase of putting a piece up: the key that drives it, what the
/// player is told he is doing, and how he looks doing it.
#[derive(Clone, Copy, Debug)]
pub struct Phase {
    pub key: char,
    pub verb: &'static str,
    pub pose: Pose,
}

const fn ph(key: char, verb: &'static str, pose: Pose) -> Phase {
    Phase { key, verb, pose }
}

#[derive(Clone, Copy, Debug)]
pub struct Cost {
    pub valu: u64,
    pub wood: u32,
    /// Loose items by name (`player.items`).
    pub items: &'static [(&'static str, u32)],
    /// Ingots by ore name.
    pub ingots: &'static [(&'static str, u32)],
}

#[derive(Clone, Copy, Debug)]
pub struct Tier {
    pub name: &'static str,
    pub blurb: &'static str,
    /// What reaching this tier unlocks, one line.
    pub unlocks: &'static str,
    /// Cost to reach this tier from the one below; tier 1's is the
    /// camp set's share.
    pub cost: Cost,
    pub phases: &'static [Phase],
    /// P.D.S. slots, zero elsewhere.
    pub slots: usize,
}

const NONE: &[(&str, u32)] = &[];

pub const SHELTER: &[Tier] = &[
    Tier {
        name: "Hay Bed",
        blurb: "A heap of hay, a blanket and four stakes to keep it honest.",
        unlocks: "sleep in fair weather",
        cost: Cost { valu: 0, wood: 0, items: NONE, ingots: NONE },
        phases: &[
            ph('a', "drive the corner stakes", Pose::Hammer),
            ph('s', "fork the hay into a heap", Pose::Haul),
            ph('d', "tuck the blanket in", Pose::Crouch),
        ],
        slots: 0,
    },
    Tier {
        name: "Tent",
        blurb: "Canvas over two poles. Keeps out rain, snow and sand; not thunder.",
        unlocks: "sleep in rain, snow, wind and sand",
        cost: Cost { valu: 450, wood: 20, items: &[("wildflower", 4)], ingots: &[("copper", 2)] },
        phases: &[
            ph('a', "hammer in the pegs", Pose::Hammer),
            ph('s', "raise the poles", Pose::Haul),
            ph('d', "haul the canvas taut", Pose::Haul),
            ph('a', "peg out the skirt", Pose::Hammer),
        ],
        slots: 0,
    },
    Tier {
        name: "Reinforced Tent",
        blurb: "Double canvas, storm flaps and guy lines to every compass point.",
        unlocks: "sleep through thunderstorms and blizzards",
        cost: Cost { valu: 1600, wood: 40, items: NONE, ingots: &[("iron", 4), ("silver", 2)] },
        phases: &[
            ph('a', "hammer in the pegs", Pose::Hammer),
            ph('s', "raise the poles", Pose::Haul),
            ph('d', "haul the canvas taut", Pose::Haul),
            ph('a', "drive the storm stakes", Pose::Hammer),
            ph('s', "run out the guy lines", Pose::Haul),
            ph('d', "lash down the storm flaps", Pose::Crouch),
        ],
        slots: 0,
    },
];

pub const KITCHEN: &[Tier] = &[
    Tier {
        name: "Campfire",
        blurb: "A ring of stones and a fire in it. Fish on a stick, sparks in your eye.",
        unlocks: "roasting and skewers",
        cost: Cost { valu: 0, wood: 0, items: NONE, ingots: NONE },
        phases: &[
            ph('a', "scrape out the fire pit", Pose::Hammer),
            ph('s', "stack the ring stones", Pose::Crouch),
            ph('d', "strike the fire", Pose::Strike),
        ],
        slots: 0,
    },
    Tier {
        name: "Cooking Pot",
        blurb: "An iron pot on a tripod over the fire. Soup is now legally possible.",
        unlocks: "soups, stews and chowders (chop, stir, pour)",
        cost: Cost { valu: 300, wood: 10, items: NONE, ingots: &[("iron", 3)] },
        phases: &[
            ph('a', "scrape out the fire pit", Pose::Hammer),
            ph('s', "stack the ring stones", Pose::Crouch),
            ph('d', "strike the fire", Pose::Strike),
            ph('a', "drive the tripod legs", Pose::Hammer),
            ph('s', "hang the pot", Pose::Haul),
        ],
        slots: 0,
    },
    Tier {
        name: "Field Kitchen",
        blurb: "A plank bench, a griddle over the coals and a spice box with too many drawers.",
        unlocks: "fried and griddled dishes (flip, season, mash)",
        cost: Cost { valu: 900, wood: 25, items: &[("pebble", 8)], ingots: &[("iron", 2), ("copper", 2)] },
        phases: &[
            ph('a', "scrape out the fire pit", Pose::Hammer),
            ph('s', "stack the ring stones", Pose::Crouch),
            ph('d', "strike the fire", Pose::Strike),
            ph('a', "drive the tripod legs", Pose::Hammer),
            ph('s', "hang the pot", Pose::Haul),
            ph('d', "lash the bench together", Pose::Crouch),
            ph('a', "seat the griddle", Pose::Hammer),
        ],
        slots: 0,
    },
    Tier {
        name: "Camp Oven",
        blurb: "A clay and stone dome beside the fire, with a smoke shelf. Every dish, at last.",
        unlocks: "breads, pies and smoked fish (knead, bake): every recipe",
        cost: Cost { valu: 2400, wood: 30, items: &[("pebble", 24)], ingots: &[("silver", 3), ("gold", 1)] },
        phases: &[
            ph('a', "scrape out the fire pit", Pose::Hammer),
            ph('s', "stack the ring stones", Pose::Crouch),
            ph('d', "strike the fire", Pose::Strike),
            ph('a', "drive the tripod legs", Pose::Hammer),
            ph('s', "hang the pot", Pose::Haul),
            ph('d', "lash the bench together", Pose::Crouch),
            ph('a', "seat the griddle", Pose::Hammer),
            ph('s', "build up the clay dome", Pose::Crouch),
            ph('d', "fire the oven", Pose::Strike),
        ],
        slots: 0,
    },
];

pub const STORAGE: &[Tier] = &[
    Tier {
        name: "P.D.S. Pouch",
        blurb: "Physics Defying Storage, pouch model. Larger inside than outside. Do not climb in.",
        unlocks: "8 stacks of storage that weigh nothing when packed",
        cost: Cost { valu: 0, wood: 0, items: NONE, ingots: NONE },
        phases: &[
            ph('a', "stake the pouch down", Pose::Hammer),
            ph('s', "unfold the inside of it", Pose::Haul),
            ph('d', "tie the drawstring", Pose::Crouch),
        ],
        slots: 8,
    },
    Tier {
        name: "P.D.S. Barrel",
        blurb: "A barrel with the same disregard for volume. The manufacturer denies any liability.",
        unlocks: "16 stacks",
        cost: Cost { valu: 500, wood: 30, items: NONE, ingots: &[("iron", 2)] },
        phases: &[
            ph('a', "knock the hoops down", Pose::Hammer),
            ph('s', "roll it upright", Pose::Haul),
            ph('d', "seat the lid", Pose::Crouch),
            ph('a', "tap the bung in", Pose::Hammer),
        ],
        slots: 16,
    },
    Tier {
        name: "P.D.S. Big Chest",
        blurb: "Iron-bound, brass-cornered and a theoretical cubic league inside. Packs to a pocket.",
        unlocks: "32 stacks",
        cost: Cost { valu: 1800, wood: 50, items: NONE, ingots: &[("iron", 4), ("gold", 2)] },
        phases: &[
            ph('a', "square the plinth", Pose::Hammer),
            ph('s', "heave the chest on", Pose::Haul),
            ph('d', "bolt the corners", Pose::Crouch),
            ph('a', "rivet the bands", Pose::Hammer),
            ph('s', "swing the lid up", Pose::Haul),
        ],
        slots: 32,
    },
];

/// The camp set itself: Hay Bed, Campfire and P.D.S. Pouch in a roll.
pub const CAMP_SET: Cost = Cost { valu: 150, wood: 12, items: &[("pebble", 6)], ingots: NONE };

/// Most of one kind a P.D.S. slot holds.
pub const STACK_MAX: u32 = 99;

// ---- where a camp may stand -----------------------------------------

/// Tiles kept clear between a camp and the edge of any settlement.
pub const SETTLEMENT_MARGIN: i32 = 24;

/// Cells the camp needs, relative to its centre: every piece plus the
/// spill of a tent's guy lines and the oven's dome.
pub fn footprint() -> impl Iterator<Item = (i32, i32)> {
    (-3..=1).flat_map(|dy| (-2..=1).map(move |dx| (dx, dy)))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    NoKit,
    AlreadyPitched,
    NotOutside,
    OnBoat,
    NearSettlement,
    Water,
    Road,
    Blocked,
    Farm,
}

impl Refusal {
    pub fn line(self) -> &'static str {
        match self {
            Refusal::NoKit => "You have no camp set. The village cook can make you one.",
            Refusal::AlreadyPitched => "Your camp is already pitched somewhere. Pack it up first.",
            Refusal::NotOutside => "Camps go up in the open air of the surface world.",
            Refusal::OnBoat => "Not on a boat. The tent pegs would sink.",
            Refusal::NearSettlement => "Too close to a settlement. Walk well out into the wild first.",
            Refusal::Water => "Too wet here. A camp needs dry ground all round.",
            Refusal::Road => "That is a road. Somebody's cart would come through your tent.",
            Refusal::Blocked => "Not enough clear ground here: trees, rocks or buildings in the way.",
            Refusal::Farm => "That is somebody's field.",
        }
    }
}

/// What a placement check asks of the world.
pub trait Ground {
    fn tile(&self, x: i32, y: i32) -> Tile;
    fn road(&self, x: i32, y: i32) -> bool;
    /// Any settlement within `margin` tiles.
    fn near_settlement(&self, x: i32, y: i32, margin: i32) -> bool;
    /// A person, a find or anything else that is not terrain.
    fn occupied(&self, x: i32, y: i32) -> bool;
    /// A town farm's ground: fields, yard, track or crop store. The app
    /// answers from `crate::farms`; test grounds have none.
    fn farm(&self, _x: i32, _y: i32) -> bool {
        false
    }
}

fn wet(t: Tile) -> bool {
    matches!(t, Tile::Water | Tile::BathWater | Tile::Dock) || format!("{t:?}").contains("Water")
}

/// Whether a camp centred on `(x, y)` may go up. Checks in order of the
/// most useful thing to tell the player.
pub fn check_site(g: &impl Ground, x: i32, y: i32) -> Result<(), Refusal> {
    if g.near_settlement(x, y, SETTLEMENT_MARGIN) {
        return Err(Refusal::NearSettlement);
    }
    let cells: Vec<(i32, i32)> = footprint().map(|(dx, dy)| (x + dx, y + dy)).collect();
    if cells.iter().any(|&(cx, cy)| wet(g.tile(cx, cy))) {
        return Err(Refusal::Water);
    }
    if cells.iter().any(|&(cx, cy)| g.road(cx, cy) || g.tile(cx, cy) == Tile::Path) {
        return Err(Refusal::Road);
    }
    if cells.iter().any(|&(cx, cy)| g.farm(cx, cy)) {
        return Err(Refusal::Farm);
    }
    let open = |t: Tile| matches!(t, Tile::Grass | Tile::Sand | Tile::Flower | Tile::Pebble);
    if cells.iter().any(|&(cx, cy)| !open(g.tile(cx, cy)) || ((cx, cy) != (x, y) && g.occupied(cx, cy))) {
        return Err(Refusal::Blocked);
    }
    Ok(())
}

// ---- weather ---------------------------------------------------------

/// The shelter tier a weather needs: 1 fair, 2 wet or wild, 3 storm.
pub fn weather_need(w: Weather) -> u8 {
    match w {
        Weather::Thunderstorm | Weather::Blizzard => 3,
        Weather::Rain | Weather::Snow | Weather::Sandstorm | Weather::Windy => 2,
        _ => 1,
    }
}

/// Whether a shelter of this tier lets you sleep and keeps the fire in.
pub fn sheltered(tier: u8, w: Weather) -> bool {
    tier >= weather_need(w)
}

// ---- tap tempo -------------------------------------------------------

/// Interval band, in seconds between taps, that earns full pace: about
/// three to seven taps a second, a brisk but sustainable mash.
pub const IDEAL_LO: f32 = 0.14;
pub const IDEAL_HI: f32 = 0.30;
/// Interval at which the pace has fallen to nothing.
pub const SLOW: f32 = 1.0;
/// Faster than this is not a finger, it is key repeat.
pub const REPEAT_GAP: f32 = 0.07;
/// The most a held key (repeat) can drive the pace to.
pub const HOLD_PACE: f32 = 0.32;
/// Steady taps in a row that start the speed-build flourish.
pub const COMBO_AT: u32 = 8;

/// Smoothed tap tempo. Feed it presses with `tap`, key repeat with
/// `hold`, and step it with `tick`; read `pace` (0..1) and `speed`.
#[derive(Clone, Debug, Default)]
pub struct Tempo {
    last: Option<f64>,
    held: f64,
    ivl: f32,
    dev: f32,
    target: f32,
    pub pace: f32,
    pub combo: u32,
    /// Bumped on every accepted tap, so the animation can land a blow.
    pub beats: u32,
}

/// How good a smoothed interval is, before steadiness.
pub fn rate_score(ivl: f32) -> f32 {
    if ivl < IDEAL_LO {
        let t = ((ivl - REPEAT_GAP) / (IDEAL_LO - REPEAT_GAP)).clamp(0.0, 1.0);
        0.45 + 0.55 * t
    } else if ivl <= IDEAL_HI {
        1.0
    } else {
        (1.0 - (ivl - IDEAL_HI) / (SLOW - IDEAL_HI)).clamp(0.0, 1.0)
    }
}

impl Tempo {
    /// A real key press at `now` seconds.
    pub fn tap(&mut self, now: f64) {
        if let Some(l) = self.last {
            let d = (now - l) as f32;
            if d < REPEAT_GAP {
                // Faster than fingers go: the terminal repeating a held
                // key as presses. Counts as holding, not mashing.
                self.hold(now);
                return;
            }
            if d > SLOW * 1.4 {
                self.ivl = 0.5;
                self.dev = 0.15;
                self.combo = 0;
            } else {
                let e = (d - self.ivl).abs();
                self.ivl = self.ivl * 0.55 + d * 0.45;
                self.dev = self.dev * 0.65 + e * 0.35;
            }
        } else {
            self.ivl = 0.5;
            self.dev = 0.15;
        }
        self.last = Some(now);
        let steady = (1.0 - self.dev / self.ivl.max(0.05) * 1.8).clamp(0.0, 1.0);
        let rate = rate_score(self.ivl);
        self.target = rate * (0.55 + 0.45 * steady);
        if steady > 0.55 && rate > 0.8 {
            self.combo += 1;
        } else {
            self.combo /= 2;
        }
        // Every tap visibly nudges, even the first.
        self.pace = (self.pace + 0.05).min(1.0);
        self.beats = self.beats.wrapping_add(1);
    }

    /// A key-repeat event (or presses too fast to be taps).
    pub fn hold(&mut self, now: f64) {
        self.held = now;
        self.combo = 0;
        self.target = HOLD_PACE;
        // Repeats do not reset the tap clock: letting go and tapping
        // again picks the rhythm up where it was.
        if self.last.is_none() {
            self.last = Some(now);
            self.ivl = 0.5;
        }
    }

    /// Step by `dt` seconds at time `now`.
    pub fn tick(&mut self, now: f64, dt: f32) {
        let since_tap = self.last.map(|l| (now - l) as f32).unwrap_or(f32::MAX);
        let since_hold = (now - self.held) as f32;
        let grace = (self.ivl * 1.6).max(0.35);
        let holding = since_hold < 0.15;
        if holding {
            self.target = self.target.min(HOLD_PACE).max(HOLD_PACE * 0.9);
        } else if since_tap > grace {
            self.target *= (-dt / 0.30).exp();
            if since_tap > grace * 2.0 {
                self.combo = 0;
            }
        }
        if self.target > self.pace && !holding && since_tap > grace {
            self.target = self.pace;
        }
        let k = if self.target > self.pace { 6.0 } else { 3.0 };
        self.pace += (self.target - self.pace) * (1.0 - (-dt * k).exp());
        if holding {
            self.pace = self.pace.min(HOLD_PACE);
        }
        if self.pace < 0.01 && self.target < 0.01 {
            self.pace = 0.0;
        }
        self.pace = self.pace.clamp(0.0, 1.0);
    }

    pub fn flourish(&self) -> bool {
        self.combo >= COMBO_AT && self.pace > 0.75
    }

    /// Work done per second relative to a perfect pace.
    pub fn speed(&self) -> f32 {
        self.pace * if self.flourish() { 1.25 } else { 1.0 }
    }
}

/// Phases built per second at full speed.
pub const BUILD_RATE: f32 = 0.42;
/// Packing runs this much faster than building.
pub const PACK_MULT: f32 = 1.7;

// ---- the saved camp --------------------------------------------------

/// Something in the P.D.S.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Stow {
    /// A fish species, by name.
    Fish(String),
    /// A loose item, kept whole so its category and blurb survive.
    Item(crate::item::Item),
    Wood,
    /// An ingot, by ore name.
    Ingot(String),
    /// A cooked dish: recipe id and grade.
    Dish(String, u8),
}

impl PartialEq for Stow {
    fn eq(&self, o: &Self) -> bool {
        match (self, o) {
            (Stow::Fish(a), Stow::Fish(b)) | (Stow::Ingot(a), Stow::Ingot(b)) => a == b,
            (Stow::Item(a), Stow::Item(b)) => a.name == b.name && a.category == b.category,
            (Stow::Wood, Stow::Wood) => true,
            (Stow::Dish(a, g), Stow::Dish(b, h)) => a == b && g == h,
            _ => false,
        }
    }
}

impl Stow {
    pub fn name(&self) -> String {
        match self {
            Stow::Fish(n) => n.clone(),
            Stow::Item(i) => i.name.clone(),
            Stow::Wood => "wood".into(),
            Stow::Ingot(n) => format!("{n} ingot"),
            Stow::Dish(id, g) => {
                let name = crate::cooking::recipe(id).map(|r| r.name).unwrap_or("dish");
                format!("{name} ({})", crate::cooking::GRADES[(*g as usize).min(4)].name)
            }
        }
    }
}

/// A camp standing in the world.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Pitch {
    pub x: i32,
    pub y: i32,
    /// Phases standing per part, 0 packed up to the tier's phase count.
    pub built: [f32; 3],
    /// The fire went out in weather the shelter could not keep off.
    #[serde(default)]
    pub doused: bool,
}

/// A timed boost to one stat, percent, until a game-clock second.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Boost {
    pub stat: String,
    pub pct: f32,
    pub until: u64,
    #[serde(default)]
    pub label: String,
}

/// Everything about camping the save keeps. All behind serde defaults.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Camp {
    #[serde(default)]
    pub owned: bool,
    /// Tier per part, 0 for none (only before the set is crafted).
    #[serde(default)]
    pub tiers: [u8; 3],
    /// P.D.S. contents: one stack per slot.
    #[serde(default)]
    pub pds: Vec<(Stow, u32)>,
    #[serde(default)]
    pub pitch: Option<Pitch>,
    /// Cooked dishes carried in the pack.
    #[serde(default)]
    pub dishes: Vec<(String, u8)>,
    /// Live boosts from meals and sleep.
    #[serde(default)]
    pub boosts: Vec<Boost>,
    /// Cook count per recipe id, which is what mastery reads.
    #[serde(default)]
    pub cooked: std::collections::BTreeMap<String, u32>,
}

impl Camp {
    pub fn craft_set(&mut self) {
        self.owned = true;
        for t in self.tiers.iter_mut() {
            *t = (*t).max(1);
        }
    }

    pub fn tier(&self, p: Part) -> u8 {
        self.tiers[p.idx()]
    }

    pub fn phases(&self, p: Part) -> usize {
        p.tier(self.tier(p)).map(|t| t.phases.len()).unwrap_or(0)
    }

    /// How much of a piece stands, 0..=1.
    pub fn standing(&self, p: Part) -> f32 {
        let n = self.phases(p).max(1) as f32;
        self.pitch.as_ref().map(|s| (s.built[p.idx()] / n).clamp(0.0, 1.0)).unwrap_or(0.0)
    }

    pub fn complete(&self, p: Part) -> bool {
        self.standing(p) >= 0.999
    }

    /// Every piece is down: the camp can be rolled up.
    pub fn all_packed(&self) -> bool {
        self.pitch.as_ref().is_none_or(|s| s.built.iter().all(|b| *b <= 0.0))
    }

    /// The tile a piece stands on, if a camp is pitched.
    pub fn piece_at(&self, x: i32, y: i32) -> Option<Part> {
        let s = self.pitch.as_ref()?;
        Part::ALL.into_iter().find(|p| {
            let (dx, dy) = p.offset();
            (s.x + dx, s.y + dy) == (x, y) && s.built[p.idx()] > 0.0
        })
    }

    /// Advance a piece's build (or pack) by `dt` at `speed`. Returns the
    /// phase index the work is in after the step, and whether the job
    /// finished. Never moves the other way from the job.
    pub fn work(&mut self, p: Part, packing: bool, speed: f32, dt: f32) -> (usize, bool) {
        let n = self.phases(p) as f32;
        let Some(s) = self.pitch.as_mut() else { return (0, true) };
        let b = &mut s.built[p.idx()];
        let d = speed.max(0.0) * BUILD_RATE * dt;
        if packing {
            *b = (*b - d * PACK_MULT).max(0.0);
            let i = (b.ceil() as usize).saturating_sub(1);
            (i, *b <= 0.0)
        } else {
            *b = (*b + d).min(n);
            ((b.floor() as usize).min(n as usize - 1), *b >= n)
        }
    }

    pub fn slots(&self) -> usize {
        Part::Storage.tier(self.tier(Part::Storage)).map(|t| t.slots).unwrap_or(0)
    }

    /// Put `n` of a thing in. Returns how many fitted.
    pub fn stow(&mut self, what: Stow, n: u32) -> u32 {
        let mut left = n;
        for (s, c) in self.pds.iter_mut() {
            if *s == what && *c < STACK_MAX {
                let k = left.min(STACK_MAX - *c);
                *c += k;
                left -= k;
            }
        }
        while left > 0 && self.pds.len() < self.slots() {
            let k = left.min(STACK_MAX);
            self.pds.push((what.clone(), k));
            left -= k;
        }
        n - left
    }

    /// Take up to `n` out of slot `i`.
    pub fn unstow(&mut self, i: usize, n: u32) -> Option<(Stow, u32)> {
        let (s, c) = self.pds.get_mut(i)?;
        let k = n.min(*c);
        *c -= k;
        let out = (s.clone(), k);
        if *c == 0 {
            self.pds.remove(i);
        }
        Some(out)
    }

    /// Live boost for a stat at a game-clock second, percent.
    pub fn boost(&self, stat: &str, secs: u64) -> f32 {
        self.boosts.iter().filter(|b| b.until > secs && b.stat == stat).map(|b| b.pct).sum()
    }

    /// Drop expired boosts and set a new one, replacing any with the
    /// same label (one meal, one night's rest at a time).
    pub fn set_boost(&mut self, b: Boost, secs: u64) {
        self.boosts.retain(|o| o.until > secs && o.label != b.label);
        self.boosts.push(b);
    }
}

// ---- what the renderer sees ------------------------------------------

/// The vessel over the fire while cooking.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Vessel {
    #[default]
    None,
    /// A fish on a stick over the flames.
    Spit,
    Pot,
    Pan,
    Oven,
    /// The chopping board on the bench (or a flat stone).
    Board,
}

/// The cooking going on at the fire, as drawn.
#[derive(Clone, Copy, Debug, Default)]
pub struct Cook {
    pub vessel: Vessel,
    /// What is in or on the vessel, albedo.
    pub food: [f32; 3],
    /// How browned (0 raw .. 1 done .. 1.3 burnt).
    pub done: f32,
    /// Second side's browning, for the spit and the pan.
    pub done2: f32,
    /// Spit or pan turn, radians (0 one side up, PI the other).
    pub turn: f32,
    /// Pot fill 0..1 and its stirring swirl, radians.
    pub level: f32,
    pub swirl: f32,
    pub steam: f32,
    /// Fire heat 0..1, which sizes the flames.
    pub heat: f32,
    /// An ingredient dropping in: its colour and 0..1 of the fall.
    pub drop: Option<([f32; 3], f32)>,
    /// Cuts made on the board, 0..=8.
    pub cuts: u8,
    /// A finished dish held up: its colour and 0..1 of the reveal.
    pub reveal: Option<([f32; 3], f32)>,
}

/// One piece as drawn.
#[derive(Clone, Copy, Debug, Default)]
pub struct PieceShow {
    /// 1-based tier, 0 for nothing there.
    pub tier: u8,
    /// Phases standing, fractional: `stage` floor is the last complete
    /// phase, the fraction how far into the next.
    pub built: f32,
    /// Phase count at this tier.
    pub phases: u8,
    /// Work going on at it now, 0..1, for dust and sparks.
    pub busy: f32,
}

/// Everything about the camp the renderer needs, published on
/// `World::camp`. Default is no camp.
#[derive(Clone, Debug, Default)]
pub struct Show {
    /// Camp centre tile, if pitched.
    pub at: Option<(i32, i32)>,
    pub pieces: [PieceShow; 3],
    /// Fire 0 out .. 1 roaring.
    pub fire: f32,
    pub cook: Option<Cook>,
    /// The player's work pose, its phase in radians (one blow per turn)
    /// and the way he faces.
    pub pose: Pose,
    pub work: f32,
    pub face: (f32, f32),
    /// Rain on the canvas, 0..1, for the storm flaps to shake.
    pub wind: f32,
    /// Camera lens while building or cooking: magnification (0 or 1 is
    /// none), the eye's offset from the player in tiles, and how far
    /// the surroundings are dimmed out of focus, 0..1.
    pub zoom: f32,
    pub focus: (f32, f32),
    pub blur: f32,
}

impl Show {
    /// The piece standing at a world tile.
    pub fn piece_at(&self, x: i32, y: i32) -> Option<(Part, PieceShow)> {
        let (cx, cy) = self.at?;
        Part::ALL.into_iter().find_map(|p| {
            let (dx, dy) = p.offset();
            let s = self.pieces[p.idx()];
            ((cx + dx, cy + dy) == (x, y) && s.tier > 0 && s.built > 0.0).then_some((p, s))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    struct Fake {
        tiles: HashMap<(i32, i32), Tile>,
        roads: Vec<(i32, i32)>,
        town: Option<(i32, i32)>,
    }

    impl Ground for Fake {
        fn tile(&self, x: i32, y: i32) -> Tile {
            self.tiles.get(&(x, y)).copied().unwrap_or(Tile::Grass)
        }
        fn road(&self, x: i32, y: i32) -> bool {
            self.roads.contains(&(x, y))
        }
        fn near_settlement(&self, x: i32, y: i32, m: i32) -> bool {
            self.town.is_some_and(|(tx, ty)| (tx - x).abs() <= m && (ty - y).abs() <= m)
        }
        fn occupied(&self, _: i32, _: i32) -> bool {
            false
        }
    }

    fn open() -> Fake {
        Fake { tiles: HashMap::new(), roads: Vec::new(), town: None }
    }

    #[test]
    fn open_meadow_is_fine() {
        assert_eq!(check_site(&open(), 100, 100), Ok(()));
    }

    #[test]
    fn refuses_near_a_settlement() {
        let mut g = open();
        g.town = Some((110, 100));
        assert_eq!(check_site(&g, 100, 100), Err(Refusal::NearSettlement));
        assert_eq!(check_site(&g, 100 - SETTLEMENT_MARGIN - 20, 100), Ok(()));
    }

    #[test]
    fn refuses_water_in_the_footprint() {
        let mut g = open();
        g.tiles.insert((99, 99), Tile::Water);
        assert_eq!(check_site(&g, 100, 100), Err(Refusal::Water));
    }

    #[test]
    fn refuses_roads() {
        let mut g = open();
        g.roads.push((101, 100));
        assert_eq!(check_site(&g, 100, 100), Err(Refusal::Road));
        let mut g = open();
        g.tiles.insert((100, 99), Tile::Path);
        assert_eq!(check_site(&g, 100, 100), Err(Refusal::Road));
    }

    #[test]
    fn refuses_trees_and_walls() {
        let mut g = open();
        g.tiles.insert((98, 98), Tile::TreeTrunk);
        assert_eq!(check_site(&g, 100, 100), Err(Refusal::Blocked));
        let mut g = open();
        g.tiles.insert((100, 101), Tile::Wall);
        assert_eq!(check_site(&g, 100, 100), Err(Refusal::Blocked));
    }

    #[test]
    fn the_home_village_is_refused_on_the_real_world() {
        struct Real(u32);
        impl Ground for Real {
            fn tile(&self, _: i32, _: i32) -> Tile {
                Tile::Grass
            }
            fn road(&self, _: i32, _: i32) -> bool {
                false
            }
            fn near_settlement(&self, x: i32, y: i32, m: i32) -> bool {
                !crate::world::settlements_near(x, y, m, self.0).is_empty()
            }
            fn occupied(&self, _: i32, _: i32) -> bool {
                false
            }
        }
        let g = Real(0xDEAD_BEEF);
        assert_eq!(check_site(&g, 0, 0), Err(Refusal::NearSettlement));
        assert_eq!(check_site(&g, 40 + SETTLEMENT_MARGIN - 10, 0), Err(Refusal::NearSettlement));
    }

    #[test]
    fn weather_gating_per_tier() {
        assert!(sheltered(1, Weather::Clear));
        assert!(sheltered(1, Weather::Fog));
        assert!(!sheltered(1, Weather::Rain));
        assert!(sheltered(2, Weather::Rain));
        assert!(sheltered(2, Weather::Snow));
        assert!(!sheltered(2, Weather::Thunderstorm));
        assert!(!sheltered(2, Weather::Blizzard));
        assert!(sheltered(3, Weather::Thunderstorm));
        assert!(sheltered(3, Weather::Blizzard));
    }

    fn run(t: &mut Tempo, from: f64, secs: f64, step: f64, tap_every: Option<f64>, repeat: bool) -> f64 {
        let mut now = from;
        let mut next = from;
        while now < from + secs {
            if let Some(e) = tap_every {
                if now >= next {
                    if repeat {
                        t.hold(now)
                    } else {
                        t.tap(now)
                    }
                    next += e;
                }
            }
            t.tick(now, step as f32);
            now += step;
        }
        now
    }

    #[test]
    fn steady_taps_reach_top_pace_and_the_flourish() {
        let mut t = Tempo::default();
        run(&mut t, 0.0, 4.0, 0.01, Some(0.2), false);
        assert!(t.pace > 0.9, "pace {}", t.pace);
        assert!(t.flourish());
    }

    #[test]
    fn silence_decays_to_a_halt() {
        let mut t = Tempo::default();
        let now = run(&mut t, 0.0, 3.0, 0.01, Some(0.2), false);
        run(&mut t, now, 3.0, 0.01, None, false);
        assert_eq!(t.pace, 0.0);
    }

    #[test]
    fn held_key_repeat_is_mediocre() {
        let mut t = Tempo::default();
        run(&mut t, 0.0, 4.0, 0.01, Some(0.033), true);
        assert!(t.pace <= HOLD_PACE + 1e-3 && t.pace > 0.15, "pace {}", t.pace);
        // Autorepeat delivered as presses (no event types) is the same.
        let mut t = Tempo::default();
        run(&mut t, 0.0, 4.0, 0.01, Some(0.033), false);
        assert!(t.pace <= HOLD_PACE + 0.06, "pace {}", t.pace);
        assert!(!t.flourish());
    }

    #[test]
    fn erratic_taps_are_slower_than_steady() {
        let mut t = Tempo::default();
        let mut now = 0.0;
        let gaps = [0.12, 0.55, 0.15, 0.7, 0.1, 0.6, 0.2, 0.8];
        for k in 0..40 {
            t.tap(now);
            let g = gaps[k % gaps.len()];
            let end = now + g;
            while now < end {
                t.tick(now, 0.01);
                now += 0.01;
            }
        }
        assert!(t.pace < 0.75, "pace {}", t.pace);
    }

    #[test]
    fn progress_never_goes_backwards_and_resumes() {
        let mut c = Camp::default();
        c.craft_set();
        c.pitch = Some(Pitch { x: 0, y: 0, ..Default::default() });
        let mut t = Tempo::default();
        let mut last = 0.0;
        let mut now = 0.0;
        for k in 0..600 {
            if k < 200 && k % 20 == 0 {
                t.tap(now);
            }
            t.tick(now, 0.01);
            c.work(Part::Shelter, false, t.speed(), 0.01);
            let b = c.pitch.as_ref().unwrap().built[0];
            assert!(b >= last);
            last = b;
            now += 0.01;
        }
        assert!(last > 0.0 && last < 3.0, "half built: {last}");
        // Walked away and came back: still there.
        assert_eq!(c.pitch.as_ref().unwrap().built[0], last);
        // Packing only moves down.
        for _ in 0..2000 {
            c.work(Part::Shelter, true, 1.0, 0.01);
            let b = c.pitch.as_ref().unwrap().built[0];
            assert!(b <= last);
            last = b;
        }
        assert_eq!(last, 0.0);
        assert!(c.all_packed());
    }

    #[test]
    fn pds_survives_packing_and_respects_slots() {
        let mut c = Camp::default();
        c.craft_set();
        assert_eq!(c.slots(), 8);
        assert_eq!(c.stow(Stow::Wood, 250), 250);
        assert_eq!(c.pds.len(), 3);
        for k in 0..10 {
            c.stow(Stow::Ingot(format!("ore{k}")), 1);
        }
        assert_eq!(c.pds.len(), 8);
        let before = c.pds.clone();
        c.pitch = Some(Pitch { x: 5, y: 5, built: [3.0, 3.0, 3.0], doused: false });
        c.pitch = None;
        assert_eq!(c.pds, before);
        let (s, n) = c.unstow(0, 10).unwrap();
        assert_eq!((s, n), (Stow::Wood, 10));
    }

    #[test]
    fn every_tier_is_buildable() {
        for p in Part::ALL {
            for (i, t) in p.tiers().iter().enumerate() {
                assert!(!t.phases.is_empty());
                assert!(t.phases.iter().all(|ph| matches!(ph.key, 'a' | 's' | 'd')));
                if i > 0 {
                    assert!(t.phases.len() >= p.tiers()[i - 1].phases.len());
                }
            }
        }
        assert_eq!(Part::Kitchen.max_tier(), 4);
    }
}
