# Third-party code

## Cinderwatch

`src/iso.rs` ports several terrain-generation techniques from
**Cinderwatch** by kevintngo — <https://github.com/kevintngo/cinderwatch>
— used under the MIT licence:

- value noise / fbm and the two-argument smoothstep (`src/00-util.js`)
- jittering interior vertices of the terrain lattice so the mesh stops
  reading as a regular grid (`src/31-terrain.js`, `buildBoard`)
- quantising a height difference into terraces joined by steep risers, to
  turn a smooth bank into a cliff (`src/31-terrain.js`, `hAt`)
- perturbing the land/water boundary with fbm so a coastline is ragged
  (`src/31-terrain.js`, `hAt`)
- mixing terrain colour from an fbm earth/grass blend plus a per-facet
  hash (`src/31-terrain.js`, `tcol`)

MIT License, Copyright (c) 2026 kevintngo. Full text:
<https://github.com/kevintngo/cinderwatch/blob/main/LICENSE>
