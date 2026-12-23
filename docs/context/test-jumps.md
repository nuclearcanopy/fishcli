# Test jumps and debug commands

Code: `src/app/testjump.rs` (+ `testjump/tests.rs`); rail in `testlist.rs`.

## Using it
- Checklist rail: F11 (or click the `[go]` line under the selected entry)
  runs its setup. Again cycles variants; the `[go]` line names the next.
  Shift+F11 (or `:back`) returns to where the last jump started.
  F10 or a click on the entry's own line ticks; detail lines only select.
- Jumps work whenever the rail is shown (F9). The narrator says where, the
  hour, weather and all grants (they go into the loaded save, by design).
- A jump first closes menus, stops casts, walks, camp builds and cooking,
  leaves a house, unpins the weather. The search runs on a thread, then the
  rest applies.

## Commands (`:` line, after the secret console command this session)
`tp <x> <y>`, `tp <thing>` (`:dhelp` lists them: church organ chapel shrine
cottage lhouse twostorey hut fisherhut house tavern smithy mill prison
lighthouse watchtower warehouse boathouse roman market rodshop school pyramid
mine portal well lakevillage bridge road bend junction lake river tundra
hamlet town village city camp kitchen merchant), `where`, `back`,
`time <9|19:30|noon|dusk|night>`, `weather <name|storm|auto>`, `day [n]`,
`give <wood|pebble|wildflower|fish|bait|iron..gold|ingredient> [n]`,
`money <n>`, `camp <shelter> <kitchen> <pds>`, `cook <recipe>`,
`speed <x>` (one step a tick at most: about x3 is the ceiling), `noclip`,
`jump <checklist id>`, `dhelp`. `camp` and `cook` alone stay the menus.
Gate: `State::unlocked`, set by the hashed command (and by the m-debug jump).

## The kit (`Step`)
- `Go(Thing)`: door step of the nearest `Build(kinds, min, max size)`, the
  nth distinct room `Layout`, `Well`, `Village(n)`, `LakeVillage` (causeway
  shore end), `Hamlet`/`StoneTown` (outside the wall), `Kitchen` (home pot,
  the only one), `Pyramid`, `Mine`, `Portal`, `Bridge`, `Road(Straight|Bend|
  Junction)`, `Shore`, `River`, `Tundra`, `CampSite`, `Merchant`.
- `Enter` (into the building found), `Hour(h)` (clock forward to it),
  `Weather(w)` (`weather::pin`), `Days(n)`, `Money`, `Wood`, `Item`,
  `Ingot`, `Fish`, `Bait`, `Kit(tiers)`, `Unkit`, `Camp(tiers)` (pitched
  here, all up), `Cook(recipe)` (ingredients, cookbook on it),
  `Ingredients`, `Open(Camp|Pds|Debug)`, `NormalSpeed`.
- Finders are `find(&World, from, Thing, tick)`: pure, ring search outward,
  capped (settlements 1500, hashes 3000 tiles), a plain not-found message.
- No animal finder (fauna is private to `iso/fauna.rs`): herds use
  `Tundra`, rabbits and skeins `CampSite` (open country).

## Adding a setup for a new checklist entry
1. Add an arm to `table` in testjump.rs:
   `"id" => j!(&[s("label for the rail", &[Go(..), Hour(12.0), ..]), ..]),`
   or `Some(Jump::Nothing("why"))`.
2. `cargo test testjump`: `every_checklist_entry_has_a_jump` lists any id
   without one. Unknown ids fall back by section in `jump_for` at runtime.
3. A new kind of place: a `Thing` variant, its arm in `find`, a row in
   `THINGS` for `tp`, and a row in the finder tests.

## Hooks (marked `test-jump hook`)
app.rs: `mod testjump`, `App::jump`, `jump_key` atop `handle_key`,
`tick_jump` in `tick`, unlock in the secret branch, the command block,
`speed` in `step_dispatch`, `noclip` in `step` and `can_walk`.
camp.rs: `camp_halt`, `camp_site_ok`, `camp_cookbook_at`. weather.rs:
`pin`/`pinned`/`by_name`. world.rs: `is_mine_entrance_anchor` pub(crate).
