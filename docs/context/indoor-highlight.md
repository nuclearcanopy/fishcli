# Indoor highlight

Indoors the pointer and the keys show what they would act on. Nothing of
it is in the world frame: it is two kitty sprites over it, so it follows
the mouse without the house being rendered again.

## Pieces

- `App::indoor_lit` (`src/app/indoors.rs`): `hover` (the piece, person or
  floor cell under the pointer, from `indoor_hover`, which `indoor_mouse`
  sets on every motion), `walk` (the cell a click there would walk to,
  from the same `click_goals` the click uses), `focus` (the piece or
  person being walked to, a clicked floor cell's `goal`, or else what is
  faced, which `x` and `f` act on). Hover is dropped when it equals focus.
- `iso::lit_sprite` (`src/iso/inside.rs`, block `---- indoor highlight
  ----`): rebuilds the piece's or person's mesh the way `draw` places it,
  rasterises its coverage (no depth test, so it reads through what stands
  in front) and outlines it, with a dark rim; a cell is a dark ring with a
  light one inside. Colours match the overworld: grey hover, yellow focus.
- `main.rs` `paint_hover`: cursor sprite = hover + walk ring, focus
  sprite (`kitty::paint_focus`, its own image id) = focus. Each is redrawn
  only when its content or the frame on screen changes. `rehover` re-picks
  a still pointer when a frame lands.
- `kitty::paint_sprite`: sprites over 48 KB go through a tmpfs file
  (`t=f`) instead of base64 down the pty.

## Keep in step

`lit_mesh` mirrors the item placement and folk dressing in `draw`. A
change to either there (lift, push, sit drop, sleeper) has to be made in
both, or the outline drifts off the piece.

## Cost (measured)

`app::indoors::tests::highlight_timing` (ignored; start house, 1500x1000,
600 pointer positions): pick about 1 us, `indoor_lit` under 0.04 ms,
both sprites at most 0.15 ms, largest sprite 64 KB. The warm indoor frame
from `dump_interior` is 8 to 11 ms on the same machine.

## Stills

`dump_interior` takes `FISHCLI_LIT=item:K|person:K|cell:X,Y` and
`FISHCLI_LIT_FOCUS=...` (item K is the Kth line of the printed list).
