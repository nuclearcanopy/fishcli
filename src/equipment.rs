//! The body: every equipment slot and what goes in it.
//!
//! Older systems keep their own storage and stay the source of truth for
//! their slots, so nothing that reads them changes: forged gear
//! (`gear::EquippedGear`: neck, finger, feet, back, tool), tackle
//! (`tackle::EquippedTackle`: head, torso and the rod rig) and the rod
//! (`rod::OwnedRods`). Slots that are new (eyes, ears, wrist, hands,
//! waist, legs) hold "wear" pieces kept in [`Wardrobe`]. Wear pieces give
//! their bonuses through the talisman effect engine.

use crate::effects::{parse_effect, Effect, Instrument};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum BodySlot {
    Head,
    Eyes,
    Ears,
    Neck,
    Back,
    Torso,
    Wrist,
    Hands,
    Finger,
    Waist,
    Legs,
    Feet,
    Rod,
    Tool,
    Line,
    Reel,
    Float,
    Lure,
}

impl BodySlot {
    pub const ALL: [BodySlot; 18] = [
        BodySlot::Head,
        BodySlot::Eyes,
        BodySlot::Ears,
        BodySlot::Neck,
        BodySlot::Back,
        BodySlot::Torso,
        BodySlot::Wrist,
        BodySlot::Hands,
        BodySlot::Finger,
        BodySlot::Waist,
        BodySlot::Legs,
        BodySlot::Feet,
        BodySlot::Rod,
        BodySlot::Tool,
        BodySlot::Line,
        BodySlot::Reel,
        BodySlot::Float,
        BodySlot::Lure,
    ];

    pub fn label(self) -> &'static str {
        match self {
            BodySlot::Head => "head",
            BodySlot::Eyes => "eyes",
            BodySlot::Ears => "ears",
            BodySlot::Neck => "neck",
            BodySlot::Back => "back",
            BodySlot::Torso => "torso",
            BodySlot::Wrist => "wrist",
            BodySlot::Hands => "hands",
            BodySlot::Finger => "finger",
            BodySlot::Waist => "waist",
            BodySlot::Legs => "legs",
            BodySlot::Feet => "feet",
            BodySlot::Rod => "rod",
            BodySlot::Tool => "tool",
            BodySlot::Line => "line",
            BodySlot::Reel => "reel",
            BodySlot::Float => "float",
            BodySlot::Lure => "lure",
        }
    }

    fn tackle(self) -> Option<crate::tackle::Slot> {
        use crate::tackle::Slot as T;
        Some(match self {
            BodySlot::Head => T::Hat,
            BodySlot::Torso => T::Vest,
            BodySlot::Line => T::Line,
            BodySlot::Reel => T::Reel,
            BodySlot::Float => T::Float,
            BodySlot::Lure => T::Lure,
            _ => return None,
        })
    }

    fn gear(self) -> Option<crate::gear::Slot> {
        use crate::gear::Slot as G;
        Some(match self {
            BodySlot::Neck => G::Neck,
            BodySlot::Finger => G::Ring,
            BodySlot::Feet => G::Feet,
            BodySlot::Back => G::Cape,
            BodySlot::Tool => G::Pickaxe,
            _ => return None,
        })
    }

    /// Slots the player cannot change by hand: the cape follows
    /// achievements.
    pub fn locked(self) -> bool {
        matches!(self, BodySlot::Back)
    }
}

fn body_of_tackle(s: crate::tackle::Slot) -> BodySlot {
    use crate::tackle::Slot as T;
    match s {
        T::Hat => BodySlot::Head,
        T::Vest => BodySlot::Torso,
        T::Line => BodySlot::Line,
        T::Reel => BodySlot::Reel,
        T::Float => BodySlot::Float,
        T::Lure => BodySlot::Lure,
    }
}

