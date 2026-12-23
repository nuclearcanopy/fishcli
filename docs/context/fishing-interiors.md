# Fishing trade interiors: rod shop and fishing school

Designers in `src/interior/fishing.rs`; furniture in
`src/iso/furnish/fishing.rs`; staff roles and dress in the trade files
(`interior/trade.rs`, `iso/inside/trade.rs`). Shared lists carry
`// ---- fishing trade ----` markers.

## Which doors open

- `fishing::shop(b)`: `Some(Rods)` for a `RodShop` with `DoorRod`,
  `Some(School)` for a `FishingSchool` with `DoorSchool`. `enterable`
  includes these. Cottages and lake huts with those doors still open the
  menu at the door (`app.rs` falls through when `enterable` is false).
- `App::serve_menu` (was `tavern_rods`) opens the building's menu: school
  lessons, the rod shop's rods, or a rod tavern's rack.
- `fishing::serves(shop, furn)`: ShopCounter, RodRack, TackleShelf,
  LureCase sell rods; TeachDesk, Chalkboard, KnotBoard open lessons. They
  serve at any hour, so the menus are never locked behind staff hours.
- Talking: `Trade::Shopkeeper` gives `LineAct::Rods` ("See the rods"),
  `Trade::Teacher` gives `LineAct::School` ("Take a lesson").
- Closing either menu indoors keeps the player inside (`exit_subscene`).

## Layouts

- Rod shop: counter (1 or 2 `ShopCounter`) two cells off the back wall,
  keeper's aisle behind it with `TackleShelf`s on the wall, `RodRack`s up
  the west wall, a `LureCase` on the floor, trophy, nets, bench, rug.
  Inner depth 18+ gets a stockroom behind a partition.
- School: teacher's spot then `TeachDesk` at the front middle,
  `Chalkboard` hung behind him (N bays there blind), rows of benches
  facing north, a `CastTank` (4x3) on the east side of halls 14+ cells
  wide, rod racks, knot board, bookshelf. Village schools can be 3x3
  tiles: desk, board and a bench or two only.
- Shells (`shell.rs`) mirror the building pass: the rod shop is a stone
  floor (eave 1.40) under a jettied blind upper storey, the school one
  limewashed hall (eave 1.90, hipped).

## Staff

Shopkeeper 8 to 20 at the counter (green apron), Teacher 7 to 20 behind
the desk (tweed, cap, blue scarf), Pupils 9 to 16 on benches, 2 to 4 by
`plan.key`. Non-Sit spots are kept clear (`kept_clear`).

## Checks

`cargo test rod_shop` (`app::indoors` walk in, use the counter or desk,
talk, leave; `other_rod_and_school_doors_still_open_their_menus`) and
`interior::tests::rod_shops_and_schools_have_a_reachable_counter_and_staff`.
Checklist: `in-rodshop`, `in-school` (jumps in `testjump.rs`).
