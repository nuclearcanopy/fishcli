# River banks follow the bend (`src/iso/shore.rs`)

## Why
- Every river bank was the same sheer cut at full land height to the
  line: a hard dark ribbon that read as unnatural, worst at bends.

## How
- `curvature()` in `Field::build`: div of the unit gradient of `sd`
  blurred 4 more times (the same field rounds bends in plan), taken only within |sd| < 0.9 and off ridges
  (mid-channel, spits: neighbour normals disagree), spread with a
  weighted 2-pass blur (not further: the far bank of a narrow river has
  the opposite sign) and one plain blur.
- Sign: + where land bulges into water (inside of a bend), - where water
  bites into land (outside). `bend` = curvature / `BEND` (0.16 per tile,
  about a 6-tile radius), clamped to -1..1.
- Inside of a bend: the river's share of `steep` drops by up to 85% and
  `width` gains up to 1.2 tiles, so it grades into a point bar.
- Cut banks (`lip`, `sw` in `Pt`, read by `rise`): a face of `lip` of the
  height (0.6 straight, 0.35 at a full bend), then a t(2-t) shoulder over
  `sw` tiles (0.45 straight, 1.2 at a bend). Hard tiles (walls, roads,
  docks, rock) keep lip 1 and sw 0.05: a sheer drop.
- Plan: at bends `sd` is mixed (up to 80%) with that 4-pass blur,
  then pinned again, so the line rounds there and keeps tile centres.

## Checks and cost
- `a_river_bank_is_a_cut_face`: face > 0.15 high, shoulder not a knife
  edge (except at hard tiles), full height by 1.5 tiles in.
- Stills: `FISHCLI_SHOTS="bend:17,-774,11;straight:-165,-900,11;river:-123,-893,11"`
  with `dump_shore`; `find_shores` now also prints `bend` places.
- Cost: rebuild frames only. `field_build_cost` half-wet 151 window, min
  of 12 at load ~44: 2.6 ms before, ~3.6 ms after (noisy; remeasure idle).
