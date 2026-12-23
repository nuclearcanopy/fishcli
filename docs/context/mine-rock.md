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
- Terrain under Mines rock and stalagmite tiles is floor height (tile
  pass hook, `flat_under`); the march still sees `crag_h`, so shadows
  keep their height. Rock occlusion (`occ`) is sampled 2.0 up, not at
  the floor, which every neighbour shades.
- Cutaway: `cap` limits rock height to the camera's sight line to the
  player's feet (rises 0.674 per plan unit toward +x+z, widening off
  axis). The cut must be wide (crown triangles span a tile and
  interpolate) and fillets/jitter never enter the player's cell, or the
  figure (about 0.6 units tall) vanishes behind a 0.2-high ledge.

- Front walls: a corner with open ground within `BEHIND` (6) cells
  behind it (-x-z, away from the eye) is capped at the sight line to that
  floor plus `FRONT` (0.55), so galleries read along their length.
- Crowns are coloured by their uncut height (`Corner::full`): a cut crown
  is dark, never pale strata (the "pale spikes" a player inside rock saw).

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
prints render ms; `FISHCLI_REPS=n` keeps the fastest of n.
`FISHCLI_ISO_PROF=1` splits the frame and counts object/glow tris.
`mine_rock::tests::find_ores` lists veins near `FISHCLI_AT`;
`dump_strike` writes spent/full/strike crops.
