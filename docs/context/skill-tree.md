# Skill tree (fishing school)

## Data and rules (`src/skill_tree.rs`, `assets/skill_tree.json`)
- 75 nodes in 5 branches, each with 1-5 ranks; a rank costs 1 point. Points come from `SkillTree::earned` (fishing level curve, side skills, achievements, mastery, encyclopedia); `App::skill_points_earned` wraps it.
- A node's tier is its longest parent chain below the branch root (`tiers`, `tier_of`). Tier `t` opens once `t * TIER_POINTS` (2) points sit in that branch (`branch_spent`).
- `blocker(node, available)` is the one rule check: Maxed, TierLocked{need, have}, NeedsParent (no parent at rank 1), NoPoints. `invest` refuses anything `can_invest` refuses.
- Ranks held before tiers existed stay; the gate only stops new points.
- Effects are summed per effect string (`sum`/`any`); many strings in the JSON have no accessor yet and do nothing.

## Saves
- `SkillTree::migrate` runs in `apply_save`: folds v1 named fields (quickcatch_t1/t2/t3, legends_t1, legends_yank) into ang-quick-strike/perfect-throw/effortless/steady-hand/heavy-yank (old rank, capped), clamps ranks to max, and resets `spent` to the ranks held. That refunds v1 points with no successor (legends_t2/t3, tamer_*) and points an earlier load dropped.
- The v1 fields are read only (`skip_serializing`).

## Screen (`render_skill_tree` in `src/app.rs`)
- Popup: branch tabs and point purse on top, drawn tree left, detail panel right (tier, rank pips, description, cost, parents, status), key hints at the bottom.
- The tree is a picture: `src/skill_art.rs` draws an RGBA buffer (gradient backdrop, tier bands hatched when closed, cubic edges dark/primed/lit with glow, bevelled domed nodes with procedural icons, rank pips round the rim, nameplates, gold cursor ring). Labels and tier numerals are ratatui text over it.
- `kitty::request_panel` during render, `kitty::flush_panel` after `terminal.draw` in main.rs; image id 7797 at z=-1 over the popup cells. Redrawn only when `Tree::key` changes; a frame that requests nothing deletes it; a resize forgets the shown key (`forget_panel`) so the next frame repaints.
- Learning a rank sets `App::skill_flash`; for 24 ticks the node bursts and a light runs down the edge into it, then out along edges it opened.
- Layout: `layout(branch)` seats nodes per tier by parent barycentre; `step_cursor` moves within a tier (h/l) and to the nearest slot in the next tier (j/k). Tab, [ ] or 1-5 switch branch.

## Checks
- `cargo test skill_` : rules, tier gates, rank caps, layout and cursor walk, v1 migration, icon ink, draw buffer.
- Still: `FISHCLI_SKILL_STILL=/tmp/x.png cargo test skill_tree_still -- --ignored` writes a PNG of a branch.
