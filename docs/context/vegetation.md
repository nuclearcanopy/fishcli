# Vegetation and ground cover

Code: `world.rs` (`biome_params`, `tree_density`, `grove`, `tundra_stand`,
`berry_bush_at`), `iso.rs` (`tree_kind`, the `is_tree` object arm, the
scatter `spot` closure, the ground `paint` closure, `fen_reeds`).

## How a tree gets on screen
- World: at most one anchor per 4x4 grid cell; an anchor wins its roll
  against `tree_density` (biome base x `grove`, or x `tundra_stand`).
  `TreeSpecies` (Round, Pine, Bush, BigOak, TallPine) only sets the
  footprint: 1 to 12 `TreeTrunk`/`TreeCanopy` tiles.
- Iso: every trunk or canopy tile is its own tree model, so a footprint
  is a clump. The model is `tree_kind(TreeSite)`: biome, sand, mountain,
  water near, and berry flag. Not tied to the world species.
- Berry bush: a `TreeTrunk` tile with `berry_bush_at` (per-biome %).
  Same test in the renderer and in `try_forage_at` (PickBerries: canopy
  bait table plus guaranteed wild berries, no wood).

## Audit (2026-12, before this pass)
| biome | tree base | grove | models |
|---|---|---|---|
| Meadow | 0.025 | none | generic mix |
| Forest | 0.090 | none | generic mix |
| Rocky | 0.008 | none | generic mix |
| Scrub | 0.005 | none | generic mix |
| Desert | 0.0 | none | none (cacti only) |
| Tundra | 0.040 | stands | spruce, dwarf birch, snag, willow |
| Swamp | 0.050 | none | generic mix (no swamp trees, no mud) |
Uniform scatter everywhere but the tundra; swamp ground was plain grass.

## Now
- Bases (`grove` floors: Forest .65, Swamp .5): Meadow .030, Forest .090, Rocky .016, Scrub .016, Desert .005,
  Tundra .055 (stands), Swamp .065. `grove` noise (freq .075 per grid
  cell, floor 0.30-0.35 so open country is never bare) gives copses in open country, glades in woods, oases in desert.
- Models per biome: Forest conifer/broadleaf/birch/pine; Meadow
  broadleaf/birch/bush; Rocky pine/conifer; Scrub pine/scrub oak/snags;
  Desert palm/snag/bush; Tundra spruce, snowy pine, dwarf birch, willow,
  lingonberry/crowberry; Swamp mangrove (near water), bald cypress
  (buttress, knees, moss), willowy broadleaf, snags.
- Swamp ground (`BiomeFx::fen`): mud where the bare-earth fbm runs low,
  standing puddles in the lowest of it (same puddle path as rain).
  Purely visual: the tiles stay walkable grass, nothing to fish in.
  Reeds and cattails ring the mud and the water's edge.
- Tundra rocks carry lichen crusts under their snow caps.

## Settlements and biome
- `village_biome_override` forces the anchor's biome only over the
  settlement (town walls + 2, hamlet ring + 2, lake village 46) plus a
  noisy 0-5 tile margin. It used to cover the whole tile gate (up to 121
  square), which painted a straight-edged, treeless desert or scrub
  square into a forest round a town. Test: `town_biome_stops_at_its_margin`.
- Also thinned it: forest glade floor raised (grove floor .65), road
  tree clearance cut to 2.9-3.7 tiles (just past the 2.8 verge), and
  the gaps between lake-ring stands keep 0.6 of the land's density.
- Still clear by design: home village zone, road verges, farms
  (`farms::clears`), entrance clearings. The test compares open forest
  land near settlements against forest far away: 9.4% vs 17.2% tree
  tiles (seed DEADBEEF), asserted >= 0.5x. Rest of the gap not traced.

## Checks
- `land_and_water_are_unchanged` (iso/shore.rs) pins walkability; tree
  density changes move it, repin only for intended density changes.
- Stills: `cargo test --release dump_biomes -- --ignored`, writes
  `/tmp/fishcli-biome-*.ppm`.
