# Mines

Shared reference for the mines rework (layout, light, rock, props, life).

## Audit (before the rework)

- Old generation: `cave_open_at` sines + per-cell jitter, so speckled
  one-cell rock islands and no structure; ore 8% of wall margins; exits
  had a 3x3 pocket that reached nothing in particular. Now replaced by
  `crate::mines` (below). Crypts (`mines_crypt_at`, 11x7 at 0,0 door
  0,3; 7x5 at 22,0) and `MineExit` at every mine/lakebed entrance anchor
  are unchanged; `lakebed_region` still floods its zone (fish "lakebed").
- Render (src/iso.rs): CaveWall/OreRock/Stalactite go through the
  masonry "strata wall" builder (`is_struct`); `solid()` joins only
  village wall tiles, so each rock cell is its own inset brick box:
  the "bunch of pillars". Light: `dim_light(Mines)` fixed warm lamp fed
  as the `sun`; `Relight` (per-pixel point lights via `Mesh::light`,
  gated by darkness) exists but nothing underground registers a light.
- Play: `f` on OreRock (`mining::ore_at_vein`, 3 charges, 30 min
  cooldown, pickaxe tiers). Faceless: 3 wanderers on random walkable
  cells 5..14 out (app.rs `tick_faceless`). Curios overlay walkable
  floor (`World::get`), never on a mine lane. `:travel mines` snaps to
  walkable; a shaft drops you on the `MineExit` at the same (x, y).
- Still: `FISHCLI_DIM=mines FISHCLI_VIEW=x,y,13,7.25 FISHCLI_DUMP=dir
  cargo test --release --bin fishcli dump_view -- --ignored`.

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

Query API (src/mines.rs) for the render/props/life facets:
- `feature_at(x, y, seed) -> Feature`: Rock, Gallery, Drift, Crawl,
  Collapse, Cavern, Junction, Grotto, Camp, Pool, Stream, Shaft, Exit,
  Crypt (the hall round both crypts), Lake (lakebed zone).
- `rail_at(x, y, seed) -> Option<u8>`: rail bits 1 N(-y) 2 E 4 S 8 W on
  haulage centre lines; bits always pair up; never on a blocked cell.
- `timber_at(x, y, seed) -> Option<bool>`: timber set (posts + cap) every
  3rd straight step of galleries and drifts; `true` = runs along x.
- `lane_at`: centre lines kept clear (no curio, rubble, water, dripstone).
- `hub(rx, ry, seed)`, `hubs_near(x, y, r, seed) -> Vec<Hub>`: hub centre,
  `HubKind` (Cavern, Junction, Grotto, Pool, Camp, Shaft) and radius, for
  placing torches, camp props, the shaft cage (2x2 at hub - (2, 2)).
- `grotto_wall`: wall facing a grotto; `mining::ore_at_vein` makes its
  ore a gem there. `tile_at`: raw tile under crypt/exits/curios.
- Tiles stay the old set: floor CaveFloor/Pebble; walls CaveWall,
  OreRock (seams, drift faces 85%, grotto 42%), Stalactite (cavern rims);
  blocking floor Stalagmite (dripstone, ring of 8 open round it) and Rock
  (boulder, collapse rubble, shaft column: ask `feature_at`);
  MineralWater (pool, stream, lakebed).
- Tests: `cargo test --bin fishcli mines::` (reachability of hubs, exits,
  crypt doors, every walkable cell and ore face; rails pair; every
  feature occurs; order-independent). ASCII plan: `FISHCLI_AT=x,y cargo
  test --bin fishcli dump_plan -- --ignored --nocapture`.
- Blocking extras for props: `F_SIDING` (a railed gallery's N/W niche
  middle, walled behind) and `F_KIT` (`CAMP_KIT` offsets in a camp, ring
  all open camp floor) become floor `Rock`; camps also take 8% random
  kit under the dripstone ring rule.
- Facets on the layout: props (track, timber, carts, kit), light (hub
  lanterns, timber and mouth torches), life (sites by feature). See their
  notes. `find_spots` (ignored) lists hubs and the nearest walled railed
  gallery round `FISHCLI_AT`. Stills: camp (13,-17), flooded camp
  (10,-41), crypt hall (9,8), railed gallery (-19,-43), shaft (47,9).
