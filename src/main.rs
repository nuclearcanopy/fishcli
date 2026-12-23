use anyhow::Result;
use crossterm::{
    event::{
        self, DisableMouseCapture, EnableMouseCapture, Event, KeyboardEnhancementFlags,
        MouseButton, MouseEvent, MouseEventKind, PopKeyboardEnhancementFlags,
        PushKeyboardEnhancementFlags,
    },
    execute,
};
use std::io::stdout;
use std::time::{Duration, Instant};

mod accessories;
mod achievements;
mod app;
mod bait;
mod boss;
mod buffs;
mod bug_catch;
mod bugs;
mod camp;
mod chop;
mod cooking;
mod crops;
mod daily;
mod discoveries;
mod effects;
mod equipment;
mod fish;
mod forage;
mod gametime;
mod gear;
mod hydro;
mod inspect_text;
mod interior;
mod inventory;
mod iso;
mod landmarks;
mod lure_recipes;
mod weather;
mod fishdex;
mod farms;
mod farmers;
mod fishing;
mod fishlist;
mod narrator;
mod pack;
mod item;
mod journal;
mod kitty;
mod mastery_challenges;
mod mine_action;
mod mine_action_art;
mod mines;
mod mining;
mod notes;
mod npc;
mod perf;
mod player;
mod procedural_quests;
mod quest;
mod roads;
mod rod;
mod save;
mod skill_art;
mod skill_tree;
mod spike;
mod stats;
mod tackle;
mod theme;
mod villagers;
mod wayfarer;
mod world;

use app::App;

/// The simulation clock. Fixed, and not negotiable: the game's rules are
/// written in ticks, so changing it changes the game.
const TICK_RATE: Duration = Duration::from_millis(50);

fn main() -> Result<()> {
    if !kitty::supported() {
        eprintln!(
            "fishcli draws its world with the kitty graphics protocol and needs kitty to run.\n\
             Set FISHCLI_KITTY=1 to start anyway in another terminal that speaks it."
        );
        std::process::exit(1);
    }
    let mut terminal = ratatui::init();
    let enhanced = execute!(
        stdout(),
        PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::REPORT_EVENT_TYPES)
    )
    .is_ok();
    let mouse = execute!(stdout(), EnableMouseCapture).is_ok();
    // Pixel mouse reports (SGR 1016) where the terminal is kitty: a cell
    // is half a tile tall, so cell reports put the cursor's tile a guess
    // away and moved the hover in jumps. Same SGR encoding, so crossterm
    // still parses it; the coordinates are just pixels.
    let pixel_mouse = mouse && kitty::pixel_mouse();
    if pixel_mouse {
        print!("\x1b[?1016h");
        let _ = std::io::Write::flush(&mut stdout());
    }
    spike::init();
    let result = run(&mut terminal);
    spike::finish();
    if pixel_mouse {
        print!("\x1b[?1016l");
    }
    if mouse {
        let _ = execute!(stdout(), DisableMouseCapture);
    }
    if enhanced {
        let _ = execute!(stdout(), PopKeyboardEnhancementFlags);
    }
    kitty::clear();
    ratatui::restore();
    result
}

/// Where the frame on screen was drawn from: the camera the player is
/// actually looking at, which lags the game by up to a frame because the
/// world renders on its own thread.
#[derive(Clone, Copy, PartialEq)]
struct Shown {
    player: (i32, i32),
    slide: (f32, f32),
    /// Indoors the camera is zoomed in on the house. The camp lens is
    /// not in here: `View` reads it off the world snapshot itself.
    zoom: f32,
    pw: i32,
    ph: i32,
    ox: u16,
    oy: u16,
}

/// The world tile under a mouse report, through the camera of the frame
/// on screen, or `None` off the world. Clicks and the hover both resolve
/// against what the player can see, not against a camera that has since
/// moved on.
fn tile_under(app: &App, shown: Option<Shown>, column: u16, row: u16) -> Option<(i32, i32)> {
    let (px, py, ww, wh) = pointer_px(column, row)?;
    let (player, slide) = match shown {
        Some(s) => (s.player, s.slide),
        None => ((app.player.x, app.player.y), app.view_slide()),
    };
    Some(app.pick(player, ww, wh, slide, px, py))
}

