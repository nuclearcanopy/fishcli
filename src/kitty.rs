//! Kitty graphics protocol surface for the overworld viewport.
//!
//! Every menu, panel, chip and the fishing minigame are ratatui text; the
//! rectangle `WorldSurface` reserves is a bitmap transmitted to the
//! terminal.
//!
//! How the two layers are kept apart without duplicating any layout code:
//!
//! 1. `WorldSurface` fills its area with blanks carrying a sentinel
//!    background colour.
//! 2. Everything else renders normally *on top* of those cells - the
//!    almanac chip, the streak chip, the log, the purse, banners, popups.
//!    Whatever they cover stops being sentinel.
//! 3. After the frame is composed, the finished buffer is scanned for
//!    cells that still carry the sentinel. Those - and only those - are
//!    the game surface. They get covered with image placements.
//!
//! So the concave shape of the surface falls out of the existing render
//! code for free. Add a panel tomorrow and the bitmap gets out of its way
//! with no changes here.
//!
//! Images are placed at `z=-1`, which puts them under the terminal's text
//! layer but over cell backgrounds. That is why the surface has to be
//! carved around the panels rather than drawn as one rectangle behind
//! everything: at `z=-1` a panel's opaque background would be hidden, and
//! the depth that *is* under cell backgrounds (`z < -1073741824`) only
//! shows through when the terminal background is transparent, which we
//! cannot assume.

use ratatui::buffer::Buffer;
use ratatui::style::Color;
use std::io::Write;
use std::sync::OnceLock;

/// Background colour marking "this cell is game surface". Picked to be a
/// value no part of the real palette uses.
pub const SENTINEL: Color = Color::Rgb(1, 2, 3);

/// Image id we own. Arbitrary, just has to not collide with anything else
/// the terminal is showing.
const IMAGE_ID: u32 = 7731;
/// The hover cursor's own image, over the world one.
const CURSOR_ID: u32 = 7799;
/// The indoor focus outline's, over the world too.
const FOCUS_ID: u32 = 7798;
/// A menu's own picture (the skill tree), over its popup.
const PANEL_ID: u32 = 7797;
/// A menu's item preview, over its popup's blank cells.
const PREVIEW_ID: u32 = 7798;

/// Whether the terminal can show the world. Checked once at startup: the
/// overworld exists only as a bitmap, so without the protocol there is no
/// game to show. `FISHCLI_KITTY=1` vouches for a terminal the sniff misses.
pub fn supported() -> bool {
    let forced = std::env::var("FISHCLI_KITTY")
        .map(|v| v != "0" && !v.is_empty())
        .unwrap_or(false);
    forced
        || std::env::var_os("KITTY_WINDOW_ID").is_some()
        || std::env::var("TERM").map(|t| t.contains("kitty")).unwrap_or(false)
}

/// `,N=1` for a terminal that knows the transient usage hint, else
/// nothing.
///
/// Every world frame is a new image that is on screen for a few
/// milliseconds. Without the hint kitty files each one in its disk cache
/// all the same, which is megabytes copied, obfuscated and written per
/// frame for data nobody will read back. The hint came in with kitty
/// 0.48, and an older kitty throws out the whole command over a key it
/// does not know, so it is only sent to a kitty that says it is new
/// enough. `FISHCLI_KITTY_TRANSIENT=1` or `=0` overrides the guess.
fn transient() -> &'static str {
    static T: OnceLock<bool> = OnceLock::new();
    let on = *T.get_or_init(|| {
        if let Ok(v) = std::env::var("FISHCLI_KITTY_TRANSIENT") {
            return v != "0" && !v.is_empty();
        }
        // Only a kitty on this machine can be asked; over ssh the
        // binary on PATH, if any, is not the one drawing.
        if std::env::var_os("KITTY_PID").is_none() {
            return false;
        }
        let Ok(out) = std::process::Command::new("kitty").arg("--version").output() else {
            return false;
        };
        // "kitty 0.51.1 created by Kovid Goyal"
        let text = String::from_utf8_lossy(&out.stdout);
        let mut nums = text
            .split_whitespace()
            .nth(1)
            .unwrap_or("")
            .split('.')
            .map(|n| n.parse::<u32>().unwrap_or(0));
        let (major, minor) = (nums.next().unwrap_or(0), nums.next().unwrap_or(0));
        (major, minor) >= (0, 48)
    });
    if on { ",N=1" } else { "" }
}

