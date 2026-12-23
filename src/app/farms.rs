//! App glue for the farms: the farm clock, the crop store menu, the
//! weekly fee round and what a farmer says. The farms themselves are
//! `crate::farms`; the only saved state is `App::farm_ledger`.

use super::*;
use crate::farms::ledger::{self, Refuse, MAX_MEMBERSHIPS};
use crate::farms::life::{self, Act, DAY};
use crate::farms::Farm;
use crate::wayfarer::Walker;
use std::sync::Arc;

/// One row of the store menu.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum StoreRow {
    Join,
    Pay,
    Cancel,
    Item(&'static str),
}

impl App {
    /// Game minutes since play began, unrounded so the farmers walk
    /// smoothly between whole seconds.
    pub(crate) fn farm_clock(&self) -> f64 {
        (self.saved_play_secs as f64 + self.session_start.elapsed().as_secs_f64()) / 6.0
    }

    /// What grows on a farm tile, its stage and when it ripens. None off
    /// the fields.
    pub(crate) fn crop_describe(&self, x: i32, y: i32) -> Option<String> {
        use crate::farms::life::{self, Stage};
        if self.world.dim != crate::world::Dimension::Surface || self.world.get_cached(x, y) != crate::world::Tile::Field {
            return None;
        }
        let seed = self.world.seed;
        let farm = crate::farms::farm_at(x, y, seed)?;
        let (fi, f) = farm.field_at(x, y)?;
        let t = self.farm_clock();
        let day = (t / life::DAY).floor() as i64;
        let cy = life::cycle(&farm, f, day);
        let Some(i) = f.index_of(x, y) else {
            let what = cy.crop.map(|c| c.name.to_lowercase()).unwrap_or_else(|| "fallow".into());
            return Some(format!("A scarecrow minding the {what} of {} farm.", farm.name()));
        };
        let lk = life::look(&farm, fi, i, t, seed);
        let name = |c: Option<&crate::crops::Crop>| c.map(|c| c.name).unwrap_or("crop");
        let kind = lk.crop.map(|c| format!(" ({:?})", c.family).to_lowercase()).unwrap_or_default();
        let ripe_in = cy.harvest_day().map(|h| h - day).filter(|&d| d > 0).map(|d| {
            if d == 1 { " Ripe tomorrow.".to_string() } else { format!(" Ripe in about {d} days.") }
        });
        let ripe_in = ripe_in.unwrap_or_default();
        let mut s = match lk.stage {
            Stage::Fallow(g) => format!("Fallow ground resting, clover {:.0}% grown in.", g * 100.0),
            Stage::Stubble => format!("Stubble left from the {}.", name(lk.crop).to_lowercase()),
            Stage::Manured => "Muck spread, waiting for the plough.".into(),
            Stage::Ploughed => "Fresh furrows, ploughed for the next crop.".into(),
            Stage::Harrowed => "Raked fine, ready for seed.".into(),
            Stage::Sown => format!("{}{kind} sown, nothing up yet.{ripe_in}", name(lk.crop)),
            Stage::Growing(p) => format!("{}{kind}, {:.0}% grown.{ripe_in}", name(lk.crop), p * 100.0),
            Stage::Ripe => format!("{}{kind}, ripe. {}", name(lk.crop), lk.crop.map(|c| c.blurb).unwrap_or("")),
            Stage::Cut { stook: true } => format!("Mown {}, a stook drying.", name(lk.crop).to_lowercase()),
            Stage::Cut { stook: false } => format!("Mown {}.", name(lk.crop).to_lowercase()),
        };
        if lk.paddy {
            s.push_str(" A flooded paddy.");
        }
        if lk.wet > 0.5 {
            s.push_str(" Freshly watered.");
        }
        if lk.weeds > 0.3 {
            s.push_str(" Weeds coming through.");
        }
        s.push_str(&format!(" ({} farm)", farm.name()));
        Some(s)
    }

    fn farm_by_town(&self, town: (i32, i32)) -> Option<Arc<Farm>> {
        crate::farmers::farms_round((self.player.x, self.player.y), self.world.seed).into_iter().find(|f| f.town == town)
    }