/// A mouse report as a pixel of the world canvas, with the canvas size,
/// or `None` off it.
fn pointer_px(column: u16, row: u16) -> Option<(f32, f32, i32, i32)> {
    let (ox, oy, cw, ch) = kitty::world_rect();
    let (cpw, cph) = kitty::cell_px();
    // Pointer position in pixels inside the world canvas.
    let (px, py) = if kitty::pixel_mouse() {
        (
            column as f32 - (ox as i32 * cpw) as f32 + 0.5,
            row as f32 - (oy as i32 * cph) as f32 + 0.5,
        )
    } else {
        // Aim at the centre of the cell: a cell is several pixels wide
        // and its top-left corner can sit in the neighbouring tile.
        (
            (column as f32 - ox as f32) * cpw as f32 + cpw as f32 * 0.5,
            (row as f32 - oy as f32) * cph as f32 + cph as f32 * 0.5,
        )
    };
    let (ww, wh) = (cw as i32 * cpw, ch as i32 * cph);
    if cw == 0 || ch == 0 || px < 0.0 || py < 0.0 || px >= ww as f32 || py >= wh as f32 {
        return None;
    }
    Some((px, py, ww, wh))
}

/// Hand a mouse report to the app. Returns whether the frame needs
/// redrawing. The world rectangle is whatever the last frame's panels
/// left over, so a cursor over the HUD falls outside it and clears the
/// hover.
fn handle_mouse(app: &mut App, shown: Option<Shown>, m: MouseEvent) -> bool {
    let (cpw, cph) = kitty::cell_px();
    // The pointer's cell, for the text layer (the object menu).
    let (ccol, crow) = if kitty::pixel_mouse() && cpw > 0 && cph > 0 {
        ((m.column as i32 / cpw) as u16, (m.row as i32 / cph) as u16)
    } else {
        (m.column, m.row)
    };
    // A popup owns the mouse: clicks outside it close it rather than
    // walking, and the wheel scrolls it (`app/popup.rs`).
    if app.popup_open() {
        use app::popup::PopMouse;
        let pm = match m.kind {
            MouseEventKind::Down(_) => Some(PopMouse::Down),
            MouseEventKind::Moved | MouseEventKind::Drag(_) => Some(PopMouse::Moved),
            MouseEventKind::ScrollUp => Some(PopMouse::ScrollUp),
            MouseEventKind::ScrollDown => Some(PopMouse::ScrollDown),
            _ => None,
        };
        // The pack takes its own clicks, drags and wheel inside itself.
        let pack_own = app.pack_open() && (app.on_popup(ccol, crow) || !matches!(pm, Some(PopMouse::Down)));
        if !pack_own {
            app.set_hover(None);
            return pm.is_some_and(|pm| app.popup_mouse(pm, ccol, crow));
        }
    }
    if !app.pack_open() && app.menu.is_none() {
        let used = match m.kind {
            MouseEventKind::Down(MouseButton::Left) => app.testlist.press(ccol, crow),
            MouseEventKind::ScrollUp => app.testlist.wheel(ccol, crow, -1),
            MouseEventKind::ScrollDown => app.testlist.wheel(ccol, crow, 1),
            _ => false,
        };
        if used {
            return true;
        }
    }
    if app.pack_open() {
        use crate::pack::Mouse;
        let kind = match m.kind {
            MouseEventKind::Down(MouseButton::Left) => Mouse::Down,
            MouseEventKind::Down(MouseButton::Right) => Mouse::Right,
            MouseEventKind::Up(MouseButton::Left) => Mouse::Up,
            MouseEventKind::Drag(MouseButton::Left) => Mouse::Drag,
            MouseEventKind::Moved => Mouse::Moved,
            MouseEventKind::ScrollUp => Mouse::ScrollUp,
            MouseEventKind::ScrollDown => Mouse::ScrollDown,
            _ => return false,
        };
        return app.pack_mouse(kind, ccol, crow);
    }
    if app.menu.is_some() {
        return match m.kind {
            MouseEventKind::Moved | MouseEventKind::Drag(_) => app.menu_hover(ccol, crow),
            MouseEventKind::Down(_) => {
                app.menu_press(ccol, crow);
                true
            }
            _ => false,
        };
    }
    // Indoors the pointer picks people and furniture on the plan.
    if app.indoor_active() {
        app.set_hover(None);
        let Some((px, py, ww, wh)) = pointer_px(m.column, m.row) else {
            return app.clear_indoor_hover();
        };
        let (player, slide, zoom) = match shown {
            Some(s) => (s.player, s.slide, s.zoom),
            None => ((app.player.x, app.player.y), app.view_slide(), app.view_zoom()),
        };
        let press = match m.kind {
            MouseEventKind::Down(MouseButton::Left) => app::IndoorPress::Left,
            MouseEventKind::Down(MouseButton::Right) => app::IndoorPress::Right,
            MouseEventKind::Moved | MouseEventKind::Drag(_) => app::IndoorPress::Move,
            _ => return false,
        };
        let fr = app::IndoorFrame { player, slide, zoom, w: ww, h: wh };
        return app.indoor_mouse(press, fr, px, py);
    }
    let Some(tile) = tile_under(app, shown, m.column, m.row) else {
        return app.set_hover(None);
    };
    match m.kind {
        MouseEventKind::Moved | MouseEventKind::Drag(_) => app.set_hover(Some(tile)),
        // Left walks there, or up to a thing and uses it; right opens
        // the thing's menu, or on bare ground stops.
        MouseEventKind::Down(MouseButton::Left) => {
            app.set_hover(Some(tile));
            app.left_click(tile);
            true
        }
        MouseEventKind::Down(MouseButton::Right) => {
            app.set_hover(Some(tile));
            app.right_click(tile, (ccol, crow));
            true
        }
        _ => false,
    }
}

