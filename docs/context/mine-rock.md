# Mine rock and ores

`src/iso/mine_rock.rs` draws the Mines' rock, ore, dripstone and floor
dressing. Hooked from the object pass in `src/iso.rs` (search
`MINE ROCK HOOK`); only when `world.dim == Mines`. Other dims still use
the coursed wall builder for `CaveWall`.

## Rock mass
- One shared position and crown height per tile *corner* (`corner`):
  convex corners pull into their rock cell, concave ones fillet out,
  then jitter. Neighbouring cells share corners, so walls merge into
  one mass with an irregular outline; no per-tile boxes.
- Only camera-facing (+x, +z) faces onto open ground are built: a 3x4
  vertex grid (flared foot on the ground, bulge, recessed lip, broken
  crown). Far cells (> `LOD_FAR` tiles) get 2 rows and a 2-tri crown.
- Colour: warped strata bands, faded to near black with height
  (`rock_col`), so the ceiling is implied. Damp (water within 2 tiles)
  greens the foot with moss and adds sheen; lichen spots, cracks,
  stalactites off the lip (many on `Stalactite` tiles), rubble at feet.
- The terrain still mounds under wall tiles (`tile_h`); face feet sit on
  `ground()`, which reads as talus.

## Ores
- Look per `ORES` name (`ore_look`): metals are nuggets on a seam
  (copper with verdigris, iron with rust runs, silver/gold glints),
  turquoise matte nodules, other gems hexagonal self-lit prisms.
- Glow: a screen-space halo in `gl` pulsing by value, plus a `Light`
  registered on the mesh (`ore_emission` gives colour and reach for the
  lights pass). Rock with no camera-facing face grows crystals out of
  the crown.
- Vein state: the app calls `mine_rock::set_veins` after a mine and a
  load; 0 charges left = no glow, pale chipped scars. Each correctly
  typed letter in the mining scene calls `mine_rock::strike`: chips
  and sparks for 0.7 s.

## Checking
`FISHCLI_DIM=mines FISHCLI_VIEW=40,30,13,7.25 cargo test --release
--bin fishcli dump_view -- --ignored` (pools and ore nearby); the test
prints render ms. `FISHCLI_ISO_PROF=1` splits the frame.