    /// The store whose counter is at `(x, y)`.
    pub(crate) fn open_crop_store(&mut self, x: i32, y: i32) {
        let Some(f) = crate::farms::farm_at(x, y, self.world.seed) else { return };
        let week = ledger::week_of(self.farm_clock());
        let t = ledger::terms(&f);
        let fee = self.farm_ledger.fee(&f);
        let line = match self.farm_ledger.member(f.town) {
            Some(_) => match self.farm_ledger.left(&f, week) {
                Ok(n) => format!("{} crop store. Your share this week: {n} of {} left.", f.name(), t.allowance),
                Err(_) => format!("{} crop store. This week's {fee} valu is owed.", f.name()),
            },
            None => format!("{} crop store. Members pay {fee} valu a week for {} units of the harvest.", f.name(), t.allowance),
        };
        self.narrator.say(line);
        self.scene = Scene::CropStore { town: f.town, cursor: 0 };
        self.mode = Mode::Insert;
    }

    pub(crate) fn store_rows(&self, f: &Farm) -> Vec<StoreRow> {
        let mut v = Vec::new();
        match self.farm_ledger.member(f.town) {
            None => v.push(StoreRow::Join),
            Some(_) => {
                v.push(StoreRow::Pay);
                v.push(StoreRow::Cancel);
            }
        }
        let stock = ledger::stock(f, &self.farm_ledger, self.farm_clock(), self.world.seed);
        for id in crate::crops::item_ids() {
            let have = stock.iter().find(|s| s.0 == id).map(|s| s.1).unwrap_or(0);
            if have > 0 || self.player.bait.count(&crate::crops::bait_id(id)) > 0 {
                v.push(StoreRow::Item(id));
            }
        }
        v
    }

    pub(crate) fn handle_crop_store_key(&mut self, code: KeyCode) {
        let Scene::CropStore { town, cursor } = self.scene else { return };
        let Some(f) = self.farm_by_town(town) else {
            self.scene = Scene::Overworld;
            return;
        };
        let rows = self.store_rows(&f);
        let n = rows.len();
        let set = |app: &mut App, c: usize| {
            if let Scene::CropStore { cursor, .. } = &mut app.scene {
                *cursor = c;
            }
        };
        let row = rows.get(cursor.min(n.saturating_sub(1))).copied();
        match code {
            KeyCode::Esc | KeyCode::Char('q') => self.scene = Scene::Overworld,
            KeyCode::Char('j') | KeyCode::Down => set(self, (cursor + 1).min(n.saturating_sub(1))),
            KeyCode::Char('k') | KeyCode::Up => set(self, cursor.saturating_sub(1)),
            KeyCode::Enter | KeyCode::Char(' ') => match row {
                Some(StoreRow::Join) => self.store_join(&f),
                Some(StoreRow::Pay) => self.store_pay(&f),
                Some(StoreRow::Cancel) => {
                    if self.farm_ledger.cancel(f.town) {
                        self.narrator.say(format!("You give up your share of {}'s harvest. No refund for the week.", f.name()));
                        set(self, 0);
                    }
                }
                Some(StoreRow::Item(id)) => self.store_take(&f, id, 1),
                None => {}
            },
            KeyCode::Char('t') => {
                if let Some(StoreRow::Item(id)) = row {
                    self.store_take(&f, id, 10);
                }
            }
            KeyCode::Char('s') | KeyCode::Char('S') => {
                if let Some(StoreRow::Item(id)) = row {
                    let all = code == KeyCode::Char('S');
                    self.store_sell(id, all);
                }
            }
            _ => {}
        }
        // Keep the cursor on the list as rows come and go.
        let n2 = self.store_rows(&f).len();
        if let Scene::CropStore { cursor, .. } = &mut self.scene {
            *cursor = (*cursor).min(n2.saturating_sub(1));
        }
    }

    fn store_join(&mut self, f: &Farm) {
        let week = ledger::week_of(self.farm_clock());
        match self.farm_ledger.join(f, week, &mut self.player.valu) {
            Ok(fee) => self.narrator.say(format!(
                "You pay {fee} valu and join {}'s store ({}/{MAX_MEMBERSHIPS} memberships). The fee falls due each week.",
                f.name(),
                self.farm_ledger.members.len()
            )),
            Err(e) => self.narrator.say(refusal(e, f)),
        }
    }