/// One world frame for the render thread to draw.
struct Job {
    world: crate::world::World,
    shown: Shown,
    tint: (f32, f32, f32),
    hour: f32,
    phase: f64,
    air: iso::Air,
    marks: iso::Marks,
    /// The relief map to lay over the world, while the map is up.
    relief: Option<iso::relief::Req>,
    /// When it was asked for.
    sent: Instant,
}

/// A drawn frame: the shared-memory slot it is in, and what it was
/// drawn from.
struct Done {
    slot: Option<usize>,
    shown: Shown,
    /// Timings for the spike recorder.
    frame: spike::Frame,
    at: Instant,
}

/// What wakes the main loop: something typed or clicked, or a frame the
/// render thread has finished. One queue for both, so the loop sleeps
/// until there is something to do and is woken the instant there is.
/// Polling the terminal with a 1 ms timeout while a frame drew left each
/// finished frame waiting half a millisecond on average to go up.
enum Wake {
    Input(Event),
    Frame(Done),
    /// The terminal could not be read any more.
    Lost(std::io::Error),
}

/// Draw world frames off the input thread.
///
/// A frame costs from about 8 ms on a small window to over 20 ms full
/// screen. Drawn inline, every one of those milliseconds was time the
/// loop could not read the mouse or move the hover sprite, so the cursor
/// trailed a fast pointer by a frame or two and the whole game felt
/// slower than the monitor. Here the main thread only composes the text
/// layer, sends the finished bitmap and moves the sprite. Jobs that pile
/// up while one is drawing are dropped for the newest: a stale frame is
/// never worth drawing.
fn spawn_renderer(wake_tx: std::sync::mpsc::Sender<Wake>) -> std::sync::mpsc::Sender<Job> {
    let (job_tx, job_rx) = std::sync::mpsc::channel::<Job>();
    std::thread::Builder::new()
        .name("render".into())
        .spawn(move || {
            let mut relief = iso::relief::Cache::default();
            // The world behind the map popup, drawn once per map session
            // rather than once per pan or turn.
            let mut backdrop: Option<((i32, i32), i32, i32, crate::world::Dimension, Vec<u8>)> = None;
            while let Ok(mut job) = job_rx.recv() {
                while let Ok(newer) = job_rx.try_recv() {
                    job = newer;
                }
                let s = job.shown;
                let queued_ms = job.sent.elapsed().as_secs_f32() * 1000.0;
                let rt = Instant::now();
                let len = (s.pw * s.ph * 4) as usize;
                let slot = kitty::draw_frame(len, |px| {
                    let world_into = |px: &mut [u8]| {
                        iso::render_into(
                            px,
                            &job.world,
                            s.player,
                            s.pw,
                            s.ph,
                            job.tint,
                            job.hour,
                            job.phase,
                            job.air,
                            job.marks,
                        )
                    };
                    match &job.relief {
                        Some(req) => {
                            let key = (s.player, s.pw, s.ph, job.world.dim);
                            match &backdrop {
                                Some((p, w, h, d, b)) if (*p, *w, *h, *d) == key && b.len() == px.len() => px.copy_from_slice(b),
                                _ => {
                                    world_into(px);
                                    backdrop = Some((key.0, key.1, key.2, key.3, px.to_vec()));
                                }
                            }
                            iso::relief::draw(px, s.pw, s.ph, &job.world, req, &mut relief);
                        }
                        None => {
                            backdrop = None;
                            world_into(px);
                        }
                    }
                    if std::env::var_os("FISHCLI_KITTY_DEBUG").is_some() {
                        use std::io::Write as _;
                        if let Ok(mut f) = std::fs::File::create("/tmp/fishcli-canvas.ppm") {
                            let _ = write!(f, "P6\n{} {}\n255\n", s.pw, s.ph);
                            let rgb: Vec<u8> = px.chunks_exact(4).flat_map(|c| [c[0], c[1], c[2]]).collect();
                            let _ = f.write_all(&rgb);
                        }
                    }
                });
                let frame = spike::Frame {
                    queued_ms,
                    render_ms: rt.elapsed().as_secs_f32() * 1000.0,
                    landed_ms: 0.0,
                    laps: spike::take_laps(),
                };
                if wake_tx.send(Wake::Frame(Done { slot, shown: s, frame, at: Instant::now() })).is_err() {
                    break;
                }
            }
        })
        .expect("spawn render thread");
    job_tx
}

