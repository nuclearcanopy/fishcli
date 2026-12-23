//! Talking to people: a speech box docked at the bottom of the view with
//! the player's replies in a panel to its right (docs/context/ui-popups.md).
//!
//! Every person who talks goes through here. The replies are the things
//! that person already did when used: their shop, their trade or gift,
//! and the rest of what they have to say. Nothing here is a new system.

use super::{popup, viewport, App, FishmongerStep, Mode, Scene};
use crate::wayfarer::{Kind, Walker};
use crossterm::event::KeyCode;
use ratatui::{
    layout::{Alignment, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Paragraph, Wrap},
    Frame,
};

/// Who the player is talking to, beyond their template.
#[derive(Clone, Debug)]
pub enum Who {
    /// One of the named people in `assets/npcs.json`.
    Roster,
    /// Someone met on the road or in a village.
    Walker(Walker),
    /// Someone at work or at prayer with a line to say (indoor staff,
    /// farmers): their name, role tag and what using them does.
    Line { name: String, role: String, act: LineAct },
}

/// What a `Who::Line` person does when asked.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LineAct {
    None,
    /// A rod-selling tavern's keeper or the rod shop's: the rod rack.
    Rods,
    /// The fishing school's teacher: the lessons.
    School,
    /// A farmer: what he is at, off the farm's schedule.
    Farmer(Walker),
}

/// The open conversation.
pub struct Talk {
    pub who: Who,
    /// The template id spoken for, so a stale `Talk` is never reused.
    pub id: String,
    pub sel: usize,
    /// `anim_tick` the shown line started on, for the typewriter.
    pub since: u64,
    /// The line was skipped to its end.
    pub full: bool,
    /// What they said back to the last reply, shown instead of their line.
    pub reply: Option<String>,
    /// Where the replies and the speech box were drawn, for the mouse.
    pub rows: Vec<Rect>,
    pub speech: Option<Rect>,
}

/// One of the player's replies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opt {
    /// Hear the rest.
    More,
    /// What this person does: their shop, trade or gift.
    Act,
    /// A villager: where they live.
    Home,
    Bye,
}

/// Characters the typewriter shows per tick (20 ticks a second).
const CPS_TICK: u64 = 3;

impl App {
    /// Start talking: the caller has already set `Scene::Dialogue`.
    pub(crate) fn begin_talk(&mut self, who: Who) {
        let id = match &self.scene {
            Scene::Dialogue { npc, .. } => npc.id.clone(),
            _ => return,
        };
        self.pop.talk = Some(Talk { who, id, sel: 0, since: self.anim_tick, full: false, reply: None, rows: Vec::new(), speech: None });
        self.mode = Mode::Insert;
    }

    /// Talk to someone who has one line for you: the speech box opens on
    /// `text`, with whatever `act` offers as a reply.
    pub(crate) fn talk_line(&mut self, carrier: &'static crate::npc::Npc, name: &str, role: &str, text: String, act: LineAct) {
        self.scene = Scene::Dialogue { npc: carrier, line: 0 };
        self.begin_talk(Who::Line { name: name.to_string(), role: role.to_string(), act });
        if let Some(t) = self.pop.talk.as_mut() {
            t.reply = Some(text);
        }
    }

    /// The conversation for the scene, made up if something opened a
    /// `Scene::Dialogue` without one.
    fn talk(&mut self) -> Option<&mut Talk> {
        let Scene::Dialogue { npc, .. } = &self.scene else {
            return None;
        };
        if self.pop.talk.as_ref().is_none_or(|t| t.id != npc.id) {
            self.pop.talk = Some(Talk { who: Who::Roster, id: npc.id.clone(), sel: 0, since: self.anim_tick, full: false, reply: None, rows: Vec::new(), speech: None });
        }
        self.pop.talk.as_mut()
    }

