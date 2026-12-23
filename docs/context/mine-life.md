# Mine life, ambience and the entrance

Code: `src/iso/mine_life.rs` (life, pixels), `src/iso/mine_life/gate.rs`
(adit yard above, ladderway below).

## Life underground (`mine_life::draw`)

Called after the props in `render_into`, Mines only. Sites are a pure
function of tile + seed, planned once per tile window (`Sites`). Kinds:

- glow-worms: visible wall faces (S, E) near `MineralWater`, density by a
  chamfer distance to water ("damp"). Emissive, added not blended.
- bat roosts: ~3.5% of visible faces. Flush when the eye is within 3.5
  tiles, wheel ~10 s after it leaves, settle over 3 s. State: `FLUSH`.
- drips (falling bead, splash ring), trickles (faces over water), pebble
  falls (one every ~28 s on a face 5+ tiles off), mist and blind fish on
  pool cells, fungi + spores and crickets/beetles on floor cells by walls,
  dust motes on one wandering air current (`air_dir`).
- faceless: drawn here as robed figures with a blank pale face and two
  faint cold eyes. Positions come from `World::faceless`, published by
  `App::publish_faceless`; behaviour unchanged.

Anything on rock is placed by `on_rock`: project the nominal point and
accept it only if the depth buffer there is within a tolerance. So it
sticks to whatever the rock pass built; if rock geometry changes, life
follows or vanishes, never floats.

Emissive bits (glow-worms, fungi caps, eyes) use `add`, but the murk
(`mine_light::Murk`) fades drawn pixels with distance and keeps only
light. So `draw` also hands up to `LIGHTS` (10) glows to the frame's
`LightSet` (through the `life` mesh in `render_into`): faceless eyes
first, then fungi and one per damp glow-worm face, within 7 tiles. They
share `mine_light::CAP` with the torches; raise `LIGHTS` with care.

## Hooks for the other mine branches

- `Env::support(wx, wy)`: a timber set over the tile
  (`mine_props::Window::timbered`). Grit sifts while the player walks
  under one.
- `Env::plan` reads `mines::feature_at`: roosts 7% on faces onto
  cavern/pool/lake roofs, 4% grotto, 2.5% galleries/crawls; grotto, pool
  and stream faces and floors count as damp (glow-worms, fungi); lakebed
  water keeps a quarter of its pool sites.

## Entrance (surface) and exit (below)

`Gate::Adit` builds `adit_yard` over the 7x5 block the generator
reserves; halo `Rock` cells in `gate::yard_cell` skip their boulders
(check in the object pass). Nothing on the anchor or the south lane but
flat rails. Lantern post and drift lamp register `Light`s for night.

`Gate::Exit` (`Tile::MineExit`) is the ladderway: timbered shaft on the
back of the cell, ladder on its south face, daylight column and floor
pool in `gl`, a `Light::window` at its foot.

## Minecart ride

Not built: no rails exist in the mines yet. Plan: a rail query
`rail(wx, wy) -> bool` from the layout branch; on interact with a rail
cell, trace the run (follow the single rail neighbour, stop at a fork
or end) and feed it to the click-walk path at ~3x speed with a cart
drawn under the player. Gate it off when the query returns nothing.

## Cost

`life_cost` (ignored) times the pass inside a 1600x1000 frame: 2.3 to
3.4 ms measured under load average ~30 (frames 110 to 400 ms then), so
about 1 to 2% of a frame. Sites are culled to the screen and the
ground sampler is called once per face (`foot`): before that the pass
was 75+ ms.

## Checks

- `cargo test --release mine_life` (unit tests); ignored
  `dump_mine_life` writes `$FISHCLI_DUMP/mine-*.ppm`.