fn b64(src: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(src.len().div_ceil(3) * 4);
    for c in src.chunks(3) {
        let b = [c[0], *c.get(1).unwrap_or(&0), *c.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

/// A maximal run of surface cells: cell coordinates, width and height.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Span {
    pub x: u16,
    pub y: u16,
    pub w: u16,
    pub h: u16,
}

/// Find the game surface in a composed frame.
///
/// Walks each row for horizontal runs of sentinel cells, then merges a run
/// into the one directly above it when they share a left edge and width.
/// For a viewport with panels bitten out of the corners that collapses to
/// a handful of rectangles, and the cost of placing them is flat anyway.
pub fn scan_surface(buf: &Buffer) -> Vec<Span> {
    let area = buf.area;
    let mut open: Vec<Span> = Vec::new();
    let mut done: Vec<Span> = Vec::new();

    for y in area.top()..area.bottom() {
        let mut row: Vec<Span> = Vec::new();
        let mut run_start: Option<u16> = None;
        for x in area.left()..area.right() {
            let is_surface = buf[(x, y)].style().bg == Some(SENTINEL);
            match (is_surface, run_start) {
                (true, None) => run_start = Some(x),
                (false, Some(s)) => {
                    row.push(Span { x: s, y, w: x - s, h: 1 });
                    run_start = None;
                }
                _ => {}
            }
        }
        if let Some(s) = run_start {
            row.push(Span { x: s, y, w: area.right() - s, h: 1 });
        }

        // Extend rectangles from the previous row where the run lines up.
        let mut next_open: Vec<Span> = Vec::with_capacity(row.len());
        for r in row {
            match open.iter().position(|o| o.x == r.x && o.w == r.w) {
                Some(i) => {
                    let mut o = open.swap_remove(i);
                    o.h += 1;
                    next_open.push(o);
                }
                None => next_open.push(r),
            }
        }
        // Anything not continued ends here.
        done.append(&mut open);
        open = next_open;
    }
    done.append(&mut open);
    done
}

/// Paint one image per span.
///
/// Each span is sent as a self-contained `a=T` (transmit *and* display in
/// a single escape) carrying its own tiny solid-colour bitmap, under its
/// own image id.
///
/// The tidier-looking design - upload once with `a=t`, then issue cheap
/// `a=p` placements - does not survive contact with kitty here: the
/// deferred upload is gone by the time the placements reference it, and
/// because errors have to be suppressed (`q=2`, or replies land in the
/// game's stdin as keystrokes) the failure is silent. `a=T` has no such
/// dependency, and the payload is negligible: the source bitmap is 8x8,
/// scaled up by the `c`/`r` cell box, so a span costs a few hundred bytes
/// regardless of how much screen it covers.
pub fn paint(spans: &[Span]) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static LAST: AtomicUsize = AtomicUsize::new(0);

    // Source size matters: kitty filters on upscale, and the outermost
    // half-texel samples past the image edge, so a small source blown up
    // to a few hundred pixels fades out around its border. The soft edge
    // is half a scaled texel wide, so a 64x64 source keeps it under a
    // pixel or two at any realistic span size.
    const SRC: usize = 64;
    let px: Vec<u8> = std::iter::repeat([0xFFu8, 0x00, 0x00, 0xFF])
        .take(SRC * SRC)
        .flatten()
        .collect();
    let payload = b64(&px);

    let mut out = String::with_capacity(spans.len() * (payload.len() + 80));
    out.push_str("\x1b7");
    let mut n = 0usize;
    for s in spans.iter() {
        if s.w == 0 || s.h == 0 {
            continue;
        }
        let id = IMAGE_ID + n as u32;
        n += 1;
        // Terminal coordinates are 1-based.
        out.push_str(&format!("\x1b[{};{}H", s.y + 1, s.x + 1));
        out.push_str(&format!(
            "\x1b_Ga=T,f=32,s={SRC},v={SRC},i={id},t=d,c={},r={},z=-1,C=1,q=2,m=0;{payload}\x1b\\",
            s.w, s.h
        ));
    }
    // Retire ids this frame no longer uses, freeing their data too.
    let last = LAST.swap(n, Ordering::Relaxed);
    for k in n..last {
        out.push_str(&format!(
            "\x1b_Ga=d,d=I,i={},q=2\x1b\\",
            IMAGE_ID + k as u32
        ));
    }
    out.push_str("\x1b8");

    let mut stdout = std::io::stdout();
    let _ = stdout.write_all(out.as_bytes());
    let _ = stdout.flush();
}

/// The cell rect `WorldSurface` last drew into. Recorded by the renderer so
/// the bitmap can be positioned without duplicating the layout maths.
static WORLD_RECT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn set_world_rect(x: u16, y: u16, w: u16, h: u16) {
    let v = ((x as u64) << 48) | ((y as u64) << 32) | ((w as u64) << 16) | h as u64;
    WORLD_RECT.store(v, std::sync::atomic::Ordering::Relaxed);
}

pub fn world_rect() -> (u16, u16, u16, u16) {
    let v = WORLD_RECT.load(std::sync::atomic::Ordering::Relaxed);
    (
        (v >> 48) as u16,
        (v >> 32) as u16,
        (v >> 16) as u16,
        v as u16,
    )
}

/// Whether mouse reports come in pixels (SGR 1016). Kitty itself only:
/// another terminal let in by `FISHCLI_KITTY` may not know the mode and
/// would go on reporting cells, which would then be read as pixels.
pub fn pixel_mouse() -> bool {
    static P: OnceLock<bool> = OnceLock::new();
    *P.get_or_init(|| {
        std::env::var_os("KITTY_WINDOW_ID").is_some()
            || std::env::var("TERM").is_ok_and(|t| t.contains("kitty"))
    })
}

/// Pixel size of one terminal cell, queried once from the tty.
pub fn cell_px() -> (i32, i32) {
    static C: OnceLock<(i32, i32)> = OnceLock::new();
    *C.get_or_init(|| match crossterm::terminal::window_size() {
        Ok(ws) if ws.width > 0 && ws.height > 0 && ws.columns > 0 && ws.rows > 0 => (
            (ws.width / ws.columns) as i32,
            (ws.height / ws.rows) as i32,
        ),
        // A terminal that will not answer still has to get something
        // sane; 8x16 is the usual shape and only costs a little scaling.
        _ => (8, 16),
    })
}

/// Shared-memory frames the terminal reads the world bitmap from.
///
/// Inlining the pixels (t=d) means base64ing the whole framebuffer down
/// the pty every frame, which is far too slow and past the length kitty
/// will accept in one escape. `t=f` hands over a *path* instead and the
/// terminal reads the pixels out of RAM; /dev/shm is tmpfs, so this
/// never touches a disk.
///
/// Each frame stays mapped and the renderer draws straight into it, so a
/// finished picture is written exactly once and never copied. Three of
/// them, because kitty reads the file asynchronously and the renderer
/// runs a frame ahead of the one on screen: overwriting one the terminal
/// is still reading tears.
const SLOTS: usize = 3;

type Mapped = (String, std::fs::File, memmap2::MmapMut);

fn slots() -> &'static [std::sync::Mutex<Option<Mapped>>] {
    static S: OnceLock<Vec<std::sync::Mutex<Option<Mapped>>>> = OnceLock::new();
    S.get_or_init(|| (0..SLOTS).map(|_| std::sync::Mutex::new(None)).collect())
}

