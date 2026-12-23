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
hamlet town village city camp kitchen merchant farm farmhut cropstore),
`where`, `back`, `time <9|19:30|noon|dusk|night>`, `weather <name|storm|
auto>`, `day [n]`, `give <wood|pebble|wildflower|fish|bait|iron..gold|
ingredient> [n]`, `money <n>`, `camp <shelter> <kitchen> <pds>`, `cook
<recipe>`, `farmday <act|rain|stocked>` (farm gate at that moment),
`member <n>` (n other memberships, the store open), `speed <x>` (about x3
is the ceiling), `noclip`, `jump <id>`, `dhelp`. Gate: `State::unlocked`
(hashed command, or the m-debug jump). `camp`/`cook` alone stay menus.

## The kit (`Step`)
- `Go(Thing)`: door step of the nearest `Build(kinds, min, max size)`, the
  nth distinct room `Layout`, `Well`, `Village(n)`, `LakeVillage` (causeway
  shore end), `Hamlet`/`StoneTown` (outside the wall), `Kitchen` (home pot,
  the only one), `Pyramid`, `Mine`, `Portal`, `Bridge`, `Road(Straight|Bend|
  Junction)`, `Shore`, `River`, `Tundra`, `CampSite`, `Merchant`,
  `Farm(Gate|Hut|Store|Field(stage), when)`: `when` = `Acts(acts, h0, h1)`
  (first day, up to 42, a farmer does it in those hours; stand beside
  him), `Rain`, `Stocked` (15+ deposited). The farm clock goes forward to
  that minute, so such setups carry no `Hour`/`Days`.
- `Enter`, `Use(Furn)` (walk to it indoors and use it), `Hour(h)`,
  `Weather(w)` (`weather::pin`), `Days(n)`, `Money`, `Wood`, `Item`,
  `Ingot`, `Fish`, `Bait`, `Kit(tiers)`, `Unkit`, `Camp(tiers)`,
  `Cook(recipe)` (crops go to the `crop:` bait stack), `Ingredients`,
  `Open(Camp|Pds|Debug|Store)`, `NormalSpeed`, `Members(n)` (n others,
  paid), `JoinHere`, `Unjoin`, `Overdue(weeks)` (the found farm's).
- Finders: `find(&World, from, Thing, tick)`, pure, capped ring search.
  No animal finder: herds use `Tundra`, rabbits and skeins `CampSite`.
- Caveats: a weather pin bakes into cached farm day plans; stock ignores takes.

## Adding a setup for a new checklist entry
1. An arm in `table`: `"id" => j!(&[s("rail label", &[Go(..), ..]), ..]),`
   or `Some(Jump::Nothing("why"))`. Unknown ids fall back by section.
2. `cargo test testjump`: `every_checklist_entry_has_a_jump` lists gaps.
3. A new place: a `Thing` variant, its `find` arm, a `THINGS` row for
   `tp`, a row in the finder tests.

## Hooks (marked `test-jump hook`)
app.rs: `mod testjump`, `App::jump`, `jump_key`, `tick_jump`, unlock in
the secret branch, the command block, `speed`, `noclip`. camp.rs:
`camp_halt`, `camp_site_ok`, `camp_cookbook_at`. weather.rs: `pin`/
`pinned`/`by_name`. world.rs: `is_mine_entrance_anchor` pub(crate).
