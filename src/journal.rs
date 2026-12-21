//! The journal page of the pack: discoveries found, by place, with
//! counts that never give the total away.

use crate::discoveries::{self, FindId, Ledger, Site};
use crate::theme;
use crossterm::event::KeyCode;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};
use ratatui::Frame;

#[derive(Clone, Debug, Default)]
pub struct Journal {
    pub site: usize,
    pub cursor: usize,
    scroll: usize,
    /// Entries in the shown place at the last draw, for the wheel.
    len: usize,
}

/// What a cell of the journal is, for the mouse.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Target {
    /// The column of places.
    Places,
    Place(usize),
    /// The entry list of the shown place.
    List,
    Entry(usize),
}

const PLACES_W: u16 = 26;

fn entries(l: &Ledger, site: Site) -> Vec<FindId> {
    l.found_in(site).collect()
}

/// "37 of ?": the second number is never told.
pub fn count_label(n: usize) -> String {
    format!("{n} of ?")
}

impl Journal {
    pub fn key(&mut self, code: KeyCode, l: &Ledger) {
        let n_sites = Site::ALL.len();
        match code {
            KeyCode::Char('h') | KeyCode::Left => {
                self.site = (self.site + n_sites - 1) % n_sites;
                self.cursor = 0;
                self.scroll = 0;
            }
            KeyCode::Char('l') | KeyCode::Right => {
                self.site = (self.site + 1) % n_sites;
                self.cursor = 0;
                self.scroll = 0;
            }
            _ => {
                let step: i64 = match code {
                    KeyCode::Char('j') | KeyCode::Down => 1,
                    KeyCode::Char('k') | KeyCode::Up => -1,
                    KeyCode::PageDown => 10,
                    KeyCode::PageUp => -10,
                    _ => 0,
                };
                let n = entries(l, Site::ALL[self.site]).len() as i64;
                self.cursor = (self.cursor as i64 + step).clamp(0, (n - 1).max(0)) as usize;
            }
        }
    }

    fn set_site(&mut self, i: usize) {
        if i != self.site {
            self.site = i;
            self.cursor = 0;
            self.scroll = 0;
        }
    }

    /// A click on what `render` reported under the pointer.
    pub fn click(&mut self, t: Target) {
        match t {
            Target::Place(i) => self.set_site(i.min(Site::ALL.len() - 1)),
            Target::Entry(i) => self.cursor = i,
            Target::Places | Target::List => {}
        }
    }

    /// The wheel: a place at a time over the places, a few entries at a
    /// time over the list.
    pub fn wheel(&mut self, t: Target, d: i64) {
        match t {
            Target::Places | Target::Place(_) => {
                let i = (self.site as i64 + d.signum()).clamp(0, Site::ALL.len() as i64 - 1);
                self.set_site(i as usize);
            }
            Target::List | Target::Entry(_) => {
                self.cursor = (self.cursor as i64 + d).clamp(0, (self.len as i64 - 1).max(0)) as usize;
            }
        }
    }

