//! Fullscreen text is indexed by logical line and byte offset. Reflow only
//! the visible window, retaining the same text anchor when a terminal resizes.
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Anchor {
    pub line: usize,
    byte: usize,
}

impl Anchor {
    pub fn byte(self) -> usize {
        self.byte
    }

    pub fn line(line: usize) -> Self {
        Self { line, byte: 0 }
    }

    pub fn at_match(line: usize, text: &str, query: &str) -> Self {
        let lower = text.to_lowercase();
        let offset = lower.find(&query.to_lowercase()).unwrap_or(0);
        let byte = if text.is_ascii() {
            offset
        } else {
            // Case folding may change the number of bytes before a match.
            let mut remaining = offset;
            text.char_indices()
                .find(|(_, ch)| {
                    let size = ch.to_lowercase().map(char::len_utf8).sum::<usize>();
                    if remaining < size {
                        return true;
                    }
                    remaining -= size;
                    false
                })
                .map_or(0, |(i, _)| i)
        };
        Self { line, byte }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Viewport {
    pub columns: usize,
    pub rows: usize,
}

impl Viewport {
    pub fn page_size(self) -> isize {
        if self.rows == 0 {
            10
        } else {
            self.rows as isize
        }
    }

    pub fn fit(self, lines: &[String], mut top: Anchor) -> Anchor {
        if lines.is_empty() {
            return Anchor::default();
        }
        if top.line >= lines.len() {
            return self.end(lines);
        }
        if top.byte != 0 {
            top.byte = fragments(&lines[top.line], self.columns)
                .take_while(|(i, _)| *i <= top.byte)
                .last()
                .map_or(0, |(i, _)| i);
        }
        // Even without wrapping, there are enough lines to fill this page.
        if lines.len() - top.line >= self.rows {
            top
        } else {
            top.min(self.end(lines))
        }
    }

    pub fn end(self, lines: &[String]) -> Anchor {
        self.back(lines, Anchor::line(lines.len()), self.rows.max(1))
    }

    fn back(self, lines: &[String], start: Anchor, mut count: usize) -> Anchor {
        let mut line = start.line;
        let mut end = start.byte;
        loop {
            if end > 0 {
                let text = &lines[line][..end];
                let parts = fragments(text, self.columns).count();
                if parts >= count {
                    let byte = fragments(text, self.columns).nth(parts - count).unwrap().0;
                    return Anchor { line, byte };
                }
                count -= parts;
            }
            if line == 0 {
                return Anchor::default();
            }
            line -= 1;
            end = lines[line].len();
            if end == 0 {
                count -= 1;
                if count == 0 {
                    return Anchor::line(line);
                }
            }
        }
    }

    pub fn scroll(self, lines: &[String], start: Anchor, delta: isize) -> Anchor {
        let start = self.fit(lines, start);
        if delta < 0 {
            self.back(lines, start, delta.unsigned_abs())
        } else {
            self.from(lines, start)
                .nth(delta as usize)
                .map_or_else(|| self.end(lines), |(anchor, _)| self.fit(lines, anchor))
        }
    }

    pub fn from(self, lines: &[String], start: Anchor) -> impl Iterator<Item = (Anchor, &str)> {
        lines
            .iter()
            .enumerate()
            .skip(start.line)
            .flat_map(move |(line, text)| {
                let base = if line == start.line { start.byte } else { 0 };
                fragments(&text[base..], self.columns).map(move |(offset, part)| {
                    (
                        Anchor {
                            line,
                            byte: base + offset,
                        },
                        part,
                    )
                })
            })
    }
}

pub(crate) fn fragments(text: &str, width: usize) -> impl Iterator<Item = (usize, &str)> {
    let mut offset = 0;
    let mut done = false;
    std::iter::from_fn(move || {
        if done {
            return None;
        }
        let start = offset;
        let rest = &text[offset..];
        if width == 0 || rest.len() <= width {
            offset = text.len();
        } else if rest.is_char_boundary(width)
            && rest[..width].is_ascii()
            && rest.as_bytes()[width].is_ascii()
        {
            offset += width;
        } else {
            let mut remaining = width;
            for g in rest.graphemes(true) {
                let cells = g.width();
                if cells > remaining && offset > start {
                    break;
                }
                remaining = remaining.saturating_sub(cells);
                offset += g.len();
            }
        }
        done = offset == text.len();
        Some((start, &text[start..offset]))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forward_and_reverse_scroll_agree_across_empty_lines_and_multicell_text() {
        let text = [
            "",
            "abc界界defg",
            "",
            "e\u{301}é🙂b",
            "1234",
            "",
            "123456789",
        ]
        .map(String::from);
        for cols in 2..10 {
            for rows in 1..8 {
                let view = Viewport {
                    columns: cols,
                    rows,
                };
                let all = view.from(&text, Anchor::default()).collect::<Vec<_>>();
                assert_eq!(
                    all.iter().map(|(_, s)| *s).collect::<String>(),
                    text.concat()
                );
                let last = all.len().saturating_sub(rows);
                assert_eq!(view.end(&text), all[last].0);
                for i in 0..=last {
                    let anchor = all[i].0;
                    assert_eq!(view.scroll(&text, anchor, 1), all[(i + 1).min(last)].0);
                    assert_eq!(view.scroll(&text, anchor, -1), all[i.saturating_sub(1)].0);
                    assert_eq!(
                        view.scroll(&text, anchor, -(rows as isize)),
                        all[i.saturating_sub(rows)].0
                    );
                }
            }
        }
    }
}
