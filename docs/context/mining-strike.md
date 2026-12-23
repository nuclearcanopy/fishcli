# Mining strike (ore rocks)

## Rules (`src/mine_action.rs`)
- Facing an `OreRock` with a pickaxe of the ore's tier and a ready vein opens `Scene::Mining`
  (`App::open_mining` in `src/app/mine_scene.rs`). Gates (no pickaxe, tier, resting vein) are unchanged.
- A marker ping-pongs over the gauge (0..1, also across the rock face). The weak point
  (`crack`, half-width `window`, perfect core `core = 0.3 * window`) sits on it.
- Space/Enter/f/j or a click in the popup strikes; a swing locks input for `SWING_TICKS` (7).
  Perfect: 1.6x depth, 12% gem chance (`GEM_CHANCE`). Good: 1x depth. Each good hit moves the
  weak point and grows a streak (+10% per hit, up to +30%). Jar: no depth, streak reset, `JAR_STAMINA`.
- `need = 3 + 0.8 * ore tier`. Pickaxe tiers above the ore's minimum widen the window, slow the
  marker and add 25% power each; mining level widens and slows a little.
- Done: 1 stamina, `record_mine`, 1 ore (+1 at 2 perfects), any gem, XP x1 (x1.5 with the bonus).
  The nugget pops for `POP_TICKS`, then the screen closes (a key or Esc closes it sooner).
- Ring `ore_prewrite_letters` and mine-speed talismans now give a head start on depth.

## Picture (`src/mine_action_art.rs`)
- Kitty panel (`kitty::request_panel`) over the popup's left part; text side panel on the right.
- Rock: dome smooth-min'd with ~18 fracture planes of varying depth, strata bands, 3 soft
  fbm-warped seams and grain noise (no voronoi cells). Blows leave noisy crater pits and cracks
  only where they land.
- Two layers: the static rock + background (per size, seed, gem; `Base`) and the lit HDR rock
  layer per vein state (`LayerKey`: landed blow count) are baked on `bake_pool()` (own rayon
  pool, half the cores) so the frame never queues behind a bake. Until a layer lands the frame
  shows the last layer of the same rock (or black, first open). `settle()` bakes inline (tests).
- Per frame: copy the layer (shake offset, lantern flicker), `relight()` approximates flash and
  nugget glow on the baked colour, then z-buffered triangles (pick, chunks, chips, nugget),
  sparks, gauge, vignette + filmic LUT. Triangles rasterize per-row clipped spans.
- Particles are pure functions of the blow list and tick: no state to save.

## Checks
- `cargo test mine`: rules, payout, resting vein refuses, side panel text, art smoke test.
- Still: `FISHCLI_MINE_STILL=/tmp/m.png FISHCLI_MINE_AT=mid|idle|impact|cracked|pop FISHCLI_MINE_ORE=gold cargo test mining_still -- --ignored --nocapture` (prints frame cost).

## Cost (measured)
- Method: `mining_still` in a release test build (LTO off, 16 CGUs), panel 750x672 px; first
  draw, worker bake time, best of 20 cached frames, best of 5 on a 1-thread pool; phases in
  `PROF`. Host: 8 cores shared with parallel agent builds; load average logged per run.
- 2026-12-23, load avg ~19-20 (upper bounds): first draw 85-123 ms (was 290-545 ms when the bake
  shared the global pool); worker bake 0.5-0.8 s; cached frame best of 20: 14.6-29.7 ms
  (idle, mid, impact, cracked, pop); tonemap dominates (~15 ms on one thread). Not measured idle.
