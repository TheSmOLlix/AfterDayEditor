//! Shows the Markdown that models write: headings, lists, bold, italic, code, quotes and tables.
//! What is not understood stays on the screen as it was written.

use egui::text::{LayoutJob, TextFormat};

#[derive(Debug, Default, Clone, Copy, PartialEq)]
struct Style {
    bold: bool,
    italic: bool,
    code: bool,
    strike: bool,
}

/// Where the mark that closes what `mark` opened stands in `rest`.
fn closing(rest: &str, mark: &str) -> Option<usize> {
    if mark == "`" {
        return rest.find(mark).filter(|at| *at > 0);
    }
    // "2 * 3 * 4" is no italic: a mark touches the words it is around.
    if rest.starts_with(char::is_whitespace) {
        return None;
    }
    rest.match_indices(mark)
        // Of three stars the first closes the italic inside, the other two the bold around it.
        .map(|(at, _)| {
            if mark == "**" && rest[at + 2..].starts_with('*') {
                at + 1
            } else {
                at
            }
        })
        .find(|&at| {
            at > 0
            && !rest[..at].ends_with(char::is_whitespace)
            // The first star of a pair does not close a single one.
            && (mark != "*" || (!rest[at + 1..].starts_with('*') && !rest[..at].ends_with('*')))
        })
}

fn push(spans: &mut Vec<(String, Style)>, text: &str, style: Style) {
    match spans.last_mut() {
        Some((last, as_it_is)) if *as_it_is == style => last.push_str(text),
        _ if !text.is_empty() => spans.push((text.to_string(), style)),
        _ => {}
    }
}

/// The pieces of one line, each with its style.
fn inline(text: &str, style: Style, spans: &mut Vec<(String, Style)>) {
    let mut rest = text;
    'text: while let Some(first) = rest.chars().next() {
        for mark in ["`", "**", "~~", "*"] {
            let Some(after) = rest.strip_prefix(mark) else {
                continue;
            };
            let Some(end) = closing(after, mark) else {
                continue;
            };
            let mut inner = style;
            match mark {
                "`" => inner.code = true,
                "**" => inner.bold = true,
                "~~" => inner.strike = true,
                _ => inner.italic = true,
            }
            if inner.code {
                push(spans, &after[..end], inner);
            } else {
                inline(&after[..end], inner, spans);
            }
            rest = &after[end + mark.len()..];
            continue 'text;
        }
        // A mark that opens nothing is shown whole.
        let length = if rest.starts_with("**") || rest.starts_with("~~") {
            2
        } else {
            first.len_utf8()
        };
        push(spans, &rest[..length], style);
        rest = &rest[length..];
    }
}

fn job(ui: &egui::Ui, text: &str, size: f32, heading: bool) -> LayoutJob {
    let mut spans = Vec::new();
    inline(
        text,
        Style {
            bold: heading,
            ..Style::default()
        },
        &mut spans,
    );
    let visuals = ui.visuals();
    let mut job = LayoutJob::default();
    for (piece, style) in spans {
        // The editor has no bold letters, so what is strong is brighter.
        let color = if style.bold {
            visuals.strong_text_color()
        } else {
            visuals.text_color()
        };
        let mut format = TextFormat {
            font_id: if style.code {
                egui::FontId::monospace(size - 1.0)
            } else {
                egui::FontId::proportional(size)
            },
            color,
            italics: style.italic,
            ..TextFormat::default()
        };
        if style.code {
            format.background = visuals.extreme_bg_color;
        }
        if style.strike {
            format.strikethrough = egui::Stroke::new(1.0, color);
        }
        job.append(&piece, 0.0, format);
    }
    job
}

/// `- item` or `3. item`: what stands before the item, and the item.
fn list_item(line: &str) -> Option<(&str, &str)> {
    if let Some(item) = ["- ", "* ", "+ "]
        .iter()
        .find_map(|mark| line.strip_prefix(mark))
    {
        return Some(("•", item));
    }
    let digits = line.len() - line.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let item = line[digits..].strip_prefix(". ")?;
    (digits > 0).then(|| (&line[..digits + 1], item))
}

fn heading(line: &str) -> Option<(usize, &str)> {
    let level = line.len() - line.trim_start_matches('#').len();
    let title = line[level..].strip_prefix(' ')?;
    (1..=6).contains(&level).then_some((level, title))
}

/// The cells of a row of a table.
fn cells(line: &str) -> Vec<&str> {
    line.trim_matches('|').split('|').map(str::trim).collect()
}