/// Draw a frame of `len` bytes into the next free slot with `draw`, and
/// return the slot for `show_frame`. `None` if shared memory is
/// unavailable.
pub fn draw_frame(len: usize, draw: impl FnOnce(&mut [u8])) -> Option<usize> {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let i = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % SLOTS;
    let mut slot = slots()[i].lock().ok()?;
    // A resize changes the frame size, so the file has to follow it or
    // kitty reads the tail of the previous, larger frame. Remapping is
    // the cost of a resize, not of a frame.
    if slot.as_ref().map(|s| s.2.len()) != Some(len) {
        let path = format!("/dev/shm/fishcli-frame-{i}.rgba");
        let f = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .ok()?;
        f.set_len(len as u64).ok()?;
        // SAFETY: the only other reader is the terminal, and the slots
        // rotate so it is never reading the one being written.
        let m = unsafe { memmap2::MmapMut::map_mut(&f) }.ok()?;
        *slot = Some((path, f, m));
    }
    let (_, _, map) = slot.as_mut()?;
    draw(&mut map[..]);
    Some(i)
}

/// Put the frame in slot `i` up over the cell rect starting at
/// `(ox, oy)`, with every pixel outside `spans` punched transparent.
///
/// Transparency is what lets a single image coexist with the panels: at
/// `z=-2` the bitmap sits above the cell background but below text, so a
/// hole over the log panel lets that panel's own background through while
/// the surrounding surface still covers the terrain cells.
pub fn show_frame(i: usize, w: i32, h: i32, ox: u16, oy: u16, spans: &[Span]) {
    let (cw, ch) = cell_px();
    if cw <= 0 || ch <= 0 {
        return;
    }
    let cols = (w + cw - 1) / cw;
    let rows = (h + ch - 1) / ch;
    let Some(Ok(mut slot)) = slots().get(i).map(|s| s.lock()) else {
        return;
    };
    let Some((path, _, px)) = slot.as_mut() else {
        return;
    };
    if px.len() != (w * h * 4) as usize {
        return;
    }
    // Punch holes: a pixel survives only if its cell is part of the
    // scanned surface. Resolved once per cell, then only the cells that
    // are *not* covered are touched: the surface is nearly all surface.
    let mut mask = vec![false; (cols * rows) as usize];
    for s in spans {
        for cy in s.y..s.y.saturating_add(s.h) {
            let my = cy as i32 - oy as i32;
            if my < 0 || my >= rows {
                continue;
            }
            for cx in s.x..s.x.saturating_add(s.w) {
                let mx = cx as i32 - ox as i32;
                if mx < 0 || mx >= cols {
                    continue;
                }
                mask[(my * cols + mx) as usize] = true;
            }
        }
    }
    for cy in 0..rows {
        for cx in 0..cols {
            if mask[(cy * cols + cx) as usize] {
                continue;
            }
            for y in cy * ch..((cy + 1) * ch).min(h) {
                let row = y * w;
                for x in cx * cw..((cx + 1) * cw).min(w) {
                    px[((row + x) * 4 + 3) as usize] = 0;
                }
            }
        }
    }
    let mut out = String::with_capacity(256);
    out.push_str("\x1b7");
    out.push_str(&format!("\x1b[{};{}H", oy + 1, ox + 1));
    out.push_str(&format!(
        "\x1b_Ga=T,f=32,s={w},v={h},i={IMAGE_ID},t=f,c={cols},r={rows},z=-2,C=1,q=2{};{}\x1b\\",
        transient(),
        b64(path.as_bytes())
    ));
    out.push_str("\x1b8");
    drop(slot);
    let mut stdout = std::io::stdout();
    let _ = stdout.write_all(out.as_bytes());
    let _ = stdout.flush();
}

