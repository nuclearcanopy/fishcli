# Trade interiors: smithy, tavern, mill

Designers in `src/interior/trade.rs`; furniture in `src/iso/furnish/trade.rs`;
the mill's round wall, the cinder floor and the people at work in
`src/iso/inside/trade.rs`. Shared lists carry `// ---- trade ----` blocks.
Mill pieces are `SackHoist`, `MillLadder`, `MillDesk` (`Hoist`, `Ladder`,
`Desk` belong to the civic and sacred sets).

## Which doors open

- `enterable`: `DoorHouse`, or a Tavern's `DoorRod`. Every tavern walks in.
  `trade::sells_rods(b)` (a tavern whose door is `DoorRod`) sells rods over
  the bar: using the Bar, Taps or Bottles, or talking to the keeper, calls
  `App::serve_menu`, which opens `Scene::RodShop`; leaving it keeps you
  inside. RodShop and FishingSchool walk in too: see fishing-interiors.md.
  Tests: `a_tavern_door_walks_in_and_the_bar_sells_rods`,
  `rod_shop_and_school_walk_in_and_serve_their_menus`,
  `every_tavern_has_a_reachable_bar_and_keeper`.

## People at work (no household)

- `trade::staff(plan, hour)` reads the plan's spots and decides who is
  there by what the spot stands beside (`role_at`): anvil = smith,
  bellows = striker, bar = keeper, kitchen fire = cook, the dais = fiddler,
  any other seat = patron, stones or desk = miller. Hours in `Trade::on_at`;
  patrons scale with the hour (1 to 6). `iso::staff_folk` turns them into
  `Indoor`s with `trade: Some(..)`; `refresh_folk` appends them after the
  household or civic staff (empty for other kinds).
- Talking, faced or clicked, goes through `talk_indoor`: trade, then civic
  staff, then sacred, then a household walker.
- In trade kinds `kept_clear` includes non-Sit spots, so nothing is put
  where someone stands to work. `INDOOR_FOLK` (10) is the drawn cap.

## Shapes the exterior dictates (`shell.rs`)

- Smithy: brick, eave 1.86, flat; `chimney` is the forge stack
  `(bw*0.28, bd*0.32)`. Windows behind the forge are dropped.
- Tavern: stone ground floor eave 1.44 plus the jettied upper mass. A
  village inn (inner width under 12) gets a compact bar across the back
  and a plain hearth on the west wall, those bays blind.
- Mill: `trade::mill_foot` is the footprint (disc plus the door passage),
  asked by `civic::in_tower`, so `open_ground` and `Draft::shell` make the
  round wall. `inside::trade::round` draws floor and wall in facets from
  the `walls`/`floors` hooks, as the lighthouse does with its own.

## Gotchas

- Round walls give few two-cell flats: use `Want::Near` at an angle.
- Bit 0 of the forge's and bellows' `var` says which side the nozzle
  meets the fire; bits 8.. of the shaft's `var` are the spur radius.
- The tavern kitchen doorway goes to the side away from the bar.
- Figures vanish against brick, soot and limewash: the smith (linen shirt,
  dark crop) stands beside the anvil, not between it and the forge; the
  striker at the bellows' lever end; the miller in a blue smock.
- `iso::inside::tests::find_kind` takes DoorRod doors too, for stills.