/// The line under the head of a table, such as `|---|:--:|`.
fn is_ruler(line: &str) -> bool {
    line.contains('-') && line.chars().all(|c| matches!(c, '|' | '-' | ':' | ' '))
}

pub fn show(ui: &mut egui::Ui, text: &str) {
    let size = egui::TextStyle::Body.resolve(ui.style()).size;
    let mut lines = text.lines().peekable();
    let mut block = 0;
    while let Some(line) = lines.next() {
        block += 1;
        let bare = line.trim();
        if bare.starts_with("```") {
            let mut code = Vec::new();
            for line in lines.by_ref() {
                if line.trim().starts_with("```") {
                    break;
                }
                code.push(line);
            }
            egui::Frame::new()
                .fill(ui.visuals().extreme_bg_color)
                .inner_margin(6.0)
                .corner_radius(4.0)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.add(
                        egui::Label::new(egui::RichText::new(code.join("\n")).monospace()).wrap(),
                    );
                });
        } else if bare.starts_with('|') {
            let mut rows = vec![cells(bare)];
            while let Some(next) = lines.next_if(|line| line.trim().starts_with('|')) {
                if !is_ruler(next.trim()) {
                    rows.push(cells(next.trim()));
                }
            }
            egui::ScrollArea::horizontal()
                .id_salt(("table", block))
                .show(ui, |ui| {
                    egui::Grid::new(("cells", block))
                        .striped(true)
                        .show(ui, |ui| {
                            for (number, row) in rows.iter().enumerate() {
                                for cell in row {
                                    ui.add(
                                        egui::Label::new(job(ui, cell, size, number == 0)).extend(),
                                    );
                                }
                                ui.end_row();
                            }
                        });
                });
        } else if bare.is_empty() {
            ui.add_space(6.0);
        } else if bare.len() >= 3
            && ["-", "*", "_"]
                .iter()
                .any(|c| bare.replace(c, "").is_empty())
        {
            ui.separator();
        } else if let Some((level, title)) = heading(bare) {
            let bigger = [6.0, 4.0, 2.0].get(level - 1).copied().unwrap_or(0.0);
            ui.add(egui::Label::new(job(ui, title, size + bigger, true)).wrap());
        } else if let Some((mark, item)) = list_item(bare) {
            let depth = (line.len() - line.trim_start().len()) / 2;
            ui.horizontal_top(|ui| {
                ui.add_space(4.0 + 14.0 * depth.min(4) as f32);
                ui.label(mark);
                ui.add(egui::Label::new(job(ui, item, size, false)).wrap());
            });
        } else if let Some(quoted) = bare.strip_prefix('>') {
            ui.indent(("quote", block), |ui| {
                ui.add(egui::Label::new(job(ui, quoted.trim_start(), size, false)).wrap());
            });
        } else {
            ui.add(egui::Label::new(job(ui, line, size, false)).wrap());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Vec<(String, Style)> {
        let mut spans = Vec::new();
        inline(text, Style::default(), &mut spans);
        spans
    }

    #[test]
    fn marks_become_styles() {
        let plain = Style::default();
        let bold = Style {
            bold: true,
            ..plain
        };
        let code = Style {
            code: true,
            ..plain
        };
        let both = Style {
            italic: true,
            ..bold
        };
        assert_eq!(
            read("**Sceny:** i `a * b`"),
            [
                ("Sceny:".into(), bold),
                (" i ".into(), plain),
                ("a * b".into(), code)
            ]
        );
        assert_eq!(read("**a *b***"), [("a ".into(), bold), ("b".into(), both)]);
    }

    #[test]
    fn what_is_no_mark_stays() {
        for text in [
            "2 * 3 * 4",
            "set_sun_shadows",
            "**open",
            "a ` b",
            "żółć ** ",
        ] {
            assert_eq!(read(text), [(text.to_string(), Style::default())], "{text}");
        }
    }

    #[test]
    fn lines_are_told_apart() {
        assert_eq!(list_item("- mesh"), Some(("•", "mesh")));
        assert_eq!(list_item("12. mesh"), Some(("12.", "mesh")));
        assert_eq!(list_item("1.5 metres"), None);
        assert_eq!(heading("## Sceny"), Some((2, "Sceny")));
        assert_eq!(heading("#hashtag"), None);
        assert!(is_ruler("|---|:--:|"));
        assert!(!is_ruler("| a | b |"));
    }
}
