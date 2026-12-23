# Civic and Roman interiors

Designers in `src/interior/civic.rs` (Warehouse, Boathouse, Prison,
Watchtower, Lighthouse) and `src/interior/roman.rs` (Roman). Shared-file
additions sit in `// ---- civic and roman ----` blocks.

## Shape rules

- `interior::open_ground(b, c)` is the one footprint predicate. Church:
  `sacred::church_mask`. Every other kind: `!in_shell`, where the tile must
  be one `world::build_tile` gives as Wall, Roof or a door (so the L notch,
  the Roman court and street gaps are open), then `civic::in_tower` trims
  the towers. `Draft::shell` and the footprint tests both use it.
- Furn `TallyDesk` and `TrapLadder` are the civic desk and ladder; the
  sacred `Desk` (vestry) and `Ladder` (ringing chamber) are separate.
- Roman: the court (rows 2 and down, between the side ranges) is Out. The
  back range holds triclinium, kitchen and cubiculum; one-cell passages run
  down the sides and across the front. `inside::roman_wall` cuts court-side
  walls to 1.0 so the court and its pool (`roman_bath`) show.
- Lighthouse: plan cells are a stepped disc; `inside::round_wall` and
  `round_floor` draw a smooth 40-segment ring over it. Items still hug the
  stepped cells, so nothing is wall-hung there.
- Watchtower: room inset to roughly the drawn shaft; still a little larger
  than the exterior at some sizes.
- Boathouse open end: `civic::open_end` copies the renderer's water scan;
  `open_gable` cuts that wall to Gap cells.
- MarketHall has no door tile (open arcade on Path tiles): walkable outdoor
  space, no designer. RodShop, FishingSchool and Tavern walk in through
  DoorRod or DoorSchool (fishing-interiors.md, trade-interiors.md).

## Staff

`interior::staff(kind)` gives a count and a name (2 guards, 1 watchman,
1 keeper). `Input.household` is set to it, and `app/indoors.rs`
`refresh_folk` seats synthetic walkers from `staff_now` when nobody lives
there (`home: None`). Clicks and hover use short staff lines, not "household".

## House polish (house.rs)

- `wealth(d)`: town size (`inp.town`/24), kind (TwoStorey, LHouse) and a
  roll, 0..1. Poor homes get a shelf for the dresser and pallets for beds;
  rich ones get settles, bookshelves, clocks, extra pictures and rugs.
- Layout variants by roll: Cottage (side bedroom, back bedroom, open hall,
  side store room), LHouse (arm bedroom, arm parlour, bedroom plus pantry,
  open L), TwoStorey (side parlour, front parlour, ground-floor bedroom,
  study). Each falls back to the usual layout when the house is too small.
- `dress(d, room, w)` runs after furnishing: pegs and boots by the door,
  woodpile and settle by a hearth, clutter on tables, pictures, a cradle
  and toys for some large households.
