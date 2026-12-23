use ratatui::{
    layout::Rect,
    style::{Color, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, Paragraph, Wrap},
    Frame,
};
use std::collections::VecDeque;

const MAX: usize = 200;

/// Greedy word wrap. Falls back to a hard split for any single word wider
/// than the column so a long species name can't blow out the panel.
fn wrap_words(s: &str, width: usize) -> Vec<String> {
    if width == 0 {
        return vec![String::new()];
    }
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    for word in s.split_whitespace() {
        let wlen = word.chars().count();
        if wlen > width {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            let mut chunk = String::new();
            for ch in word.chars() {
                chunk.push(ch);
                if chunk.chars().count() == width {
                    out.push(std::mem::take(&mut chunk));
                }
            }
            cur = chunk;
            continue;
        }
        let sep = if cur.is_empty() { 0 } else { 1 };
        if cur.chars().count() + sep + wlen > width {
            out.push(std::mem::take(&mut cur));
        }
        if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(word);
    }
    if !cur.is_empty() || out.is_empty() {
        out.push(cur);
    }
    out
}

pub struct Narrator {
    messages: VecDeque<String>,
    /// Lines said so far, ever: tells a caller whether something new was.
    said: u64,
}

impl Narrator {
    pub fn new() -> Self {
        Self {
            messages: VecDeque::with_capacity(MAX),
            said: 0,
        }
    }

    pub fn last(&self) -> Option<&str> {
        self.messages.back().map(String::as_str)
    }

    /// How many lines have been said, ever.
    pub fn said(&self) -> u64 {
        self.said
    }

    pub fn say(&mut self, msg: impl Into<String>) {
        self.said += 1;
        if self.messages.len() == MAX {
            self.messages.pop_front();
        }
        self.messages.push_back(msg.into());
    }

    pub fn render(&self, frame: &mut Frame, area: Rect) {
        use crate::theme;
        frame.render_widget(Clear, area);
        let block = theme::panel("log").padding(ratatui::widgets::Padding::horizontal(1));
        let inner = block.inner(area);
        frame.render_widget(block, area);

        if inner.height == 0 || inner.width < 4 {
            return;
        }

        // Newest message sits at the bottom and is the brightest; older
        // entries fade toward the panel fill so the eye lands on what just
        // happened. Wrapping is done here rather than by Paragraph so
        // continuation rows can be indented under the bullet instead of
        // starting hard against the left border.
        let inner_w = inner.width as usize;
        let wrap_w = inner_w.saturating_sub(2).max(1);
        let mut rows: Vec<Line<'static>> = Vec::new();
        let n = self.messages.len();
        // A generous slice: wrapping can multiply one message into several
        // rows, so take more than the row budget and trim from the top.
        let start = n.saturating_sub(inner.height as usize * 2 + 2);
        let visible: Vec<&String> = self.messages.iter().skip(start).collect();
        let last = visible.len().saturating_sub(1);
        for (i, m) in visible.iter().enumerate() {
            let age = last - i;
            let fg = match age {
                0 => theme::mix(theme::TEXT, theme::ACCENT, 0.25),
                1 => theme::TEXT,
                2 => theme::DIM,
                3 => theme::mix(theme::DIM, theme::BG_PANEL, 0.35),
                _ => theme::mix(theme::MUTE, theme::BG_PANEL, 0.45),
            };
            let bullet = if age == 0 { "› " } else { "  " };
            let bullet_style = if age == 0 {
                Style::default()
                    .fg(theme::ACCENT)
                    .add_modifier(ratatui::style::Modifier::BOLD)
            } else {
                Style::default().fg(theme::mix(fg, theme::BG_PANEL, 0.4))
            };
            for (k, chunk) in wrap_words(m, wrap_w).into_iter().enumerate() {
                rows.push(Line::from(vec![
                    if k == 0 {
                        Span::styled(bullet, bullet_style)
                    } else {
                        Span::raw("  ")
                    },
                    Span::styled(chunk, Style::default().fg(fg)),
                ]));
            }
        }
        let budget = inner.height as usize;
        if rows.len() > budget {
            rows.drain(0..rows.len() - budget);
        }
        while rows.len() < budget {
            rows.insert(0, Line::from(""));
        }
        frame.render_widget(Paragraph::new(rows), inner);
    }
}
