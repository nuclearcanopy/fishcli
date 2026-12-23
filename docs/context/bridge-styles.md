# Bridge styles

A bridge's look comes from the settlement nearest to it. Its gameplay
does not change: `hydro` still picks the kind (log, timber, stone) from
the channel width, and the kind still sets which cells are deck, how
wide the deck is, how high it stands (`bridge::rise`), the ramp off each
end (`ramp_len`) and the approach paving tiles. Everything new is in
`src/iso/bridge.rs`.

## Selection

- `bridge::style(cx, cy, seed)`: `(cx, cy)` is the bridge centre (lane 0,
  `k` 0, the same as `world::deck_key`). It looks at the 3x3 settlement
  anchor cells (`village_in_cell`, which is cached) and the home village. The
  nearest one wins, measured from the centre to the ground it occupies
  (`village_extent`), with ties broken on (hash, anchor) so the order of
  the sweep never matters. Past `STYLE_REACH` (64 tiles) nobody owns it.
- The climate comes from `biome_at_noise` at the centre. Plain `biome_at`
  calls every wet floodplain a swamp, which would turn most rivers into
  boardwalks.
- A 16-slot cache per thread, keyed by centre. The renderer asks once per
  deck tile per frame (`Span::style`).

## Settlement classes and what they build

| Settlement (what tells you) | Folk | Model |
|---|---|---|
| Hamlet (log palisade ring, dirt huts) | Rustic | split planks on driven poles, pole rail |
| Town, palisade tier (buckets 0-1) | Carpentered | sawn deck, battered braced bents, balusters, truss when hl >= 4 |
| Town, stone tier (2-3) | Arch | rubble arches (1, or 3 when hl >= 6), cutwaters, pyramid newels |
| Stone town with 2 or more Roman courts | Formal | brick spandrels, flat ashlar arches in a row, kerbs, markers |
| Town, castle tier (4) | Grand | grey ashlar, 3 or 5 arches, lamps, statues, toll booth |
| Lake village | Piles | boards laid along on piles, rope rail |
| Home village | Carpentered | |
| Nobody within reach | Neutral | the plain beam trestle, or two logs over a stream |

How climate changes it (`model()`): in the desert the timber folk lay
stone slabs (`Slab(Sand)`), except the lake village, which keeps its
piles, and the masons build in mud brick. In a swamp,
neutral and rustic bridges become a boardwalk. In the tundra there is
snow on everything that faces the sky, and the timbers are heavier.
Masonry folk crossing a log-kind stream use slabs, because there is no
height for an arch. Span adds bents or arches but never changes the class.

## Measured (seed 0xDEAD_BEEF, `style_lookup_is_cheap`)

312 standing bridges. An uncached lookup averages 20.6 us and a cached
one 192 ns (release build, one run). The uncached cost is mostly
`settlement_plan` for stone towns, which it needs for the Roman count.
`triangle_counts_stay_sane` gives whole-bridge triangle counts for hl 5,
2 wide: timber models about 2.3k, rubble arch 4.0k, ashlar 4.4k, Roman
brick 5.9k (the brick courses cost the most).
Stream slabs come to about 650.

## Gotchas

- Do not make `rise` depend on style. The walk height, the `off_end` ramp
  and shadows all read it, and `deck_cells_are_unchanged_by_style` guards
  that.
- Roman courts are rare. On the default seed only 2 stone towns that
  have bridges qualify as Formal.
