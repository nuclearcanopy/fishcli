//! App glue for woodcutting: starting a chop on the faced tree, keys,
//! the tick, the reward when the tree goes, and the screen (3D scene in
//! the kitty panel, swing meter, side panel). Rules: `crate::chop`.

use super::*;
use crate::chop::{Chopping, Event, Hit, Phase};
use crate::effects::Stat;
use ratatui::text::{Line, Span};

impl App {
    /// Begin chopping the tree the player is facing.
    pub(crate) fn do_chop(&mut self) {
        let (dx, dy) = self.player.facing;
        let (tx, ty) = (self.player.x + dx, self.player.y + dy);
        if !self.try_chop_at(tx, ty) {
            self.narrator.say("Nothing to chop. Face a tree and `:chop` again.");
        }
    }

    /// Chop the tree at (tx, ty) if there is one. False when there is not.
    pub(crate) fn try_chop_at(&mut self, tx: i32, ty: i32) -> bool {
        if !matches!(self.world.get(tx, ty), Tile::TreeTrunk | Tile::TreeCanopy) {
            return false;
        }
        if self.stamina <= 0.0 && !self.skill_tree.stamina_second_wind() {
            self.narrator.say("Too tired to swing. Fish first.");
            return true;
        }
        // The anchor is the tree's trunk cell; village oaks have none and
        // stand for themselves.
        let anchor = crate::world::find_tree_anchor_pub(tx, ty, self.world.seed).unwrap_or((tx, ty));
        self.pending_chop_anchor = Some(anchor);
        let mut look = crate::iso::chop::tree_look(&self.world, anchor.0, anchor.1);
        look.size = crate::world::tree_yield_mult_at(anchor.0, anchor.1, self.world.seed);
        let lvl = self.skills.woodcutting_level();
        let speed = self.tal_mult(Stat::ChopSpeed);
        let c = Chopping::with(look, lvl, speed, &mut self.rng_state);
        self.scene = Scene::Chopping(Box::new(c));
        self.mode = Mode::Insert;
        self.narrator.say("Swing when the needle crosses the bright mark. Space swings.");
        self.tutorial_advance(5);
        true
    }

    pub(crate) fn handle_chop_key(&mut self, code: KeyCode) {
        let Scene::Chopping(c) = &mut self.scene else { return };
        match code {
            KeyCode::Esc | KeyCode::Char('q') => {
                if c.granted.is_none() && c.cut > 0.0 {
                    self.narrator.say("You leave the tree standing, half cut.");
                }
                self.pending_chop_anchor = None;
                self.scene = Scene::Overworld;
            }
            KeyCode::Char(' ') | KeyCode::Char('f') | KeyCode::Char('F') | KeyCode::Enter => {
                if c.phase == Phase::Down {
                    c.skip();
                } else {
                    c.swing();
                }
            }
            _ => {}
        }
    }

    /// Advance the chop one game tick; grants the wood when the tree goes
    /// and closes the screen once it has settled.
    pub(crate) fn tick_chop(&mut self) {
        let Scene::Chopping(c) = &mut self.scene else { return };
        let ev = c.tick(crate::iso::chop::TICK_S);
        let done = c.done();
        if let Some(Event::Felled) = ev {
            self.chop_felled();
        }
        if done {
            self.scene = Scene::Overworld;
        }
    }

