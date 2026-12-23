//! Mining: ore definitions, per-cell ore lookup, vein cooldown state.
//!
//! Each OreRock cell has a *predetermined* ore · derived from a hash of
//! (x, y, dim, seed) · so the same vein always gives the same ore.
//!
//! Each vein has 3 charges. After the third successful mine, the vein
//! enters a 30-minute real-time cooldown. The cooldown is wall-clock
//! based: the game can be closed and reopened; if 30 minutes elapse, the
//! vein is ready again.

use crate::world::Dimension;
use ratatui::style::Color;
use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

pub const COOLDOWN_SECS: u64 = 30 * 60;
pub const MAX_CHARGES: u8 = 3;

pub struct OreDef {
    pub name: &'static str,
    /// Base sell value of a raw ore to the blacksmith.
    pub value: u64,
    pub color: Color,
    /// Minimum pickaxe tier needed to mine this ore. Tier 1 is the
    /// starter pickaxe granted by the Miner NPC; higher tiers come from
    /// the blacksmith forge.
    pub min_pickaxe_tier: u32,
    /// Tier of the ingot produced when smelted. Drives recipe-gating in
    /// the forge and the per-ingot sell value (ingot_value = value * 4 +
    /// 10 · slight markup so smelting is profitable).
    pub tier: u32,
    /// Number of raw ores fused per ingot in the smelt minigame.
    pub ore_per_ingot: u32,
}

pub const ORES: &[OreDef] = &[
    // tier 1 · starter pickaxe can hit these
    OreDef { name: "copper",     value: 60,  color: Color::Rgb(220, 130, 90),  min_pickaxe_tier: 1, tier: 1, ore_per_ingot: 4 },
    OreDef { name: "iron",       value: 80,  color: Color::Rgb(180, 130, 100), min_pickaxe_tier: 1, tier: 1, ore_per_ingot: 4 },
    OreDef { name: "turquoise",  value: 90,  color: Color::Rgb(100, 220, 180), min_pickaxe_tier: 1, tier: 1, ore_per_ingot: 4 },
    // tier 2 · copper-forged pickaxe
    OreDef { name: "silver",     value: 120, color: Color::Rgb(200, 220, 240), min_pickaxe_tier: 2, tier: 2, ore_per_ingot: 4 },
    OreDef { name: "amethyst",   value: 130, color: Color::Rgb(180, 160, 220), min_pickaxe_tier: 2, tier: 2, ore_per_ingot: 4 },
    // tier 3 · iron-forged pickaxe
    OreDef { name: "gold",       value: 200, color: Color::Rgb(230, 200, 90),  min_pickaxe_tier: 3, tier: 3, ore_per_ingot: 4 },
    OreDef { name: "ruby",       value: 220, color: Color::Rgb(240, 100, 100), min_pickaxe_tier: 3, tier: 3, ore_per_ingot: 4 },
    // tier 4 · silver-forged pickaxe
    OreDef { name: "sapphire",   value: 220, color: Color::Rgb(80, 200, 240),  min_pickaxe_tier: 4, tier: 4, ore_per_ingot: 4 },
    OreDef { name: "emerald",    value: 240, color: Color::Rgb(100, 220, 130), min_pickaxe_tier: 4, tier: 4, ore_per_ingot: 4 },
    // tier 5 · gold-forged pickaxe
    OreDef { name: "diamond",    value: 500, color: Color::Rgb(230, 245, 255), min_pickaxe_tier: 5, tier: 5, ore_per_ingot: 4 },
];

impl OreDef {
    /// Sell value of one ingot of this ore.
    pub fn ingot_value(&self) -> u64 {
        self.value * (self.ore_per_ingot as u64) + 10
    }
}

pub fn ore_by_name(name: &str) -> Option<&'static OreDef> {
    ORES.iter().find(|o| o.name.eq_ignore_ascii_case(name))
}

fn hash3(x: i32, y: i32, dim: u32, seed: u32) -> u32 {
    let mut h = seed
        .wrapping_mul(0x9E37_79B1)
        .wrapping_add(x as u32 ^ 0x85eb_ca77)
        .wrapping_add((y as u32).wrapping_mul(0xC2B2_AE3D))
        .wrapping_add(dim.wrapping_mul(0x27D4_EB2F));
    h ^= h >> 16;
    h = h.wrapping_mul(0x85eb_ca6b);
    h ^= h >> 13;
    h = h.wrapping_mul(0xc2b2_ae35);
    h ^ (h >> 16)
}

