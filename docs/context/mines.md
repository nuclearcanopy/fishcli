# Mines

Shared reference for the mines rework (layout, light, rock, props, life).

## Audit (before the rework)

- Generation: `World::mines_get` (src/world.rs). Open/closed from
  `cave_open_at`: three sines plus +-0.3 per-cell hash jitter, so the
  rock is speckled with one-cell islands and the open space has no
  structure (no tunnels, rooms, or purpose). Ore = 8% of wall cells
  touching open (`is_mines_wall_margin`), Stalactite = wall variant,
  floor scatter: Stalagmite/Rock (block), Pebble. `mineral_pool_at` sine
  blobs. `lakebed_region` makes a big flooded zone (fish pool "lakebed").
  Crypt (11x7 at 0,0, door 0,3) and a 7x5 crypt at (22,0) via
  `mines_crypt_at`. Exits: `MineExit` at every surface mine/lakebed
  entrance anchor, 3x3 floor pocket round it; nothing guarantees the
  pocket reaches anything.
- Render: src/iso.rs. CaveWall/OreRock/Stalactite go through the object
  pass's masonry builder (`is_struct`, "strata walls"): every wall cell is
  its own inset brick box 1.65 tall, and `solid()` only joins village
  wall tiles, so a cave wall reads as a field of separate brick pillars.
  That is the "bunch of pillars". Light: `dim_light(Mines)` fixed warm
  lamp (0.40, 0.64), fed to `render` as the `sun`; `Relight` (per-pixel
  point lights from `Mesh::light`, gated by darkness) exists but nothing
  in the mines registers a light.
- Play: `f` on OreRock mines (`mining::ore_at_vein`, 3 charges, 30 min
  cooldown, pickaxe tier gates). Faceless: 3 wanderers on random
  walkable cells 5..14 from the player (app.rs `tick_faceless`). Curio
  overlay (`World::get`) can sit on any walkable mine floor and blocks.
  `:travel mines` snaps to a walkable cell; entering via a shaft puts
  you on the `MineExit` at the same (x, y).
- Debug still: `FISHCLI_DIM=mines FISHCLI_VIEW=x,y,13,7.25
  FISHCLI_DUMP=/tmp/m cargo test --release --bin fishcli dump_view --
  --ignored` (dump_view reads `FISHCLI_DIM`, lights as the game does).

## Layout (src/mines.rs)

Region plan, 32x32 tiles per region, pure function of (x, y, seed),
built per region and cached. Each region has one hub (cavern, timbered
junction, crystal grotto, pool cavern, miners' camp, shaft bottom) and
owns links to its east and south neighbours' hubs, so the whole plane is
one connected network. Links: haulage gallery (3 wide, rails on the
centre line, timber sets), natural crawl (2 wide, winding), or a
collapsed gallery (rubble, 2-wide gap). Side drifts end blind at an ore
face. Every exit anchor and both crypt doors get a gallery to the hub.
Blocking decoration (stalagmite, boulder) is only placed where all 8
neighbours are open, so it can never cut a path.

Query API for the render/props/life facets:
- `mines::feature_at(x, y, seed) -> Feature`: Rock, Gallery, Drift,
  Crawl, Collapse, Cavern, Junction, Grotto, Camp, Pool, Stream, Shaft,
  Exit, Crypt, Lake.
- `mines::rail_at(x, y, seed) -> Option<u8>`: rail bits (1 N, 2 E, 4 S,
  8 W) on haulage centre lines.
- `mines::timber_at(x, y, seed) -> Option<bool>`: a timber set here,
  `true` when the gallery runs along x (posts on the z walls).
- Tiles stay the old set: floor CaveFloor/Pebble, walls CaveWall,
  OreRock, Stalactite; blocking floor objects Stalagmite (dripstone) and
  Rock (boulder, rubble, shaft hole: ask `feature_at`); MineralWater.
