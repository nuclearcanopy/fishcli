//! App glue for mining an ore rock: opening the strike screen, keys,
//! ticking it, paying out, and drawing it (3D close-up in the kitty panel,
//! side panel in text). Rules in `mine_action`, picture in
//! `mine_action_art`.

use super::*;
use crate::mine_action::{self as act, Hit};
use ratatui::text::{Line, Span};

impl App {
    /// XP one mined vein of `ore` pays, with every multiplier.
    pub(crate) fn mining_xp_for(&self, ore: &crate::mining::OreDef) -> u64 {
        let base_weight: u64 = (ore.value / 20).max(2);
        let tackle_xp = 1.0 + self.player.tackle.sum_effect("xp_mult");
        let faceless_boost = if crate::mining::now_secs() < self.mining_boost_until { 1.25 } else { 1.0 };
        let weight = ((base_weight as f32)
            * self.skill_tree.global_xp_mult()
            * self.skill_tree.mining_xp_mult()
            * tackle_xp
            * faceless_boost
            * self.tal_mult(crate::effects::Stat::XpGain)) as u64;
        weight.max(1)
    }

    /// Step up to a ready vein the pickaxe can take.
    pub(crate) fn open_mining(&mut self, x: i32, y: i32, ore: &'static crate::mining::OreDef) {
        let dim = self.world.dim;
        let mut m = crate::mining::Mining::with(x, y, dim, ore, self.player.pickaxe_tier(), self.skills.mining_level());
        m.left = crate::mining::charges_left(&self.veins, (dim, x, y));
        m.xp = self.mining_xp_for(ore);
        // Ring perk letters and mine-speed talismans start the face part
        // cracked (they used to pre-type the ore's name).
        let n = ore.name.len() as f32;
        let quick = 1.0 - 1.0 / self.tal_mult(crate::effects::Stat::MineSpeed);
        let ring = self.player.gear.combined_perks().ore_prewrite_letters as f32 / n;
        m.act.head_start(quick + ring);
        self.scene = Scene::Mining(m);
    }

    pub(crate) fn handle_mining_key(&mut self, code: KeyCode) {
        let Scene::Mining(m) = &self.scene else { return };
        if m.act.done_at.is_some() {
            // The nugget is ours already; any key past the first beat
            // closes the screen.
            if code == KeyCode::Esc || m.act.t >= m.act.done_at.unwrap_or(0) + 6 {
                self.scene = Scene::Overworld;
            }
            return;
        }
        match code {
            KeyCode::Esc => self.scene = Scene::Overworld,
            KeyCode::Char(' ') | KeyCode::Enter | KeyCode::Char('f') | KeyCode::Char('j') => self.mining_strike(),
            _ => {}
        }
    }

    fn mining_strike(&mut self) {
        let Scene::Mining(m) = &self.scene else { return };
        if m.act.swinging() {
            return;
        }
        if self.stamina <= 0.0 && !self.skill_tree.stamina_second_wind() {
            self.narrator.say("Too tired to swing. Fish first.");
            self.scene = Scene::Overworld;
            return;
        }
        let Scene::Mining(m) = &mut self.scene else { return };
        let Some(hit) = m.act.strike() else { return };
        let done = m.act.done_at.is_some();
        // A good hit is a pick strike in the world too: chips fly there.
        if hit != Hit::Jar {
            crate::iso::mine_rock::strike(m.dim, m.x, m.y);
        }
        if hit == Hit::Jar {
            self.spend_stamina(act::JAR_STAMINA);
        }
        if done {
            self.spend_stamina(1.0);
            self.mining_payout();
        }
    }