    /// The replies on offer, with their labels.
    pub(crate) fn talk_opts(&self) -> Vec<(Opt, String)> {
        let Scene::Dialogue { npc, line } = &self.scene else {
            return Vec::new();
        };
        let mut v = Vec::new();
        if *line + 1 < npc.dialogue.len() {
            v.push((Opt::More, "Go on".to_string()));
        }
        let who = self.pop.talk.as_ref().map_or(Who::Roster, |t| t.who.clone());
        if let Who::Line { act, .. } = &who {
            v.clear();
            match act {
                LineAct::Rods => v.push((Opt::Act, "See the rods".to_string())),
                LineAct::School => v.push((Opt::Act, "Take a lesson".to_string())),
                LineAct::Farmer(_) => v.push((Opt::Act, "Ask about the work".to_string())),
                LineAct::None => {}
            }
            v.push((Opt::Bye, "Goodbye".to_string()));
            return v;
        }
        let act = match &who {
            Who::Walker(w) => match w.kind {
                Kind::Merchant => Some("Show me your wares".to_string()),
                Kind::Resident => None,
                _ if self.wf_dealt.contains(&w.who) => None,
                _ => match super::wayfarers::offer_is_gift(w) {
                    Some(true) => Some("Anything for me?".to_string()),
                    Some(false) if self.wf_offer == Some(w.who) => Some("It's a deal".to_string()),
                    Some(false) => Some("What are you offering?".to_string()),
                    None => None,
                },
            },
            Who::Roster => act_label(&npc.id).map(String::from),
            Who::Line { .. } => None,
        };
        if let Some(a) = act {
            v.push((Opt::Act, a));
        }
        if let Who::Walker(Walker { home: Some(_), .. }) = &who {
            v.push((Opt::Home, "Where do you live?".to_string()));
        }
        v.push((Opt::Bye, "Goodbye".to_string()));
        v
    }

    /// A key while talking.
    pub(crate) fn talk_key(&mut self, code: KeyCode) {
        let n = self.talk_opts().len();
        let revealing = self.talk_revealing();
        let Some(t) = self.talk() else { return };
        match code {
            KeyCode::Esc | KeyCode::Char('q') => self.end_talk(),
            KeyCode::Up | KeyCode::Char('k') => t.sel = t.sel.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => t.sel = (t.sel + 1).min(n.saturating_sub(1)),
            KeyCode::Char(c @ '1'..='9') => {
                let i = (c as u8 - b'1') as usize;
                if i < n {
                    self.talk_choose(i);
                }
            }
            KeyCode::Enter | KeyCode::Char(' ') => {
                if revealing {
                    t.full = true;
                } else {
                    let i = t.sel.min(n.saturating_sub(1));
                    self.talk_choose(i);
                }
            }
            _ => {}
        }
    }

    fn end_talk(&mut self) {
        self.pop.talk = None;
        self.scene = Scene::Overworld;
    }

    /// Whether the typewriter is still writing the shown line.
    fn talk_revealing(&self) -> bool {
        let Some(t) = &self.pop.talk else { return false };
        !t.full && (self.anim_tick.saturating_sub(t.since) * CPS_TICK) < self.talk_text().chars().count() as u64
    }

    /// What the person is saying now.
    fn talk_text(&self) -> String {
        let Scene::Dialogue { npc, line } = &self.scene else {
            return String::new();
        };
        if let Some(r) = self.pop.talk.as_ref().and_then(|t| t.reply.clone()) {
            return r;
        }
        npc.dialogue.get(*line).cloned().unwrap_or_else(|| "...".to_string())
    }

    /// Take reply `i`.
    pub(crate) fn talk_choose(&mut self, i: usize) {
        let opts = self.talk_opts();
        let Some(&(opt, _)) = opts.get(i) else { return };
        let Scene::Dialogue { npc, line } = &mut self.scene else { return };
        let npc: &'static crate::npc::Npc = *npc;
        match opt {
            Opt::More => {
                *line += 1;
                self.restart_line(None);
            }
            Opt::Bye => self.end_talk(),
            Opt::Home => {
                if let Some(Talk { who: Who::Walker(Walker { home: Some(door), .. }), .. }) = &self.pop.talk {
                    let at = crate::villagers::house_words(&self.world, *door);
                    self.restart_line(Some(format!("They live in {at}.")));
                }
            }
            Opt::Act => {
                let before = self.narrator.said();
                match self.pop.talk.as_ref().map(|t| t.who.clone()) {
                    Some(Who::Walker(w)) => self.meet_walker(w),
                    Some(Who::Line { act: LineAct::Rods | LineAct::School, .. }) => {
                        self.serve_menu();
                    }
                    Some(Who::Line { act: LineAct::Farmer(w), .. }) => {
                        let said = self.farmer_says(&w);
                        self.restart_line(Some(said));
                        return;
                    }
                    Some(Who::Line { .. }) => {}
                    _ => self.roster_act(npc),
                }
                if !matches!(self.scene, Scene::Dialogue { .. }) {
                    // A shop or trade menu took over.
                    self.pop.talk = None;
                    return;
                }
                let said = (self.narrator.said() != before).then(|| self.narrator.last().map(String::from)).flatten();
                self.restart_line(said.or_else(|| Some("...".to_string())));
            }
        }
    }

