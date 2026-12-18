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

/// Send one RGBA canvas covering the cell rect starting at
/// `(ox, oy)`, with every pixel outside `spans` punched transparent.
///
/// Transparency is what lets a single image coexist with the panels: at
/// `z=-1` the bitmap sits above the cell background but below text, so a
/// hole over the log panel lets that panel's own background through while
/// the surrounding surface still covers the terrain cells.
pub fn paint_canvas(px: &mut [u8], w: i32, h: i32, ox: u16, oy: u16, spans: &[Span]) {
    let (cw, ch) = cell_px();
    if cw <= 0 || ch <= 0 {
        return;
    }
    let cols = (w + cw - 1) / cw;
    let rows = (h + ch - 1) / ch;

    // Punch holes: a pixel survives only if its cell is part of the
    // scanned surface.
    //
    // Resolved once per *cell*, then indexed per pixel. The obvious
    // version tested `spans.iter().any()` inside the pixel loop, which
    // on a full-screen canvas is a few million pixels times a span list
    // - tens of millions of comparisons every frame, spent re-deciding
    // something that can only change at cell granularity. It never
    // looked like a slow renderer because it is not in the renderer; it
    // surfaced as input lag.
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
    // Only the holes are touched, not every pixel.
    //
    // The surface is nearly all surface: the holes are the few panels
    // sitting over it. Sweeping the whole canvas to ask "is this pixel
    // still covered" is work proportional to the window, repeated at the
    // refresh rate, to clear a few thousand pixels. Walking the cells
    // that are *not* covered and clearing those blocks instead is work
    // proportional to the panels.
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

    // Transmission medium. Inlining the pixels (t=d) means base64ing the
    // whole framebuffer down the pty every frame - about 6.7 MB here,
    // which is both far too slow and past the length kitty will accept in
    // one escape. `t=f` instead hands over a *path*: the escape carries a
    // few dozen bytes and the terminal reads the pixels out of RAM.
    // /dev/shm is tmpfs, so this never touches a disk.
    //
    // The buffers alternate because kitty reads the file asynchronously -
    // overwriting the one it is still reading produces tearing.
    //
    // The two files are opened once and written in place. `fs::write`
    // truncates, which hands every page of a multi-megabyte tmpfs file
    // back to the kernel and then faults it in again on the next frame;
    // at 60fps that was a measurable part of the frame spent allocating
    // and freeing the same few megabytes.
    // Each buffer stays mapped, and a frame is a plain memcpy into it.
    //
    // `pwrite` already avoided the truncation, but it still pays a
    // syscall and a kernel-side copy per frame. Mapping the tmpfs file
    // once makes the frame a user-space copy straight into the pages
    // kitty will read. Benchmarked against a real kitty window at a
    // 9.22 MB canvas: truncating `fs::write` 4.77 ms, `pwrite` 1.59 ms,
    // mapped memcpy 0.57 ms.
    static FLIP: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    type Mapped = (String, std::fs::File, memmap2::MmapMut);
    static FILES: OnceLock<std::sync::Mutex<Vec<Mapped>>> = OnceLock::new();
    let files = FILES.get_or_init(|| {
        std::sync::Mutex::new(
            (0..2)
                .filter_map(|n| {
                    let path = format!("/dev/shm/fishcli-frame-{n}.rgba");
                    let f = std::fs::OpenOptions::new()
                        .read(true)
                        .write(true)
                        .create(true)
                        .truncate(false)
                        .open(&path)
                        .ok()?;
                    f.set_len(px.len() as u64).ok()?;
                    // SAFETY: the only other reader is the terminal, and
                    // the buffers alternate so it is never reading the
                    // one being written.
                    let m = unsafe { memmap2::MmapMut::map_mut(&f) }.ok()?;
                    Some((path, f, m))
                })
                .collect(),
        )
    });
    let mut out = String::with_capacity(256);
    if let Ok(mut files) = files.lock() {
        if !files.is_empty() {
            let i = FLIP.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % files.len();
            let (path, file, map) = &mut files[i];
            // A resize changes the frame size, so the file has to follow
            // it or kitty reads the tail of the previous, larger frame.
            // Remapping is the cost of a resize, not of a frame.
            if map.len() != px.len() {
                if file.set_len(px.len() as u64).is_ok() {
                    match unsafe { memmap2::MmapMut::map_mut(&*file) } {
                        Ok(m) => *map = m,
                        Err(_) => return,
                    }
                } else {
                    return;
                }
            }
            if map.len() == px.len() {
                map.copy_from_slice(px);
                out.push_str("\x1b7");
                out.push_str(&format!("\x1b[{};{}H", oy + 1, ox + 1));
                out.push_str(&format!(
                    "\x1b_Ga=T,f=32,s={w},v={h},i={IMAGE_ID},t=f,c={cols},r={rows},z=-2,C=1,q=2;{}\x1b\\",
                    b64(path.as_bytes())
                ));
                out.push_str("\x1b8");
            }
        }
    }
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
    let mut out = String::new();
    out.push_str(&format!("\x1b_Ga=d,d=I,i={CURSOR_ID},q=2\x1b\\"));
    if let Some(s) = sprite {
        let (cw, ch) = cell_px();
        if cw > 0 && ch > 0 && s.w > 0 && s.h > 0 {
            let mut px = s.px.clone();
            for y in 0..s.h {
                for x in 0..s.w {
                    let (cx, cy) = ((s.x + x) / cw + ox as i32, (s.y + y) / ch + oy as i32);
                    let on = spans.iter().any(|p| {
                        cx >= p.x as i32 && cx < (p.x + p.w) as i32 && cy >= p.y as i32 && cy < (p.y + p.h) as i32
                    });
                    if !on {
                        px[((y * s.w + x) * 4 + 3) as usize] = 0;
                    }
                }
            }
            let data = b64(&px);
            let (col, row) = (ox as i32 + s.x / cw, oy as i32 + s.y / ch);
            out.push_str("\x1b7");
            out.push_str(&format!("\x1b[{};{}H", row + 1, col + 1));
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
                        "\x1b_Ga=T,f=32,s={},v={},i={CURSOR_ID},t=d,X={},Y={},z=-1,C=1,q=2,m={more};{c}\x1b\\",
                        s.w,
                        s.h,
                        s.x % cw,
                        s.y % ch
                    ));
                } else {
                    out.push_str(&format!("\x1b_Gm={more};{c}\x1b\\"));
                }
            }
            out.push_str("\x1b8");
        }
    }
    let mut stdout = std::io::stdout();
    let _ = stdout.write_all(out.as_bytes());
    let _ = stdout.flush();
}

pub fn clear() {
    let mut out = String::new();
    for k in 0..64u32 {
        out.push_str(&format!("\x1b_Ga=d,d=I,i={},q=2\x1b\\", IMAGE_ID + k));
    }
    out.push_str(&format!("\x1b_Ga=d,d=I,i={CURSOR_ID},q=2\x1b\\"));
    let mut stdout = std::io::stdout();
    let _ = stdout.write_all(out.as_bytes());
    let _ = stdout.flush();
}