/// Drop every placement we own. Called on exit so the image does not
/// outlive the game on the user's scrollback.
/// Show the hover sprite over the world at `(x, y)` output pixels into
/// the world rect, or take it down with `None`. One small image at
/// `z=-1` over the world's `z=-2`, so moving it costs a few kilobytes
/// and no world render. Clipped to the surface cells, or it would sit
/// over a panel's background.
pub fn paint_cursor(sprite: Option<&crate::iso::Sprite>, ox: u16, oy: u16, spans: &[Span]) {
    paint_sprite(CURSOR_ID, sprite, ox, oy, spans);
}

/// The indoor focus outline (what `x` and `f` act on): a sprite of its
/// own, so the one that follows the mouse stays small.
pub fn paint_focus(sprite: Option<&crate::iso::Sprite>, ox: u16, oy: u16, spans: &[Span]) {
    paint_sprite(FOCUS_ID, sprite, ox, oy, spans);
}

/// Raw sprites over this many bytes go through a tmpfs file rather than
/// base64 down the pty: an outline round a bed at the indoor zoom is a
/// few hundred kilobytes, nearly all of it transparent.
const SPRITE_INLINE_MAX: usize = 48 * 1024;

fn paint_sprite(id: u32, sprite: Option<&crate::iso::Sprite>, ox: u16, oy: u16, spans: &[Span]) {
    let mut out = String::new();
    out.push_str(&format!("\x1b_Ga=d,d=I,i={id},q=2\x1b\\"));
    if let Some(s) = sprite {
        let (cw, ch) = cell_px();
        if cw > 0 && ch > 0 && s.w > 0 && s.h > 0 {
            let mut px = s.px.clone();
            // Clipped to the surface a cell at a time.
            let (c0, r0) = (s.x.div_euclid(cw), s.y.div_euclid(ch));
            let (c1, r1) = ((s.x + s.w - 1).div_euclid(cw), (s.y + s.h - 1).div_euclid(ch));
            for r in r0..=r1 {
                for c in c0..=c1 {
                    let (cx, cy) = (c + ox as i32, r + oy as i32);
                    let on = spans.iter().any(|p| {
                        cx >= p.x as i32 && cx < (p.x + p.w) as i32 && cy >= p.y as i32 && cy < (p.y + p.h) as i32
                    });
                    if on {
                        continue;
                    }
                    for y in (r * ch - s.y).max(0)..((r + 1) * ch - s.y).min(s.h) {
                        for x in (c * cw - s.x).max(0)..((c + 1) * cw - s.x).min(s.w) {
                            px[((y * s.w + x) * 4 + 3) as usize] = 0;
                        }
                    }
                }
            }
            let (col, row) = (ox as i32 + s.x.div_euclid(cw), oy as i32 + s.y.div_euclid(ch));
            let (xo, yo) = (s.x.rem_euclid(cw), s.y.rem_euclid(ch));
            out.push_str("\x1b7");
            out.push_str(&format!("\x1b[{};{}H", row + 1, col + 1));
            let file = if px.len() > SPRITE_INLINE_MAX { sprite_file(id, &px) } else { None };
            if let Some(path) = file {
                out.push_str(&format!(
                    "\x1b_Ga=T,f=32,s={},v={},i={id},t=f,X={xo},Y={yo},z=-1,C=1,q=2{};{}\x1b\\",
                    s.w,
                    s.h,
                    transient(),
                    b64(path.as_bytes())
                ));
            } else {
                let data = b64(&px);
                // Direct data has to come in chunks of at most 4096 bytes.
                let chunks: Vec<&str> = data
                    .as_bytes()
                    .chunks(4096)
                    .map(|c| std::str::from_utf8(c).unwrap_or(""))
                    .collect();
                for (k, c) in chunks.iter().enumerate() {
                    let more = (k + 1 < chunks.len()) as u8;
                    if k == 0 {
                        out.push_str(&format!(
                            "\x1b_Ga=T,f=32,s={},v={},i={id},t=d,X={xo},Y={yo},z=-1,C=1,q=2,m={more};{c}\x1b\\",
                            s.w, s.h
                        ));
                    } else {
                        out.push_str(&format!("\x1b_Gm={more};{c}\x1b\\"));
                    }
                }
            }
            out.push_str("\x1b8");
        }
    }
    let mut stdout = std::io::stdout();
    let _ = stdout.write_all(out.as_bytes());
    let _ = stdout.flush();
}

