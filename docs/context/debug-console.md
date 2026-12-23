# Debug console and demo build

## Console rows (opened by the secret `:` command)
Code: `debug_entries`/`debug_adjust`/`debug_action` in `src/app.rs`.
Top rows, session-only state in `testjump::State`, never saved:
- Build camp here: h/l kit tier; drops any camp and plays the real tap
  build (`camp_debug_build` in `app/camp.rs`).
- Cook at camp: h/l recipe; runs the `cook` command (grants ingredients,
  goes to a camp site, opens the cookbook).
- Free cooking: `free_cook` skips ingredients and the kitchen tier.
- Materials bundle (wood, ingots, bait, fish), hour (clock only runs
  forward, so h wraps through a day), weather pin cycle, noclip.

## Demo build
`cargo build --release --features demo`: no checklist rail, F9/F11 inert.
The `testlist` key tests assume the rail, so run tests without `demo`.
