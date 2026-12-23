# Settlements

Placement of procedural hamlets, towns and lake villages (`src/world.rs`).

## Placement
- One roll per `PV_CELL` (120) square: `village_roll` picks kind, size
  and a site (river bank, lake shore, coast, open country) in its cell.
  Pure function of seed and cell; the generation order is documented
  at `village_roll`.
- `village_in_cell` resolves crowding between raw rolls within two
  cells: a roll is dropped if any rival with a larger `settlement_key`
  is `too_close`. Comparison is on raw rolls, so no recursion and both
  sides agree; a roll that lost still clears its own smaller rivals.

## Spacing rule
- Rank (`settlement_rank`): hamlet 0, village 1 (palisade town or lake
  village), town 2 (stone walls), city 3 (castle wall tier).
- `SETTLE_GAP` = [36, 48, 64, 84]: least Euclidean distance between two
  wall boxes (`village_extent`), using the larger rank of the pair.
- Priority `settlement_key` = (rank, hash, ax, ay): bigger wins, then
  raw hash. Farms' rival order uses the same key.
- Home village counts as rank 2: `clear_of_home` pads its box by
  `SETTLE_GAP[max(rank, 2)]`.
- The two-cell sweep holds while 2 * (FLOATING_R + 2) + max gap < 240;
  `settlements_keep_their_spacing` asserts it.

## Measured (spacing_survey, release, x -3000..3000, y -3000..-60)
Method: `cargo test --release spacing_survey -- --ignored --nocapture`;
nearest neighbour per settlement. "before" replays the old overlap-only
rule (+4 tiles, hash order) on the new rolls.
- seed 0xDEADBEEF: n 342 -> 263, NN min 45 -> 80, median 129 -> 173.
- seed 7: n 339 -> 269, NN min 41 -> 68, median 136 -> 159.
- seed 42: n 347 -> 253, NN min 48 -> 80, median 128 -> 167.
- Wall gap (Chebyshev) min 5 -> 35..41 across the three seeds.

## Save impact
- Nothing saved is keyed by a settlement except farm memberships
  (`farms::ledger`, by anchor). `Ledger::drop_missing` runs on load and
  drops memberships and takes whose town has no farm, with a line.
- `App::snap_player_to_open_ground` (end of `apply_save`, surface only):
  a player on an unwalkable cell, or in a settlement on a pocket that
  reaches under 400 cells, moves to the nearest cell that does.
- `App::roll_up_lost_camp`: a pitched camp whose site fails
  `camp::check_site` is rolled up, set kept, with a line.
- Test: `app::tests::a_save_inside_a_moved_town_loads_outside_it`.

## Knock-on (found with the spacing change)
- Roads: no signpost where a farm track is drawn over the road (the
  farm tile wins in `World::get`).
- Villagers: a city (43 residents) had 4 spots round one well and a
  knot of 8 people. Spots are now one per 3x3 plus street spots 4 apart
  up to one per two residents (`Town::survey`); home square unchanged.
  In `Villagers::step` nobody enters a cell that would put five in any
  3x3: they wait, or (sparse looks) go back along their way, or step
  aside. Covered by `about_by_day_and_in_by_night`.
- Land/water digest repinned once after merging main's vegetation pass.
