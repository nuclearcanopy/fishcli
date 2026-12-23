# Mine lighting

Code: `src/iso/mine_light.rs`, hooks in `src/iso.rs` (`render_into`, all
guarded by `mines = world.dim == Dimension::Mines`).

## The dark
- No sun underground: `sun` is forced to zero and `sun_up` to 0, so the
  cast-shadow pass builds nothing and `Relight` runs at full strength.
- Ambient is `AMB`/`AMB_DN` (cool, low); the void is `VOID`.
- `Murk` (post pass, per pixel): the ambient part of a pixel fades from
  the player (`NEAR` 3 to `FAR` 12 tiles, down to `FLOOR`) into a cool
  `FOG`; light added by `Relight` is kept, so far torches still glow.
  Rock tops more than about 1 tile over the player's floor lose `TOPS`
  of their ambient, so the floor reads as the way through.
- Dither drops to 0.007 in the mines: gamma blows it up in the blacks.

## Lights
- Point lights are the existing `Relight` (depth-buffer relight, tile
  occlusion march, flicker by world phase). Mines pass `CAP` (nearest
  40 to the eye) and `STEPS` (32 brightness steps, the surface uses 6).
- Reach is capped at `LIGHT_REACH` (4.5 tiles) for everything.
- `Murk` also draws an additive halo on each flame and dust motes that
  rise through torch and lantern light (lights with flicker >= 0.03).
  Halos and motes use the same nearest-`CAP` cut as `Relight`.

## API for other facets (ores, crystals, props)
- Every `Mesh` has `lights: LightSet`. In any builder:
  `t.lights.push(pos, rgb, radius, flicker)`; `pos` is the local world
  point `Cam::project` takes. In model space on a `Site`:
  `site.emit(t, x, y, z, rgb, radius, flicker)`.
- rgb is linear and may exceed 1 (torch `[1.15, 0.62, 0.26]`). radius in
  tiles (<= 4.5); flicker 0 steady, 0.05 lamp, 0.22 torch. A glowing ore
  wants a small radius (1 to 2) and low flicker; it gets a small halo.
- Register only lights that are drawn this frame: object-pass cells off
  screen are culled before their builders run.

## Fixtures
- `plan(tile, window)`: one wall torch per 7x7 lattice cell on a floor
  cell with a wall to the north or west (the faces the camera sees),
  lowest hash wins; a lantern post in 55% of 12x12 cells, on a floor cell
  with no wall within 1 and 21+ open cells within 2.
- Winners closer than 4 (torches) or 8 (lanterns) tiles are thinned,
  lowest hash first. Cached per thread until the tile window is rebuilt
  (`planned`).
- TODO: switch placement to `mines::feature_at` (layout facet) when it
  lands; `plan` is the only place to change.
- The player carries a lantern at the hip (`Site::carried`), warm white,
  reach 4.5.

## Checks
- `cargo test --release --bin fishcli dump_mine_light -- --ignored`
  writes `/tmp/mine-light-{0,1,2}.ppm` (or `$FISHCLI_DUMP`).
- `bench_mine_light` (ignored): mean ms/frame at 2560x1600, tile (34, 18),
  standing and walking, plus one `plan` over 121x121 (about 2.7 ms).
- Measured under load avg ~30 (other builds), interleaved old/new test
  binaries, 4 runs each: ~125 ms before, ~129 ms after (noise ~15 ms).
  Add `FISHCLI_ISO_PROF=1` for the stage split. Use
  `CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16`.
