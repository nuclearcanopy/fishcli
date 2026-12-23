#![allow(dead_code)]
//! Fishing School skill tree · data-driven.
//!
//! 75 nodes across 5 trees (Angler / Naturalist / Mariner / Prospector /
//! Spirit). Each node has 1-5 ranks; investing 1 point in a node unlocks
//! all of its direct children (no need to max). All node definitions live
//! in `assets/skill_tree.json` so labels and descriptions can be rewritten
//! without touching source. Source only knows the effect *ids* and how
//! each one resolves into a gameplay number.
//!
//! Skill points come from fishing level-ups (1 per level) plus future
//! achievement / mastery streams. Maxing every rank takes ~280 points.
//!
//! Tiers: a node's tier is its depth below the branch root. Tier `t`
//! opens once `t * TIER_POINTS` points sit in that branch, so a build
//! has to commit to a branch before its deep nodes.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::OnceLock;

const SKILLS_JSON: &str = include_str!("../assets/skill_tree.json");

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
pub enum TreeBranch {
    Angler,
    Naturalist,
    Mariner,
    Prospector,
    Spirit,
}

impl TreeBranch {
    pub fn label(self) -> &'static str {
        match self {
            TreeBranch::Angler => "Angler",
            TreeBranch::Naturalist => "Naturalist",
            TreeBranch::Mariner => "Mariner",
            TreeBranch::Prospector => "Prospector",
            TreeBranch::Spirit => "Spirit",
        }
    }
    pub const ALL: &'static [TreeBranch] = &[
        TreeBranch::Angler,
        TreeBranch::Naturalist,
        TreeBranch::Mariner,
        TreeBranch::Prospector,
        TreeBranch::Spirit,
    ];
}

#[derive(Clone, Debug, Deserialize)]
pub struct NodeDef {
    pub id: String,
    pub tree: TreeBranch,
    #[serde(default)]
    pub parents: Vec<String>,
    pub label: String,
    pub description: String,
    pub max_rank: u32,
    pub effect: String,
    #[serde(default)]
    pub per_rank: f32,
}

static NODES: OnceLock<Vec<NodeDef>> = OnceLock::new();

pub fn nodes() -> &'static [NodeDef] {
    NODES.get_or_init(|| {
        let raw: Vec<serde_json::Value> = serde_json::from_str(SKILLS_JSON)
            .expect("assets/skill_tree.json failed to parse");
        raw.into_iter()
            .filter(|v| v.get("id").and_then(|n| n.as_str()).is_some())
            .map(|v| serde_json::from_value(v).expect("skill node entry malformed"))
            .collect()
    })
}

pub fn node_by_id(id: &str) -> Option<&'static NodeDef> {
    nodes().iter().find(|n| n.id == id)
}

pub fn nodes_in_tree(t: TreeBranch) -> Vec<&'static NodeDef> {
    nodes().iter().filter(|n| n.tree == t).collect()
}

/// Points in a branch needed per tier of depth.
pub const TIER_POINTS: u32 = 2;

/// Tier (depth below the root, 0-based) of every node, by index into
/// `nodes()`. Longest parent chain, so a node always sits below all of
/// its parents.
pub fn tiers() -> &'static [u32] {
    static T: OnceLock<Vec<u32>> = OnceLock::new();
    T.get_or_init(|| {
        let all = nodes();
        let mut t: Vec<Option<u32>> = vec![None; all.len()];
        fn depth(i: usize, all: &[NodeDef], t: &mut Vec<Option<u32>>, guard: u32) -> u32 {
            if let Some(d) = t[i] {
                return d;
            }
            let mut d = 0;
            if guard < 64 {
                for p in &all[i].parents {
                    if let Some(j) = all.iter().position(|n| &n.id == p) {
                        d = d.max(depth(j, all, t, guard + 1) + 1);
                    }
                }
            }
            t[i] = Some(d);
            d
        }
        (0..all.len()).map(|i| depth(i, all, &mut t, 0)).collect()
    })
}