    fn store_pay(&mut self, f: &Farm) {
        let week = ledger::week_of(self.farm_clock());
        match self.farm_ledger.pay(f, week, &mut self.player.valu) {
            Ok(fee) => {
                let through = self.farm_ledger.member(f.town).map(|m| m.paid_through).unwrap_or(week);
                let what = if through > week { "next week" } else { "this week" };
                self.narrator.say(format!("You pay {fee} valu for {what} at {}.", f.name()));
            }
            Err(e) => self.narrator.say(refusal(e, f)),
        }
    }

    fn store_take(&mut self, f: &Farm, id: &'static str, want: u32) {
        let now = self.farm_clock();
        let stock = ledger::stock(f, &self.farm_ledger, now, self.world.seed);
        let have = stock.iter().find(|s| s.0 == id).map(|s| s.1).unwrap_or(0);
        match self.farm_ledger.take(f, id, want, now, have) {
            Ok(got) => {
                self.player.bait.add(&crate::crops::bait_id(id), got);
                let left = self.farm_ledger.left(f, ledger::week_of(now)).unwrap_or(0);
                self.narrator.say(format!("You take {got} {} ({left} left of this week's share).", crate::crops::item_name(id).to_lowercase()));
            }
            Err(e) => self.narrator.say(refusal(e, f)),
        }
    }

    /// The store buys produce back at its sale value, from anybody.
    fn store_sell(&mut self, id: &'static str, all: bool) {
        let bid = crate::crops::bait_id(id);
        let own = self.player.bait.count(&bid);
        if own == 0 {
            self.narrator.say("You have none of that to sell.");
            return;
        }
        let n = if all { own } else { 1 };
        if let Some(s) = self.player.bait.stock.get_mut(&bid) {
            *s -= n;
        }
        if self.player.bait.count(&bid) == 0 && self.player.bait.active.as_deref() == Some(bid.as_str()) {
            self.player.bait.active = None;
        }
        let v = crate::crops::item_value(id) * n as u64;
        self.player.valu += v;
        self.narrator.say(format!("Sold {n} {} for {v} valu.", crate::crops::item_name(id).to_lowercase()));
    }

    /// Once per game week: memberships left unpaid through a whole week
    /// lapse, and what falls due is announced.
    pub(crate) fn tick_farm_ledger(&mut self) {
        let week = ledger::week_of(self.farm_clock());
        if self.farm_ledger.noticed_week == week {
            return;
        }
        let first = self.farm_ledger.noticed_week == 0 && week > 0 && self.farm_ledger.members.is_empty();
        self.farm_ledger.noticed_week = week;
        if first {
            return;
        }
        for name in self.farm_ledger.lapse(week) {
            self.narrator.say(format!("Your membership of {name}'s crop store has lapsed: the week went unpaid."));
        }
        let due: Vec<String> = self.farm_ledger.due(week).iter().map(|m| m.name.clone()).collect();
        if !due.is_empty() {
            self.narrator.say(format!("A new week: fees are due at {} before it ends.", due.join(", ")));
        }
    }

    /// Plain talk with a farmer: he stops for a word in the dialogue
    /// box, and asked about the work says what he is at, the weather and
    /// the crop.
    pub(crate) fn talk_farmer(&mut self, w: Walker) {
        self.stats.npcs_talked += 1;
        if crate::farmers::farm_of(&self.world, &w).is_none() {
            self.narrator.say("The farmer nods and gets on.");
            return;
        }
        let npc = crate::wayfarer::Kind::Farmer.npc();
        let hello = "The farmer stops and leans on his tool.".to_string();
        self.talk_line(npc, "Farmer", "farmer", hello, super::dialogue::LineAct::Farmer(w));
        self.quest_progress("talk", &npc.id);
    }