/// Read the terminal on a thread of its own and queue what it says.
/// Nothing else in the process reads events, which is what makes this
/// safe: crossterm's reader is a single shared one.
fn spawn_input(wake_tx: std::sync::mpsc::Sender<Wake>) {
    std::thread::Builder::new()
        .name("input".into())
        .spawn(move || loop {
            let msg = match event::read() {
                Ok(e) => Wake::Input(e),
                Err(e) => Wake::Lost(e),
            };
            let lost = matches!(msg, Wake::Lost(_));
            if wake_tx.send(msg).is_err() || lost {
                break;
            }
        })
        .expect("spawn input thread");
}

/// The presentation clock: when the overworld was last asked to move on
/// a frame, and how many times it has been.
struct Clock {
    last_frame: Instant,
    /// Counts redraws the presentation clock has asked for. The ambient
    /// animation advances continuously, so this is what tells the scene
    /// fingerprint that the picture has moved even though nothing in the
    /// simulation has.
    anim_frame: u64,
    was_sliding: bool,
}

impl Clock {
    /// Time left before the next frame is due.
    fn remaining(&self, app: &App) -> Duration {
        app.settings
            .frame_interval()
            .checked_sub(self.last_frame.elapsed())
            .unwrap_or(Duration::ZERO)
    }

    /// Whether the overworld has anything to animate. It is never still
    /// while it is on screen: the swell, the surf and the chimney smoke
    /// all move. A full-screen menu hides it, and there is nothing else
    /// in the game that animates between ticks.
    fn wanted(&self, app: &App, surface_live: bool) -> bool {
        surface_live || app.view_slide() != (0.0, 0.0) || self.was_sliding
    }

    /// Move the animation on a frame if one is due. True if it did.
    fn beat(&mut self, app: &App, surface_live: bool) -> bool {
        if self.remaining(app) > Duration::ZERO {
            return false;
        }
        self.last_frame = Instant::now();
        let wanted = self.wanted(app, surface_live);
        if wanted {
            self.anim_frame = self.anim_frame.wrapping_add(1);
        }
        self.was_sliding = app.view_slide() != (0.0, 0.0);
        wanted
    }
}

