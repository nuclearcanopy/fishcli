# Frozen lakes

## Rule (`world::ice_water_at`, `World::ice_at`)
- Still water freezes: lakes and ponds (`lake_at`), marsh pools and
  oxbows (hydro `still`). Rivers run open unless carried through a lake;
  the sea (y >= 5) never freezes. Village-zone ponds are not lakes, so
  they stay open.
- Tundra (`cached_biome_at`): frozen all year. Cold margin
  (`climate_temp` < `WINTER_ICE_TEMP`, not desert): frozen in winter.
- The tile stays `Tile::Water`: world digests, shores, fishing pools and
  `water_kind_at` are untouched. Ice is a query, not a tile.
- `World::season` is published by `App::tick_ice` (and on load before
  the snap); `World::new` starts in spring.

## Gameplay hooks (`app.rs`)
- Walking: `step` (incl. diagonal corner test), `can_walk` (click-walk
  routes), `snap_player_to_walkable` treat ice as ground.
- Boats: inspect-to-board refuses ice (`ICE_LINE`); a boat stepping onto
  ice puts the player out on it; the depth gate skips ice.
- Fishing: facing ice casts as usual (same lake pool); the bobber stops
  at the adjacent tile (a hole) and the narrator says so.
- Thaw: when the season turns and the player stands on open water off a
  boat, they are snapped ashore.

## Look (`iso.rs`, `iso/fauna.rs`)
- `TileWin::ice` per tile, rebuilt with the window or on a season change.
  `iced(lx, lz)` reads it through `Field::water_tile`.
- Flat: `relief_on` drops the sea term; no foam, no breakers.
- Colour (ground pass, `---- ice`): clear black ice, wind-streaked snow
  drifts, crack lines, thinner (water showing) within ~1.4 of the bank.
  Tundra rivers get a narrow shelf along the banks only.
- Fauna: no shoals, ducks, pads, river fish or herons on ice.

## Checks
- `world::tests::lakes_freeze_by_climate_and_season`
- `app::ice::tests` (walk out, boat refused, hole fishing, thaw).

## Gaps
- Cold-margin ground does not get winter snow, so a winter-iced lake
  sits in green meadow. No ice-specific fish pool.
