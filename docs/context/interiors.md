# Interiors

Walking into a building is not a scene. The player crosses the threshold on
the overworld; the view eases (0.45 s) to `iso::inside::ZOOM` (2.5x), the
roof and near walls come off, and everything outside the building is blurred,
dimmed and dithered. `Scene::HouseInterior` and `src/house.rs` are gone.

## Pieces

- `src/interior.rs`: the model. `plan_for(world, build)` gives a cached,
  deterministic `Plan`: cells, rooms (purpose, floor), doorways, windows,
  furniture `Item`s, `Spot`s where the household is drawn.
- `src/interior/house.rs`: designers for Cottage, LHouse, TwoStorey, DirtHut,
  FishersHut. `src/interior/tests.rs`: plan invariants.
- `src/iso/shell.rs`: what the exterior decides (wall, eave, band, chimney,
  windows), read from the building pass's own rolls (`roof_roll`,
  `chimney_spot`), so the hearth sits under the stack and windows match.
- `src/iso/furnish.rs`: one `fur_*` builder per `Furn`. `src/iso/inside.rs`:
  floors, cut walls, windows, folk, the defocus blur, the pick helpers.
- `src/app/indoors.rs`: entering, cell walking, clicks, keys, household
  placement (`place_folk`), leaving. `Villagers::home_now` says who is in.

## Coordinates

- `SUB` = 3 cells per tile (a cell is about half a metre). Plan cell (0,0) is
  the footprint's north-west corner, world tile `plan.origin`. x east, y
  (z in the renderer) south. `Plan::mid(cell)` is plan-local tiles.
- The outer wall ring is one cell. Partitions block a whole cell, drawn thin.
- The front door is the middle cell of the door tile's bottom row. Two porch
  cells south of it (on the doorstep tile) are walkable to enter and leave.
- `Item.x/y/w/h` are cells, already turned; `face` is where its front looks.
  Furniture models are built facing south (+z) round the footprint centre.
- Cutaway: an outer wall stands full height only with floor to its S/E/SE
  (the far N and W walls); partitions stand only when the player is on the
  camera side. Hence `Draft::place` keeps Tall and wall-hung pieces facing
  S or E, and sill plants only on N and W windows.

## Adding a building kind

1. Write `fn design(d: &mut Draft)` in a new `src/interior/<kind>.rs`: split
   rooms with `wall_x`/`wall_y` (gap = doorway), `room(rect, purpose, floor)`,
   then `place`/`place_any` with `Want`s, `on` for things on tables, and
   finish with house.rs `spots` (or your own `d.spot`).
2. Register it in `designer()` in `interior.rs`. `enterable` follows.
3. If its exterior is not a plain mass, mirror its masses in `shell.rs`.
4. New furniture: a `Furn` variant (size, height, top, words) and a
   `fur_*` in furnish.rs dispatched from `furnish`. Keep a section per kind.

## Stills

`FISHCLI_KIND=Cottage FISHCLI_HOUR=22 FISHCLI_NTH=0 FISHCLI_AT=dx,dy
FISHCLI_DUMP=/tmp/x FISHCLI_NAME=n cargo test --release -- --ignored --exact
iso::inside::tests::dump_interior --nocapture` writes `/tmp/x/n.ppm`, prints
the plan as text, and times a warm frame. Convert with `magick n.ppm n.png`.