/// Ask the render thread for the scene as it stands, unless it is the
/// one last asked for or a frame is still drawing.
///
/// A frame is megabytes of texture for the GPU to swallow, so the
/// surface is only rebuilt when something it depends on actually moved.
/// One of those things is the animation clock itself: `anim_frame`
/// ticks once per redraw the presentation clock asks for, which is what
/// lets the swell move at the refresh rate instead of at the
/// simulation's. The plain hover ring is a sprite over the world
/// (`kitty::paint_cursor`), not part of the frame, so moving the mouse
/// does not render the world again.
fn request_frame(
    app: &App,
    job_tx: &std::sync::mpsc::Sender<Job>,
    last_scene: &mut u64,
    in_flight: &mut bool,
    anim_frame: u64,
    last_tick: Instant,
) {
    if *in_flight {
        return;
    }
    let (ox, oy, cw, chh) = kitty::world_rect();
    let (cpw, cph) = kitty::cell_px();
    let pw = cw as i32 * cpw;
    let ph = chh as i32 * cph;
    if pw <= 0 || ph <= 0 {
        return;
    }
    let mut marks = app.marks();
    marks.hover = None;
    // The outlines are part of the picture, so moving the cursor onto
    // something usable has to count as the scene changing.
    let mark_key = |m: Option<(i32, i32)>| match m {
        Some((x, y)) => (x as u64 & 0xFFFF) << 16 | (y as u64 & 0xFFFF) | 1 << 32,
        None => 0,
    };
    // Hour of the game clock, fractional. The renderer puts the sun
    // where this says, so it is part of the scene: dawn and dusk nearly
    // match in colour but throw their shadows opposite ways.
    let hour = crate::gametime::hour_f(app.total_play_secs());
    // What the weather is doing, as the numbers the renderer draws
    // from: see `iso::Air`. Part of the scene because the weather can
    // change under a player who is standing still, and the picture has
    // to follow it.
    let air = app.air_now();
    // The map is still: its picture moves with its camera, not the clock.
    let relief = app.relief_req();
    let anim_frame = if relief.is_some() { 0 } else { anim_frame };
    let scene_key = (app.player.x as u64 & 0xFFFF)
        | ((app.player.y as u64 & 0xFFFF) << 16)
        | ((cw as u64 & 0xFF) << 32)
        | ((chh as u64 & 0xFF) << 40)
        | ((crate::world::light_tag() & 0xFF) << 48)
        | ((anim_frame & 0xFF) << 56)
        ^ mark_key(marks.target).wrapping_mul(0x85EB_CA6B)
        ^ mark_key(marks.focus).wrapping_mul(0xD6E8_FEB8)
        ^ mark_key(marks.hover_obj).wrapping_mul(0x9E37_79B9)
        // Quantised finer than an output pixel of glide: a tile step is
        // about 44 output pixels across.
        ^ (((marks.slide.0 * 96.0) as i64 as u64 & 0xFFFF) << 8).wrapping_mul(0x27D4_EB2D)
        ^ (((marks.slide.1 * 96.0) as i64 as u64 & 0xFFFF) << 24).wrapping_mul(0x1656_67B1)
        ^ marks
            .cast
            .map_or(0, |c| mark_key(Some(c.bobber)) ^ (c.biting as u64) << 40)
            .wrapping_mul(0xC2B2_AE35)
        // Quantised to the game minute, which is as fine as the clock
        // itself moves.
        ^ ((hour * 60.0) as u64).wrapping_mul(0x9E37_79B1)
        ^ ((air.wind * 100.0) as u64).wrapping_mul(0x2545_F491)
        ^ ((air.rain * 100.0) as u64).wrapping_mul(0x1656_67B1)
        ^ ((air.snow * 100.0) as u64).wrapping_mul(0x9E37_79B9)
        ^ ((air.haze * 100.0) as u64).wrapping_mul(0x27D4_EB2D)
        ^ ((air.wet * 100.0) as u64).wrapping_mul(0x85EB_CA77)
        ^ marks.inside.map_or(0, |iv| ((iv.focus * 200.0) as u64) << 1 | iv.cut as u64).wrapping_mul(0xA24B_AED4_963E_E407)
        // camp zoom hook: the build/cooking lens is read off the world.
        ^ ((app.world.camp.zoom * 200.0) as u64).wrapping_mul(0x9FB2_1C65_1E98_DF25)
        ^ relief.as_ref().map_or(0, |r| r.key() | 1).wrapping_mul(0xC6A4_A793_5BD1_E995);
    if scene_key == *last_scene {
        return;
    }
    *last_scene = scene_key;
    // Animation time, in ticks but continuous: the tick we are on plus
    // how far through it we are. Taken from the simulation clock rather
    // than from the wall, so the motion stays locked to game time.
    let phase = app.anim_tick as f64
        + (last_tick.elapsed().as_secs_f64() / TICK_RATE.as_secs_f64()).clamp(0.0, 1.0);
    let job = Job {
        world: app.world.snapshot(),
        shown: Shown {
            player: (app.player.x, app.player.y),
            slide: marks.slide,
            zoom: marks.inside.map_or(1.0, |iv| iv.zoom()),
            pw,
            ph,
            ox,
            oy,
        },
        tint: crate::world::light_mul_f32(),
        hour,
        phase,
        air,
        marks,
        relief,
        sent: Instant::now(),
    };
    *in_flight = job_tx.send(job).is_ok();
}