fn body_of_gear(s: crate::gear::Slot) -> BodySlot {
    use crate::gear::Slot as G;
    match s {
        G::Neck => BodySlot::Neck,
        G::Ring => BodySlot::Finger,
        G::Feet => BodySlot::Feet,
        G::Cape => BodySlot::Back,
        G::Pickaxe => BodySlot::Tool,
    }
}

// ---- wear pieces --------------------------------------------------------

pub struct WearDef {
    pub id: &'static str,
    pub name: &'static str,
    pub slot: BodySlot,
    pub effects: Vec<Effect>,
    pub reveals: Option<Instrument>,
    pub desc: &'static str,
    pub rarity: u8,
}

/// Wear catalog. APPEND ONLY by id; saves store the id.
pub fn wears() -> &'static [WearDef] {
    static W: OnceLock<Vec<WearDef>> = OnceLock::new();
    W.get_or_init(|| {
        use BodySlot::*;
        let raw: &[(&str, &str, BodySlot, &str, bool, u8, &str)] = &[
            ("tin-wristwatch", "Tin Wristwatch", Wrist, "", true, 1, "Ticks loudly. Keeps time, mostly."),
            ("brass-chronometer", "Brass Chronometer", Wrist, "fish_speed+3", true, 3, "A ship's chronometer cut down to fit a wrist."),
            ("tide-watch", "Tide Watch", Wrist, "bite+6 if ocean ; rare+3 if ocean", true, 4, "A second dial tracks the tide."),
            ("polarized-specs", "Polarized Specs", Eyes, "rare+3 ; bite+2", false, 3, "Cut the glare. See the fish."),
            ("sea-glass-monocle", "Sea Glass Monocle", Eyes, "rare+6 if fog", false, 3, "Green glass, ground by the sea."),
            ("miners-goggles", "Miner's Goggles", Eyes, "mine+8 if underground ; walk+4 if underground", false, 2, "Smoked glass and a cracked strap."),
            ("shell-earring", "Shell Earring", Ears, "bite+4", false, 1, "Hold it to your ear and hear the bite coming."),
            ("conch-earring", "Conch Earring", Ears, "bite+8 if ocean", false, 3, "The sea is always in your ear."),
            ("fingerless-gloves", "Fingerless Gloves", Hands, "fish_speed+4", false, 2, "Warm palms, free fingers."),
            ("lumber-gloves", "Lumber Gloves", Hands, "chop+10 ; wood+5", false, 2, "Thick leather, sap-stained."),
            ("tackle-belt", "Tackle Belt", Waist, "bait_saver+5", false, 2, "A pocket for every hook."),
            ("ore-pouch-belt", "Ore Pouch Belt", Waist, "mine+8", false, 2, "Heavy at the end of a good day."),
            ("rubber-waders", "Rubber Waders", Legs, "walk+6 if rain ; walk+6 if swamp ; bite+3 if river", false, 3, "Up to the chest and still damp."),
            ("canvas-trousers", "Canvas Trousers", Legs, "stamina_max+5", false, 1, "Patched at both knees."),
            // Found lying about the world: see `discoveries`.
            ("heron-quill-earring", "Heron Quill Earring", Ears, "bite+5 if river", false, 3, "A grey heron quill hung from a loop of fishing line."),
            ("fox-fur-cuffs", "Fox Fur Cuffs", Wrist, "stamina_regen+6 if snow", false, 2, "Two strips of red fur, stitched to stay on."),
            ("bone-bead-bracelet", "Bone Bead Bracelet", Wrist, "luck+3 if desert", false, 2, "Knucklebones of something small, strung on gut."),
            ("mudlark-gloves", "Mudlark Gloves", Hands, "scales+5 if swamp", false, 2, "Stiff with dried river mud, and lucky with it."),
            ("cairn-builders-gloves", "Cairn Builder's Gloves", Hands, "mine+6 if rocky", false, 2, "Palms worn shiny from lifting stones onto other stones."),
            ("smoked-glass-specs", "Smoked Glass Specs", Eyes, "rare+5 if heat", false, 3, "Two discs of smoked glass in a wire frame."),
            ("sailcloth-sash", "Sailcloth Sash", Waist, "rare+4 if ocean ; walk+3 if wind", false, 3, "A strip of old sail, salt-stiff, knotted at the hip."),
            ("snow-goggles", "Snow Goggles", Eyes, "walk+8 if snow ; rare+3 if tundra", false, 3, "Bone slits against the glare, carved by someone patient."),
            ("beekeepers-gauntlets", "Beekeeper's Gauntlets", Hands, "luck+4 if meadow", false, 2, "Waxed canvas, faintly sweet."),
            ("drovers-leggings", "Drover's Leggings", Legs, "stamina_max+8 ; walk+3 if rain", false, 3, "Oiled leather, scarred by a thousand hedges."),
            ("ferry-bell-earring", "Ferry Bell Earring", Ears, "rare+6 if fog ; bite+3 if river", false, 4, "A tiny bronze bell. It rings for no one."),
            ("pilgrim-wraps", "Pilgrim Wraps", Legs, "walk+5 if scrub ; walk+5 if desert", false, 2, "Linen wound from ankle to knee, for long roads."),
            ("lantern-hook-belt", "Lantern Hook Belt", Waist, "fish_speed+5 if night", false, 3, "An iron hook at the hip, just the size of a lantern ring."),
            ("reed-whistle-cord", "Reed Whistle Cord", Wrist, "xp+5 if swamp", false, 3, "A reed whistle on a cord, tied round the wrist."),
            ("old-silver-bangle", "Old Silver Bangle", Wrist, "luck+5 if night", false, 4, "Tarnished silver, a name inside worn smooth."),
            ("drowned-kings-spectacles", "Drowned King's Spectacles", Eyes, "rare+8 ; luck+5 if fullmoon", false, 5, "Gold rims, no glass. They still seem to see."),
            ("tide-reader-gloves", "Tide Reader Gloves", Hands, "bite+6 if ocean", false, 3, "Sealskin, cracked at the knuckles, cold even in summer."),
            ("moss-patched-breeches", "Moss-Patched Breeches", Legs, "wood+6 if forest", false, 2, "More patch than breeches, and the patches are growing."),
        ];
        raw.iter()
            .map(|&(id, name, slot, fx, watch, rarity, desc)| WearDef {
                id,
                name,
                slot,
                effects: fx
                    .split(';')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|s| parse_effect(s).unwrap_or_else(|e| panic!("wear {id}: {e}")))
                    .collect(),
                reveals: watch.then_some(Instrument::Watch),
                desc,
                rarity,
            })
            .collect()
    })
}