    /// The vein gave: record it and pay ore, bonuses and XP.
    fn mining_payout(&mut self) {
        let Scene::Mining(m) = &self.scene else { return };
        let key = (m.dim, m.x, m.y);
        let ore = m.ore;
        let (count, gem, bonus) = (m.act.ore_count(), m.act.gem, m.act.bonus);
        crate::mining::record_mine(&mut self.veins, key);
        self.show_veins();
        let item = |name: &str| crate::item::Item {
            name: name.to_string(),
            category: crate::item::Category::Mineral,
            description: "Mined from a vein. A smith will weigh it for you.".to_string(),
        };
        for _ in 0..count {
            self.player.items.push(item(ore.name));
        }
        if let Some(g) = gem {
            self.player.items.push(item(g.name));
        }
        let weight = self.mining_xp_for(ore) * if bonus > 0 { 3 } else { 2 } / 2;
        let before = self.skills.mining_level();
        self.skills.mining_xp += weight;
        let after = self.skills.mining_level();
        self.show_xp_gain("Mining", weight, self.skills.mining_xp, after);
        if after > before {
            self.narrator.say(format!("Mining level up! Now level {after}."));
        }
        let mut line = if count > 1 {
            format!("Clean strikes! {count} {} come loose.", ore.name)
        } else {
            format!("You chip a {} loose.", ore.name)
        };
        if let Some(g) = gem {
            line.push_str(&format!(" A {} glints in the rubble.", g.name));
        }
        self.narrator.say(line);
        self.tal_event(crate::effects::Ev::Mine);
        self.find_talisman(0.01, 5.0, None, None, "Something glints in the rubble");
    }

    /// Camp-style hook in `tick`: the gauge runs, the pop runs out.
    pub(crate) fn tick_mining(&mut self) {
        let Scene::Mining(m) = &mut self.scene else { return };
        m.act.tick();
        if m.act.finished() {
            self.scene = Scene::Overworld;
        }
    }
}

fn rgb(c: Color) -> (u8, u8, u8) {
    match c {
        Color::Rgb(r, g, b) => (r, g, b),
        _ => (200, 200, 200),
    }
}

fn pick_name(tier: u32) -> &'static str {
    match tier {
        0 | 1 => "Miner's pickaxe",
        2 => "Copper pickaxe",
        3 => "Iron pickaxe",
        4 => "Silver pickaxe",
        _ => "Gold pickaxe",
    }
}

/// Side panel width in cells.
const SIDE: u16 = 32;

