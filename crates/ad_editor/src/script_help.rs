//! What the script editor offers while somebody writes. It comes from the documentation, which a
//! test keeps complete, so every function of the engine is here.

use std::ops::Range;
use std::sync::OnceLock;

const PAGE: &str = include_str!("../../../docs/skrypty.md");
/// Tables whose functions are called with a dot.
const TABLES: [&str; 4] = ["World", "Engine", "Input", "Net"];

pub struct Hint {
    /// `World`, `:` for what actors have, or empty for functions that the engine calls.
    group: &'static str,
    name: &'static str,
    pub signature: &'static str,
    pub description: String,
}

impl Hint {
    /// What to put in place of the word, and how many characters of it stay before the cursor.
    fn insert(&self) -> (String, usize) {
        let name = self.name.chars().count();
        if self.group.is_empty() {
            let head = format!("{}\n    ", self.signature);
            return (format!("{head}\nend"), head.chars().count());
        }
        let rest = &self.signature[self.signature.find(self.name).unwrap_or(0) + self.name.len()..];
        match rest {
            "()" => (format!("{}()", self.name), name + 2),
            _ if rest.starts_with('{') => (format!("{}{{}}", self.name), name + 1),
            _ => (format!("{}()", self.name), name + 1),
        }
    }
}

fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// The rows of the tables that begin with one or more functions in backticks.
fn all() -> &'static [Hint] {
    static ALL: OnceLock<Vec<Hint>> = OnceLock::new();
    ALL.get_or_init(|| {
        let mut hints = Vec::new();
        for row in PAGE.lines().filter_map(|line| line.strip_prefix("| `")) {
            let Some((functions, description)) = row.trim_end_matches([' ', '|']).split_once(" | ") else {
                continue;
            };
            for signature in functions.split('`').step_by(2).filter(|text| text.contains(['(', '{'])) {
                let head = signature.find(['(', '{']).unwrap_or(0);
                let (group, name) = match signature[..head].find(['.', ':']) {
                    Some(at) if signature.as_bytes()[at] == b':' => (":", &signature[at + 1..head]),
                    Some(at) => (&signature[..at], &signature[at + 1..head]),
                    None => ("", &signature[..head]),
                };
                let known = matches!(group, "" | ":") || TABLES.contains(&group);
                if known && !name.is_empty() && name.chars().all(is_word) {
                    // Only the text of a link, without where it leads.
                    let description = description.replace(['`', '*', '['], "");
                    let description = description.split("](").enumerate().map(|(i, part)| match i {
                        0 => part,
                        _ => part.split_once(')').map_or("", |(_, rest)| rest),
                    });
                    hints.push(Hint { group, name, signature, description: description.collect() });
                }
            }
        }
        hints
    })
}

/// What could follow at the cursor, and the bytes of the word that it replaces.
pub fn suggest(source: &str, cursor_char: usize) -> Option<(Range<usize>, Vec<&'static Hint>)> {
    let cursor = source.char_indices().nth(cursor_char).map_or(source.len(), |(byte, _)| byte);
    if in_literal(source, cursor) {
        return None;
    }
    let line = &source[source[..cursor].rfind('\n').map_or(0, |at| at + 1)..cursor];
    let before = line.trim_end_matches(is_word);
    let word = &line[before.len()..];
    let group = if let Some(owner) = before.strip_suffix(':') {
        owner.ends_with(|c: char| is_word(c) || c == ')' || c == ']').then_some(":")?
    } else if let Some(owner) = before.strip_suffix('.') {
        let table = &owner[owner.trim_end_matches(is_word).len()..];
        TABLES.into_iter().find(|name| *name == table)?
    } else if before.trim() == "function" && before.ends_with(' ') && !word.is_empty() {
        ""
    } else {
        return None;
    };
    let found: Vec<_> = all()
        .iter()
        .filter(|hint| hint.group == group && hint.name.starts_with(word))
        // It is all there already.
        .filter(|hint| hint.name != word || !source[cursor..].starts_with(['(', '{']))
        .take(12)
        .collect();
    (!found.is_empty()).then(|| (cursor - word.len()..cursor, found))
}

/// Puts a hint into the text and returns the character where the cursor belongs.
pub fn insert(source: &mut String, place: Range<usize>, hint: &Hint) -> usize {
    let start = source[..place.start].chars().count();
    let (text, cursor) = hint.insert();
    source.replace_range(place, &text);
    start + cursor
}

fn in_literal(source: &str, end: usize) -> bool {
    let mut chars = source[..end].chars().peekable();
    let mut quote = None;
    let mut comment = false;
    while let Some(c) = chars.next() {
        match quote {
            _ if comment => comment = c != '\n',
            Some(_) if c == '\\' => {
                chars.next();
            }
            Some(end) => quote = quote.filter(|_| c != end),
            None if c == '-' && chars.peek() == Some(&'-') => comment = true,
            None if c == '\'' || c == '"' => quote = Some(c),
            None => {}
        }
    }
    comment || quote.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(source: &str) -> Vec<&'static str> {
        let found = suggest(source, source.chars().count());
        found.map(|(_, hints)| hints.iter().map(|hint| hint.name).collect()).unwrap_or_default()
    }

    #[test]
    fn all_functions_are_offered_where_they_belong() {
        assert!(all().len() > 120, "only {}", all().len());
        assert_eq!(names("x = 1\n  self:set_po"), ["set_position"]);
        assert_eq!(names("local gracz = 1; gracz:hu"), ["hud"]);
        assert_eq!(names("World.find_path(World.find_a"), ["find_actor"]);
        assert_eq!(names("Engine.aft"), ["after"]);
        assert_eq!(names("function OnE"), ["OnEnter", "OnExit"]);
        for nothing in ["-- self:set_p", "'World.fi", "wart.fi", "set_po", "function ", "World.nope", "x ="] {
            assert_eq!(names(nothing), [""; 0], "{nothing}");
        }
    }

    #[test]
    fn a_hint_leaves_the_cursor_where_one_goes_on() {
        let write = |text: &str| {
            let mut source = text.to_string();
            let (place, hints) = suggest(&source, text.chars().count()).unwrap();
            let cursor = insert(&mut source, place, hints[0]);
            source.insert(source.char_indices().nth(cursor).map_or(source.len(), |(at, _)| at), '|');
            source
        };
        assert_eq!(write("-- żółw\nself:set_posi"), "-- żółw\nself:set_position(|)");
        assert_eq!(write("self:get_posi"), "self:get_position()|");
        assert_eq!(write("World.spawn_part"), "World.spawn_particles{|}");
        assert_eq!(write("function OnUs"), "function OnUse(self, gracz)\n    |\nend");
    }
}
