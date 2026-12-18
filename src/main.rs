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

mod achievements;
mod app;
mod bait;
mod boss;
mod buffs;
mod bug_catch;
mod bugs;
mod chop;
mod daily;
mod fish;
mod forage;
mod gametime;
mod gear;
mod house;
mod inspect_text;
mod iso;
mod landmarks;
mod lure_recipes;
mod weather;
mod fishdex;
mod fishing;
mod fishlist;
mod narrator;
mod item;
mod kitty;
mod mastery_challenges;
mod mining;
mod notes;
mod npc;
mod perf;
mod player;
mod procedural_quests;
mod quest;
mod recipes;
mod rod;
mod save;
mod skill_tree;
mod stats;
mod tackle;
mod theme;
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
    let result = run(&mut terminal);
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
    let (player, slide) = match shown {
        Some(s) => (s.player, s.slide),
        None => ((app.player.x, app.player.y), app.view_slide()),
    };
    Some(iso::pick(&app.world, player, ww, wh, slide, px, py))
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
}

/// A drawn frame: the shared-memory slot it is in, and what it was
/// drawn from.
struct Done {
    slot: Option<usize>,
    shown: Shown,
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
fn spawn_renderer() -> (std::sync::mpsc::Sender<Job>, std::sync::mpsc::Receiver<Done>) {
    let (job_tx, job_rx) = std::sync::mpsc::channel::<Job>();
    let (done_tx, done_rx) = std::sync::mpsc::channel::<Done>();
    std::thread::Builder::new()
        .name("render".into())
        .spawn(move || {
            while let Ok(mut job) = job_rx.recv() {
                while let Ok(newer) = job_rx.try_recv() {
                    job = newer;
                }
                let s = job.shown;
                let len = (s.pw * s.ph * 4) as usize;
                let slot = kitty::draw_frame(len, |px| {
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
                    );
                    if std::env::var_os("FISHCLI_KITTY_DEBUG").is_some() {
                        use std::io::Write as _;
                        if let Ok(mut f) = std::fs::File::create("/tmp/fishcli-canvas.ppm") {
                            let _ = write!(f, "P6\n{} {}\n255\n", s.pw, s.ph);
                            let rgb: Vec<u8> = px.chunks_exact(4).flat_map(|c| [c[0], c[1], c[2]]).collect();
                            let _ = f.write_all(&rgb);
                        }
                    }
                });
                if done_tx.send(Done { slot, shown: s }).is_err() {
                    break;
                }
            }
        })
        .expect("spawn render thread");
    (job_tx, done_rx)
}