    /// What a farmer says he is at now.
    pub(crate) fn farmer_says(&self, w: &Walker) -> String {
        match crate::farmers::farm_of(&self.world, w) {
            Some((f, k)) => farmer_line(&f, k, self.farm_clock(), self.world.seed),
            None => "The farmer nods and gets on.".to_string(),
        }
    }
}

fn refusal(e: Refuse, f: &Farm) -> String {
    match e {
        Refuse::Full => format!("You already hold {MAX_MEMBERSHIPS} memberships. Cancel one before joining {}.", f.name()),
        Refuse::Broke(fee) => format!("The week costs {fee} valu. You are short."),
        Refuse::NotMember => format!("Only members take from {}'s store. Join first.", f.name()),
        Refuse::Unpaid => "This week is not paid for yet.".to_string(),
        Refuse::NoneLeft => "You have taken your whole share for this week.".to_string(),
        Refuse::Empty => "The store has none of that just now.".to_string(),
        Refuse::AheadAlready => "You are paid up for this week and the next.".to_string(),
    }
}

/// What farmer `k` says at minute `t`: the job in hand, the sky and the
/// field he is in, out of the same schedule that moves him.
pub(crate) fn farmer_line(f: &Farm, k: u8, t: f64, seed: u32) -> String {
    let day = (t / DAY).floor() as i64;
    let plan = life::day_plan(f, day, seed);
    let pose = life::farmer_at(f, k, t, seed);
    let act = pose.map(|p| p.act).unwrap_or(Act::None);
    let crop = pose
        .and_then(|p| f.field_at(p.tile.0, p.tile.1))
        .and_then(|(_, fld)| life::cycle(f, fld, day).crop)
        .or_else(|| (0..f.fields.len()).find_map(|i| life::cycle(f, &f.fields[i], day).crop.filter(|_| f.fields[i].farmer == k)));
    let cname = crop.map(|c| c.name.to_lowercase()).unwrap_or_else(|| "clover".into());
    let job = match act {
        Act::Plough => format!("\"Ox and I are turning this over for the {cname}. Mind the furrow.\""),
        Act::Harrow => "\"Harrowing. Breaks the clods so the seed has a bed.\"".to_string(),
        Act::Manure => "\"Muck from the heap. Smells of money, my father said.\"".to_string(),
        Act::Broadcast => format!("\"Sowing {cname} by hand. Even swings, or it comes up in clumps.\""),
        Act::Plant => format!("\"Setting {cname} in the rows, a hand apart.\""),
        Act::Poles => "\"Poles first, then the beans can climb.\"".to_string(),
        Act::Water | Act::Fill => format!("\"The {cname} wants water. Twelve rows to a can, then back to the butt.\""),
        Act::Hoe => "\"Weeds come up faster than anything I plant.\"".to_string(),
        Act::Scythe | Act::Stook => format!("\"Getting the {cname} in while it's dry. Sheaves, then stooks.\""),
        Act::Dig => format!("\"Lifting {cname}. Careful with the spade or you halve them.\""),
        Act::Pick | Act::Cut | Act::Pull => format!("\"Picking {cname}. Basket's nearly full.\""),
        Act::Cart | Act::Deposit => "\"Off to the store with this lot. The town eats tonight.\"".to_string(),
        Act::Thresh => "\"Flailing the grain off the straw. Hard on the shoulders.\"".to_string(),
        Act::Feed => "\"Hens, then the cow, then the ox. In that order or there's a riot.\"".to_string(),
        Act::Shoo => "\"Get off it! Birds. The scarecrow only fools the young ones.\"".to_string(),
        Act::Mend => "\"Fence wants mending again. Something keeps leaning on it.\"".to_string(),
        Act::Rest => "\"Bread, cheese and ten minutes in the shade. Then back at it.\"".to_string(),
        Act::Fetch => "\"Just getting the right tool off the rack.\"".to_string(),
        Act::Walk | Act::None => format!("\"Keeping an eye on the {cname}.\""),
    };
    let sky = if plan.storm {
        " He squints up. \"Storm coming. I'll not be out long.\""
    } else if plan.rain > 0.3 {
        " \"Rain does the watering today, at least.\""
    } else {
        ""
    };
    format!("The farmer tips back his straw hat. {job}{sky}")
}

