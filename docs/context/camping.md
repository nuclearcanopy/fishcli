# Camping

Code: `src/camp.rs`, `src/app/camp.rs`, `src/iso/camp.rs`. Cooking: `cooking.md`.

## Getting a camp
- The cook at any village kitchen (the town `CookingPot` tile) crafts the
  camp set: 150$V, 12 wood, 6 pebbles. It is Hay Bed + Campfire + P.D.S. Pouch.
- `:camp` opens the camp menu anywhere; tabs camp / P.D.S. / cookbook / dishes
  (+ pantry at a village kitchen). Right-clicking a camp piece opens it too.
- Upgrades: camp menu, only while that part is packed.

## Tiers (cost to reach from the tier below; phases = build keys)
| part | 1 | 2 | 3 | 4 |
|---|---|---|---|---|
| shelter | Hay Bed (ASD) | Tent 450$V 20 wood 4 wildflower 2 copper (ASDA) | Reinforced Tent 1600$V 40 wood 4 iron 2 silver (ASDASD) | |
| kitchen | Campfire (ASD) | Cooking Pot 300$V 10 wood 3 iron (+AS) | Field Kitchen 900$V 25 wood 8 pebble 2 iron 2 copper (+DA) | Camp Oven 2400$V 30 wood 24 pebble 3 silver 1 gold (+SD) |
| P.D.S. | Pouch 8 stacks | Barrel 16, 500$V 30 wood 2 iron | Big Chest 32, 1800$V 50 wood 4 iron 2 gold | |

## Placement (`camp::check_site`)
- Surface only, not on a boat, one camp at a time (saved at its world tile).
- No settlement box within `SETTLEMENT_MARGIN` = 24 tiles (`world::settlements_near`).
- Footprint: 4x4 around the centre (x-2..x+1, y-2..y+1) must be Grass/Sand/
  Flower/Pebble, no water, no road or Path, no person or find.
- Farms: `camp::Ground::farm` returns false. TODO(farms merge): wire
  `crate::farms` in `AppGround` (`app/camp.rs`).
- Pieces stand at centre + `Part::offset()`: shelter (-1,-1), kitchen (0,-1),
  P.D.S. (-1,0). The player works and cooks from the centre. Pieces block walking.

## Weather (`camp::weather_need`, `sheltered`)
- Need 1: fair (clear, cloudy, fog, heat). Need 2: rain, snow, sandstorm, windy.
  Need 3: thunderstorm, blizzard. Hay Bed 1, Tent 2, Reinforced 3.
- Sleep is refused above the shelter tier. Weather of need 2+ above it douses
  the fire (no cooking) with a narrator line; it relights when it eases.
- Sleep: +8 game hours, full stamina, rested: regen +10/15/20%, xp +0/5/10%.

## Build minigame and the tempo model (`camp::Tempo`)
- Each piece is a list of phases, each bound to A, S or D. Pitching starts the
  shelter; finishing a piece flows into the next; packing runs in reverse
  (P.D.S., kitchen, shelter) at 1.7x and rolls the camp up at the end.
- Progress (phases standing, `Pitch::built`) only moves the way the job goes.
  Esc, a click or walking off pauses; it resumes where it stopped.
- Tempo: interval EMA and deviation EMA per press. Full pace for steady
  intervals of 0.14-0.30 s; falls to 0 at 1.0 s; faster than 0.07 s counts as
  key repeat. Steadiness scales it (0.55..1). 8 steady taps in a row at pace
  >0.75: SPEED BUILD flourish, x1.25. No taps: decays to 0 within ~1.5 s.
- Key repeat (kitty Repeat events, or presses <0.07 s apart where the terminal
  sends repeats as presses) caps the pace at `HOLD_PACE` = 0.32.
- `BUILD_RATE` 0.42 phases/s at full speed: a 3-phase piece is ~7 s.

## P.D.S.
- Separate store on `Camp::pds`, never in `player.*`, so it never shows in
  storage tabs. Reachable only when the P.D.S. piece is fully up and the player
  within 2 tiles. Survives packing. Stacks cap at 99.

## Hooks (thin, marked `camp hook` where not obvious)
- `app.rs`: fields `camp`/`camp_rt`, save/load, `camp_key` atop `handle_key`,
  `tick_camp`, `render_camp`, `can_walk`, `interactable_at`, right-click
  title, `describe_at`, `interact_facing`, village pot, `:camp`/`:cook`,
  `camp_forage`, help. `main.rs`: `camp_mouse`. `trinkets.rs`: `camp.boost`.
- `world.rs`: `World::camp: Arc<camp::Show>`, all the renderer reads.
- People rework: player `Folk` takes `kit`/`work`/`face` from `Show` (iso.rs).
