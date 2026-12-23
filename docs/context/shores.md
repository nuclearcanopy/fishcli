# Shores (where the ground meets the water)

## Why the old shore was a sawtooth
- Water was decided per tile corner (`hgt < 0.2`), so the waterline ran along
  tile sides: in the iso view, a staircase of 45-degree diamond edges.
- The bank came from a step in a noise-perturbed wetness blend, and the
  half-tile lattice was snapped onto it. Vertices that did not snap left
  sloped facets between the vertical ribbons: ramps and teeth along the line.

## How it works now (`src/iso/shore.rs`, hooks marked `shore hook`)
- `Field::build`, once per tile window (with `dist`): chamfer distance both
  ways gives a signed distance per tile centre (+ water), blurred 3 times and
  pinned to +-0.14 so every tile centre keeps its side. Read is Catmull-Rom
  near the line (bilinear corners turn sharply at cell sides), eased back to
  bilinear past |sd| 2, plus a slow 0.12-tile wander on graded shores.
- `steep` 0..1: 1 for running water (rivers, not rivers carried through a
  lake: `world::lake_at`), and near hard tiles (walls, roads, docks and
  bridge decks, rock above 0.9). Blurred so a mouth blends. Eased on
  the inside of river bends (see river-banks.md).
- `width`: beach width 0.8..3.4 tiles from the widest water within 8 tiles,
  carried onto the land from its nearest water tile.
- `land_h`: land graded from the water level over `width` (t(2-t) profile),
  or, when steep, a face of `lip` and a shoulder over `sw` (river-banks.md). `fade` takes the fine
  relief off down a beach. `swell` lets waves die on a beach.
- Ground mesh: no snap. A facet whose corners straddle sd = 0 is cut along
  the line (`shore::cut`, edge crossings from the edge's own corners, so the
  mesh stays closed); each side is painted by `paint` as land or water, and
  `shore::bank` stands an earth face (turf lip, dark wet foot) where land is
  above water. Crossing land height uses `hl0` (land at sd = 0, no relief
  overshoot); a lip under 0.04 joins the water, so beaches get no face and
  no dark specks.
- `sample_at` picks colour and height among corners on the field's side;
  `strand` (sand and damp bands) and `shallows` (bed showing) tint vertices.
- `shore` distance for surf/foam/ice is the field's sd + 0.5 (old tuning).
- River current and ice read `Field::water_tile`, the nearest water tile, so
  water drawn past its tile keeps its look.
- `walk_h` (picker, camp lens) uses `walk_ground`: the same field solved
  over a 43x43 window round the tile, cached per tile.

## Checks
- `iso::shore::tests`: stair steps (turning per 0.4 tiles on a diagonal
  river and a lake, decks excepted: worst < 75, p95 < 40, median < 12 deg;
  a one-tile confluence notch is the worst case), river bank is a cut face, lake
  shore slope < 0.5, picker height equals the drawn field, land/water
  digest (uses `World::get`: `get_cached` is shared across tests' worlds).
- `the_filters_match_brute_force`: the van Herk max filter and the padded
  chamfer against brute force.
- `shore_frame_cost` (ignored; `FISHCLI_VIEWS`, `FISHCLI_N`) times views
  standing and walking; `field_build_cost` (ignored) times one build;
  `dump_shore` (ignored) renders stills, `FISHCLI_ZOOM` for the camp lens.

## Cost
- The build runs once per window rebuild (a tile step), not per frame.
  A window with no water returns at once; otherwise passes run in
  parallel (`rayon::join`) and buffers are reused. About +1 ms on a
  rebuild frame (`FISHCLI_ISO_PROF` phase `dist+expo+fetch`), nothing
  measurable standing.