    fn restart_line(&mut self, reply: Option<String>) {
        let now = self.anim_tick;
        let n = self.talk_opts().len();
        if let Some(t) = self.talk() {
            t.reply = reply;
            t.since = now;
            t.full = false;
            t.sel = t.sel.min(n.saturating_sub(1));
        }
    }

    /// What a named person does when used, as `step` into them did.
    fn roster_act(&mut self, npc: &'static crate::npc::Npc) {
        match npc.id.as_str() {
            "sailor" => self.interact_sailor(),
            "fishmonger" | "tut-monger" | "fishmonger-template" => {
                self.scene = Scene::Fishmonger { cursor: 0, step: FishmongerStep::PickFish };
            }
            "shipwright" => self.interact_shipwright(),
            "miner" => self.interact_miner(),
            "old-angler" => {
                self.interact_old_angler();
            }
            "blacksmith" | "blacksmith-template" => self.scene = Scene::Blacksmith { cursor: 0 },
            "archeologist-template" => self.interact_archeologist(npc),
            _ => {}
        }
        self.mode = Mode::Insert;
    }

    /// A click while talking. True if it landed on the conversation.
    pub(crate) fn talk_click(&mut self, col: u16, row: u16) -> bool {
        let hit = |r: &Rect| col >= r.x && col < r.right() && row >= r.y && row < r.bottom();
        let Some(t) = &self.pop.talk else { return false };
        if let Some(i) = t.rows.iter().position(hit) {
            self.talk_choose(i);
            return true;
        }
        if t.speech.as_ref().is_some_and(hit) {
            // On the speech itself: finish the line.
            if let Some(t) = self.pop.talk.as_mut() {
                t.full = true;
            }
            return true;
        }
        false
    }

    /// The pointer over a reply lights it. True if that changed.
    pub(crate) fn talk_hover(&mut self, col: u16, row: u16) -> bool {
        let Some(t) = self.pop.talk.as_mut() else { return false };
        match t.rows.iter().position(|r| col >= r.x && col < r.right() && row >= r.y && row < r.bottom()) {
            Some(i) if i != t.sel => {
                t.sel = i;
                true
            }
            _ => false,
        }
    }

    /// The speech box and the replies, docked on the bottom of the view.
    pub(crate) fn render_talk(&mut self, frame: &mut Frame) {
        let Scene::Dialogue { npc, line } = &self.scene else { return };
        let (npc, line): (&'static crate::npc::Npc, usize) = (*npc, *line);
        let opts = self.talk_opts();
        let text = self.talk_text();
        let now = self.anim_tick;
        let Some(t) = self.talk() else { return };
        let shown = if t.full { usize::MAX } else { (now.saturating_sub(t.since) * CPS_TICK) as usize };
        let sel = t.sel.min(opts.len().saturating_sub(1));
        let who = t.who.clone();

        let v = viewport(frame);
        let (mw, _) = popup::max_size(v);
        let widest = opts.iter().map(|(_, l)| l.chars().count()).max().unwrap_or(8) as u16;
        let opt_w = (widest + 8).clamp(24, 40).min(v.width / 2);
        let box_w = mw.saturating_sub(opt_w).clamp(20, 84).min(v.width.saturating_sub(opt_w));
        let h = 9u16.min(v.height);
        let x0 = v.x + v.width.saturating_sub(box_w + opt_w) / 2;
        let y = (v.bottom().saturating_sub(h + 1)).max(v.y);
        let speech = Rect::new(x0, y, box_w, h);
        let oh = (opts.len() as u16 + 2).min(h);
        let reply = Rect::new(x0 + box_w, y + h - oh, opt_w, oh);
        popup::seat(frame, speech);
        popup::seat(frame, reply);

        // The speech box: name in the title, a role tag, the line.
        let (name, count) = match &who {
            Who::Line { name, .. } => (name.clone(), "enter picks  ·  esc leave".to_string()),
            _ => (npc.name.clone(), format!("{}/{}  ·  enter next  ·  esc leave", line + 1, npc.dialogue.len().max(1))),
        };
        let block = crate::theme::popup(name).title_bottom(crate::theme::hint(count).alignment(Alignment::Right));
        let inner = block.inner(speech);
        frame.render_widget(block, speech);
        let role = match who {
            Who::Line { role, .. } => role,
            Who::Walker(w) if w.kind == Kind::Resident => "villager".to_string(),
            Who::Walker(w) => w.kind.npc().name.to_lowercase(),
            Who::Roster => npc.id.trim_end_matches("-template").replace('-', " "),
        };
        let typed: String = text.chars().take(shown).collect();
        let lines = vec![
            Line::from(vec![
                Span::styled(" \u{25c6} ", Style::default().fg(npc.render_color()).add_modifier(Modifier::BOLD)),
                Span::styled(role, Style::default().fg(crate::theme::DIM)),
            ]),
            Line::from(""),
            Line::from(Span::styled(typed, Style::default().fg(crate::theme::TEXT))),
        ];
        let body = Rect { x: inner.x + 1, width: inner.width.saturating_sub(2), ..inner };
        frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: true }), body);

        // The replies.
        let block = crate::theme::popup("you");
        let inner = block.inner(reply);
        frame.render_widget(block, reply);
        let mut rows = Vec::new();
        for (i, (_, label)) in opts.iter().enumerate() {
            let r = Rect::new(inner.x, inner.y + i as u16, inner.width, 1);
            if r.y >= inner.bottom() {
                break;
            }
            let st = if i == sel { crate::theme::sel_row() } else { Style::default().fg(crate::theme::TEXT) };
            let l = Line::from(vec![
                crate::theme::cursor_span(i == sel),
                Span::styled(format!("{} ", i + 1), Style::default().fg(crate::theme::GOLD)),
                Span::styled(format!("{:<w$}", label, w = inner.width.saturating_sub(3) as usize), st),
            ]);
            frame.render_widget(Paragraph::new(l), r);
            rows.push(r);
        }
        if let Some(t) = self.pop.talk.as_mut() {
            t.rows = rows;
            t.speech = Some(speech);
        }
    }
}