/// Resolve which ore lives at this vein. Pure function of position +
/// dimension + world seed · the same vein always yields the same ore.
pub fn ore_at_vein(x: i32, y: i32, dim: Dimension, seed: u32) -> &'static OreDef {
    let h = hash3(x, y, dim as u32, seed);
    // A crystal grotto's walls are gems.
    if dim == Dimension::Mines && crate::mines::grotto_wall(x, y, seed) {
        const GEMS: [(usize, u32); 6] = [(2, 30), (4, 28), (6, 14), (7, 12), (8, 11), (9, 5)];
        let mut pick = h % GEMS.iter().map(|g| g.1).sum::<u32>();
        for (idx, w) in GEMS {
            if pick < w {
                return &ORES[idx];
            }
            pick -= w;
        }
    }
    // Weighted lookup: commons (copper, iron) most likely; diamond rare.
    let weights: [(usize, u32); 10] = [
        (0, 30), // copper
        (1, 25), // iron
        (2, 14), // silver
        (3, 10), // gold
        (4, 12), // turquoise
        (5, 8),  // amethyst
        (6, 5),  // ruby
        (7, 5),  // sapphire
        (8, 4),  // emerald
        (9, 1),  // diamond
    ];
    let total: u32 = weights.iter().map(|(_, w)| *w).sum();
    let pick = h % total;
    let mut acc = 0u32;
    for (idx, w) in weights {
        acc += w;
        if pick < acc {
            return &ORES[idx];
        }
    }
    &ORES[0]
}

#[derive(Clone, Copy)]
pub struct VeinState {
    /// Number of successful mines so far in this charge cycle (0..MAX_CHARGES).
    pub charges_used: u8,
    /// Unix-seconds timestamp at which the vein is next mineable. 0 = ready.
    pub ready_at_secs: u64,
}

impl Default for VeinState {
    fn default() -> Self {
        Self { charges_used: 0, ready_at_secs: 0 }
    }
}

pub type VeinKey = (Dimension, i32, i32);
pub type VeinMap = HashMap<VeinKey, VeinState>;

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Returns the vein's status: Ready, OnCooldown(seconds_left).
pub enum VeinStatus {
    Ready,
    OnCooldown(u64),
}

pub fn vein_status(map: &VeinMap, key: VeinKey) -> VeinStatus {
    let now = now_secs();
    let state = map.get(&key).copied().unwrap_or_default();
    if state.charges_used < MAX_CHARGES {
        return VeinStatus::Ready;
    }
    if now >= state.ready_at_secs {
        VeinStatus::Ready
    } else {
        VeinStatus::OnCooldown(state.ready_at_secs - now)
    }
}

/// Record a successful mine. If this puts the vein at MAX_CHARGES, start
/// the cooldown clock. If charges had already expired (cooldown lapsed),
/// reset to 1 charge used.
pub fn record_mine(map: &mut VeinMap, key: VeinKey) {
    let now = now_secs();
    let state = map.entry(key).or_default();
    // Lapsed cooldown? Reset before counting this mine.
    if state.charges_used >= MAX_CHARGES && now >= state.ready_at_secs {
        state.charges_used = 0;
        state.ready_at_secs = 0;
    }
    state.charges_used = state.charges_used.saturating_add(1);
    if state.charges_used >= MAX_CHARGES {
        state.ready_at_secs = now + COOLDOWN_SECS;
    }
}

pub struct Mining {
    pub x: i32,
    pub y: i32,
    pub dim: Dimension,
    pub ore: &'static OreDef,
    /// The strike minigame (`mine_action`).
    pub act: crate::mine_action::Strike,
    /// Charges the vein has left before it rests, counting this one.
    pub left: u8,
    /// Mining XP the vein pays, with every multiplier applied.
    pub xp: u64,
}

impl Mining {
    #[cfg(test)]
    pub fn new(x: i32, y: i32, dim: Dimension, ore: &'static OreDef) -> Self {
        Self::with(x, y, dim, ore, ore.min_pickaxe_tier, 1)
    }

    /// A strike at this vein with this pickaxe tier and mining level.
    pub fn with(x: i32, y: i32, dim: Dimension, ore: &'static OreDef, pick_tier: u32, level: u32) -> Self {
        let seed = hash3(x, y, dim as u32, 0x5EED_0A7E);
        Self {
            x,
            y,
            dim,
            ore,
            act: crate::mine_action::Strike::new(seed, ore, pick_tier, level),
            left: MAX_CHARGES,
            xp: (ore.value / 20).max(2),
        }
    }
}

/// Charges a vein has left now (a rested vein is full again).
pub fn charges_left(map: &VeinMap, key: VeinKey) -> u8 {
    let s = map.get(&key).copied().unwrap_or_default();
    if s.charges_used >= MAX_CHARGES && now_secs() >= s.ready_at_secs {
        return MAX_CHARGES;
    }
    MAX_CHARGES.saturating_sub(s.charges_used)
}
