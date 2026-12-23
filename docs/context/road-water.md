# Roads and water

Roads keep off water except at an explicit crossing (bridge deck, causeway landing, quay).

## Causes of the old faults
- The router only priced the centreline tile, so a road's paved half could sit in a lake or river.
- Smoothing and wander moved points after routing with no water check, so a routed road could drift onto water.
- The wide-margin retry and stub/apron ends cut across water with no clearance check at all.
- Bridge aprons were laid even when a link road already served that end, giving a doubled, right-angled stub.
- Raster winner by raw distance let a thin road cut a notch out of a wide one.

## Rules now enforced (src/roads.rs)
- `Ctx` builds a lazy wet grid (`world::WaterProbe`, exact, about 10x cheaper than `cached_water_body_at`) and a distance-to-water field (`wd`, up to `WD_MAX`).
- Centreline must be `CLEAR_HARD` (3.3) from water: footprint `FOOT` (1.8) plus a verge of 1.5; up to `CLEAR_SOFT` costs extra.
- Water is `WET` (impassable unless it is the target); no diagonal cuts past it.
- Bridges: lanes run `APPROACH` tiles off each end along the deck axis; a 45 degree funnel (`FAN`) forbids side entry. Landing boxes (`LANDING`) are the only places a road may come near water.
- Causeway landing box is wide across the way ashore but no longer than it.
- Smoothing, wander and corner relaxation never reduce clearance below `CLEAR_HARD` (`fits`).
- Where clearance cannot be had, `s` narrows (`room`); below 0.3 the point is not live (the road stops).
- An unrouted link becomes two aprons with a gap, not a road over water.
- A bridge end already served by a non-apron road gets no apron (`served`, memoised in SERVED).
- Raster winner is by edge distance `d - core(s)`, so wider roads win junctions.
- Fence runs are straightened (no L-steps the rail cannot span).

## Checks
- `roads_keep_off_the_water`: no water under a footprint or a tile past it, no unbridged centreline, 3 seeds (`WET_SEEDS`).
- `roads_meet_bridges_square_and_turn_gently`: skew 0, no doubled aprons, sharp windows and notches bounded.
- `water_probe_matches_the_world`; survey: `road_water_survey` (ignored, prints counts and worst sites).
- Debug: `print_road_points` with `FISHCLI_AT=x,y[,seed]` prints points and a water/road map.

## Still rough
- Cell build cost is about 2-5x the old one (more A* work and the wet grid).
- 1-2 links per seed find no dry route within the margin box and stay as two aprons.
- Some sharp corners remain where a road squeezes between settlement walls.
