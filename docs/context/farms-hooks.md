# Farms: hooks into other systems

Every hook is marked `FARM HOOK` or sits under a `// ---- farm ----` line.

## The farmer's figure (chibi people)
- `iso.rs`: `Role::Farmer` in `dress` (straw hat, neckerchief, smock
  tunic from `walker_folk`); `Kit::Held` is an empty working hand that
  sweeps with `work`; `crops::farmer_kit` maps a chore to a `Kit` and
  `crops::farmer_work` to a work phase.
- `crops::gear(site, .., walker, &folk)` draws after `person` in the
  figure's own frame (same `at` as `person`: up in `tall`, across and
  fore in `tall * build`, same bob and sway), off `Kit::hand`. A recut of
  `person` that moves `ARM_OUT`/`ARM_UP` or the hand offset (-0.09 up)
  moves the can, bag, basket, bucket, barrow and plough with it.
- The hat is the figure's own `Hat::Straw`; `gear` draws no hat.

## The farm hut interior
- `interior/farm.rs::hut`: one earth-floored room: hearth under the stack
  (stove if none), bed, cot unless one farmer, table with bench, stool
  and candle, cat basket by the fire, boots by the door, tools on the
  wall with a spare hat, seed sacks, basket, churn, barrel, chest, herbs,
  lantern. New `Furn`: `CatBasket`, `Tools`, `Churn` (furnish.rs).
- `Input::household` for a FarmHut is the farm's farmer count.
- `app/indoors.rs::refresh_folk`: a FarmHut's people are
  `farmers::at_home` (whoever `farmer_at` has indoors; asleep before
  5:30 and from 21:00).
- The crop store is not enterable: it is open-fronted and its counter is
  the click target (`Tile::CropBin`).

## Camping and cooking
- `app/camp.rs::crop_have`/`crop_take`: the `crop:<id>` bait stack, then
  loose items of that name from older saves. The pantry sells crops into
  the same stack, at the stopgap prices (2 to 4x a store's sale value).
- `cooking::INGS` crop rows use `crate::crops` ids (plus eggs, milk).
  Farm-crop recipes are appended at the end of `RECIPES`: cook counts
  are saved by index.
- `AppGround::farm`: `Farm::claims(x, y, 0)` (fields, yard, fence, track,
  store), so `check_site` refuses a camp there.

## Elsewhere
- `iso.rs`: object-pass cull exemption for Field/FarmProp and
  `crops::cell` (beside the camp hook), store and hut arms, farm track
  colour; `dump_view` takes `FISHCLI_FARM_DAY` and `FISHCLI_ZOOM=z,dx,dy`
  (the camp lens) for close stills.
- `wayfarer.rs`: `Walker::chore`, `Kind::Farmer`. Every `Walker`
  literal needs `chore: 0`.
- `villagers.rs`: villagers keep off fields and farm paths.
- `app/wayfarers.rs`: farm clock, ledger tick and farmers, each in a
  `spike::scope("tick: ..")`.
- `app/testlist.rs`: the Farms section (`fm-*`).
