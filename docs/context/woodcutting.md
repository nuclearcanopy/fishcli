# Woodcutting (chopping screen)

## Rules (`src/chop.rs`)
- Start: `f` facing a tree, a click on one, or `:chop` (`App::try_chop_at`). Trees count as interactable on the surface.
- Swing meter: a needle sweeps 0..1 and back (triangle wave, `period` 1.35 / (0.8 + 0.35 hardness) s). A sweet zone (half width `zone_half`: 0.075 + 0.012 per axe tier + 0.0006 per level, max 0.19) sits at a random spot each swing; its bright core is 40% of it.
- Space / f / Enter / a click swings at the needle: core = Perfect (full bite), zone = Good (0.55), outside = Glance (no cut, extra recoil, -15% yield each, floor 50%).
- Swing timing: wind-up 0.22 s, strike 0.07 s (impact at 0.29 s, when the cut lands), recovery 0.34 / sqrt(chop speed) s, +0.26 s on a glance. Input is ignored while a swing is in flight.
- Work: 7 x hardness x girth (girth 0.7 + 0.3 x world yield mult). A bite does axe.bite x (1 + level/120) x ChopSpeed talisman mult. The first 40% of work opens the face notch, the rest is the back cut.
- No axe item: `axe_for(level)` gives flint hatchet / iron / steel / bearded / felling axe at levels 0/10/25/50/100.
- Felled (back cut through): `Event::Felled`; `App::chop_felled` grants with the old contract: 2 stamina, wood = final_yield x species mult x WoodYield, xp 5 + level/3 (x XpGain), counters, quest, talisman event, `World::chop_tree` (10 min respawn). Then creak 0.85 s, the fall (hinged pole), a bounce, 2.4 s at rest; any swing key skips. Esc leaves (a half cut tree stays whole).

## Scene (`src/iso/chop.rs`)
- `draw` renders into the kitty panel (`kitty::request_panel`, key `scene_key`, changes every tick) with the overworld camera angle and its `facet`/`sheet`/`wrapped` shading, at 1/2 output resolution (`DIV`), dithered and point upscaled like the world.
- `tree_look` repeats `render_into`'s `TreeSite` read, `tree_kind`, bark and foliage cast (maple and old-growth casts too) for the anchor's trunk cell, so the tree matches the map. `chop::Kind` mirrors `iso::Tree` (berry bushes draw as Bush); stands name it (Oak, Maple, Taiga spruce, Cherry/Apple, Swamp willow). Hardness per kind; baobab girth x1.5. Keep `tree_look` in step when `render_into`'s tree arm changes.
- Trunk: angles include the exact chord ends of the notch and kerf; the upper piece (trunk above the cut + crown) is one `Kit` rotated about the hinge by `Chopping::lean`. Stump top carries rings; a dark slit marks the back cut until it goes; torn hinge fibres after.
- Axe: built at the moment of impact, swung about the hands by `axe_pose` (wind-up, strike, stick/follow-through, glance bounce), with a blended motion trail through the strike. Chips, sparks, leaves and dust are `Chopping::chips`, simulated in `tick`.
- Camera eases from a close-up on the cut to the whole tree while it falls.

## Overworld stump
- `World::stump_at`: a trunk cell (anchor or BigOak's second trunk) of a chopped tree that has not grown back. No save field: it reads `chopped`. `iso::chop::stump` draws it in the object pass (cull exemption `stump`). Village oaks get none.

## Checks
- `cargo test chop_` : mechanic (notch deepens, glances do not cut, notch before back cut, completion fells, skill/axe help, swing anticipation), scene draws the notch, app path in `trinkets` tests.
- Stills: `FISHCLI_CHOP_STILL=/tmp/chop cargo test --release chop_st -- --include-ignored --nocapture` writes swing, wind-up, falling and down stills per kind plus `-stump.png` (map before/after), and prints draw time (best of 8 at 700x520: 13-30 ms, release with LTO off, on a loaded 8-core box).
- Popup: `cargo test --release chop_popup_still -- --ignored --nocapture` prints the popup text and writes the panel PNG.
- The panel uses the shared `kitty::request_panel` slot (id 7797, the skill tree's); the two never show at once.
