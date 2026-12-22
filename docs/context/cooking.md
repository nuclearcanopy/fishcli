# Camp cooking

Code: `src/cooking.rs`, glue `src/app/camp.rs`. Camp rules: `camping.md`.

## Where
- Cook at your camp: the kitchen piece fully up, fire not doused, standing
  at the camp centre. Cookbook tab of the camp menu; locked tiers are greyed
  with the kitchen that unlocks them. `:cook`/`:cookbook` open it anywhere.
- Village kitchens no longer cook. They craft camp sets, run the pantry
  (staples, and a few crops as a stopgap) and buy dishes.

## Ingredients (`cooking::INGS`, the one table)
- Fish families: panfish (fresh, difficulty <=3), freshwater, sea, trophy
  (difficulty 5+); a family takes the cheapest fitting fish. Named species
  for the old cookbook's dishes.
- Forage: wild herbs, mushrooms, wild berries, wild garlic, hazelnuts,
  honeycomb, seaweed, wildflower. 40% bonus roll on a successful forage
  (`camp_forage`, table `forage_finds`).
- Staples from the pantry: salt, cooking oil, flour, butter, sugar, spice mix.
- Crops: AWAITING FARMS MERGE. Rows marked `Src::Crop`; supply goes through
  `crop_have`/`crop_take` in `app/camp.rs` only (today: `Plant` items of the
  same name). Pantry sells corn, potato, carrot, tomato, onion, rice, eggs and
  milk at a premium until farms exist (`pantry: Some(price)`).

## Recipes (`cooking::RECIPES`, 58)
- Tier 1 campfire 14, pot 16, field kitchen 14, oven 14 (incl. the 20 old
  dishes, re-tiered). The first 20 keep the old
  cookbook's order, so saved cook counts (`cooking_mastery`, by index) carry over.
- Effects are timed boosts now (not permanent): stat, % (flat for
  stamina_max), game hours, plus stamina. One meal boost at a time
  (`Camp::boosts`, label "meal"), read through `tal_with`.
- Dishes go to `Camp::dishes`; eat from the dishes tab or sell at a village
  kitchen for `base_value` (ingredient value x (1.4 + 0.2 x tier)) x grade.

## Step kit (`cooking::Step`), by kitchen tier
- 1 campfire: Roast (turn with space/click before the down side burns; act
  again when both sides are golden to lift), Fan (tap to keep heat in band;
  a good fan heats the next roast).
- 2 pot: Chop(n) (click as the sweeping knife crosses each mark: 1.0 within
  0.05, 0.7 within 0.12, else 0.35; 4 s idle is a 0 cut), Stir(revs) (circle
  the pointer or tap A/D; sweet spot 0.6-1.5 turns/s), Pour (hold, let go
  in the band; presses toggle where releases are not reported).
- 3 field kitchen: Flip(n) (two-sided pan pieces), Season (pinches, stop in
  band), Mash (A in rhythm: the build `Tempo`).
- 4 oven: Knead (A D alternating; same key twice is a stumble), Bake (pull at
  golden 0.8-1.0).
- Steps flow with a 0.45 s gap, then a 2.4 s reveal. Every step times out, so
  a run with no input ends Scorched and never hangs. Esc plates it as it is.

## Stirring input
- `cooking::Sweep` unwraps the pointer angle round the pot pivot, ignores
  samples within 12 px of it and jumps over 0.8 PI. Works on terminal cells
  and on kitty pixel reports (1016, already on). `main.rs` hands every mouse
  event to `camp_mouse` before motion coalescing while cooking.
- Pivot: `iso::screen_at` on the kitchen tile, through the camp lens.
- Keys: A/D or left/right in turn, each switch a quarter turn (2.4-6/s ideal).

## Grades (`cooking::GRADES`, mean step score)
- Scorched <0.30 x0.5, Homely x0.8, Hearty >=0.52 x1.0, Golden >=0.72 x1.25,
  Masterwork >=0.88 x1.6. Scales boost %, stamina, sell value; duration by
  sqrt(mult). Ingredients are spent at the start; failing still plates a dish.
