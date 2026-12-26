//! Writing a poll: a question and its answers, one box at a time.

use windows::core::Result;

use super::canvas::{Canvas, Rect};
use super::text::{Style, TextEngine, icon};
use super::theme::Theme;

/// As many as WhatsApp allows.
const MOST: usize = 12;
const ROW: f32 = 46.0;
const TOP: f32 = 66.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Close,
    /// The question, or an answer after it.
    Line(usize),
    Many,
    Send,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PollPage {
    pub chat_id: i64,
    /// The question first, then the answers; the last is always empty until
    /// there are enough.
    pub lines: Vec<String>,
    /// Which one is being written.
    pub at: usize,
    /// Whether several may be chosen.
    pub many: bool,
}

impl PollPage {
    pub fn new(chat_id: i64) -> Self {
        Self { chat_id, lines: vec![String::new(); 3], at: 0, many: false }
    }

    /// Keeps what was written in the open line, and offers one more.
    pub fn write(&mut self, text: &str) {
        self.lines[self.at] = text.replace('\n', " ");
        if self.lines.len() <= MOST && self.lines.last().is_some_and(|last| !last.trim().is_empty()) {
            self.lines.push(String::new());
        }
    }

    pub fn next(&mut self) {
        self.at = (self.at + 1) % self.lines.len();
    }