pub fn wear(id: &str) -> Option<&'static WearDef> {
    wears().iter().find(|w| w.id == id)
}

/// Owner id for wear effects in the effect engine, clear of talisman ids.
pub fn wear_owner(id: &str) -> u32 {
    0x2000_0000 | wears().iter().position(|w| w.id == id).unwrap_or(0) as u32
}

/// Worn and loose wear pieces. Saved.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Wardrobe {
    /// Slot label -> worn wear id.
    #[serde(default)]
    pub worn: BTreeMap<String, String>,
    /// Loose wear pieces: id -> count.
    #[serde(default)]
    pub loose: BTreeMap<String, u32>,
}

impl Wardrobe {
    pub fn grant(&mut self, id: &str, n: u32) {
        if wear(id).is_some() && n > 0 {
            *self.loose.entry(id.to_string()).or_insert(0) += n;
        }
    }

    pub fn reveals(&self, i: Instrument) -> bool {
        self.worn.values().any(|id| wear(id).and_then(|w| w.reveals) == Some(i))
    }

    /// Live effect sources for the engine.
    pub fn active(&self) -> impl Iterator<Item = (u32, &'static [Effect])> + '_ {
        self.worn
            .values()
            .filter_map(|id| wear(id).map(|w| (wear_owner(id), w.effects.as_slice())))
    }

    fn take(&mut self, id: &str) -> bool {
        match self.loose.get_mut(id) {
            Some(n) if *n > 0 => {
                *n -= 1;
                if *n == 0 {
                    self.loose.remove(id);
                }
                true
            }
            _ => false,
        }
    }
}

// ---- pieces -------------------------------------------------------------

/// Anything that can sit in a body slot.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Piece {
    Wear(String),
    Gear(String),
    Tackle(crate::tackle::Slot, u32),
    Rod(u32),
}