/// The store menu, in the bait shop's style.
pub(crate) fn render_crop_store(frame: &mut Frame, app: &App, town: (i32, i32), cursor: usize) {
    use ratatui::text::{Line, Span};
    use ratatui::widgets::Paragraph;
    let Some(f) = app.farm_by_town(town) else { return };
    let now = app.farm_clock();
    let week = ledger::week_of(now);
    let led = &app.farm_ledger;
    let title = format!(
        " {} crop store  j/k pick  enter use/take 1  t take 10  s/S sell  q close  |  {} valu ",
        f.name(),
        app.player.valu
    );
    let mut lines: Vec<Line> = Vec::new();
    let mute = Style::default().fg(crate::theme::MUTE);
    let terms = ledger::terms(&f);
    let fee = led.fee(&f);
    let days_left = ledger::week_left(now) / DAY;
    lines.push(Line::from(Span::styled(
        format!("  Memberships {}/{MAX_MEMBERSHIPS}.  Week ends in {:.1} days.", led.members.len(), days_left),
        Style::default().fg(Color::LightGreen),
    )));
    match led.member(f.town) {
        Some(m) => {
            let state = if m.paid_through > week {
                "paid through next week".to_string()
            } else if m.paid_through == week {
                format!("paid this week; next {fee} valu due in {:.1} days", days_left)
            } else {
                format!("{fee} valu owed this week, or it lapses")
            };
            let left = led.left(&f, week).map(|n| format!("{n} of {} left", terms.allowance)).unwrap_or_else(|_| "none until paid".into());
            lines.push(Line::from(Span::styled(format!("  Member: {state}.  Share: {left}."), Style::default().fg(crate::theme::TEXT))));
        }
        None => lines.push(Line::from(Span::styled(
            format!("  Not a member. {fee} valu a week for {} units of whatever is in store.", terms.allowance),
            Style::default().fg(crate::theme::TEXT),
        ))),
    }
    for m in &led.members {
        if m.town == f.town {
            continue;
        }
        let owe = if m.paid_through < week { "  (fee owed)" } else { "" };
        lines.push(Line::from(Span::styled(format!("    also: {}{owe}", m.name), mute)));
    }
    lines.push(Line::from(""));
    let stock = ledger::stock(&f, led, now, app.world.seed);
    for (i, row) in app.store_rows(&f).iter().enumerate() {
        let selected = i == cursor;
        let prefix = if selected { "\u{258c} " } else { "  " };
        let style = if selected { crate::theme::sel_row() } else { Style::default().fg(crate::theme::TEXT) };
        let text = match *row {
            StoreRow::Join if led.members.len() >= MAX_MEMBERSHIPS => format!("{prefix}Join  (you hold {MAX_MEMBERSHIPS}: cancel one first)"),
            StoreRow::Join => format!("{prefix}Join for {fee} valu a week"),
            StoreRow::Pay => format!("{prefix}Pay a week: {fee} valu"),
            StoreRow::Cancel => format!("{prefix}Cancel membership"),
            StoreRow::Item(id) => {
                let have = stock.iter().find(|s| s.0 == id).map(|s| s.1).unwrap_or(0);
                let own = app.player.bait.count(&crate::crops::bait_id(id));
                format!("{prefix}{:<11} in store {have:>3}   you carry {own:>3}   sells {}$V", crate::crops::item_name(id), crate::crops::item_value(id))
            }
        };
        lines.push(Line::from(Span::styled(text, style)));
        if selected {
            if let StoreRow::Item(id) = *row {
                lines.push(Line::from(Span::styled(format!("    {}", crate::crops::item_blurb(id)), mute)));
            }
        }
    }
    let area = super::popup::open(frame, 116, super::popup::tall(lines.len(), 2).max(22));
    let block = crate::theme::panel(title);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let (inner, card) = super::preview::split(inner);
    if let (Some(c), Some(StoreRow::Item(id))) = (card, app.store_rows(&f).get(cursor).copied()) {
        let have = stock.iter().find(|s| s.0 == id).map(|s| s.1).unwrap_or(0);
        let own = app.player.bait.count(&crate::crops::bait_id(id));
        let name = crate::crops::item_name(id);
        let mut body = vec![
            super::preview::stat("in store", format!("{have}"), crate::theme::TEXT),
            super::preview::stat("you carry", format!("{own}"), crate::theme::TEXT),
            super::preview::stat("sells", format!("{}$V", crate::crops::item_value(id)), crate::theme::GOLD),
            Line::from(""),
        ];
        body.extend(super::preview::blurb(&crate::crops::item_blurb(id), c.width.saturating_sub(2), 3));
        super::preview::card(frame, c, name, Some(super::preview::crop(name)), body);
    }
    let top = super::popup::scroll_for(cursor + led.members.len() + 3, lines.len(), inner.height as usize) as u16;
    frame.render_widget(Paragraph::new(lines).wrap(ratatui::widgets::Wrap { trim: false }).scroll((top, 0)), inner);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Stand at a store's counter on day 60 with money to spend.
    fn at_store() -> (App, Arc<Farm>) {
        let mut app = App::fresh();
        app.saved_play_secs = 60 * 1440 * 6 + 9 * 3600;
        let f = crate::farms::farms_in(-600, -300, -400, -150, app.world.seed).into_iter().next().expect("a farm by Mahuce");
        (app.player.x, app.player.y) = f.store_step;
        app.player.valu = 10_000;
        (app, f)
    }

    /// Every crop tile describes itself and counts as usable.
    #[test]
    fn crop_tiles_can_be_inspected() {
        let (app, f) = at_store();
        let (x, y) = f.fields[0].order[0];
        let line = app.crop_describe(x, y).expect("a crop line");
        assert!(line.contains(&f.name()), "{line}");
        assert!(app.interactable_at(x, y));
        assert!(app.crop_describe(f.store_step.0, f.store_step.1).is_none());
    }

    /// Joining at the counter charges the fee; a member takes produce
    /// into the pack as bait and sells it back; cancelling ends it.
    #[test]
    fn a_member_takes_from_the_store_and_sells_back() {
        let (mut app, f) = at_store();
        app.use_adjacent(f.store.door);
        assert!(matches!(app.scene, Scene::CropStore { .. }), "the counter opens the store");
        let fee = app.farm_ledger.fee(&f);
        app.handle_crop_store_key(KeyCode::Enter);
        assert_eq!(app.player.valu, 10_000 - fee);
        assert!(app.farm_ledger.member(f.town).is_some());
        let rows = app.store_rows(&f);
        let (k, id) = rows
            .iter()
            .enumerate()
            .find_map(|(k, r)| if let StoreRow::Item(id) = r { Some((k, *id)) } else { None })
            .expect("the store holds something on day 60");
        if let Scene::CropStore { cursor, .. } = &mut app.scene {
            *cursor = k;
        }
        app.handle_crop_store_key(KeyCode::Char('t'));
        let got = app.player.bait.count(&crate::crops::bait_id(id));
        assert!(got > 0, "took nothing");
        assert!(crate::bait::def_by_id(&crate::crops::bait_id(id)).is_some(), "produce is a bait");
        let before = app.player.valu;
        app.handle_crop_store_key(KeyCode::Char('S'));
        assert_eq!(app.player.valu, before + crate::crops::item_value(id) * got as u64);
        assert_eq!(app.player.bait.count(&crate::crops::bait_id(id)), 0);
        if let Scene::CropStore { cursor, .. } = &mut app.scene {
            *cursor = 1;
        }
        app.handle_crop_store_key(KeyCode::Enter);
        assert!(app.farm_ledger.member(f.town).is_none(), "cancelled");
    }

    /// Without a membership nothing comes out of the store.
    #[test]
    fn nobody_takes_without_membership() {
        let (mut app, f) = at_store();
        app.use_adjacent(f.store.door);
        let id = app.store_rows(&f).iter().find_map(|r| if let StoreRow::Item(id) = r { Some(*id) } else { None }).expect("stock");
        app.store_take(&f, id, 5);
        assert_eq!(app.player.bait.count(&crate::crops::bait_id(id)), 0);
        assert_eq!(app.player.valu, 10_000);
    }
}