    /// The back cut is through: wood, xp, the stump on the map, counters.
    /// Same contract as the old chop: 2 stamina, 5 + level/3 xp.
    fn chop_felled(&mut self) {
        let Scene::Chopping(c) = &self.scene else { return };
        let base = c.final_yield();
        let species = c.tree.size;
        let yield_ = ((base as f32 * species * self.tal_mult(Stat::WoodYield)).round() as u32).max(1);
        self.spend_stamina(2.0);
        self.player.wood = self.player.wood.saturating_add(yield_);
        let lvl = self.skills.woodcutting_level();
        let xp = ((5 + (lvl as u64) / 3) as f32 * self.tal_mult(Stat::XpGain)) as u64;
        self.skills.woodcutting_xp += xp;
        let after = self.skills.woodcutting_level();
        self.show_xp_gain("Woodcutting", xp, self.skills.woodcutting_xp, after);
        self.narrator.say(format!("Timber! +{yield_} wood. (Stash: {})", self.player.wood));
        if after > lvl {
            self.narrator.say(format!("Woodcutting level up! Now level {after}."));
        }
        // Respawns in 10 real minutes; a stump stands there meanwhile.
        if let Some(anchor) = self.pending_chop_anchor.take() {
            self.world.chop_tree(anchor.0, anchor.1, 10 * 60);
        }
        self.stats.wood_chopped = self.stats.wood_chopped.saturating_add(yield_ as u64);
        self.stats.trees_felled = self.stats.trees_felled.saturating_add(1);
        self.quest_progress_silent("chop", "any");
        self.tal_event(crate::effects::Ev::Chop);
        let biome = self.current_biome;
        self.find_talisman(0.01, 0.0, biome, None, "Something falls out of the branches");
        if let Scene::Chopping(c) = &mut self.scene {
            c.granted = Some((yield_, xp));
        }
    }

    /// Wood this tree would give if felled now, before it is.
    fn chop_estimate(&self, c: &Chopping) -> u32 {
        ((c.final_yield() as f32 * c.tree.size * self.tal_mult(Stat::WoodYield)).round() as u32).max(1)
    }

    pub(crate) fn render_chopping(&self, frame: &mut Frame) {
        let Scene::Chopping(c) = &self.scene else { return };
        let c: &Chopping = c;
        let area = popup::open(frame, 104, 32);
        let title = format!(" woodcutting · {} ", c.tree.name());
        let block = crate::theme::panel_hint(title, " space swing · esc leave ");
        let inner = block.inner(area);
        frame.render_widget(block, area);
        if inner.width < 20 || inner.height < 8 {
            return;
        }
        let side_w = 30u16.min(inner.width / 3);
        let scene = Rect::new(inner.x, inner.y, inner.width - side_w - 1, inner.height);
        let side = Rect::new(scene.right() + 1, inner.y, side_w, inner.height);
        let meter_h = 4u16;
        let pic = Rect::new(scene.x, scene.y, scene.width, scene.height.saturating_sub(meter_h));
        let meter = Rect::new(scene.x, pic.bottom(), scene.width, meter_h.min(scene.height));

        // The picture.
        let snap = c.clone();
        let key = crate::iso::chop::scene_key(&snap);
        crate::kitty::request_panel(crate::kitty::Panel {
            x: pic.x,
            y: pic.y,
            cols: pic.width,
            rows: pic.height,
            key,
            draw: Box::new(move |px, w, h| crate::iso::chop::draw(&snap, w, h, px)),
        });
        // Cells under it are left to the image.
        let buf = frame.buffer_mut();
        for y in pic.top()..pic.bottom() {
            for x in pic.left()..pic.right() {
                buf[(x, y)].set_symbol(" ").set_style(Style::default());
            }
        }
        // Hit callout over the picture's top edge.
        if let Some((hit, at, _)) = c.last {
            let age = c.t - at;
            if age < 0.9 && c.phase == Phase::Cutting {
                let (txt, col) = match hit {
                    Hit::Perfect if c.streak >= 3 => (format!(" CLEAN BITE x{} ", c.streak), crate::theme::GOLD),
                    Hit::Perfect => (" CLEAN BITE ".to_string(), crate::theme::GOLD),
                    Hit::Good => (" bite ".to_string(), crate::theme::GREEN),
                    Hit::Glance => (" glanced off ".to_string(), crate::theme::RED),
                };
                let w = txt.chars().count() as u16;
                let x = pic.x + pic.width.saturating_sub(w) / 2;
                buf.set_string(x, pic.y, &txt, Style::default().fg(Color::Black).bg(col).add_modifier(Modifier::BOLD));
            }
        }
        let banner = match c.phase {
            Phase::Creak => Some((" *creeeak* ", crate::theme::ORANGE)),
            Phase::Falling => Some((" TIMBER! ", crate::theme::GOLD)),
            _ => None,
        };
        if let Some((txt, col)) = banner {
            let x = pic.x + pic.width.saturating_sub(txt.len() as u16) / 2;
            buf.set_string(x, pic.y, txt, Style::default().fg(Color::Black).bg(col).add_modifier(Modifier::BOLD));
        }

        render_meter(frame, meter, c);
        self.render_chop_side(frame, side, c);
    }