impl Piece {
    pub fn slot(&self) -> Option<BodySlot> {
        match self {
            Piece::Wear(id) => wear(id).map(|w| w.slot),
            Piece::Gear(id) => crate::gear::def_by_id(id)
                .and_then(|d| d.slot_enum())
                .map(body_of_gear)
                .or_else(|| id.starts_with("cape-").then_some(BodySlot::Back)),
            Piece::Tackle(s, _) => Some(body_of_tackle(*s)),
            Piece::Rod(_) => Some(BodySlot::Rod),
        }
    }

    pub fn name(&self) -> String {
        match self {
            Piece::Wear(id) => wear(id).map(|w| w.name.to_string()).unwrap_or_else(|| id.clone()),
            Piece::Gear(id) => crate::gear::def_by_id(id)
                .map(|d| d.name.clone())
                .unwrap_or_else(|| cape_name(id)),
            Piece::Tackle(s, t) => crate::tackle::defs_for_slot(*s)
                .into_iter()
                .find(|d| d.tier == *t)
                .map(|d| d.name.clone())
                .unwrap_or_else(|| format!("{} {t}", s.label())),
            Piece::Rod(t) => crate::rod::rods()
                .iter()
                .find(|r| r.tier == *t)
                .map(|r| r.name.clone())
                .unwrap_or_else(|| format!("Rod {t}")),
        }
    }

    /// Short line of what it does, for tooltips.
    pub fn blurb(&self) -> String {
        match self {
            Piece::Wear(id) => match wear(id) {
                Some(w) => {
                    let mut v: Vec<String> = w.effects.iter().map(|e| e.describe()).collect();
                    if w.reveals.is_some() {
                        v.push("shows the time and date".into());
                    }
                    if v.is_empty() {
                        w.desc.to_string()
                    } else {
                        v.join(", ")
                    }
                }
                None => String::new(),
            },
            Piece::Gear(id) => match crate::gear::def_by_id(id) {
                Some(d) => {
                    let p = d.perks;
                    let mut v = Vec::new();
                    if p.move_speed_mult < 1.0 {
                        v.push(format!("{:.0}% faster steps", (1.0 - p.move_speed_mult) * 100.0));
                    }
                    if p.stamina_loss_mult < 1.0 {
                        v.push(format!("{:.0}% less stamina drain", (1.0 - p.stamina_loss_mult) * 100.0));
                    }
                    if p.double_fish_chance > 0.0 {
                        v.push(format!("{:.0}% double catch", p.double_fish_chance * 100.0));
                    }
                    if p.no_bait_consume_chance > 0.0 {
                        v.push(format!("{:.0}% bait saved", p.no_bait_consume_chance * 100.0));
                    }
                    if p.ore_prewrite_letters > 0 {
                        v.push(format!("{} ore letters pre-typed", p.ore_prewrite_letters));
                    }
                    if p.pickaxe_tier > 0 {
                        v.push(format!("pickaxe tier {}", p.pickaxe_tier));
                    }
                    v.join(", ")
                }
                None => "Earned through achievements".into(),
            },
            Piece::Tackle(s, t) => crate::tackle::defs_for_slot(*s)
                .into_iter()
                .find(|d| d.tier == *t)
                .map(|d| d.description.clone())
                .unwrap_or_default(),
            Piece::Rod(t) => format!("Rod tier {t}"),
        }
    }

