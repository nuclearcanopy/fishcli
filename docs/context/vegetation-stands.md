# Vegetation: stands, species and ground detail

Companion to `vegetation.md` (densities, groves, swamp ground, towns).
All of this is renderer-only (`iso.rs`); world tiles do not change.

## Stands (`stand_at`)
- Slow noise (freq .028, seeded) picks the kind of wood per patch, so a
  biome changes as you walk. Forest: taiga, old growth (Elder), oak,
  mixed, birch, maple, cherry. Meadow: oak, mixed, birch, maple, cherry.
- `tree_kind` weights species by stand. Elder: trees x1.22 tall, darker
  leaves. Maple: broadleaf forced into red/orange/gold casts. Cherry:
  `Tree::Blossom` (broadleaf shape, pink or white).
- Biome-only picks: Scrub is savanna (acacia, baobab, a few pines,
  snags), Desert (Joshua, palm, snag, bush), Rocky (pine, fir).
- `TreeSite::read` is shared by the tree arm and `fauna.rs` so birds
  pick the same species the renderer draws.

## Ground detail (scatter `spot`, `floor_bits`)
- `BiomeFx::wood` (Forest 1, Swamp .5, Meadow .25): ferns, mushroom
  clusters, fallen logs, stumps, patchy by a .09 noise.
- `BiomeFx::savanna` (Scrub): tall grass in drifts (fbm .12), toned
  gold, straw or pale green by a world-space field; thorn bushes,
  termite mounds, kopje boulders where a .05 noise peaks. Ground paint
  adds gold drifts and rare dry pans (cracked clay, damp heart), all
  visual only. Baobabs only on trunk tiles so giants stand apart;
  scrub trees .020 with grove floor .45.
- `BiomeFx::bloom` (Meadow 1, Forest/Rocky .35): flower patches by a
  .07 noise; raises tuft count and flower-head odds.
- `tk` codes: 1-3 tundra, 4-5 reeds/cattails, 6 fern, 7 mushrooms,
  8 log, 9 stump, 10 tall grass, 11 termite mound, 12 thorn bush,
  13 kopje stone.

## Cost
- New models are 10 to 30 limb/blob calls, like the broadleaf. Ground
  bits are a few tris each and only on scatter spots that pass a roll.