pub fn tier_of(node: &NodeDef) -> u32 {
    nodes()
        .iter()
        .position(|n| n.id == node.id)
        .map(|i| tiers()[i])
        .unwrap_or(0)
}

/// Points a branch needs before tier `t` opens.
pub fn tier_gate(t: u32) -> u32 {
    t * TIER_POINTS
}

/// Why a point cannot go into a node right now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Blocker {
    Maxed,
    /// No parent has a rank yet.
    NeedsParent,
    /// The node's tier is closed: `need` points in the branch, `have` now.
    TierLocked { need: u32, have: u32 },
    NoPoints,
}

/// One node's seat in its branch's drawing: tier row and slot in it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seat {
    /// Index into `nodes_in_tree(branch)`.
    pub idx: usize,
    pub tier: u32,
    pub slot: usize,
    /// Nodes in this tier.
    pub of: usize,
}

/// Seats for a branch, tier by tier. Within a tier nodes are ordered by
/// the mean slot position of their parents, which keeps edges from
/// crossing more than they must.
pub fn layout(branch: TreeBranch) -> Vec<Seat> {
    let list = nodes_in_tree(branch);
    let tier: Vec<u32> = list.iter().map(|n| tier_of(n)).collect();
    let max_t = tier.iter().copied().max().unwrap_or(0);
    // Normalised x (0..1) of each placed node, for the barycentre sort.
    let mut x = vec![0.5f32; list.len()];
    let mut seats = Vec::with_capacity(list.len());
    for t in 0..=max_t {
        let mut row: Vec<usize> = (0..list.len()).filter(|&i| tier[i] == t).collect();
        let key = |i: usize| {
            let ps: Vec<f32> = list[i]
                .parents
                .iter()
                .filter_map(|p| list.iter().position(|n| &n.id == p))
                .map(|j| x[j])
                .collect();
            if ps.is_empty() { 0.5 } else { ps.iter().sum::<f32>() / ps.len() as f32 }
        };
        row.sort_by(|&a, &b| key(a).partial_cmp(&key(b)).unwrap_or(std::cmp::Ordering::Equal).then(a.cmp(&b)));
        let of = row.len();
        for (slot, &i) in row.iter().enumerate() {
            x[i] = (slot as f32 + 0.5) / of as f32;
            seats.push(Seat { idx: i, tier: t, slot, of });
        }
    }
    seats
}

