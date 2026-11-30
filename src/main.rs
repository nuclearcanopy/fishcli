use anyhow::Result;
use crossterm::{
    event::{
        self, Event, KeyboardEnhancementFlags, PopKeyboardEnhancementFlags,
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

const TICK_RATE: Duration = Duration::from_millis(50);

fn main() -> Result<()> {
    let mut terminal = ratatui::init();
    let enhanced = execute!(
        stdout(),
        PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::REPORT_EVENT_TYPES)
    )
    .is_ok();
    let result = run(&mut terminal);
    if enhanced {
        let _ = execute!(stdout(), PopKeyboardEnhancementFlags);
    }
    if kitty::enabled() {
        kitty::clear();
    }
    ratatui::restore();
    result
}

fn run(terminal: &mut ratatui::DefaultTerminal) -> Result<()> {
    let mut app = App::new();
    let mut last_tick = Instant::now();
    let mut dirty = true; // render at least once on startup
    // Scene fingerprint of the last frame pushed to the terminal.
    let mut last_scene = u64::MAX;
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
                if crate::kitty::enabled() {
                    crate::kitty::scan_surface(done.buffer)
                } else {
                    Vec::new()
                }
            };
            if crate::kitty::enabled() {
                if spans.is_empty() {
                    crate::kitty::clear();
                    last_scene = u64::MAX;
                } else {
                    let (ox, oy, cw, chh) = crate::kitty::world_rect();
                    let (cpw, cph) = crate::kitty::cell_px();
                    let pw = cw as i32 * cpw;
                    let ph = chh as i32 * cph;
                    // A frame is five megabytes of texture for the GPU to
                    // swallow. Pushing one every tick saturates the
                    // compositor even though the render itself is cheap,
                    // so the surface is only rebuilt when something it
                    // depends on actually moved. Ambient motion (water)
                    // gets its own slow clock rather than the full tick.
                    let scene_key = (app.player.x as u64 & 0xFFFF)
                        | ((app.player.y as u64 & 0xFFFF) << 16)
                        | ((cw as u64 & 0xFF) << 32)
                        | ((chh as u64 & 0xFF) << 40)
                        | ((crate::world::light_tag() & 0xFF) << 48)
                        | (((app.anim_tick / 7) & 0xFF) << 56);
                    if scene_key != last_scene && pw > 0 && ph > 0 {
                        last_scene = scene_key;
                        let tint = crate::world::light_mul_f32();
                        let mut canvas = crate::iso::render(
                            &app.world,
                            (app.player.x, app.player.y),
                            pw,
                            ph,
                            tint,
                            app.anim_tick,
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
                        crate::kitty::paint_canvas(&mut canvas.px, pw, ph, ox, oy, &spans);
                    }
                }
            }
            dirty = false;
        }

        let timeout = TICK_RATE
            .checked_sub(last_tick.elapsed())
            .unwrap_or(Duration::ZERO);
        if event::poll(timeout)? {
            if let Event::Key(key) = event::read()? {
                app.handle_key(key);
                dirty = true;
            }
        }
        if last_tick.elapsed() >= TICK_RATE {
            app.tick();
            last_tick = Instant::now();
            dirty = true;
        }
    }
    Ok(())
}
