# Sacred interiors: church and shrine

Designer: `src/interior/sacred.rs`. Read `interiors.md` first.

## Church

- The plan is the exterior's own: `iso::church(b)` (shell.rs) maps the
  building pass's `church_plan` (tower, nave, chancel, porch) to plan-local
  tiles. Cells outside those masses are `Cell::Out`; `interior::open_ground`
  says which, and the footprint test allows for it. The inside draws turf
  and headstones there (`inside::churchyard`).
- Laid out in a frame with the tower at low x; a tower-east church is
  mirrored (`Frame`). Tall and wall pieces that the mirror would turn away
  from the camera fall back to `Want::Wall(N)`.
- Rooms: Nave (pews, aisle runner, font by the south door, pulpit and
  lectern at the chancel arch, hymn board, banners, votive stand, alms box),
  Chancel (dais, altar, standard candlesticks, communion rail), TowerBase
  (bell ropes, ladder, robes, chest, vestry desk), Porch (notices).
- Windows: lancets from `iso::lancets` (one per tile bay, as the wall
  builder). The nave's north wall keeps every other one and never the
  westmost, to leave wall for the organ and hangings; the exterior never
  shows that face. Drawn by `inside::lancet`: stained glass, colour on the
  floor by day.
- Instruments by `Input::town` (`settlement_size_at`): organ at
  `ORGAN_TOWN` (14) and up, harmonium from 6, nothing below. Bell ropes 1-3.
- Everything on the sanctuary step gets `lift += DAIS_H`.

## Shrine

- The exterior is a plinth under a canopy on four posts: the ring of wall
  cells is drawn as the plinth's kerb with the posts and two far beams
  (`inside::pavilion`), never as walls.
- Idol in the middle with room to walk round it, offering table (bowls and
  incense placed with `on`), mat, candle stands, votive racks behind, bell.

## People

- Nobody lives in either, so `app::indoors::sacred_folk` places the
  building's own: priest (`Walker::fig == iso::CLERIC_FIG`, dressed by
  `inside::cleric`), congregation at the 8-10 service and 17:30 evensong,
  organist at the service, a lone visitor now and then. Shrine: keeper at
  dawn and dusk, someone kneeling most hours.
- Their lines and the pieces' use lines: `talk_indoor`, `sacred_words`,
  `sacred_use` in `app/indoors.rs`.