    pub fn rarity(&self) -> u8 {
        match self {
            Piece::Wear(id) => wear(id).map(|w| w.rarity).unwrap_or(1),
            Piece::Gear(id) => crate::gear::def_by_id(id).map(|d| d.tier.clamp(1, 5) as u8).unwrap_or(5),
            Piece::Tackle(_, t) => ((*t + 1) / 2).clamp(1, 5) as u8,
            Piece::Rod(t) => (1 + t / 40).clamp(1, 5) as u8,
        }
    }
}

fn cape_name(id: &str) -> String {
    match id.strip_prefix("cape-of-").and_then(|r| r.strip_suffix("-memories")) {
        Some(n) => format!("Cape of {n} Memories"),
        None => id.to_string(),
    }
}

/// What the body has on: the stores that hold equipment.
pub struct Body<'a> {
    pub gear: &'a crate::gear::EquippedGear,
    pub tackle: &'a crate::tackle::EquippedTackle,
    pub rods: &'a crate::rod::OwnedRods,
    pub wardrobe: &'a Wardrobe,
}

pub struct BodyMut<'a> {
    pub gear: &'a mut crate::gear::EquippedGear,
    pub tackle: &'a mut crate::tackle::EquippedTackle,
    pub rods: &'a mut crate::rod::OwnedRods,
    pub wardrobe: &'a mut Wardrobe,
}

impl Body<'_> {
    /// The piece in a slot.
    pub fn in_slot(&self, slot: BodySlot) -> Option<Piece> {
        if let Some(t) = slot.tackle() {
            let tier = self.tackle.tier(t);
            return (tier > 0).then_some(Piece::Tackle(t, tier));
        }
        if let Some(g) = slot.gear() {
            return self.gear.equipped(g).map(|id| Piece::Gear(id.to_string()));
        }
        if slot == BodySlot::Rod {
            return (self.rods.equipped > 0).then_some(Piece::Rod(self.rods.equipped));
        }
        self.wardrobe.worn.get(slot.label()).map(|id| Piece::Wear(id.clone()))
    }

    /// Every piece owned and not worn, with counts.
    pub fn loose(&self) -> Vec<(Piece, u32)> {
        let mut out = Vec::new();
        for (id, n) in &self.wardrobe.loose {
            out.push((Piece::Wear(id.clone()), *n));
        }
        for id in &self.gear.owned {
            let worn = crate::gear::Slot::ALL.iter().any(|s| self.gear.equipped(*s) == Some(id.as_str()));
            if !worn {
                out.push((Piece::Gear(id.clone()), 1));
            }
        }
        for s in crate::tackle::Slot::ALL {
            let cur = self.tackle.tier(*s);
            for t in 1..=self.tackle.owned(*s) {
                if t != cur {
                    out.push((Piece::Tackle(*s, t), 1));
                }
            }
        }
        for t in 1..=self.rods.max_owned {
            if t != self.rods.equipped {
                out.push((Piece::Rod(t), 1));
            }
        }
        out
    }
}