pub(super) fn render_mining(frame: &mut Frame, m: &crate::mining::Mining) {
    let a = &m.act;
    let area = popup::open(frame, 112, 34);
    let title = format!("mining · {}", m.ore.name);
    let block = crate::theme::screen(title, "space strike · esc leave");
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width < 20 || inner.height < 6 {
        return;
    }
    let side = SIDE.min(inner.width / 2);
    let art = Rect { x: inner.x, y: inner.y, width: inner.width - side - 1, height: inner.height };
    let panel = Rect { x: art.right() + 1, y: inner.y, width: side, height: inner.height };

    // The close-up.
    let scene = crate::mine_action_art::Scene {
        seed: a.seed,
        ore: rgb(m.ore.color),
        gem: act::is_gem(m.ore),
        pick_tier: a.pick_tier,
        t: a.t,
        frac: a.frac(),
        marker: a.marker,
        crack: a.crack,
        window: a.window,
        core: a.core,
        blows: a.blows.clone(),
        done_at: a.done_at,
        bonus_gem: a.gem.map(|g| rgb(g.color)),
        bonus_ore: a.bonus > 0,
    };
    crate::kitty::request_panel(crate::kitty::Panel {
        x: art.x,
        y: art.y,
        cols: art.width,
        rows: art.height,
        key: scene.key(),
        draw: Box::new(move |px, w, h| crate::mine_action_art::draw(&scene, w, h, px)),
    });
    // Blank cells over the picture so text from the world does not show.
    let buf = frame.buffer_mut();
    for y in art.y..art.bottom() {
        for x in art.x..art.right() {
            buf[(x, y)].set_char(' ').set_style(Style::default());
        }
    }
    // A word on the last blow, over the picture's top.
    let word = match (a.done_at, a.blows.last()) {
        (Some(_), _) => {
            let mut s = format!("+{} {}", a.ore_count(), m.ore.name);
            if let Some(g) = a.gem {
                s.push_str(&format!("  +1 {}", g.name));
            }
            Some((s, m.ore.color))
        }
        (None, Some(b)) if a.t - b.tick < 14 => Some(match b.hit {
            Hit::Perfect => ("PERFECT".to_string(), Color::Rgb(255, 225, 140)),
            Hit::Good => ("crack".to_string(), Color::Rgb(220, 190, 150)),
            Hit::Jar => ("jarred".to_string(), Color::Rgb(200, 110, 100)),
        }),
        _ => None,
    };
    if let Some((s, c)) = word {
        let x = art.x + art.width.saturating_sub(s.chars().count() as u16) / 2;
        buf.set_stringn(x, art.y + 1, &s, art.width as usize, Style::default().fg(c).add_modifier(Modifier::BOLD));
    }

    // Side panel.
    let w = side as usize;
    let dim = Style::default().fg(crate::theme::MUTE);
    let val = |s: String, c: Color| Span::styled(s, Style::default().fg(c).add_modifier(Modifier::BOLD));
    let hard = act::hardness_name(m.ore.tier);
    let mut lines: Vec<Line> = vec![
        crate::theme::section("ore"),
        Line::from(vec![Span::raw("  "), val(m.ore.name.to_uppercase(), m.ore.color), Span::styled(format!("  tier {}", m.ore.tier), dim)]),
        crate::theme::kv("hardness", val(hard.into(), crate::theme::gauge_color(1.0 - m.ore.tier as f32 / 5.0)), w),
        crate::theme::kv("value", val(format!("{}v", m.ore.value), Color::Rgb(230, 200, 90)), w),
        Line::from(""),
        crate::theme::section("vein"),
    ];
    let pips: String = (0..crate::mining::MAX_CHARGES).map(|i| if i < m.left { '◆' } else { '◇' }).collect();
    lines.push(crate::theme::kv("richness", val(pips, m.ore.color), w));
    lines.push(crate::theme::kv("remaining", val(format!("{} of {}", m.left, crate::mining::MAX_CHARGES), Color::Gray), w));
    let mut bar = vec![Span::raw("  "), Span::styled("depth ", dim)];
    bar.extend(crate::theme::meter(a.frac(), w.saturating_sub(10), m.ore.color));
    lines.push(Line::from(bar));
    lines.push(Line::from(""));
    lines.push(crate::theme::section("yield"));
    lines.push(crate::theme::kv("expected", val(format!("{} {}", a.ore_count(), m.ore.name), m.ore.color), w));
    let more = act::BONUS_PERFECTS.saturating_sub(a.perfects);
    let bonus = if a.bonus > 0 || more == 0 { "+1 earned".to_string() } else { format!("{more} perfect to go") };
    lines.push(crate::theme::kv("bonus ore", val(bonus, Color::Rgb(255, 225, 140)), w));
    lines.push(crate::theme::kv("gem chance", val(format!("{:.0}%/perfect", act::GEM_CHANCE * 100.0), Color::Rgb(180, 160, 220)), w));
    lines.push(crate::theme::kv("xp", val(format!("~{}", m.xp), Color::LightGreen), w));
    lines.push(Line::from(""));
    lines.push(crate::theme::section("tool"));
    lines.push(crate::theme::kv(pick_name(a.pick_tier), val(format!("T{}", a.pick_tier), Color::Gray), w));
    lines.push(crate::theme::kv("mining lvl", val(a.level.to_string(), Color::Gray), w));
    lines.push(crate::theme::kv("window", val(format!("{:.0}%", a.window * 200.0), Color::Gray), w));
    lines.push(crate::theme::kv("swing", val(format!("{:.2}/s", a.speed), Color::Gray), w));
    lines.push(Line::from(""));
    lines.push(crate::theme::section("strikes"));
    lines.push(Line::from(vec![
        Span::raw("  "),
        val(format!("{} perfect", a.perfects), Color::Rgb(255, 225, 140)),
        Span::styled("  ", dim),
        val(format!("{} jarred", a.jars), Color::Rgb(200, 110, 100)),
    ]));
    if a.combo > 1 {
        lines.push(Line::from(vec![Span::raw("  "), val(format!("streak x{}", a.combo), Color::Rgb(240, 170, 90))]));
    }
    let used = lines.len() as u16;
    if panel.height > used + 2 {
        for _ in 0..panel.height - used - 2 {
            lines.push(Line::from(""));
        }
        let hint = if a.done_at.is_some() {
            Line::from(vec![crate::theme::key("any"), Span::styled(" close", dim)])
        } else {
            Line::from(vec![crate::theme::key("space"), Span::styled(" strike on the glow  ", dim), crate::theme::key("esc")])
        };
        lines.push(hint);
    }
    frame.render_widget(Paragraph::new(lines), panel);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mine_action::SWING_TICKS;

    fn app_at_rock() -> (App, i32, i32) {
        let mut a = App::fresh();
        a.scene = Scene::Overworld;
        a.world.dim = crate::world::Dimension::Mines;
        a.player.has_pickaxe = true;
        for r in 1..200i32 {
            for x in -r..=r {
                for y in [-r, r] {
                    if a.world.get(x, y) == Tile::OreRock
                        && crate::mining::ore_at_vein(x, y, a.world.dim, a.world.seed).min_pickaxe_tier == 1
                    {
                        (a.player.x, a.player.y) = (x - 1, y);
                        a.player.facing = (1, 0);
                        return (a, x, y);
                    }
                }
            }
        }
        panic!("no ore rock");
    }

    fn strike(a: &mut App, off: f32) {
        if let Scene::Mining(m) = &mut a.scene {
            m.act.aim(off);
        }
        a.handle_mining_key(KeyCode::Char(' '));
        for _ in 0..SWING_TICKS {
            a.tick_mining();
        }
    }

    fn depth(a: &App) -> f32 {
        match &a.scene {
            Scene::Mining(m) => m.act.depth,
            _ => -1.0,
        }
    }

    #[test]
    fn mining_good_hits_progress_and_jars_cost_stamina() {
        let (mut a, _, _) = app_at_rock();
        a.interact_facing();
        assert!(matches!(a.scene, Scene::Mining(_)), "rock opened the strike screen");
        let d0 = depth(&a);
        strike(&mut a, 0.0);
        assert!(depth(&a) > d0);
        let (d1, s1) = (depth(&a), a.stamina);
        if let Scene::Mining(m) = &mut a.scene {
            m.act.crack = 0.9;
            m.act.marker = 0.1;
        }
        a.handle_mining_key(KeyCode::Char(' '));
        assert_eq!(depth(&a), d1);
        assert!(a.stamina < s1);
    }

    #[test]
    fn mining_completion_yields_the_ore() {
        let (mut a, x, y) = app_at_rock();
        let ore = crate::mining::ore_at_vein(x, y, a.world.dim, a.world.seed);
        let have = |a: &App| a.player.items.iter().filter(|i| i.name == ore.name).count();
        let before = (have(&a), a.skills.mining_xp);
        a.interact_facing();
        for _ in 0..30 {
            if matches!(&a.scene, Scene::Mining(m) if m.act.done_at.is_some()) {
                break;
            }
            let w = match &a.scene {
                Scene::Mining(m) => m.act.window,
                _ => 0.0,
            };
            strike(&mut a, 0.6 * w);
        }
        assert!(have(&a) > before.0, "ore in the pack");
        assert!(a.skills.mining_xp > before.1);
        assert_eq!(crate::mining::charges_left(&a.veins, (a.world.dim, x, y)), crate::mining::MAX_CHARGES - 1);
        // The pop plays, then the screen closes by itself.
        for _ in 0..crate::mine_action::POP_TICKS + 2 {
            a.tick_mining();
        }
        assert!(matches!(a.scene, Scene::Overworld));
    }

    #[test]
    fn mining_depleted_rocks_refuse() {
        let (mut a, x, y) = app_at_rock();
        for _ in 0..crate::mining::MAX_CHARGES {
            crate::mining::record_mine(&mut a.veins, (a.world.dim, x, y));
        }
        a.interact_facing();
        assert!(matches!(a.scene, Scene::Overworld), "a resting vein will not open");
    }

    #[test]
    fn mining_screen_draws_panel_and_side() {
        let (mut a, _, _) = app_at_rock();
        a.interact_facing();
        let buf = crate::app::menus_test::draw(&mut a, 150, 49);
        let text: String = buf.content().iter().map(|c| c.symbol()).collect();
        for w in ["ORE", "VEIN", "YIELD", "TOOL", "hardness", "richness"] {
            assert!(text.contains(w), "{w}");
        }
    }

    /// `FISHCLI_MINE_STILL=/tmp/m.png FISHCLI_MINE_AT=mid cargo test mining_still -- --ignored`
    /// AT: idle, mid (mid-swing), impact, cracked, pop.
    #[test]
    #[ignore]
    fn mining_still() {
        let out = std::env::var("FISHCLI_MINE_STILL").unwrap_or("/tmp/fishcli-mine.png".into());
        let at = std::env::var("FISHCLI_MINE_AT").unwrap_or("mid".into());
        let ore = std::env::var("FISHCLI_MINE_ORE").unwrap_or("gold".into());
        let ore = crate::mining::ore_by_name(&ore).unwrap();
        let mut a = crate::app::menus_test::app();
        let mut m = crate::mining::Mining::with(11, 4, a.world.dim, ore, ore.min_pickaxe_tier, 20);
        let s = &mut m.act;
        for _ in 0..13 {
            s.tick();
        }
        let hits = match at.as_str() {
            "idle" => 0,
            "cracked" | "pop" => 3,
            _ => 2,
        };
        for k in 0..hits {
            s.aim(if k == 1 { 0.0 } else { s.window * 0.7 });
            s.strike();
            for _ in 0..SWING_TICKS + 9 {
                s.tick();
            }
        }
        match at.as_str() {
            "mid" => {
                s.aim(0.0);
                s.strike();
                s.tick();
            }
            "impact" => {
                s.aim(0.0);
                s.strike();
                for _ in 0..crate::mine_action::IMPACT_TICK + 1 {
                    s.tick();
                }
            }
            "pop" => {
                while s.done_at.is_none() {
                    s.aim(0.0);
                    s.strike();
                    for _ in 0..SWING_TICKS {
                        s.tick();
                    }
                }
                for _ in 0..14 {
                    s.tick();
                }
            }
            _ => {}
        }
        a.scene = Scene::Mining(m);
        let _ = crate::kitty::take_panel();
        let _ = crate::app::menus_test::draw(&mut a, 150, 49);
        let p = crate::kitty::take_panel().expect("no panel requested");
        let (cw, ch) = (10, 21);
        let (w, h) = (p.cols as i32 * cw, p.rows as i32 * ch);
        let mut px = vec![0u8; (w * h * 4) as usize];
        let t0 = std::time::Instant::now();
        (p.draw)(&mut px, w, h);
        println!("first draw (bake handed to a worker) {:.1} ms", t0.elapsed().as_secs_f64() * 1000.0);
        while crate::mine_action_art::baking() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        println!("bake (base and layer, on the worker) {:.1} ms", *crate::mine_action_art::BAKE_MS.lock().unwrap());
        let Scene::Mining(m) = &a.scene else { unreachable!() };
        let _ = m;
        // Frame cost with the base cached: redraw the same panel 20 times.
        let mut best = f64::MAX;
        for _ in 0..20 {
            let _ = crate::app::menus_test::draw(&mut a, 150, 49);
            let p = crate::kitty::take_panel().unwrap();
            let t0 = std::time::Instant::now();
            (p.draw)(&mut px, w, h);
            best = best.min(t0.elapsed().as_secs_f64() * 1000.0);
        }
        println!("frame {best:.1} ms best of 20 at {w}x{h} (layer cached)");
        println!("phases {:?}", crate::mine_action_art::PROF.lock().unwrap());
        // One core, so the figure means something on a busy machine.
        let pool = rayon::ThreadPoolBuilder::new().num_threads(1).build().unwrap();
        let mut one = f64::MAX;
        for _ in 0..5 {
            let _ = crate::app::menus_test::draw(&mut a, 150, 49);
            let p = crate::kitty::take_panel().unwrap();
            let t0 = std::time::Instant::now();
            pool.install(|| (p.draw)(&mut px, w, h));
            one = one.min(t0.elapsed().as_secs_f64() * 1000.0);
        }
        println!("frame {one:.1} ms best of 5 on one thread; phases {:?}", crate::mine_action_art::PROF.lock().unwrap());
        let f = std::fs::File::create(&out).unwrap();
        let mut e = png::Encoder::new(std::io::BufWriter::new(f), w as u32, h as u32);
        e.set_color(png::ColorType::Rgba);
        e.set_depth(png::BitDepth::Eight);
        e.write_header().unwrap().write_image_data(&px).unwrap();
        println!("wrote {out} {w}x{h}");
    }
}