/// What a named person's use is called in a reply, if they have one.
fn act_label(id: &str) -> Option<&'static str> {
    Some(match id {
        "sailor" => "Ask about passage",
        "fishmonger" | "tut-monger" | "fishmonger-template" => "Sell some fish",
        "shipwright" => "Hull upgrades",
        "miner" => "Ask about a pickaxe",
        "old-angler" => "Ask about the bug net",
        "blacksmith" | "blacksmith-template" => "Smithing",
        "archeologist-template" => "Unearth a fossil",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::super::menus_test::{app, draw};
    use super::*;

    fn talking(a: &mut App, id: &str) {
        let npc = crate::npc::npcs().iter().find(|n| n.id == id).unwrap();
        a.scene = Scene::Dialogue { npc, line: 0 };
        a.begin_talk(Who::Roster);
    }

    #[test]
    fn replies_pick_by_key_and_number() {
        let mut a = app();
        talking(&mut a, "fishmonger");
        let opts = a.talk_opts();
        assert!(opts.iter().any(|(o, _)| *o == Opt::Act), "{opts:?}");
        assert_eq!(opts.last().unwrap().0, Opt::Bye);
        // Down moves the light; Enter first finishes the line, then picks.
        a.talk_key(KeyCode::Down);
        assert_eq!(a.pop.talk.as_ref().unwrap().sel, 1.min(opts.len() - 1));
        let act = opts.iter().position(|(o, _)| *o == Opt::Act).unwrap();
        a.talk_key(KeyCode::Char((b'1' + act as u8) as char));
        assert!(matches!(a.scene, Scene::Fishmonger { .. }), "the shop did not open");
    }

    #[test]
    fn enter_skips_the_typewriter_before_it_chooses() {
        let mut a = app();
        let npc = crate::npc::npcs().iter().find(|n| n.dialogue.len() > 1).unwrap();
        a.scene = Scene::Dialogue { npc, line: 0 };
        a.begin_talk(Who::Roster);
        a.talk_key(KeyCode::Enter);
        assert!(a.pop.talk.as_ref().unwrap().full);
        assert!(matches!(a.scene, Scene::Dialogue { line: 0, .. }));
        a.talk_key(KeyCode::Enter); // "Go on" is first
        assert!(matches!(a.scene, Scene::Dialogue { line: 1, .. }));
        a.talk_key(KeyCode::Esc);
        assert!(matches!(a.scene, Scene::Overworld));
    }

    #[test]
    fn a_click_on_a_reply_takes_it() {
        let mut a = app();
        talking(&mut a, "fishmonger");
        draw(&mut a, 200, 60);
        let bye = *a.pop.talk.as_ref().unwrap().rows.last().unwrap();
        assert!(a.talk_click(bye.x + 2, bye.y));
        assert!(matches!(a.scene, Scene::Overworld));
    }
}
