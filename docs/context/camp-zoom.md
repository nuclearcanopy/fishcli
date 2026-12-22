# Camp zoom (the lens)

At 1x a camp piece is about 40x25 px and unreadable, so the camera eases in
while the player works at camp. Interiors (`interiors.md`) zoom the same way.

## Behaviour (`app/camp.rs`, `ease_lens`)
- Build or pack job: 2.5x (`BUILD_ZOOM`), eye halfway from the player to the
  piece being worked. Cooking run: 3.0x (`COOK_ZOOM`), eye 0.7 of the way to
  the kitchen, the surroundings dimmed and blurred out of focus.
- 0.45 s smoothstep in; the same back out when the job ends, is paused (Esc,
  click, walking off) or the run plates. Packing the camp away mid-zoom still
  eases out (a bare `Show` with only the lens).

## Plumbing
- `camp::Show { zoom, focus, blur }` on `World::camp`; zoom 0/1 means none.
- `iso::camp::lens(world)` reads it (Surface only). `View::zoomed` multiplies
  it into the zoom and offsets the camera origin by `focus` (tiles), so the
  frame, `iso::pick` and `iso::screen_at` (the stir pivot) share one camera.
  `View` carries the zoom actually used; the render's tile size and tile window
  radius read it (radius padded by the focus offset).
- Defocus: `iso::camp::defocus_box` (camp footprint box), fed to
  `inside::defocus` at 0.6 strength when no interior defocus is active.
- `main.rs`: the scene key includes `world.camp.zoom` so easing redraws even
  when nothing else moves. `Shown.zoom` stays the interior zoom only.
- All hooks are marked `camp zoom hook`.

## Checks
- `iso::camp::tests::screen_at_inverts_pick_under_the_camp_lens`: pick of
  screen_at is the tile at 1.6x/2.5x/3x with focus and slides, tile span
  scales by the zoom, no lens off the surface.
- `app::camp::tests::the_lens_eases_in_on_a_build_and_out_when_it_stops`.
- Stills: `tools/camp-view.sh spec name hour wet phase "zoom,fx,fy,blur"`.

## Caveat
- Mouse picking uses the live world while the frame drawn is a snapshot; the
  lens can differ by one frame's easing (sub-pixel to a few px mid-ease).