    /// The question and answers, once they can be sent.
    pub fn ready(&self) -> std::result::Result<(String, Vec<String>), &'static str> {
        let question = self.lines[0].trim().to_owned();
        let mut answers: Vec<String> = Vec::new();
        for line in &self.lines[1..] {
            let line = line.trim();
            if answers.iter().any(|answer| answer == line) {
                return Err("Two answers are the same.");
            }
            if !line.is_empty() {
                answers.push(line.to_owned());
            }
        }
        match (question.is_empty(), answers.len()) {
            (true, _) => Err("Write a question first."),
            (_, 0 | 1) => Err("Write at least two answers."),
            _ => Ok((question, answers)),
        }
    }

    fn column(area: Rect) -> Rect {
        let width = (area.width - 40.0).clamp(100.0, 460.0);
        Rect { x: area.x + (area.width - width) / 2.0, y: area.y, width, height: area.height }
    }

    /// Lines come closer together where the window is low.
    fn step(&self, area: Rect) -> f32 {
        let room = area.height - TOP - 130.0;
        (room / self.lines.len() as f32).clamp(36.0, ROW)
    }

    fn line(&self, area: Rect, at: usize) -> Rect {
        let step = self.step(area);
        let y = area.y + TOP + at as f32 * step + if at > 0 { 12.0 } else { 0.0 };
        Rect { y, height: step - 6.0, ..Self::column(area) }
    }

    pub fn field_area(&self, area: Rect) -> Rect {
        let line = self.line(area, self.at);
        Rect { x: line.x + 14.0, y: line.y + (line.height - 24.0) / 2.0, width: line.width - 28.0, height: 24.0 }
    }

    fn many_place(&self, area: Rect) -> Rect {
        let last = self.line(area, self.lines.len() - 1);
        Rect { y: last.bottom() + 12.0, height: 34.0, ..last }
    }

    fn send(&self, area: Rect) -> Rect {
        let many = self.many_place(area);
        Rect { y: many.bottom() + 10.0, height: 42.0, ..many }
    }

    fn close(area: Rect) -> Rect {
        Rect { x: area.x + area.width - 56.0, y: area.y + 8.0, width: 40.0, height: 40.0 }
    }

    pub fn hit(&self, x: f32, y: f32, area: Rect) -> Option<Press> {
        if Self::close(area).contains(x, y) {
            return Some(Press::Close);
        }
        if self.many_place(area).contains(x, y) {
            return Some(Press::Many);
        }
        if self.send(area).contains(x, y) {
            return Some(Press::Send);
        }
        (0..self.lines.len()).find(|at| self.line(area, *at).contains(x, y)).map(Press::Line)
    }

    pub fn paint(&self, canvas: &Canvas, engine: &TextEngine, theme: &Theme, area: Rect) -> Result<()> {
        let (ink, muted) = (canvas.brush(theme.ink)?, canvas.brush(theme.muted)?);
        let target = &canvas.target;
        let column = Self::column(area);
        engine.label("New poll", Style::Strong, column.width)?.draw(target, column.x, area.y + 20.0, &ink);
        let close = Self::close(area);
        engine.label(icon::CLOSE, Style::Icon, 30.0)?.draw(target, close.x + 11.0, close.y + 10.0, &muted);
        for (at, text) in self.lines.iter().enumerate() {
            let place = self.line(area, at);
            if at == self.at {
                let edge = Rect { x: place.x - 1.5, y: place.y - 1.5, width: place.width + 3.0, height: place.height + 3.0 };
                canvas.fill_rounded(edge, 11.0, theme.accent)?;
            }
            canvas.fill_rounded(place, 10.0, theme.field)?;
            if at == self.at {
                continue;
            }
            let hint = if at == 0 { "Question".to_owned() } else { format!("Answer {at}") };
            let (text, tone) = if text.is_empty() { (hint.as_str(), &muted) } else { (text.as_str(), &ink) };
            engine.label(text, Style::Body, place.width - 28.0)?.draw(target, place.x + 14.0, place.y + place.height / 2.0 - 11.0, tone);
        }
        let many = self.many_place(area);
        let mark = Rect { x: many.x + 2.0, y: many.y + 7.0, width: 20.0, height: 20.0 };
        canvas.fill_rounded(mark, 6.0, if self.many { theme.accent } else { theme.line })?;
        if self.many {
            let tick = engine.label("✓", Style::Small, 20.0)?;
            tick.draw(target, mark.x + (20.0 - tick.width) / 2.0, mark.y + 2.0, &canvas.brush(theme.on_accent)?);
        }
        engine.label("Several answers may be chosen", Style::Body, many.width - 40.0)?.draw(target, many.x + 32.0, many.y + 6.0, &ink);
        let (send, is_ready) = (self.send(area), self.ready().is_ok());
        canvas.fill_rounded(send, 10.0, if is_ready { theme.accent } else { theme.selected })?;
        let label = engine.label("Send poll", Style::Strong, send.width)?;
        let tone = canvas.brush(if is_ready { theme.on_accent } else { theme.muted })?;
        label.draw(target, send.x + (send.width - label.width) / 2.0, send.y + 10.0, &tone);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_poll_needs_a_question_and_two_different_answers() {
        let mut page = PollPage::new(1);
        assert!(page.ready().is_err());
        for (at, text) in ["نتغدى فين؟", "بيتزا", "بيتزا "].iter().enumerate() {
            page.at = at;
            page.write(text);
        }
        assert_eq!(page.ready(), Err("Two answers are the same."));
        page.write("كشري");
        assert_eq!(page.ready(), Ok(("نتغدى فين؟".into(), vec!["بيتزا".into(), "كشري".into()])));
        assert_eq!(page.lines.len(), 4, "there is room for another");
    }

    #[test]
    fn it_ends_at_twelve_answers_which_all_fit() {
        let area = Rect { x: 0.0, y: 0.0, width: 600.0, height: 640.0 };
        let mut page = PollPage::new(1);
        for at in 0..=MOST {
            page.at = at;
            page.write(&at.to_string());
        }
        assert_eq!(page.lines.len(), MOST + 1);
        assert_eq!(page.ready().unwrap().1.len(), MOST);
        assert!(page.send(area).bottom() <= area.height);
        for at in 0..page.lines.len() {
            let place = page.line(area, at);
            assert_eq!(page.hit(place.x + 5.0, place.y + 5.0, area), Some(Press::Line(at)));
        }
    }
}