/// Put the hover sprite where the mouse is, through the camera of the
/// frame it sits on. Does nothing if it is already there.
///
/// Indoors the cursor sprite is the indoor highlight instead (the piece
/// or floor cell under the pointer, and where a click walks to), and a
/// second sprite outlines what is walked to or faced: see
/// `App::indoor_lit`. Both are sprites so neither waits on a render.
fn paint_hover(app: &App, shown: Option<Shown>, spans: &[kitty::Span], last: &mut Painted) {
    let Some(s) = shown else {
        return;
    };
    // Nothing is lit under a popup, indoors or out.
    let popup = app.popup_open();
    let iv = app.inside_view().filter(|_| app.indoor_active() && !popup);
    let lit = app.indoor_lit();
    let ckey = match iv {
        Some(_) => Cursor::Indoor(lit.hover, lit.walk),
        None => Cursor::Tile(if popup { None } else { app.marks().hover }),
    };
    if last.cursor != Some((ckey, s)) {
        last.cursor = Some((ckey, s));
        let sprite = match (ckey, iv) {
            (Cursor::Tile(hover), _) => hover.and_then(|t| iso::hover_sprite(&app.world, s.player, s.pw, s.ph, s.slide, t)),
            (Cursor::Indoor(hover, walk), Some(iv)) => {
                let mut parts = Vec::new();
                parts.extend(walk.map(|c| (iso::Highlight::Cell(c), iso::LIT_RING)));
                parts.extend(hover.map(|l| (l, if matches!(l, iso::Highlight::Cell(_)) { iso::LIT_RING } else { iso::LIT_HOVER })));
                iso::lit_sprite(&app.world, s.player, s.pw, s.ph, s.slide, s.zoom, &iv, &parts)
            }
            _ => None,
        };
        kitty::paint_cursor(sprite.as_ref(), s.ox, s.oy, spans);
    }
    let focus = iv.and(lit.focus);
    if last.focus != Some((focus, s)) {
        // Nothing indoors and nothing up: no escape to send.
        let was = last.focus.is_some_and(|f| f.0.is_some());
        last.focus = Some((focus, s));
        if focus.is_some() || was {
            let sprite = focus.zip(iv).and_then(|(l, iv)| iso::lit_sprite(&app.world, s.player, s.pw, s.ph, s.slide, s.zoom, &iv, &[(l, iso::LIT_FOCUS)]));
            kitty::paint_focus(sprite.as_ref(), s.ox, s.oy, spans);
        }
    }
}

/// What the cursor sprite shows.
#[derive(Clone, Copy, PartialEq)]
enum Cursor {
    Tile(Option<(i32, i32)>),
    Indoor(Option<iso::Highlight>, Option<(i32, i32)>),
}

/// What the two sprites were last drawn for, through which frame.
#[derive(Default)]
struct Painted {
    cursor: Option<(Cursor, Shown)>,
    focus: Option<(Option<iso::Highlight>, Shown)>,
}

/// Re-resolve what a still pointer is over through the frame `s`, which
/// has moved the world under it.
fn rehover(app: &mut App, s: Shown, (c, r): (u16, u16)) {
    if app.menu.is_some() || app.popup_open() {
        return;
    }
    if app.indoor_active() {
        match pointer_px(c, r) {
            Some((px, py, ww, wh)) => {
                let fr = app::IndoorFrame { player: s.player, slide: s.slide, zoom: s.zoom, w: ww, h: wh };
                app.indoor_mouse(app::IndoorPress::Move, fr, px, py);
            }
            None => {
                app.clear_indoor_hover();
            }
        }
        return;
    }
    let tile = tile_under(app, Some(s), c, r);
    app.set_hover(tile);
}

