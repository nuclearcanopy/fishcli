# Menus are popups; one key per menu

## Rules
- No menu is fullscreen. Every menu draws into `popup::open(frame, want_w, want_h)` (`src/app/popup.rs`): centred in the viewport, at most `MAX_FRAC` (80%) of it each way, at least 30x5; only a viewport under 80x22 lets it fill. Content longer than the popup scrolls inside it (`popup::scroll_for`, `popup::tall`, `render_list_with_footer`).
- `open` also draws the shared drop shadow (one dark cell right and below) and records the rect for the mouse (`popup::last`). A hand-placed panel uses `popup::seat(frame, rect)`.
- The world is drawn first: `App::render` calls `render_world_layer` for every `popup_scene()`, so the kitty image shows wherever the popup and its shadow leave sentinel cells (`kitty::scan_surface`). Never `dim_area` or `Clear` the viewport in a menu: that blanks the image.
- Full views, deliberately not popups: `Fishing` (reel) and `Boss` replace the world; `Perf` is its own overlay; `NamePrompt` is a popup over an empty backdrop because the player's world does not exist until the name seeds it.

## What runs behind a popup
- Keeps going: game clock (wall time), weather easing, wayfarers and villagers (`tick_people`; the one you are dealing with holds still via `wf_hail`), indoor folk (`refresh_folk`), stamina regen, camp ticks, autosave, water and smoke animation (main.rs keeps requesting frames because spans are non-empty).
- Paused: the player's own walk (cancelled when a scene opens, as before); a live cast (`tick_cast` skipped while `popup_open()`, so a bite cannot come and go unseen); hover and object outlines.
- Keys belong to the popup. Mouse: inside a popup goes to it (pack, dialogue replies); a click outside is Esc (minigame panels ignore it); the wheel is Up/Down; nothing reaches the world or walks.

## Dialogue (`src/app/dialogue.rs`)
- `Scene::Dialogue { npc, line }` plus `pop.talk` (`Talk`: who, sel, typewriter start, reply, hit rects). Set `Who` with `begin_talk` right after setting the scene; a missing `Talk` is made up as `Who::Roster`.
- Layout: speech box docked on the bottom edge (name, role tag, line typed at 3 chars a tick; Enter or a click on it finishes the line), replies panel immediately to its right.
- Replies: Go on (more lines), the person's existing use (`roster_act` by npc id: fishmonger, smith, shipwright, sailor, miner, old angler, archeologist; `meet_walker` for wayfarers: wares, gift, offer then deal), Where do you live (villagers), Goodbye. Keys 1-9, j/k or arrows, Enter, Esc; click a reply.
- Shopkeepers: `f` still opens the shop directly; Talk to (right-click menu) offers it in the dialogue.
- One-liners (`talk_line`, `Who::Line`): indoor trade, civic and sacred staff, farmers. `LineAct` adds a reply: `Rods` (rod tavern keeper, opens the rod shop popup), `Farmer` (says what he is at). Skill tree stays at the fishing school, no key.

## Keys (`src/app/keys.rs`)
- No modes. `Mode::Insert` is the game, `Mode::Command` is the palette popup (`:` or `/`, Enter runs `execute_command`, Esc closes; the debug command still matches by hash).
- `BINDS` maps a key to a `Menu`; `WORLD` lists keys the world owns (f, x, space, wasd/arrows indoors, esc, F7-F10). A test fails if two collide or a bind uses h/j/k/l/w/a/s/d.
- In the world `world_bind` opens the menu (Shift ignored). In a menu, `menu_bind_key` closes it on its own key and switches pack pages; text fields (notes, filters, name prompt, palette, ore names) never see binds.
- Esc in the world: cancel a cast, else stop the walk, else settings.

## Adding a menu
1. Add the `Scene` variant and its key handler as before.
2. In its `render_*`, get the rect from `popup::open(frame, w, h)` sized to the content (`popup::tall(rows, chrome)`), draw your block into it, scroll lists with `popup::scroll_for`.
3. If it needs `self`, draw it after the main `match` in `App::render` like Smelt/Forge.
4. If it gets a key, add a `Bind` and an arm in `open_menu`/`open_bind`.
5. Add it to `menus()` in `src/app/menus_test.rs`; the centring/not-fullscreen and tiny-size tests then cover it. Dump with `cargo test --release dump_popups -- --ignored` (files in /tmp/fishcli-popup-dumps, `.` is world).