    fn render_chop_side(&self, frame: &mut Frame, r: Rect, c: &Chopping) {
        let lbl = |s: &str| Span::styled(format!("{s:<11}"), Style::default().fg(crate::theme::DIM));
        let val = |s: String| Span::styled(s, Style::default().fg(crate::theme::TEXT));
        let bar_w = r.width.saturating_sub(17).max(6) as usize;
        let bar = |f: f32, col: Color| -> Vec<Span<'static>> {
            let n = (f.clamp(0.0, 1.0) * bar_w as f32).round() as usize;
            vec![
                Span::styled("█".repeat(n), Style::default().fg(col)),
                Span::styled("░".repeat(bar_w - n), Style::default().fg(crate::theme::MUTE)),
                Span::styled(format!(" {:>3}%", (f * 100.0).round() as u32), Style::default().fg(crate::theme::DIM)),
            ]
        };
        let rule = || Line::styled("─".repeat(r.width as usize), Style::default().fg(crate::theme::BORDER));
        let to_rgb = |c: [f32; 3]| {
            let g = |v: f32| ((v * 1.6).powf(1.0 / 1.9).min(1.0) * 255.0) as u8;
            Color::Rgb(g(c[0]), g(c[1]), g(c[2]))
        };
        let t = &c.tree;
        let hard = t.hardness();
        let pips = ((hard - 0.4) / 0.85 * 5.0).round().clamp(1.0, 5.0) as usize;
        let mut lines = vec![
            Line::from(vec![
                Span::styled("■ ", Style::default().fg(to_rgb(t.leaf))),
                Span::styled(t.name().to_string(), Style::default().fg(crate::theme::TEXT).add_modifier(Modifier::BOLD)),
            ]),
            Line::from(vec![
                lbl("hardness"),
                Span::styled("■".repeat(pips), Style::default().fg(crate::theme::ORANGE)),
                Span::styled("■".repeat(5 - pips), Style::default().fg(crate::theme::MUTE)),
                val(format!(" {}", t.hardness_label())),
            ]),
            Line::from(vec![lbl("girth"), val(format!("{:.0} cm", 30.0 * t.girth() * 1.4))]),
            Line::from(vec![lbl("axe"), val(c.axe.name.to_string())]),
            rule(),
        ];
        let mut notch = vec![lbl("notch")];
        notch.extend(bar(c.face(), crate::theme::GOLD));
        lines.push(Line::from(notch));
        let mut back = vec![lbl("back cut")];
        back.extend(bar(c.back(), crate::theme::ORANGE));
        lines.push(Line::from(back));
        let left = match c.phase {
            Phase::Cutting if c.face() < 1.0 => "open the notch",
            Phase::Cutting => "cut toward the hinge",
            Phase::Creak => "it's going...",
            Phase::Falling => "TIMBER!",
            Phase::Down => "down",
        };
        lines.push(Line::from(vec![lbl("now"), val(left.to_string())]));
        if c.phase == Phase::Cutting {
            lines.push(Line::from(vec![lbl("bites left"), val(format!("~{} clean", c.bites_left()))]));
        }
        lines.push(rule());
        match c.granted {
            Some((wood, xp)) => {
                lines.push(Line::from(vec![
                    lbl("felled"),
                    Span::styled(format!("+{wood} wood"), Style::default().fg(crate::theme::GOLD).add_modifier(Modifier::BOLD)),
                ]));
                lines.push(Line::from(vec![
                    lbl(""),
                    Span::styled(format!("+{xp} woodcutting xp"), Style::default().fg(crate::theme::ACCENT)),
                ]));
            }
            None => {
                let est = self.chop_estimate(c);
                let clean = if c.glances == 0 { " (clean)".to_string() } else { format!(" (-{} glanced)", c.glances) };
                lines.push(Line::from(vec![lbl("yield"), val(format!("~{est} wood")), Span::styled(clean, Style::default().fg(crate::theme::MUTE))]));
            }
        }
        lines.push(Line::from(vec![
            lbl("swings"),
            val(format!("{} · ", c.swings)),
            Span::styled(format!("{} clean · ", c.perfects), Style::default().fg(crate::theme::GOLD)),
            Span::styled(format!("{} off", c.glances), Style::default().fg(crate::theme::RED)),
        ]));
        if c.streak >= 2 {
            lines.push(Line::from(vec![lbl("streak"), Span::styled(format!("x{}", c.streak), Style::default().fg(crate::theme::GOLD))]));
        }
        lines.push(rule());
        let xp = self.skills.woodcutting_xp;
        let lvl = self.skills.woodcutting_level();
        let lo = crate::stats::level_to_xp(lvl);
        let hi = crate::stats::level_to_xp(lvl + 1).max(lo + 1);
        lines.push(Line::from(vec![lbl("woodcut"), val(format!("level {lvl}"))]));
        let mut xpbar = vec![lbl("")];
        xpbar.extend(bar((xp - lo) as f32 / (hi - lo) as f32, crate::theme::ACCENT));
        lines.push(Line::from(xpbar));
        lines.push(Line::styled(format!("{:>11}{} / {} xp", "", xp - lo, hi - lo), Style::default().fg(crate::theme::MUTE)));
        if c.granted.is_none() {
            let gain = ((5 + (lvl as u64) / 3) as f32 * self.tal_mult(Stat::XpGain)) as u64;
            lines.push(Line::styled(format!("{:>11}+{gain} xp on felling", ""), Style::default().fg(crate::theme::DIM)));
        }
        lines.push(Line::styled(format!("{:>11}stamina {:.0}", "", self.stamina), Style::default().fg(crate::theme::MUTE)));
        frame.render_widget(Paragraph::new(lines), r);
    }
}

