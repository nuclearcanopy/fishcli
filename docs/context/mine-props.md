# Mine props

`src/iso/mine_props.rs`: track, timbering and clutter in the Mines, drawn by
the object pass through one hook in `iso.rs` (search `Mines hook`).

## Placement

- Pure in (seed, mine tiles, `crate::mines` layout); planned per 16x16 chunk
  (`plan_chunk`, 9-cell margin) into a `Grid` holding tiles, features,
  lanes, merged track and timber sets; cached in a global map; `Window`
  grabs the frame's chunks once.
- Track: `mines::rail_at`, masked off the exit pockets (2) and crypts, bits
  re-paired. A segment with a twin 1..=3 cells north (west) is dropped and
  the cut ends join the kept line across (one track per wide working).
  Siding spur: a floor `Rock` in a `Gallery` niche with the line two cells
  S/E gets rails to it and a cart. Ends get buffer stops, 3+ bits a lever.
- Timber: `timber_at` on Gallery/Drift, spanning wall to wall (walls within
  2 each side), stored on the north/west cell; ~18% sag.
  `Window::timbered` answers `mine_life::Env::support`.
- Blockers only on floor `Rock` (already blocks): carts on siding rails;
  shaft column = `Headframe` (2x2, on the SE cell) + `ShaftFoot`; camp kit
  cells (`mines::CAMP_KIT`: table, tool rack, then stores); collapse rubble
  mostly stays rubble (buried/tipped cart 15%); caverns keep most boulders.
- Visual clutter on walkable floor off track, timber and lanes, backed by a
  bare N or W wall: alcoves (niches, drift ends) get face kit, camps their
  stores, else sparse and busier near track ends and points.
- `MineExit` gets `ExitShaft`; nothing else within 2 of an exit or near the
  crypts. Walkability is untouched (blocked cells come from the layout).
- Visibility: camera south-east; blockers and clutter need S, E, SE open.
- LOD: past ~15-21 tiles chalk, cobwebs, mushrooms, bones drop.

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

- `cargo test mine_props` (determinism, tile rules, >= 20 kinds;
  `props_follow_the_layout`: track on layout rails, paired, no twins,
  carts, tables, headframes).
- Stills: `cargo test --release mine_props_dump -- --ignored` writes
  `/tmp/fishcli-mprops-*.ppm`; cost: `mine_props_cost -- --ignored --nocapture`.