    /// Draws the page and returns where the mouse can act on it.
    pub fn render(&mut self, f: &mut Frame, area: Rect, l: &Ledger) -> Vec<(Rect, Target)> {
        let mut hits = Vec::new();
        if area.width < PLACES_W + 20 || area.height < 6 {
            return hits;
        }
        hits.push((Rect { x: area.x, y: area.y, width: PLACES_W, height: area.height }, Target::Places));
        let buf = f.buffer_mut();
        // Places down the left.
        let head = Style::default().fg(theme::DIM).add_modifier(Modifier::BOLD);
        buf.set_stringn(area.x, area.y, "places", PLACES_W as usize, head);
        for (i, s) in Site::ALL.iter().enumerate() {
            let y = area.y + 1 + i as u16;
            if y >= area.y + area.height {
                break;
            }
            let n = l.found_in(*s).count();
            let sel = i == self.site;
            let text = format!(" {:<14}{:>9} ", s.label(), count_label(n));
            let st = if sel {
                Style::default().bg(theme::BG_SEL).fg(theme::TEXT)
            } else if n == 0 {
                Style::default().fg(theme::MUTE)
            } else {
                Style::default().fg(theme::TEXT)
            };
            buf.set_stringn(area.x, y, &text, PLACES_W as usize, st);
            hits.push((Rect { x: area.x, y, width: PLACES_W, height: 1 }, Target::Place(i)));
        }
        let total_y = area.y + 2 + Site::ALL.len() as u16;
        if total_y < area.y + area.height {
            let t = format!(" {:<14}{:>9} ", "everywhere", count_label(l.found.len()));
            buf.set_stringn(area.x, total_y, &t, PLACES_W as usize, Style::default().fg(theme::ACCENT));
        }

        let site = Site::ALL[self.site];
        let ids = entries(l, site);
        self.len = ids.len();
        let rx = area.x + PLACES_W + 2;
        let rw = area.width - PLACES_W - 2;
        if ids.is_empty() {
            let msg = format!("Nothing yet from the {}. There is always more out there.", site.label().to_lowercase());
            buf.set_stringn(rx, area.y, &msg, rw as usize, Style::default().fg(theme::MUTE));
            return hits;
        }
        self.cursor = self.cursor.min(ids.len() - 1);
        // The list on top, the selected entry's text under it.
        let list_h = ((area.height as usize).saturating_sub(1) / 2).max(3);
        if self.cursor < self.scroll {
            self.scroll = self.cursor;
        } else if self.cursor >= self.scroll + list_h {
            self.scroll = self.cursor + 1 - list_h;
        }
        buf.set_stringn(rx, area.y, site.label().to_lowercase(), rw as usize, head);
        hits.push((Rect { x: rx, y: area.y + 1, width: rw, height: list_h as u16 }, Target::List));
        for (row, id) in ids.iter().enumerate().skip(self.scroll).take(list_h) {
            let Some(e) = discoveries::entry(*id) else { continue };
            let y = area.y + 1 + (row - self.scroll) as u16;
            let sel = row == self.cursor;
            // The start of what was done, then what turned up: two finds
            // of one kind differ in one or the other.
            let lead: Vec<&str> = e.act.split_whitespace().take(4).collect();
            let gist: String = format!("{}... {}", lead.join(" "), e.text).chars().take(rw as usize).collect();
            let name = format!(" {:<22} ", fit(&e.arch.name, 22));
            hits.push((Rect { x: rx, y, width: rw, height: 1 }, Target::Entry(row)));
            let bg = if sel { theme::BG_SEL } else { theme::BG };
            let name_w = name.chars().count();
            buf.set_stringn(rx, y, &name, rw as usize, Style::default().bg(bg).fg(theme::rarity(e.arch.rarity)));
            if (name_w as u16) < rw {
                buf.set_stringn(
                    rx + name_w as u16,
                    y,
                    &gist,
                    rw as usize - name_w,
                    Style::default().bg(bg).fg(if sel { theme::TEXT } else { theme::DIM }),
                );
            }
        }
        let dy = area.y + 2 + list_h as u16;
        if dy + 2 >= area.y + area.height {
            return hits;
        }
        let Some(e) = discoveries::entry(ids[self.cursor]) else { return hits };
        let detail = Rect { x: rx, y: dy, width: rw, height: area.y + area.height - dy };
        let text = vec![
            Line::from(Span::styled(e.arch.name.clone(), Style::default().fg(theme::rarity(e.arch.rarity)).add_modifier(Modifier::BOLD))),
            Line::from(Span::styled(e.act.to_string(), Style::default().fg(theme::DIM))),
            Line::from(Span::styled(e.text.to_string(), Style::default().fg(theme::TEXT))),
        ];
        f.render_widget(Paragraph::new(text).wrap(Wrap { trim: true }), detail);
        hits
    }
}

