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
- Settlements move between versions; nothing saved is keyed by a
  settlement except farm memberships (`farms::ledger`, by anchor).
  `Ledger::drop_missing` runs on load and drops memberships and takes
  whose town no longer has a farm, with a narrator line.
- Not migrated: a pitched camp or the saved player position can end up
  inside a settlement that newly wins its ground.

## Knock-on (found with the spacing change)
- Roads: no signpost where a farm track is drawn over the road (the
  farm tile wins in `World::get`).
- Open: `villagers::about_by_day_and_in_by_night` sees 5-8 villagers in
  one 3x3 by the well of the city at (-193, -105), seed 0xDEADBEEF (43
  residents, 4 spots). Fixed sample points used to miss every city.