fn run(terminal: &mut ratatui::DefaultTerminal) -> Result<()> {
    let mut app = App::new();
    let (wake_tx, wake_rx) = std::sync::mpsc::channel::<Wake>();
    let job_tx = spawn_renderer(wake_tx.clone());
    spawn_input(wake_tx);
    let mut last_tick = Instant::now();
    let mut clock = Clock {
        last_frame: Instant::now(),
        anim_frame: 0,
        was_sliding: false,
    };
    let mut dirty = true; // render at least once on startup
    // Scene fingerprint of the last frame asked for.
    let mut last_scene = u64::MAX;
    // A frame is being drawn. One at a time: the renderer already uses
    // every core, so a second job would only slow the first.
    let mut in_flight = false;
    // Frames the render thread has finished and the loop has yet to put up.
    let mut landed: Vec<Done> = Vec::new();
    // The frame on screen, and the surface cells it was clipped to.
    let mut shown: Option<Shown> = None;
    let mut spans: Vec<kitty::Span> = Vec::new();
    // Last pointer position, so the hover can follow the world when the
    // camera moves under a still mouse.
    let mut mouse_at: Option<(u16, u16)> = None;
    // What the hover sprite was last drawn for.
    let mut last_cursor = Painted::default();
    // Whether the world bitmap was actually on screen last frame. A
    // full-screen menu covers it, and animating a surface nobody can see
    // is the one thing a 60Hz redraw must not do.
    let mut surface_live = false;
    while app.running {
        // A finished frame goes up the moment it lands, and the hover is
        // re-resolved through its camera: the world under a still
        // pointer has moved.
        for mut done in landed.drain(..) {
            in_flight = false;
            done.frame.landed_ms = done.at.elapsed().as_secs_f32() * 1000.0;
            let (ox, oy, cw, chh) = kitty::world_rect();
            let (cpw, cph) = kitty::cell_px();
            let fits = done.shown.pw == cw as i32 * cpw
                && done.shown.ph == chh as i32 * cph
                && (done.shown.ox, done.shown.oy) == (ox, oy);
            if !fits || spans.is_empty() {
                // Drawn for a layout that is gone; ask again.
                last_scene = u64::MAX;
                dirty = true;
                continue;
            }
            let s = done.shown;
            if let Some(at) = mouse_at {
                rehover(&mut app, s, at);
            }
            // The next frame is asked for before this one is put up, so
            // the renderer is drawing again while the terminal is told
            // about the last one. The text layer has not changed for a
            // frame landing, so it is not composed again either.
            clock.beat(&app, surface_live);
            spike::timed("request", || {
                request_frame(&app, &job_tx, &mut last_scene, &mut in_flight, clock.anim_frame, last_tick)
            });
            let Some(slot) = done.slot else {
                continue;
            };
            let pt = Instant::now();
            kitty::show_frame(slot, s.pw, s.ph, s.ox, s.oy, &spans);
            spike::shown(&done.frame, pt.elapsed().as_secs_f32() * 1000.0);
            if std::env::var_os("FISHCLI_ISO_PROF").is_some() {
                eprintln!("  show: {:.2} ms", pt.elapsed().as_secs_f64() * 1000.0);
            }
            shown = Some(s);
            paint_hover(&app, shown, &spans, &mut last_cursor);
        }

        // Render only when something changed or the tick fired. Without
        // this we drew every event-loop iteration · i.e. once per key
        // event PLUS once per tick, so holding a movement key drove the
        // CPU much harder than 20fps required.
        if dirty {
            // The kitty surface is terminal-side state that ratatui's
            // cell diff cannot see, so the placements are re-emitted
            // from the finished frame rather than left to the diff.
            // `scan_surface` reads the composed buffer, so whatever the
            // panels covered this frame is already excluded.
            spans = {
                let dt = Instant::now();
                let done = terminal.draw(|frame| app.render(frame))?;
                let spans = kitty::scan_surface(done.buffer);
                spike::stage("text", dt.elapsed().as_secs_f32() * 1000.0);
                spans
            };
            surface_live = !spans.is_empty();
            if spans.is_empty() {
                spike::hidden();
                kitty::clear();
                app::preview::forget();
                last_scene = u64::MAX;
                last_cursor = Painted::default();
                shown = None;
            } else {
                request_frame(&app, &job_tx, &mut last_scene, &mut in_flight, clock.anim_frame, last_tick);
                // The cursor follows the mouse at once.
                paint_hover(&app, shown, &spans, &mut last_cursor);
            }
            // A menu's own picture goes over its popup, after any clear.
            kitty::flush_panel();
            // The menu's item preview, after any clear above.
            spike::timed("preview", app::preview::present);
            dirty = false;
        }

        // Simulation and presentation run on separate clocks. The world
        // ticks at a fixed 20Hz because the game's rules are written in
        // ticks; the picture is redrawn at whatever rate the player asked
        // for, which is the only one of the two that is a preference.
        //
        // The frame clock only counts while a frame could be asked for:
        // not while one is drawing, since its landing wakes the loop,
        // and not while the overworld is hidden. Uncapped, the interval
        // is zero, and waiting on it regardless would spin.
        let mut timeout = TICK_RATE.checked_sub(last_tick.elapsed()).unwrap_or(Duration::ZERO);
        if !in_flight && clock.wanted(&app, surface_live) {
            timeout = timeout.min(clock.remaining(&app));
        }
        // Drain the whole queue before drawing, not one event per redraw.
        //
        // The terminal emits a motion event for every pixel or cell the
        // pointer crosses, so motion arrives faster than frames retire.
        // Handling a single event per iteration let the backlog grow
        // without bound. Coalescing costs nothing, because the
        // intermediate hover states were never going to be seen. The cap
        // stops a pointer being waved around from starving the loop.
        //
        // Motion is not even handled per event: resolving the hover picks
        // the object under the pointer, about a millisecond, and a mouse
        // reporting a thousand times a second then fills the loop on its
        // own while finished frames wait behind it in the queue. Only the
        // last motion of a drain is resolved, and before any click or
        // key so those still see the pointer where it was.
        const MAX_DRAIN: u32 = 4096;
        let mut drained = 0;
        let mut moved: Option<MouseEvent> = None;
        while drained < MAX_DRAIN {
            let wake = if drained == 0 {
                match wake_rx.recv_timeout(timeout) {
                    Ok(w) => w,
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => break,
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                        anyhow::bail!("input and render threads are gone")
                    }
                }
            } else {
                match wake_rx.try_recv() {
                    Ok(w) => w,
                    Err(_) => break,
                }
            };
            drained += 1;
            match wake {
                Wake::Input(Event::Key(key)) => {
                    if let Some(m) = moved.take() {
                        dirty |= spike::timed("mouse", || handle_mouse(&mut app, shown, m));
                    }
                    spike::timed("key", || app.handle_key(key));
                    dirty = true;
                }
                Wake::Input(Event::Mouse(m)) => {
                    // camp hook: cooking reads every pointer sample,
                    // uncoalesced, for the stirring sweep.
                    if app.camp_mouse(&m) {
                        dirty = true;
                        continue;
                    }
                    if matches!(
                        m.kind,
                        MouseEventKind::Moved | MouseEventKind::Drag(_) | MouseEventKind::Down(_)
                    ) {
                        mouse_at = Some((m.column, m.row));
                    }
                    // A drag that changes button is a different gesture.
                    let motion = matches!(m.kind, MouseEventKind::Moved | MouseEventKind::Drag(_));
                    if let Some(prev) = moved.take() {
                        if !(motion && prev.kind == m.kind) {
                            dirty |= spike::timed("mouse", || handle_mouse(&mut app, shown, prev));
                        }
                    }
                    if motion {
                        moved = Some(m);
                    } else {
                        dirty |= spike::timed("mouse", || handle_mouse(&mut app, shown, m));
                    }
                }
                Wake::Input(Event::Resize(..)) => {
                    kitty::forget_panel();
                    dirty = true;
                }
                Wake::Input(_) => {}
                Wake::Frame(done) => landed.push(done),
                Wake::Lost(e) => return Err(e.into()),
            }
        }
        if let Some(m) = moved.take() {
            dirty |= spike::timed("mouse", || handle_mouse(&mut app, shown, m));
        }
        if last_tick.elapsed() >= TICK_RATE {
            spike::timed("tick", || app.tick());
            spike::context(|| {
                format!(
                    "{:?} at ({}, {}), menu {}, anim tick {}",
                    app.world.dim,
                    app.player.x,
                    app.player.y,
                    app.menu.is_some(),
                    app.anim_tick
                )
            });
            last_tick = Instant::now();
            dirty = true;
        }
        // A frame falling due asks for the world alone. The text layer is
        // composed on ticks and input, which is as often as it changes.
        if !in_flight && landed.is_empty() && clock.beat(&app, surface_live) {
            if surface_live {
                request_frame(&app, &job_tx, &mut last_scene, &mut in_flight, clock.anim_frame, last_tick);
            } else {
                dirty = true;
            }
        }
    }
    Ok(())
}