fn fit(s: &str, w: usize) -> String {
    if s.chars().count() <= w {
        s.to_string()
    } else {
        let mut o: String = s.chars().take(w.saturating_sub(1)).collect();
        o.push('.');
        o
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    fn screen(term: &Terminal<TestBackend>) -> String {
        let buf = term.backend().buffer();
        let mut s = String::new();
        for y in 0..buf.area.height {
            for x in 0..buf.area.width {
                s.push_str(buf[(x, y)].symbol());
            }
            s.push('\n');
        }
        s
    }

    #[test]
    fn journal_lists_counts_without_totals_and_shows_text() {
        let mut l = Ledger::default();
        let ids: Vec<FindId> = discoveries::all_ids().filter(|id| id >> 26 == Site::Forest as u32).step_by(9).take(14).collect();
        l.found.extend(ids.iter().copied());
        l.found.extend(discoveries::all_ids().filter(|id| id >> 26 == Site::Beach as u32).take(3));
        let mut j = Journal { site: 1, ..Default::default() };
        j.key(KeyCode::Char('j'), &l);
        j.key(KeyCode::Char('j'), &l);
        let mut term = Terminal::new(TestBackend::new(110, 30)).unwrap();
        term.draw(|f| {
            j.render(f, f.area(), &l);
        })
        .unwrap();
        let s = screen(&term);
        eprintln!("{s}");
        assert!(s.contains("14 of ?"), "{s}");
        assert!(s.contains("3 of ?"));
        assert!(s.contains("17 of ?"));
        assert!(s.contains("0 of ?"));
        let e = discoveries::entry(ids[2]).unwrap();
        let start: String = e.text.split_whitespace().take(3).collect::<Vec<_>>().join(" ");
        assert!(s.contains(&start), "missing {start}");
        // Never a total.
        assert!(!s.contains(" of 1") && !s.contains(" of 2") && !s.contains(" of 3 "));
        // Empty place reads as an invitation.
        j.key(KeyCode::Char('l'), &l);
        j.key(KeyCode::Char('l'), &l);
        term.draw(|f| {
            j.render(f, f.area(), &l);
        })
        .unwrap();
        assert!(screen(&term).contains("always more"));
    }

    fn at(hits: &[(Rect, Target)], t: Target) -> (u16, u16) {
        hits.iter().find(|(_, h)| *h == t).map(|(r, _)| (r.x, r.y)).unwrap_or_else(|| panic!("no {t:?}"))
    }

    fn under(hits: &[(Rect, Target)], (x, y): (u16, u16)) -> Target {
        hits.iter().rev().find(|(r, _)| x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height).unwrap().1
    }

    #[test]
    fn the_journal_answers_clicks_and_the_wheel() {
        let mut l = Ledger::default();
        l.found.extend(discoveries::all_ids().filter(|id| id >> 26 == Site::Forest as u32).step_by(7).take(30));
        let mut j = Journal::default();
        let mut term = Terminal::new(TestBackend::new(110, 30)).unwrap();
        let mut draw = |j: &mut Journal| {
            let mut hits = Vec::new();
            term.draw(|f| hits = j.render(f, f.area(), &l)).unwrap();
            hits
        };
        // A click on a place shows it, from the top.
        let hits = draw(&mut j);
        j.click(under(&hits, at(&hits, Target::Place(1))));
        assert_eq!((j.site, j.cursor), (1, 0));
        // A click on an entry picks it, and the text under the list follows.
        let hits = draw(&mut j);
        let p = at(&hits, Target::Entry(4));
        j.click(under(&hits, (p.0 + 30, p.1)));
        assert_eq!(j.cursor, 4);
        // The wheel over the list moves through it, and stops at the ends.
        j.wheel(under(&hits, p), 3);
        assert_eq!(j.cursor, 7);
        j.wheel(Target::List, 100);
        assert_eq!(j.cursor, 29);
        let hits = draw(&mut j);
        assert!(hits.iter().any(|(_, t)| *t == Target::Entry(29)), "the list did not follow the cursor");
        j.wheel(Target::List, -100);
        assert_eq!(j.cursor, 0);
        // Over the places, a place a click of the wheel.
        let hits = draw(&mut j);
        j.wheel(under(&hits, at(&hits, Target::Place(5))), 3);
        assert_eq!((j.site, j.cursor), (2, 0));
        j.wheel(Target::Places, -3);
        j.wheel(Target::Places, -3);
        j.wheel(Target::Places, -3);
        assert_eq!(j.site, 0);
    }
}