fn run(terminal: &mut ratatui::DefaultTerminal) -> Result<()> {
    let mut app = App::new();
    let (job_tx, done_rx) = spawn_renderer();
    let mut last_tick = Instant::now();
    let mut last_frame = Instant::now();
    let mut was_sliding = false;
    let mut dirty = true; // render at least once on startup
    // Scene fingerprint of the last frame asked for.
    let mut last_scene = u64::MAX;
    // A frame is being drawn. One at a time: the renderer already uses
    // every core, so a second job would only slow the first.
    let mut in_flight = false;
    // The frame on screen, and the surface cells it was clipped to.
    let mut shown: Option<Shown> = None;
    let mut spans: Vec<kitty::Span> = Vec::new();
    // Last pointer position, so the hover can follow the world when the
    // camera moves under a still mouse.
    let mut mouse_at: Option<(u16, u16)> = None;
    // What the hover sprite was last drawn for.
    let mut last_cursor: Option<(Option<(i32, i32)>, Shown)> = None;
    // Counts redraws the presentation clock has asked for. The ambient
    // animation advances continuously now, so this is what tells the
    // fingerprint that the picture has moved even though nothing in the
    // simulation has.
    let mut anim_frame: u64 = 0;
    // Whether the world bitmap was actually on screen last frame. A
    // full-screen menu covers it, and animating a surface nobody can see
    // is the one thing a 60Hz redraw must not do.
    let mut surface_live = false;
    while app.running {
        // A finished frame goes up the moment it lands, and the hover is
        // re-resolved through its camera: the world under a still
        // pointer has moved.
        while let Ok(done) = done_rx.try_recv() {
            in_flight = false;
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
            let Some(slot) = done.slot else {
                continue;
            };
            let pt = Instant::now();
            kitty::show_frame(slot, s.pw, s.ph, s.ox, s.oy, &spans);
            if std::env::var_os("FISHCLI_ISO_PROF").is_some() {
                eprintln!("  show: {:.2} ms", pt.elapsed().as_secs_f64() * 1000.0);
            }
            shown = Some(s);
            if let Some((c, r)) = mouse_at {
                if app.menu.is_none() {
                    let tile = tile_under(&app, shown, c, r);
                    app.set_hover(tile);
                }
            }
            // The next frame can go as soon as this one is up.
            dirty = true;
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
                let done = terminal.draw(|frame| app.render(frame))?;
                kitty::scan_surface(done.buffer)
            };
            surface_live = !spans.is_empty();
            if spans.is_empty() {
                kitty::clear();
                last_scene = u64::MAX;
                last_cursor = None;
                shown = None;
            } else {
                let (ox, oy, cw, chh) = kitty::world_rect();
                let (cpw, cph) = kitty::cell_px();
                let pw = cw as i32 * cpw;
                let ph = chh as i32 * cph;
                // A frame is megabytes of texture for the GPU to
                // swallow, so the surface is only rebuilt when
                // something it depends on actually moved. One of
                // those things is the animation clock itself:
                // `anim_frame` ticks once per redraw the presentation
                // clock asks for, which is what lets the swell move
                // at the refresh rate instead of at the simulation's.
                // The plain hover ring is a sprite over the world
                // (`kitty::paint_cursor`), not part of the frame, so
                // moving the mouse does not render the world again.
                let mut marks = app.marks();
                let hover = marks.hover.take();
                // The outlines are part of the picture, so moving the
                // cursor onto something usable has to count as the
                // scene changing.
                let mark_key = |m: Option<(i32, i32)>| match m {
                    Some((x, y)) => (x as u64 & 0xFFFF) << 16 | (y as u64 & 0xFFFF) | 1 << 32,
                    None => 0,
                };
                // Hour of the game clock, fractional. The renderer puts
                // the sun where this says, so it is part of the scene:
                // dawn and dusk nearly match in colour but throw their
                // shadows opposite ways.
                let hour = crate::gametime::hour_f(app.total_play_secs());
                // What the weather is doing, as the numbers the renderer
                // draws from: see `iso::Air`. Part of the scene because
                // the weather can change under a player who is standing
                // still, and the picture has to follow it.
                let air = app.air_now();
                let scene_key = (app.player.x as u64 & 0xFFFF)
                    | ((app.player.y as u64 & 0xFFFF) << 16)
                    | ((cw as u64 & 0xFF) << 32)
                    | ((chh as u64 & 0xFF) << 40)
                    | ((crate::world::light_tag() & 0xFF) << 48)
                    | ((anim_frame & 0xFF) << 56)
                    ^ mark_key(marks.target).wrapping_mul(0x85EB_CA6B)
                    ^ mark_key(marks.focus).wrapping_mul(0xD6E8_FEB8)
                    ^ mark_key(marks.hover_obj).wrapping_mul(0x9E37_79B9)
                    // Quantised finer than an output pixel of glide: a
                    // tile step is about 44 output pixels across.
                    ^ (((marks.slide.0 * 96.0) as i64 as u64 & 0xFFFF) << 8)
                        .wrapping_mul(0x27D4_EB2D)
                    ^ (((marks.slide.1 * 96.0) as i64 as u64 & 0xFFFF) << 24)
                        .wrapping_mul(0x1656_67B1)
                    ^ marks
                        .cast
                        .map_or(0, |c| mark_key(Some(c.bobber)) ^ (c.biting as u64) << 40)
                        .wrapping_mul(0xC2B2_AE35)
                    // Quantised to the game minute, which is as fine as
                    // the clock itself moves.
                    ^ ((hour * 60.0) as u64).wrapping_mul(0x9E37_79B1)
                    ^ ((air.wind * 100.0) as u64).wrapping_mul(0x2545_F491)
                    ^ ((air.rain * 100.0) as u64).wrapping_mul(0x1656_67B1)
                    ^ ((air.snow * 100.0) as u64).wrapping_mul(0x9E37_79B9)
                    ^ ((air.haze * 100.0) as u64).wrapping_mul(0x27D4_EB2D)
                    ^ ((air.wet * 100.0) as u64).wrapping_mul(0x85EB_CA77);
                if scene_key != last_scene && !in_flight && pw > 0 && ph > 0 {
                    last_scene = scene_key;
                    // Animation time, in ticks but continuous: the tick
                    // we are on plus how far through it we are. Taken
                    // from the simulation clock rather than from the
                    // wall, so the motion stays locked to game time.
                    let phase = app.anim_tick as f64
                        + (last_tick.elapsed().as_secs_f64() / TICK_RATE.as_secs_f64()).clamp(0.0, 1.0);
                    let job = Job {
                        world: app.world.snapshot(),
                        shown: Shown {
                            player: (app.player.x, app.player.y),
                            slide: marks.slide,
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
                    };
                    in_flight = job_tx.send(job).is_ok();
                }
                // The cursor follows the mouse at once, through the
                // camera of the frame it sits on.
                if let Some(s) = shown {
                    let ckey = (hover, s);
                    if last_cursor != Some(ckey) {
                        last_cursor = Some(ckey);
                        let sprite = hover.and_then(|t| iso::hover_sprite(&app.world, s.player, s.pw, s.ph, s.slide, t));
                        kitty::paint_cursor(sprite.as_ref(), s.ox, s.oy, &spans);
                    }
                }
            }
            dirty = false;
        }

        // Simulation and presentation run on separate clocks. The world
        // ticks at a fixed 20Hz because the game's rules are written in
        // ticks; the picture is redrawn at whatever rate the player asked
        // for, which is the only one of the two that is a preference.
        //
        // Read fresh every pass, so changing the setting takes effect on
        // the next frame rather than on the next launch.
        let frame_rate = app.settings.frame_interval();
        let now = Instant::now();
        let mut timeout = TICK_RATE
            .checked_sub(now - last_tick)
            .unwrap_or(Duration::ZERO)
            .min(frame_rate.checked_sub(now - last_frame).unwrap_or(Duration::ZERO));
        // While a frame is drawing, wake often enough to put it up the
        // moment it is done.
        if in_flight {
            timeout = timeout.min(Duration::from_millis(1));
        }
        // Drain the whole queue before drawing, not one event per redraw.
        //
        // The terminal emits a motion event for every pixel or cell the
        // pointer crosses, so motion arrives faster than frames retire.
        // Handling a single event per iteration let the backlog grow
        // without bound. Coalescing costs nothing, because the
        // intermediate hover states were never going to be seen. The cap
        // stops a pointer being waved around from starving the loop.
        const MAX_DRAIN: u32 = 256;
        let mut drained = 0;
        while drained < MAX_DRAIN && event::poll(if drained == 0 { timeout } else { Duration::ZERO })? {
            drained += 1;
            match event::read()? {
                Event::Key(key) => {
                    app.handle_key(key);
                    dirty = true;
                }
                Event::Mouse(m) => {
                    if matches!(
                        m.kind,
                        MouseEventKind::Moved | MouseEventKind::Drag(_) | MouseEventKind::Down(_)
                    ) {
                        mouse_at = Some((m.column, m.row));
                    }
                    dirty |= handle_mouse(&mut app, shown, m);
                }
                _ => {}
            }
        }
        if last_tick.elapsed() >= TICK_RATE {
            app.tick();
            last_tick = Instant::now();
            dirty = true;
        }
        if last_frame.elapsed() >= frame_rate {
            last_frame = Instant::now();
            let slide = app.view_slide();
            // The overworld is never still: the swell, the surf and the
            // chimney smoke all move, so the presentation clock drives a
            // redraw whether or not the player is doing anything. It is
            // gated on the bitmap actually being on screen, because a
            // full-screen menu hides it and there is nothing else in the
            // game that animates between ticks.
            if surface_live || slide != (0.0, 0.0) || was_sliding {
                dirty = true;
                anim_frame = anim_frame.wrapping_add(1);
            }
            was_sliding = slide != (0.0, 0.0);
        }
    }
    Ok(())
}