impl BodyMut<'_> {
    pub fn view(&self) -> Body<'_> {
        Body { gear: self.gear, tackle: self.tackle, rods: self.rods, wardrobe: self.wardrobe }
    }

    /// Put a loose piece on. Whatever was in the slot goes back to the
    /// loose pile. Returns the slot used.
    pub fn equip(&mut self, p: &Piece) -> Result<BodySlot, String> {
        let slot = p.slot().ok_or("that does not go on the body")?;
        if slot.locked() {
            return Err("the cape follows your achievements".into());
        }
        let owned = self.view().loose().iter().any(|(q, _)| q == p);
        if !owned {
            return Err(format!("you have no loose {}", p.name()));
        }
        match p {
            Piece::Wear(id) => {
                self.wardrobe.take(id);
                if let Some(old) = self.wardrobe.worn.insert(slot.label().to_string(), id.clone()) {
                    self.wardrobe.grant(&old, 1);
                }
            }
            Piece::Gear(id) => self.gear.equip(slot.gear().unwrap(), Some(id.clone())),
            Piece::Tackle(s, t) => self.tackle.set_tier(*s, *t),
            Piece::Rod(t) => self.rods.equipped = *t,
        }
        Ok(slot)
    }

    /// Empty a slot back into the loose pile.
    pub fn unequip(&mut self, slot: BodySlot) -> Result<Piece, String> {
        if slot.locked() {
            return Err("the cape follows your achievements".into());
        }
        if slot == BodySlot::Rod {
            return Err("you always hold a rod; drop another one on to swap".into());
        }
        let p = self.view().in_slot(slot).ok_or("nothing there")?;
        match &p {
            Piece::Wear(id) => {
                self.wardrobe.worn.remove(slot.label());
                self.wardrobe.grant(id, 1);
            }
            Piece::Gear(_) => self.gear.equip(slot.gear().unwrap(), None),
            Piece::Tackle(s, _) => self.tackle.set_tier(*s, 0),
            Piece::Rod(_) => unreachable!(),
        }
        Ok(p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stores() -> (crate::gear::EquippedGear, crate::tackle::EquippedTackle, crate::rod::OwnedRods, Wardrobe) {
        let mut g = crate::gear::EquippedGear::default();
        g.add_owned("copper-boots");
        g.feet = Some("copper-boots".into());
        let mut t = crate::tackle::EquippedTackle::default();
        t.set_tier(crate::tackle::Slot::Hat, 3);
        let r = crate::rod::OwnedRods { max_owned: 4, equipped: 4 };
        (g, t, r, Wardrobe::default())
    }

    #[test]
    fn every_wear_piece_parses_and_watches_go_on_the_wrist() {
        assert!(!wears().is_empty());
        for w in wears() {
            if w.reveals == Some(Instrument::Watch) {
                assert_eq!(w.slot, BodySlot::Wrist, "{}", w.id);
            }
        }
    }

    #[test]
    fn slots_only_take_matching_pieces_and_swap_back() {
        let (mut g, mut t, mut r, mut w) = stores();
        w.grant("tin-wristwatch", 1);
        w.grant("shell-earring", 1);
        let mut b = BodyMut { gear: &mut g, tackle: &mut t, rods: &mut r, wardrobe: &mut w };
        assert_eq!(b.equip(&Piece::Wear("tin-wristwatch".into())).unwrap(), BodySlot::Wrist);
        assert!(b.wardrobe.reveals(Instrument::Watch));
        assert_eq!(b.equip(&Piece::Wear("shell-earring".into())).unwrap(), BodySlot::Ears);
        // Not owned loose any more.
        assert!(b.equip(&Piece::Wear("tin-wristwatch".into())).is_err());
        // Downgrade the hat and back: tier 3 stays owned.
        b.equip(&Piece::Tackle(crate::tackle::Slot::Hat, 1)).unwrap();
        assert_eq!(b.tackle.hat, 1);
        assert!(b.view().loose().contains(&(Piece::Tackle(crate::tackle::Slot::Hat, 3), 1)));
        b.unequip(BodySlot::Head).unwrap();
        assert_eq!(b.tackle.owned(crate::tackle::Slot::Hat), 3);
        // Boots come off and go back on.
        let p = b.unequip(BodySlot::Feet).unwrap();
        assert_eq!(p, Piece::Gear("copper-boots".into()));
        assert!(b.gear.feet.is_none());
        b.equip(&p).unwrap();
        assert_eq!(b.gear.feet.as_deref(), Some("copper-boots"));
        // The rod can be swapped but never emptied.
        assert!(b.unequip(BodySlot::Rod).is_err());
        b.equip(&Piece::Rod(2)).unwrap();
        assert_eq!(b.rods.equipped, 2);
    }
}