/// The swing meter under the picture: the bar with its sweet zone and
/// bright core, the needle, and where the last swing landed.
fn render_meter(frame: &mut Frame, r: Rect, c: &Chopping) {
    if r.height < 2 || r.width < 12 {
        return;
    }
    let buf = frame.buffer_mut();
    let w = r.width.saturating_sub(4) as usize;
    let x0 = r.x + 2;
    let cell = |i: usize| (i as f32 + 0.5) / w as f32;
    let needle = c.needle();
    let ni = ((needle * w as f32) as usize).min(w - 1);
    let live = c.phase == Phase::Cutting;
    let flash = c.last.filter(|l| c.t - l.1 < 0.5);
    for i in 0..w {
        let x = cell(i);
        let e = (x - c.zone).abs();
        let bg = if !live {
            Color::Rgb(30, 34, 40)
        } else if e <= c.core {
            Color::Rgb(250, 214, 92)
        } else if e <= c.half {
            Color::Rgb(116, 150, 72)
        } else {
            // Warms toward the top of the swing.
            let k = (x * 40.0) as u8;
            Color::Rgb(34 + k, 38 + k / 3, 44)
        };
        let st = Style::default().bg(bg);
        buf[(x0 + i as u16, r.y + 1)].set_symbol(" ").set_style(st);
    }
    // The needle: a marker above and a bright cell in the bar.
    if live {
        let nc = match flash {
            Some((Hit::Perfect, _, _)) => crate::theme::GOLD,
            Some((Hit::Good, _, _)) => crate::theme::GREEN,
            Some((Hit::Glance, _, _)) => crate::theme::RED,
            None => Color::White,
        };
        buf.set_string(x0 + ni as u16, r.y, "▼", Style::default().fg(nc).add_modifier(Modifier::BOLD));
        buf[(x0 + ni as u16, r.y + 1)].set_symbol("┃").set_style(Style::default().fg(Color::Black).bg(nc));
    }
    buf.set_string(r.x, r.y + 1, "◂", Style::default().fg(crate::theme::MUTE));
    buf.set_string(x0 + w as u16 + 1, r.y + 1, "▸", Style::default().fg(crate::theme::MUTE));
    if r.height >= 3 {
        let hint = match c.phase {
            Phase::Cutting if c.swing.is_some() => "...",
            Phase::Cutting => "space / f / click: swing   bright gold = clean bite   green = bite   grey = glance",
            Phase::Creak | Phase::Falling => "stand clear",
            Phase::Down => "space: done",
        };
        let x = r.x + r.width.saturating_sub(hint.chars().count() as u16) / 2;
        buf.set_string(x, r.y + 2, hint, Style::default().fg(crate::theme::DIM));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::menus_test::{app, draw, dump};

    /// Fells a tree through the app: wood and xp land once, the screen
    /// closes itself.
    #[test]
    fn chop_app_fells_and_grants_once() {
        let mut a = app();
        let (w0, x0) = (a.player.wood, a.skills.woodcutting_xp);
        let mut r = 3;
        a.scene = Scene::Chopping(Box::new(Chopping::new(1, &mut r)));
        let mut felled_at = None;
        for i in 0..2000 {
            let Scene::Chopping(c) = &mut a.scene else { break };
            if c.granted.is_some() && felled_at.is_none() {
                felled_at = Some(i);
                assert!(a_wood(c) > 0);
            }
            if c.ready() {
                let z = c.zone;
                c.needle_force(z);
                a.handle_chop_key(KeyCode::Char(' '));
            }
            a.tick_chop();
        }
        assert!(matches!(a.scene, Scene::Overworld));
        assert!(a.player.wood > w0);
        assert_eq!(a.skills.woodcutting_xp, x0 + 5);
        assert_eq!(a.stats.trees_felled, 1);
    }

    fn a_wood(c: &Chopping) -> u32 {
        c.granted.map_or(0, |g| g.0)
    }

    /// Esc mid-cut gives nothing.
    #[test]
    fn chop_leaving_early_gives_nothing() {
        let mut a = app();
        let w0 = a.player.wood;
        let mut r = 3;
        a.scene = Scene::Chopping(Box::new(Chopping::new(1, &mut r)));
        a.handle_chop_key(KeyCode::Char(' '));
        for _ in 0..20 {
            a.tick_chop();
        }
        a.handle_chop_key(KeyCode::Esc);
        assert!(matches!(a.scene, Scene::Overworld));
        assert_eq!(a.player.wood, w0);
    }

    /// The popup as text, and its picture as a PNG, mid-swing.
    /// `FISHCLI_CHOP_POPUP=/tmp/chop-popup.png cargo test --release chop_popup_still -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn chop_popup_still() {
        let out = std::env::var("FISHCLI_CHOP_POPUP").unwrap_or("/tmp/fishcli-chop-popup.png".into());
        let mut a = app();
        let mut r = 5;
        let mut c = Chopping::new(12, &mut r);
        c.cut = c.work * 0.3;
        let z = c.zone;
        c.needle_force(z);
        c.swing();
        a.scene = Scene::Chopping(Box::new(c));
        for _ in 0..7 {
            a.tick_chop();
        }
        let _ = crate::kitty::take_panel();
        let buf = draw(&mut a, 150, 46);
        println!("{}", dump(&buf));
        let p = crate::kitty::take_panel().expect("no panel requested");
        let (cw, ch) = crate::kitty::cell_px();
        let (w, h) = (p.cols as i32 * cw, p.rows as i32 * ch);
        let mut px = vec![0u8; (w * h * 4) as usize];
        let t0 = std::time::Instant::now();
        (p.draw)(&mut px, w, h);
        println!("panel {}x{} cells, {w}x{h} px, draw {:.1} ms", p.cols, p.rows, t0.elapsed().as_secs_f64() * 1000.0);
        let f = std::fs::File::create(&out).unwrap();
        let mut e = png::Encoder::new(std::io::BufWriter::new(f), w as u32, h as u32);
        e.set_color(png::ColorType::Rgba);
        e.set_depth(png::BitDepth::Eight);
        e.write_header().unwrap().write_image_data(&px).unwrap();
        println!("wrote {out}");
    }
}