/// Write a sprite's pixels to the next of three tmpfs files for `id`
/// (kitty reads them asynchronously, so one is never overwritten while
/// it may still be read) and return its path.
fn sprite_file(id: u32, px: &[u8]) -> Option<String> {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 3;
    let path = format!("/dev/shm/fishcli-sprite-{id}-{n}.rgba");
    std::fs::write(&path, px).ok()?;
    Some(path)
}

/// A picture a menu wants under its text: cell rect, a key that changes
/// whenever the picture would, and the painter (RGBA, pixel w, pixel h).
pub struct Panel {
    pub x: u16,
    pub y: u16,
    pub cols: u16,
    pub rows: u16,
    pub key: u64,
    pub draw: Box<dyn FnOnce(&mut [u8], i32, i32) + Send>,
}

static PANEL: std::sync::Mutex<Option<Panel>> = std::sync::Mutex::new(None);
/// Key of the panel on screen, 0 for none.
static PANEL_SHOWN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Ask for `p` to be shown after this frame's text; a frame that asks
/// for nothing takes the last one down.
pub fn request_panel(p: Panel) {
    if let Ok(mut g) = PANEL.lock() {
        *g = Some(p);
    }
}

/// The terminal dropped its images (resize clears the screen): show the
/// next panel again even if its key is unchanged.
pub fn forget_panel() {
    PANEL_SHOWN.store(0, std::sync::atomic::Ordering::Relaxed);
}

