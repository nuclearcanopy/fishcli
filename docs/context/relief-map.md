# Relief map

The map screen (`Scene::Map`, `m` / `:map`) is a 3D relief of the
explored world, drawn by `src/iso/relief.rs` on the render thread.

## Flow

- `render_map` (app.rs) seats the popup, fills its inner rect with the
  kitty sentinel, records it in `MAP_RECT` and lays town names on top as
  text (cells under a label become holes in the image).
- `App::relief_req` packs camera, pixel rect, the dimension's
  `seen_cells`, player, camp and spent discovery cells into a `Req`.
- `request_frame` (main.rs) drops `anim_frame` from the scene key while
  the map is up and XORs `Req::key`, so the map redraws on camera or
  exploration change only.
- The render thread keeps the world behind the popup as a backdrop
  (keyed by player, size, dim), copies it, then `relief::draw`s over it.

## Relief

- One sample per `ZOOMS[zoom]` tiles on a `GRID`+1 square window around
  the focus, snapped to the sample grid. `sample` reads `tile_look`,
  `biome_ground` and `mountain_elev`; unexplored samples are a flat fog
  sheet at land height that leaks nothing.
- `Cache` (render thread, lives all session): terrain samples per zoom
  level, only at explored points (lazy, rayon), cleared on dim or seed
  change; the fog mask is applied at mesh time, so exploring only
  samples new ground. The lit mesh is reused until window origin, zoom
  or `seen_key` changes; turning and tilting only reproject.
- `World::get` dominates: about 400 us a tile cold, 60 us warm (release,
  fresh world), so a new zoom level over wide explored ground costs
  hundreds of ms once. Do not sample unexplored points.
- Heights are exaggerated by `1.5 * sqrt(step)`; a fixed NW sun lights
  per-vertex normals; distance haze; skirts make it a diorama block.
- Markers are flat-lit prisms: towns (house), player (red pin), camp
  (orange tent), finds (gold diamond).

## Controls

hjkl/arrows pan (screen-relative), +/- zoom, [ ] turn, t/g (PgUp/PgDn)
tilt, c recentre, q/Esc close. Pan is clamped to the explored bounds.

## Checks

`cargo test relief` (mask, mesh/cache, clamps, rect). Timing still:
`cargo test --release relief_timing -- --ignored --nocapture`, writes
`/tmp/fishcli-relief.png`.