/// Move the cursor (index into the branch's node list) on the drawn tree:
/// `dx` steps within a tier, `dy` steps between tiers to the nearest slot.
pub fn step_cursor(branch: TreeBranch, cursor: usize, dx: i32, dy: i32) -> usize {
    let seats = layout(branch);
    let Some(cur) = seats.iter().find(|s| s.idx == cursor).copied().or(seats.first().copied()) else {
        return 0;
    };
    if dy == 0 {
        let slot = (cur.slot as i32 + dx).clamp(0, cur.of as i32 - 1) as usize;
        return seats.iter().find(|s| s.tier == cur.tier && s.slot == slot).map_or(cur.idx, |s| s.idx);
    }
    let max_t = seats.iter().map(|s| s.tier).max().unwrap_or(0) as i32;
    let t = (cur.tier as i32 + dy).clamp(0, max_t) as u32;
    let fx = (cur.slot as f32 + 0.5) / cur.of as f32;
    seats
        .iter()
        .filter(|s| s.tier == t)
        .min_by(|a, b| {
            let da = ((a.slot as f32 + 0.5) / a.of as f32 - fx).abs();
            let db = ((b.slot as f32 + 0.5) / b.of as f32 - fx).abs();
            da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
        })
        .map_or(cur.idx, |s| s.idx)
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct SkillTree {
    /// node_id -> rank invested. Empty by default.
    #[serde(default)]
    pub ranks: BTreeMap<String, u32>,
    #[serde(default)]
    pub spent: u32,
    // v1 trees (before the data-driven one) stored ranks as named fields.
    // Read only, folded into `ranks` by `migrate`, never written back.
    #[serde(default, rename = "quickcatch_t1", skip_serializing)]
    _quickcatch_t1: u32,
    #[serde(default, rename = "quickcatch_t2", skip_serializing)]
    _quickcatch_t2: u32,
    #[serde(default, rename = "quickcatch_t3", skip_serializing)]
    _quickcatch_t3: u32,
    #[serde(default, rename = "legends_t1", skip_serializing)]
    _legends_t1: u32,
    #[serde(default, rename = "legends_yank", skip_serializing)]
    _legends_yank: u32,
}

impl SkillTree {
    pub fn rank(&self, id: &str) -> u32 {
        self.ranks.get(id).copied().unwrap_or(0)
    }

    /// True when at least one direct parent (per JSON) has rank >= 1.
    /// Root nodes (no parents) are always unlocked.
    pub fn is_unlocked(&self, node: &NodeDef) -> bool {
        if node.parents.is_empty() {
            return true;
        }
        node.parents.iter().any(|p| self.rank(p) >= 1)
    }

    pub fn can_invest(&self, node: &NodeDef) -> bool {
        self.blocker(node, 1).is_none()
    }

    /// Points invested across a branch.
    pub fn branch_spent(&self, b: TreeBranch) -> u32 {
        nodes()
            .iter()
            .filter(|n| n.tree == b)
            .map(|n| self.rank(&n.id).min(n.max_rank))
            .sum()
    }

    pub fn tier_open(&self, b: TreeBranch, tier: u32) -> bool {
        self.branch_spent(b) >= tier_gate(tier)
    }

    /// What stops one more point going into `node`, given `available`
    /// unspent points; `None` when it can be learned.
    pub fn blocker(&self, node: &NodeDef, available: u32) -> Option<Blocker> {
        if self.rank(&node.id) >= node.max_rank {
            return Some(Blocker::Maxed);
        }
        let need = tier_gate(tier_of(node));
        let have = self.branch_spent(node.tree);
        if have < need {
            return Some(Blocker::TierLocked { need, have });
        }
        if !self.is_unlocked(node) {
            return Some(Blocker::NeedsParent);
        }
        if available == 0 {
            return Some(Blocker::NoPoints);
        }
        None
    }

    /// Fold a pre-data-driven tree's named ranks into their matching
    /// nodes and make `spent` agree with the ranks actually held, which
    /// refunds points an older load dropped on the floor.
    pub fn migrate(&mut self) {
        let legacy = [
            (std::mem::take(&mut self._quickcatch_t1), "ang-quick-strike"),
            (std::mem::take(&mut self._quickcatch_t2), "ang-perfect-throw"),
            (std::mem::take(&mut self._quickcatch_t3), "ang-effortless"),
            (std::mem::take(&mut self._legends_t1), "ang-steady-hand"),
            (std::mem::take(&mut self._legends_yank), "ang-heavy-yank"),
        ];
        for (old, id) in legacy {
            if old == 0 {
                continue;
            }
            if let Some(n) = node_by_id(id) {
                let r = self.ranks.entry(id.to_string()).or_insert(0);
                *r = (*r).max(old.min(n.max_rank));
            }
        }
        for n in nodes() {
            if let Some(r) = self.ranks.get_mut(&n.id) {
                *r = (*r).min(n.max_rank);
            }
        }
        self.spent = nodes().iter().map(|n| self.rank(&n.id)).sum();
    }

    /// Skill points the player has earned across the lifetime of the
    /// save. Fishing is the primary stream; cooking, mining, woodcutting
    /// and blacksmithing each contribute a smaller channel so a player
    /// invested in side-skills can still complete a tree branch without
    /// grinding fishing exclusively. Encyclopedia is its own scoring
    /// channel at 2 pts per level · wide-roster discovery rewards.
    pub fn earned(
        fishing_level: u32,
        achievements_unlocked: u32,
        mastery_milestones: u32,
        encyclopedia_level: u32,
        cooking_level: u32,
        mining_level: u32,
        woodcutting_level: u32,
        blacksmithing_level: u32,
    ) -> u32 {
        // Tapered curve so the tree doesn't self-complete from fishing
        // alone · players have to pick a build instead of a full sweep.
        //   L  1- 30 : 1 per level         (30 pts)
        //   L 31- 60 : 1 per 2 levels      (+15 -> 45 at L60)
        //   L 61-120 : 1 per 3 levels      (+20 -> 65 at L120)
        //   L121-240 : 1 per 5 levels      (+24 -> 89 at L240)
        //   L241+    : 1 per 8 levels
        // Side skills feed at 1 point per 3 levels each. A dedicated cook
        // who runs Cooking to L100 picks up 33 points; same for the rest.
        // Combined a cross-skill player can reasonably reach the ~280
        // points needed to fully max the tree.
        let l = fishing_level;
        let level_pts = if l <= 30 {
            l
        } else if l <= 60 {
            30 + (l - 30) / 2
        } else if l <= 120 {
            45 + (l - 60) / 3
        } else if l <= 240 {
            65 + (l - 120) / 5
        } else {
            89 + (l - 240) / 8
        };
        let side_pts = cooking_level / 3
            + mining_level / 3
            + woodcutting_level / 3
            + blacksmithing_level / 3;
        level_pts
            .saturating_add(side_pts)
            .saturating_add(achievements_unlocked)
            .saturating_add(mastery_milestones)
            .saturating_add(encyclopedia_level.saturating_mul(2))
    }

    pub fn available(
        &self,
        fishing_level: u32,
        achievements: u32,
        mastery: u32,
        encyclopedia_level: u32,
        cooking_level: u32,
        mining_level: u32,
        woodcutting_level: u32,
        blacksmithing_level: u32,
    ) -> u32 {
        Self::earned(
            fishing_level,
            achievements,
            mastery,
            encyclopedia_level,
            cooking_level,
            mining_level,
            woodcutting_level,
            blacksmithing_level,
        )
        .saturating_sub(self.spent)
    }

    pub fn total_invested(&self) -> u32 {
        self.ranks.values().sum()
    }

    // ---- pre-aggregated effect accessors --------------------------------
    // Every effect known to gameplay code is a method here. Each one walks
    // the node list, summing contributions from invested nodes whose effect
    // string matches. This keeps the schema flat: adding a new node with an
    // existing effect string just works.

    fn sum(&self, effect: &str) -> f32 {
        let mut acc = 0.0f32;
        for n in nodes() {
            if n.effect == effect {
                acc += n.per_rank * self.rank(&n.id) as f32;
            }
        }
        acc
    }

    fn any(&self, effect: &str) -> bool {
        for n in nodes() {
            if n.effect == effect && self.rank(&n.id) >= 1 {
                return true;
            }
        }
        false
    }

    // ---- fishing minigame ------------------------------------------------

    pub fn fishing_speed_mult(&self) -> f32 {
        1.0 + self.sum("catch_speed_mult") + self.sum("master_angler_mult")
    }

    pub fn perfect_throw_mult(&self) -> f32 {
        1.0 + self.sum("perfect_throw_mult")
    }

    pub fn effortless_mult(&self) -> f32 {
        1.0 + self.sum("effortless_mult")
    }

    pub fn inertia_reduce(&self) -> f32 {
        // legacy node 'legends_t1' contributed 0.20/rank · new tree uses
        // a smaller per-rank to avoid runaway robotic control at low ranks.
        (self.sum("inertia_reduce") * 4.0).min(1.0)
    }

    pub fn coyote_frames(&self) -> u32 {
        self.sum("coyote_frames") as u32
    }

    pub fn legends_boost_frames(&self) -> u32 {
        // No direct equivalent in the new tree; reserve for a future
        // "rod boost" node. Kept here so the fishing scene compiles.
        0
    }

    pub fn yank_down_strength(&self) -> f32 {
        // Base 0.30, +0.18 per Heavy Yank rank (same as old behavior).
        0.30 + self.sum("yank_down_strength")
    }

    pub fn phantom_pull(&self) -> f32 {
        // Reserved · no node currently emits this effect.
        0.0
    }

    pub fn telepathic_grace_frames(&self) -> u32 {
        0
    }

    pub fn tamer_calm_mult(&self) -> f32 {
        // Reduce fish chaos. Reserved · no node currently emits this.
        1.0
    }

    pub fn tamer_slow_strength(&self) -> f32 {
        0.0
    }

    pub fn rect_h_bonus(&self) -> f32 {
        self.sum("rect_h_bonus")
    }

    pub fn bite_window_mult(&self) -> f32 {
        1.0 + self.sum("bite_window_mult")
    }

    pub fn snap_reel_mult(&self) -> f32 {
        1.0 + self.sum("snap_reel_mult")
    }

    /// Extra width added to the bug-catch target zone (0.0 by default; the
    /// Entomologist tree will populate this once added).
    pub fn bug_target_widen(&self) -> f32 {
        self.sum("bug_target_widen")
    }

    pub fn line_tension_pct(&self) -> f32 {
        self.sum("line_tension_pct")
    }

    pub fn water_catch_pct(&self) -> f32 {
        self.sum("water_catch_pct")
    }

    // ---- value / xp multipliers ------------------------------------------

    /// Multiplier applied to fish sale value at the fishmonger.
    pub fn valu_mult(&self) -> f32 {
        1.0 + self.sum("valu_mult")
    }

    /// Multiplier applied to every xp source (fishing, mining, etc.).
    pub fn global_xp_mult(&self) -> f32 {
        1.0 + self.sum("global_xp_mult")
    }

    pub fn mining_xp_mult(&self) -> f32 {
        1.0 + self.sum("mining_xp_mult") + self.sum("mines_yield_mult")
    }

    pub fn ore_value_mult(&self) -> f32 {
        1.0 + self.sum("ore_value_mult") + self.sum("mines_yield_mult")
    }

    // ---- rarity / variant ------------------------------------------------

    /// Global rare-fish chance bump (additive to weight roll). Combined
    /// here from Lucky + spirit devotion + variant caller.
    pub fn rare_chance_bonus(&self) -> f32 {
        self.sum("global_rare_pct") + self.sum("variant_chance_pct")
    }

    pub fn morning_rare_bonus(&self) -> f32 {
        self.sum("morning_rare_pct")
    }

    pub fn night_rare_bonus(&self) -> f32 {
        self.sum("night_rare_pct")
    }

    pub fn ocean_rare_bonus(&self) -> f32 {
        self.sum("ocean_rare_pct")
    }

    // ---- biome value multipliers ----------------------------------------

    pub fn biome_value_mult(&self, biome_label: &str) -> f32 {
        let mut m = 1.0 + self.sum("biome_value_mult");
        match biome_label {
            "Desert" => m += self.sum("desert_value_pct"),
            "Tundra" => m += self.sum("tundra_value_pct"),
            "Swamp"  => m += self.sum("swamp_value_pct"),
            "Meadow" => m += self.sum("meadow_value_pct"),
            _ => {}
        }
        m
    }

    pub fn deepwater_value_mult(&self) -> f32 {
        1.0 + self.sum("deepwater_value_pct")
    }

    // ---- mining ----------------------------------------------------------

    /// Multiplier on the typing-speed display (purely visual / QoL).
    pub fn mining_typing_mult(&self) -> f32 {
        1.0 + self.sum("mining_typing_mult")
    }

    /// Seconds to subtract from a vein's cooldown on cooldown start.
    pub fn vein_cooldown_reduce(&self) -> u64 {
        self.sum("vein_cooldown_red") as u64
    }

    pub fn double_ore_pct(&self) -> f32 {
        self.sum("double_ore_pct")
    }

    pub fn deep_vein_pct(&self) -> f32 {
        self.sum("deep_vein_pct")
    }

    pub fn diamond_chance_pct(&self) -> f32 {
        self.sum("diamond_chance_pct")
    }

    pub fn rare_ore_pct(&self) -> f32 {
        self.sum("rare_ore_pct")
    }

    pub fn blast_first_letter(&self) -> bool {
        self.any("blast_first_letter")
    }

    pub fn wall_reveal_radius(&self) -> u32 {
        self.sum("wall_reveal_radius") as u32
    }

    pub fn typo_forgive(&self) -> bool {
        self.any("typo_forgive")
    }

    pub fn tunnel_through(&self) -> bool {
        self.any("tunnel_through")
    }

    // ---- mariner ---------------------------------------------------------

    pub fn boat_full_speed(&self) -> bool {
        self.any("boat_full_speed")
    }

    pub fn boat_anchor(&self) -> bool {
        self.any("boat_anchor")
    }

    pub fn atlantis_gate_reduction(&self) -> u64 {
        self.sum("atlantis_gate_red") as u64
    }

    pub fn basket_capacity_bonus(&self) -> u32 {
        self.sum("basket_capacity") as u32
    }

    pub fn fog_radius_bonus(&self) -> u32 {
        self.sum("fog_radius_bonus") as u32
    }

    pub fn escape_save_pct(&self) -> f32 {
        self.sum("escape_save_pct")
    }

    pub fn archivist_per_dex(&self) -> u64 {
        self.sum("archivist_per_dex") as u64
    }

    pub fn dawn_window_hours(&self) -> u32 {
        self.sum("dawn_window_hours") as u32
    }

    pub fn midnight_boost_pct(&self) -> f32 {
        self.sum("midnight_boost_pct")
    }

    // ---- stamina ---------------------------------------------------------

    pub fn stamina_max_bonus(&self) -> f32 {
        self.sum("stamina_max_bonus")
    }

    pub fn stamina_fish_regen_mult(&self) -> f32 {
        1.0 + self.sum("stamina_fish_regen")
    }

    pub fn stamina_walk_reduce(&self) -> f32 {
        self.sum("stamina_walk_red").min(0.9)
    }

    pub fn stamina_idle_regen(&self) -> f32 {
        self.sum("stamina_idle_regen")
    }

    pub fn stamina_second_wind(&self) -> bool {
        self.any("stamina_second_wind")
    }
}

/// Put one point into `node`; the caller has checked there is a point to
/// spend (or uses `blocker` with the real count first).
pub fn invest(tree: &mut SkillTree, node: &NodeDef) -> bool {
    if !tree.can_invest(node) {
        return false;
    }
    let entry = tree.ranks.entry(node.id.clone()).or_insert(0);
    *entry += 1;
    tree.spent += 1;
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(id: &str) -> &'static NodeDef {
        node_by_id(id).unwrap()
    }

    #[test]
    fn every_parent_sits_in_an_earlier_tier() {
        for node in nodes() {
            for p in &node.parents {
                let parent = node_by_id(p).unwrap_or_else(|| panic!("{} names missing {p}", node.id));
                assert_eq!(parent.tree, node.tree, "{}", node.id);
                assert!(tier_of(parent) < tier_of(node), "{}", node.id);
            }
        }
    }

    #[test]
    fn roots_need_nothing_but_a_point() {
        let t = SkillTree::default();
        assert_eq!(t.blocker(n("ang-quick-strike"), 1), None);
        assert_eq!(t.blocker(n("ang-quick-strike"), 0), Some(Blocker::NoPoints));
    }

    #[test]
    fn a_child_needs_a_parent_rank_and_its_tier_gate() {
        let mut t = SkillTree::default();
        // Tier 1 opens at 2 branch points, so one point in the root is not enough.
        assert!(invest(&mut t, n("ang-quick-strike")));
        assert_eq!(
            t.blocker(n("ang-steady-hand"), 5),
            Some(Blocker::TierLocked { need: 2, have: 1 })
        );
        assert!(!invest(&mut t, n("ang-steady-hand")));
        assert!(invest(&mut t, n("ang-quick-strike")));
        assert_eq!(t.blocker(n("ang-steady-hand"), 5), None);
        // Tier 2 is open by points elsewhere but its parent is still unranked.
        assert!(invest(&mut t, n("ang-quick-strike")));
        assert!(invest(&mut t, n("ang-quick-strike")));
        assert_eq!(t.blocker(n("ang-iron-arms"), 5), Some(Blocker::NeedsParent));
        // Points in another branch do not open Angler tiers.
        let mut u = SkillTree::default();
        for _ in 0..5 {
            invest(&mut u, n("spi-quick-learner"));
        }
        invest(&mut u, n("ang-quick-strike"));
        assert!(matches!(u.blocker(n("ang-steady-hand"), 5), Some(Blocker::TierLocked { .. })));
    }

    #[test]
    fn ranks_cap_and_each_rank_costs_one_point() {
        let mut t = SkillTree::default();
        let root = n("mar-sealegs");
        assert_eq!(root.max_rank, 1);
        assert!(invest(&mut t, root));
        assert_eq!(t.blocker(root, 9), Some(Blocker::Maxed));
        assert!(!invest(&mut t, root));
        assert_eq!((t.rank(&root.id), t.spent), (1, 1));
    }

    #[test]
    fn layout_seats_every_node_once_and_the_cursor_walks_it() {
        for &b in TreeBranch::ALL {
            let seats = layout(b);
            let count = nodes_in_tree(b).len();
            assert_eq!(seats.len(), count);
            let mut seen = vec![false; count];
            for s in &seats {
                assert!(!seen[s.idx]);
                seen[s.idx] = true;
                assert!(s.slot < s.of);
            }
            // Down from the root reaches the last tier, up comes back.
            let mut c = seats[0].idx;
            for _ in 0..12 {
                c = step_cursor(b, c, 0, 1);
            }
            let max_t = seats.iter().map(|s| s.tier).max().unwrap();
            assert_eq!(seats.iter().find(|s| s.idx == c).unwrap().tier, max_t);
            for _ in 0..12 {
                c = step_cursor(b, c, 0, -1);
            }
            assert_eq!(c, seats[0].idx);
        }
    }

    #[test]
    fn a_v1_tree_folds_into_ranked_nodes() {
        let old = r#"{"quickcatch_t1":5,"quickcatch_t2":2,"legends_t1":3,"legends_yank":1,
            "legends_t2":4,"tamer_t1":2,"tamer_t2":0,"spent":17}"#;
        let mut t: SkillTree = serde_json::from_str(old).unwrap();
        t.migrate();
        assert_eq!(t.rank("ang-quick-strike"), 5);
        assert_eq!(t.rank("ang-perfect-throw"), 2);
        assert_eq!(t.rank("ang-steady-hand"), 3);
        assert_eq!(t.rank("ang-heavy-yank"), 1);
        // Spent follows the ranks held; dropped v1 nodes are refunded.
        assert_eq!(t.spent, 11);
        let back = serde_json::to_string(&t).unwrap();
        assert!(!back.contains("quickcatch"), "{back}");
        let again: SkillTree = serde_json::from_str(&back).unwrap();
        assert_eq!(again.ranks, t.ranks);
    }

    #[test]
    fn a_save_without_ranks_or_spent_loads_empty() {
        let mut t: SkillTree = serde_json::from_str("{}").unwrap();
        t.migrate();
        assert!(t.ranks.is_empty());
        assert_eq!(t.spent, 0);
    }
}