/// Put up (or take down) the panel the last composed frame asked for.
/// Redraws only when its key changed. Called after `terminal.draw`.
pub fn flush_panel() {
    use std::sync::atomic::Ordering;
    let want = PANEL.lock().ok().and_then(|mut g| g.take());
    let shown = PANEL_SHOWN.load(Ordering::Relaxed);
    let Some(p) = want else {
        if shown != 0 {
            PANEL_SHOWN.store(0, Ordering::Relaxed);
            let mut stdout = std::io::stdout();
            let _ = write!(stdout, "\x1b_Ga=d,d=I,i={PANEL_ID},q=2\x1b\\");
            let _ = stdout.flush();
        }
        return;
    };
    let (cw, ch) = cell_px();
    let key = p.key ^ ((p.x as u64) << 48 | (p.y as u64) << 32 | (p.cols as u64) << 16 | p.rows as u64);
    let key = key ^ ((cw as u64) << 40) ^ ((ch as u64) << 20) | 1;
    if key == shown || cw <= 0 || ch <= 0 || p.cols == 0 || p.rows == 0 {
        return;
    }
    let (w, h) = (p.cols as i32 * cw, p.rows as i32 * ch);
    let mut px = vec![0u8; (w * h * 4) as usize];
    (p.draw)(&mut px, w, h);
    let Some(path) = sprite_file(PANEL_ID, &px) else {
        return;
    };
    PANEL_SHOWN.store(key, Ordering::Relaxed);
    let mut out = String::with_capacity(256);
    out.push_str("\x1b7");
    out.push_str(&format!("\x1b[{};{}H", p.y + 1, p.x + 1));
    out.push_str(&format!(
        "\x1b_Ga=T,f=32,s={w},v={h},i={PANEL_ID},t=f,c={},r={},z=-1,C=1,q=2{};{}\x1b\\",
        p.cols,
        p.rows,
        transient(),
        b64(path.as_bytes())
    ));
    out.push_str("\x1b8");
    let mut stdout = std::io::stdout();
    let _ = stdout.write_all(out.as_bytes());
    let _ = stdout.flush();
}

/// Show an RGB item preview of `w` x `h` pixels scaled into the cell box
/// at `(col, row)`, or take it down with `None`. Same id every time, so a
/// new turn replaces the last in one escape and never flickers. At
/// `z=-1` it sits over the popup's cell background and under its text.
pub fn paint_preview(img: Option<(&[u8], i32, i32, u16, u16, u16, u16)>) {
    let mut out = String::new();
    match img {
        None => out.push_str(&format!("\x1b_Ga=d,d=I,i={PREVIEW_ID},q=2\x1b\\")),
        Some((px, w, h, col, row, cols, rows)) => {
            let Some(path) = sprite_file(PREVIEW_ID, px) else {
                return;
            };
            out.push_str("\x1b7");
            out.push_str(&format!("\x1b[{};{}H", row + 1, col + 1));
            out.push_str(&format!(
                "\x1b_Ga=T,f=24,s={w},v={h},i={PREVIEW_ID},t=f,c={cols},r={rows},z=-1,C=1,q=2{};{}\x1b\\",
                transient(),
                b64(path.as_bytes())
            ));
            out.push_str("\x1b8");
        }
    }
    let mut stdout = std::io::stdout();
    let _ = stdout.write_all(out.as_bytes());
    let _ = stdout.flush();
}

pub fn clear() {
    let mut out = String::new();
    out.push_str(&format!("\x1b_Ga=d,d=I,i={PANEL_ID},q=2\x1b\\"));
    PANEL_SHOWN.store(0, std::sync::atomic::Ordering::Relaxed);
    for k in 0..64u32 {
        out.push_str(&format!("\x1b_Ga=d,d=I,i={},q=2\x1b\\", IMAGE_ID + k));
    }
    out.push_str(&format!("\x1b_Ga=d,d=I,i={CURSOR_ID},q=2\x1b\\"));
    out.push_str(&format!("\x1b_Ga=d,d=I,i={FOCUS_ID},q=2\x1b\\"));
    out.push_str(&format!("\x1b_Ga=d,d=I,i={PREVIEW_ID},q=2\x1b\\"));
    let mut stdout = std::io::stdout();
    let _ = stdout.write_all(out.as_bytes());
    let _ = stdout.flush();
}

/// The panel the last render asked for, taken (tests and stills).
#[cfg(test)]
pub fn take_panel() -> Option<Panel> {
    PANEL.lock().ok().and_then(|mut g| g.take())
}
