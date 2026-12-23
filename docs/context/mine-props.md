# Mine props

`src/iso/mine_props.rs`: track, timbering and clutter in the Mines, drawn by
the object pass through one hook in `iso.rs` (search `Mines hook`).

## Placement

- Pure in (seed, mine tiles); planned per 16x16 chunk (`plan_chunk`, 9-cell
  margin) and cached in a global map; `Window` grabs the frame's chunks once.
- `layout()` is the single swap point for the layout branch's
  `mines::rail_at` / `feature_at`. Today: haulage lines every 13th row and
  17th column (seed offset), laid only on runs of >= 6 floor cells, toggled per
  24-cell block. Ends get buffer stops, crossings a points lever.
- Timber sets: every 4th cell along a gallery 1..=3 cells wide (wall, floor,
  wall), stored on the north/west cell; ~18% sag with a crack and prop post.
- Blockers (cart, tipped cart, buried cart, crates, barrels, ore pile,
  wheelbarrow, table + map + lamp, tool rack, winze + windlass, headframe,
  platform) only on a floor `Rock`, which already blocks; the boulder is not
  drawn there. Choice by context: on track, dead end, room (>= 40 of 7x7
  open), backed by a wall, else open.
- Visual-only clutter (ladder, tools, sledge, sign, chalk, rope, bucket,
  sacks, barrel, crate, mushrooms) on walkable floor, backed by a bare N or W
  wall (the faces the camera sees, never an ore face), never on track or a
  timber cell. Denser near track ends/crossings and in rooms. Cobwebs in
  N+W corners, bones in dead ends.
- `MineExit` gets `ExitShaft` (timber frame + ladder up); nothing else within
  2 cells of an exit (the player's landing pocket) or near the crypts.
- No collision changes: walkability is untouched by construction.
- Visibility: the camera sits south-east, so blockers and clutter need S, E
  and SE open; dead-end pieces only where the mouth faces S or E.
- LOD: past ~15-21 tiles (jittered, no ring) chalk, cobwebs, mushrooms and
  bones drop and poles/sleepers thin out.

## With lighting and rock (merged)

- Floor `Rock` in the Mines gets flat floor height like rock and dripstone
  (tile-pass `flat_under` hook), so carts and tables sit level.
- A wall-side item yields its cell to a `mine_light` torch or lantern.
- The table lamp emits a small steady light (1.8 tiles), the exit shaft a
  grey daylight (2.6), through `Site::emit`.
- Dark stills: `FISHCLI_DIM=mines FISHCLI_VIEW=127,-245,13,7.25 cargo test
  --release --bin fishcli dump_view -- --ignored` (crossing room, seed
  default); exit at (-314,-496).

## Cost

Busy crossing view (-79,-78), 480x300: ~4.3k prims, ~0.6 ms CPU to build
(summed over threads, test build). Wall-clock A/B was noise under load avg 25.

## Checks

- `cargo test mine_props` (determinism, tile rules, >= 20 kinds).
- Stills: `cargo test --release mine_props_dump -- --ignored` writes
  `/tmp/fishcli-mprops-*.ppm`; cost: `mine_props_cost -- --ignored --nocapture`.
