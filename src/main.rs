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

/// Map a terminal mouse position onto a world tile and hand it to the app.
/// Returns whether the frame needs redrawing.
///
/// The world rectangle is whatever the last frame's panels left over, and
/// `scan_surface` already told us where it is, so a cursor over the HUD
/// simply falls outside it and clears the hover.
fn handle_mouse(app: &mut App, m: MouseEvent) -> bool {
    let (ox, oy, cw, ch) = kitty::world_rect();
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
    // Pointer position in pixels inside the world canvas.
    let (px, py) = if kitty::pixel_mouse() {
        (
            m.column as f32 - (ox as i32 * cpw) as f32 + 0.5,
            m.row as f32 - (oy as i32 * cph) as f32 + 0.5,
        )
    } else {
        // Aim at the centre of the cell: a cell is several pixels wide
        // and its top-left corner can sit in the neighbouring tile.
        (
            (m.column as f32 - ox as f32) * cpw as f32 + cpw as f32 * 0.5,
            (m.row as f32 - oy as f32) * cph as f32 + cph as f32 * 0.5,
        )
    };
    let (ww, wh) = (cw as i32 * cpw, ch as i32 * cph);
    if cw == 0 || ch == 0 || px < 0.0 || py < 0.0 || px >= ww as f32 || py >= wh as f32 {
        return app.set_hover(None);
    }
    let tile = iso::pick(
        &app.world,
        (app.player.x, app.player.y),
        ww,
        wh,
        app.view_slide(),
        px,
        py,
    );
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

fn run(terminal: &mut ratatui::DefaultTerminal) -> Result<()> {
    let mut app = App::new();
    let mut last_tick = Instant::now();
    let mut last_frame = Instant::now();
    let mut was_sliding = false;
    let mut dirty = true; // render at least once on startup
    // Scene fingerprint of the last frame pushed to the terminal.
    let mut last_scene = u64::MAX;
    // What the hover sprite was last drawn for.
    #[allow(clippy::type_complexity)]
    let mut last_cursor: Option<(Option<(i32, i32)>, i32, i32, i32, i32, i32, i32, u16, u16)> = None;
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
            let spans = {
                let done = terminal.draw(|frame| app.render(frame))?;
                crate::kitty::scan_surface(done.buffer)
            };
            surface_live = !spans.is_empty();
            if spans.is_empty() {
                crate::kitty::clear();
                last_scene = u64::MAX;
                last_cursor = None;
            } else {
                let (ox, oy, cw, chh) = crate::kitty::world_rect();
                let (cpw, cph) = crate::kitty::cell_px();
                let pw = cw as i32 * cpw;
                let ph = chh as i32 * cph;
                // A frame is five megabytes of texture for the GPU to
                // swallow, so the surface is only rebuilt when
                // something it depends on actually moved. One of
                // those things is now the animation clock itself:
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
                    Some((x, y)) => {
                        (x as u64 & 0xFFFF) << 16 | (y as u64 & 0xFFFF) | 1 << 32
                    }
                    None => 0,
                };
                // Hour of the game clock, fractional. The renderer
                // puts the sun where this says, so it is part of
                // the scene: two hours with the same light colour
                // (dawn and dusk nearly match) still have the sun
                // on opposite sides of the sky and throw their
                // shadows opposite ways.
                let hour = crate::gametime::hour_f(app.total_play_secs());
                // What the weather is doing, as the four numbers the
                // renderer draws from: see `iso::Air`. Assembled
                // here rather than handed over as the enum, so the
                // renderer never learns what a biome's chance of
                // sleet is. Part of the scene for the same reason
                // the hour is: the weather can change under a player
                // who is standing still, and the picture has to
                // follow it.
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
                    // Quantised: the canvas only needs rebuilding
                    // when the camera has moved enough to change a
                    // pixel, and a full-precision float would
                    // rebuild it on every loop iteration.
                    ^ (((marks.slide.0 * 24.0) as i64 as u64 & 0xFFFF) << 8)
                        .wrapping_mul(0x27D4_EB2D)
                    ^ (((marks.slide.1 * 24.0) as i64 as u64 & 0xFFFF) << 24)
                        .wrapping_mul(0x1656_67B1)
                    ^ marks
                        .cast
                        .map_or(0, |c| mark_key(Some(c.bobber)) ^ (c.biting as u64) << 40)
                        .wrapping_mul(0xC2B2_AE35)
                    // Quantised to the game minute, which is as
                    // fine as the clock itself moves.
                    ^ ((hour * 60.0) as u64).wrapping_mul(0x9E37_79B1)
                    // Every number the weather hands the renderer,
                    // not just the wind. Rain wets the ground and
                    // puts streaks across the whole frame, so a
                    // shower starting while the player stands still
                    // has to count as the scene changing.
                    ^ ((air.wind * 100.0) as u64).wrapping_mul(0x2545_F491)
                    ^ ((air.rain * 100.0) as u64).wrapping_mul(0x1656_67B1)
                    ^ ((air.snow * 100.0) as u64).wrapping_mul(0x9E37_79B9)
                    ^ ((air.haze * 100.0) as u64).wrapping_mul(0x27D4_EB2D)
                    ^ ((air.wet * 100.0) as u64).wrapping_mul(0x85EB_CA77);
                let painted = scene_key != last_scene && pw > 0 && ph > 0;
                if painted {
                    last_scene = scene_key;
                    let tint = crate::world::light_mul_f32();
                    // Animation time, in ticks but continuous: the
                    // tick we are on plus how far through it we are.
                    // Taken from the simulation clock rather than from
                    // the wall, so the motion stays locked to game
                    // time and the swell neither drifts nor jumps when
                    // the refresh rate changes.
                    let phase = app.anim_tick as f64
                        + (last_tick.elapsed().as_secs_f64() / TICK_RATE.as_secs_f64())
                            .clamp(0.0, 1.0);
                    let mut canvas = crate::iso::render(
                        &app.world,
                        (app.player.x, app.player.y),
                        pw,
                        ph,
                        tint,
                        hour,
                        phase,
                        air,
                        marks,
                    );
                    if std::env::var_os("FISHCLI_KITTY_DEBUG").is_some() {
                        use std::io::Write as _;
                        if let Ok(mut f) = std::fs::File::create("/tmp/fishcli-canvas.ppm") {
                            let _ = write!(f, "P6\n{pw} {ph}\n255\n");
                            let rgb: Vec<u8> = canvas
                                .px
                                .chunks_exact(4)
                                .flat_map(|c| [c[0], c[1], c[2]])
                                .collect();
                            let _ = f.write_all(&rgb);
                        }
                        let _ = std::fs::write(
                            "/tmp/fishcli-canvas.txt",
                            format!(
                                "pw={pw} ph={ph} ox={ox} oy={oy} cells={cw}x{chh} cellpx={cpw}x{cph} spans={}",
                                spans.len()
                            ),
                        );
                    }
                    // Paint is outside `iso::render`, so it is
                    // invisible to FISHCLI_ISO_PROF unless it is
                    // timed here. It was the expensive half.
                    let pt = std::time::Instant::now();
                    crate::kitty::paint_canvas(&mut canvas.px, pw, ph, ox, oy, &spans);
                    if std::env::var_os("FISHCLI_ISO_PROF").is_some() {
                        eprintln!(
                            "  paint: {:.2} ms",
                            pt.elapsed().as_secs_f64() * 1000.0
                        );
                    }
                }
                // The cursor follows the mouse at once, and follows the
                // camera whenever the world was repainted under it.
                let ckey = (hover, (marks.slide.0 * 96.0) as i32, (marks.slide.1 * 96.0) as i32, app.player.x, app.player.y, pw, ph, ox, oy);
                if painted || last_cursor != Some(ckey) {
                    last_cursor = Some(ckey);
                    let sprite = hover.and_then(|t| {
                        crate::iso::hover_sprite(&app.world, (app.player.x, app.player.y), pw, ph, marks.slide, t)
                    });
                    crate::kitty::paint_cursor(sprite.as_ref(), ox, oy, &spans);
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
        let timeout = TICK_RATE
            .checked_sub(now - last_tick)
            .unwrap_or(Duration::ZERO)
            .min(
                frame_rate
                    .checked_sub(now - last_frame)
                    .unwrap_or(Duration::ZERO),
            );
        // Drain the whole queue before drawing, not one event per redraw.
        //
        // A redraw costs milliseconds and the terminal emits a motion
        // event for every cell the pointer crosses, so motion arrives
        // faster than frames retire. Handling a single event per
        // iteration let the backlog grow without bound: a click entered
        // the queue behind hundreds of stale moves and only took effect
        // once every one of them had been drawn, which reads as seconds
        // of input lag. Coalescing costs nothing, because the
        // intermediate hover states were never going to be seen.
        //
        // The cap stops a pointer that is being waved around from
        // starving the renderer outright; the remainder is drained on
        // the next pass.
        const MAX_DRAIN: u32 = 256;
        let mut drained = 0;
        while drained < MAX_DRAIN
            && event::poll(if drained == 0 { timeout } else { Duration::ZERO })?
        {
            drained += 1;
            match event::read()? {
                Event::Key(key) => {
                    app.handle_key(key);
                    dirty = true;
                }
                Event::Mouse(m) => dirty |= handle_mouse(&mut app, m),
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
