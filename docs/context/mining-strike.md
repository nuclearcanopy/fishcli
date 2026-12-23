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
- Rock: relief over the face plane, static half cached per (size, seed, gem); per frame adds pits
  (broken chunk cells), crack strokes, exposed ore, then normals and lighting (lantern, cold rim,
  impact flash, nugget glow), filmic LUT. Pickaxe, chunks, chips, nugget: z-buffered triangles.
- Particles are pure functions of the blow list and tick: no state to save.

## Checks
- `cargo test mine`: rules, payout, resting vein refuses, side panel text, art smoke test.
- Still: `FISHCLI_MINE_STILL=/tmp/m.png FISHCLI_MINE_AT=mid|idle|impact|cracked|pop FISHCLI_MINE_ORE=gold cargo test mining_still -- --ignored --nocapture` (prints frame cost).

## Cost (measured)
- Method: `mining_still` in a release test build (LTO off, 16 CGUs), 150x49 terminal at 10x21 px
  cells, panel 750x672 px; best of 20 draws with rayon and best of 5 on a 1-thread pool; phase times
  in `mine_action_art::PROF`. Host was 8 cores at load average ~30 (parallel agent builds), so
  these are upper bounds: ~65-160 ms per frame, ~70-150 ms on one thread; the trivial tonemap pass
  alone read 17-85 ms. Not measured on an idle machine.
- The static base (relief, steady light) is rebuilt per vein seed: 0.5-1 s on that loaded host.
- Cheap paths: steady-lit pixels reuse `Base::lit` times flicker; the handle is Gouraud; ghosts
  are flat. Main per-frame costs: pass 2 (damaged/ore pixels), tonemap, the pick near the camera.
