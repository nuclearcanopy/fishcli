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

    pub fn render(&mut self, f: &mut Frame, area: Rect, l: &Ledger) {
        if area.width < PLACES_W + 20 || area.height < 6 {
            return;
        }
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
        }
        let total_y = area.y + 2 + Site::ALL.len() as u16;
        if total_y < area.y + area.height {
            let t = format!(" {:<14}{:>9} ", "everywhere", count_label(l.found.len()));
            buf.set_stringn(area.x, total_y, &t, PLACES_W as usize, Style::default().fg(theme::ACCENT));
        }

        let site = Site::ALL[self.site];
        let ids = entries(l, site);
        let rx = area.x + PLACES_W + 2;
        let rw = area.width - PLACES_W - 2;
        if ids.is_empty() {
            let msg = format!("Nothing yet from the {}. There is always more out there.", site.label().to_lowercase());
            buf.set_stringn(rx, area.y, &msg, rw as usize, Style::default().fg(theme::MUTE));
            return;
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
        for (row, id) in ids.iter().enumerate().skip(self.scroll).take(list_h) {
            let Some(e) = discoveries::entry(*id) else { continue };
            let y = area.y + 1 + (row - self.scroll) as u16;
            let sel = row == self.cursor;
            // The start of what was done, then what turned up: two finds
            // of one kind differ in one or the other.
            let lead: Vec<&str> = e.act.split_whitespace().take(4).collect();
            let gist: String = format!("{}... {}", lead.join(" "), e.text).chars().take(rw as usize).collect();
            let name = format!(" {:<22} ", fit(&e.arch.name, 22));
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
            return;
        }
        let Some(e) = discoveries::entry(ids[self.cursor]) else { return };
        let detail = Rect { x: rx, y: dy, width: rw, height: area.y + area.height - dy };
        let text = vec![
            Line::from(Span::styled(e.arch.name.clone(), Style::default().fg(theme::rarity(e.arch.rarity)).add_modifier(Modifier::BOLD))),
            Line::from(Span::styled(e.act.to_string(), Style::default().fg(theme::DIM))),
            Line::from(Span::styled(e.text.to_string(), Style::default().fg(theme::TEXT))),
        ];
        f.render_widget(Paragraph::new(text).wrap(Wrap { trim: true }), detail);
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
        term.draw(|f| j.render(f, f.area(), &l)).unwrap();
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
        term.draw(|f| j.render(f, f.area(), &l)).unwrap();
        assert!(screen(&term).contains("always more"));
    }
}
