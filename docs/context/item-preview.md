# Item preview cards in menus

## What
- Shop and storage menus show a card beside the list: a 3D model of the selected item turning on a lit stage, plus stats compared against what is equipped.
- Menus with it: rod shop, bait shop (village and travelling merchant), tackle shop, fishmonger (every step), crop store (item rows), pack inventory page.

## Pieces
- `src/iso/preview.rs`: `Item` (rod by tier, bait, tackle by slot and tier, fish, ingot, ore, crop, dish, crate) and `render_item(item, w, h, angle)` to RGB. Built with the world's `limb`, `facet`, `sheet`, `blob` and `Cam`, rotated about y in model space before projection, drawn into a `Target` at 2x and box-filtered. Own `shade` (key, fill, rim, spec) so the turn reads; lights stay fixed, the model turns.
- `src/app/preview.rs`: `split(inner)` gives list and card columns (no card under 64 inner columns or 8 rows); `card(frame, rect, name, item, lines)` draws the framed card, blanks the image cells and records the request; `stat`, `versus` (delta vs equipped, coloured by better/worse), `blurb`; name to model mappers (`bait`, `crop`, `metal`, `for_stack`...).
- `src/kitty.rs` `paint_preview`: image id 7797, `f=24` via a tmpfs file, `z=-1` over the popup's blank cells and under text; `a=T` with the same id replaces in place, so no flicker. `clear` drops it too.

## Frame flow
- `App::render` calls `preview::reset()`; a menu's `card` sets the request.
- main.rs calls `preview::present()` after every composed frame: renders only if rect, item or the 90 ms turn step changed; with no request it deletes the image once. After `kitty::clear()` (world hidden) `preview::forget()` makes it repaint.

## Cost
- Image capped at 240 px on the long side (kitty scales to the cell box), 4 samples a pixel, a few hundred triangles; rendered on the main thread at most ~11 times a second while a card is up.

## Adding a menu
- `let (list, card) = preview::split(inner);` draw the list into `list`, then `if let Some(c) = card { preview::card(frame, c, name, Some(item), lines) }`.
- New item shape: add a variant to `Item`, a builder in `iso/preview.rs`, and it to the test list there (non-empty, under 4000 tris, draws inside the stage).
