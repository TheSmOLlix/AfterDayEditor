//! A keyboard on the screen, for tablets: Android gives its own one only to programs written in
//! Java, and none of them has the signs that a script needs close at hand.
//!
//! Its fingers never reach egui. A field would lose the focus if they did.

use std::collections::HashMap;

use egui::{Align2, Color32, Event, FontId, Key, Modifiers, Pos2, Rect, Stroke, StrokeKind, Vec2};

use crate::touch::Phase;

/// Seconds until a held key repeats itself, and between two repeats.
const REPEAT: (f64, f64) = (0.4, 0.045);
const ROWS: f32 = 6.0;

#[derive(Clone, Copy, Default, PartialEq, Debug)]
enum Page {
    #[default]
    Letters,
    Signs,
    /// Letters with marks.
    Marks,
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Shift {
    #[default]
    Off,
    /// For one letter.
    Once,
    Locked,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Act {
    Type(char),
    Press(Key),
    /// Together with the control key.
    Command(Key),
    Shift,
    Turn(Page),
    Copy,
    Cut,
    Paste,
    Hide,
}

struct Cap {
    rect: Rect,
    act: Act,
}

struct Held {
    act: Act,
    /// When it types again.
    again: f64,
}

pub struct Keyboard {
    /// A field waits for text.
    wanted: bool,
    /// Put away by hand, until the next field.
    hidden: bool,
    rect: Option<Rect>,
    page: Page,
    shift: Shift,
    held: HashMap<u64, Held>,
    events: Vec<Event>,
    paste: bool,
    now: f64,
}

impl Default for Keyboard {
    fn default() -> Self {
        Self {
            wanted: false,
            hidden: false,
            rect: None,
            page: Page::Letters,
            shift: Shift::Off,
            held: HashMap::new(),
            events: Vec::new(),
            paste: false,
            now: 0.0,
        }
    }
}

const LETTERS: [&str; 4] = ["1234567890", "qwertyuiop", "asdfghjkl", "zxcvbnm"];
const SIGNS: [&str; 4] = ["1234567890", "()[]{}<>=~", "+-*/%^#\"'", "_:;!?&|\\@$"];
const MARKS: [&str; 4] = ["1234567890", "ąćęłńóśźż", "äöüßéèêñ", "áàâçíîôúů"];

fn rows(page: Page) -> [&'static str; 4] {
    match page {
        Page::Letters => LETTERS,
        Page::Signs => SIGNS,
        Page::Marks => MARKS,
    }
}

/// Every key with its place.
fn caps(rect: Rect, page: Page) -> Vec<Cap> {
    let high = rect.height() / ROWS;
    let mut caps = Vec::new();
    let mut row = |number: usize, keys: &[(Act, f32)]| {
        let whole: f32 = keys.iter().map(|(_, width)| width).sum();
        // The short rows of a real keyboard are shifted, not stretched.
        let unit = rect.width() / whole.max(11.0);
        let mut x = rect.center().x - whole * unit * 0.5;
        let y = rect.top() + number as f32 * high;
        for &(act, width) in keys {
            let size = Vec2::new(width * unit, high);
            caps.push(Cap { rect: Rect::from_min_size(Pos2::new(x, y), size), act });
            x += size.x;
        }
    };
    let types = |text: &str| text.chars().map(|c| (Act::Type(c), 1.0)).collect::<Vec<_>>();
    let [digits, first, second, third] = rows(page).map(types);
    row(0, &[
        (Act::Hide, 1.2),
        (Act::Command(Key::Z), 1.0),
        (Act::Command(Key::A), 1.0),
        (Act::Cut, 1.0),
        (Act::Copy, 1.0),
        (Act::Paste, 1.0),
        (Act::Press(Key::ArrowLeft), 1.0),
        (Act::Press(Key::ArrowRight), 1.0),
        (Act::Press(Key::ArrowUp), 1.0),
        (Act::Press(Key::ArrowDown), 1.0),
        (Act::Press(Key::Tab), 1.0),
    ]);
    row(1, &[digits, vec![(Act::Press(Key::Backspace), 1.4)]].concat());
    row(2, &first);
    row(3, &[second, vec![(Act::Press(Key::Enter), 1.6)]].concat());
    row(4, &[vec![(Act::Shift, 1.5)], third, vec![(Act::Type(','), 1.0), (Act::Type('.'), 1.0)]].concat());
    let other = |shown: Page| if page == shown { Page::Letters } else { shown };
    row(5, &[
        (Act::Turn(other(Page::Signs)), 1.5),
        (Act::Turn(other(Page::Marks)), 1.5),
        (Act::Type('-'), 1.0),
        (Act::Type(' '), 5.0),
        (Act::Type('='), 1.0),
        (Act::Type('"'), 1.0),
        (Act::Press(Key::Delete), 1.2),
    ]);
    caps
}

fn label(act: Act, big: bool) -> String {
    let fixed = match act {
        Act::Type(' ') => "",
        Act::Type(c) if big => return c.to_uppercase().collect(),
        Act::Type(c) => return c.to_string(),
        Act::Press(Key::Backspace) => "⬅ Back",
        Act::Press(Key::Delete) => "Del",
        Act::Press(Key::Enter) => "Enter",
        Act::Press(Key::Tab) => "Tab",
        Act::Press(Key::ArrowLeft) => "⏴",
        Act::Press(Key::ArrowRight) => "⏵",
        Act::Press(Key::ArrowUp) => "⏶",
        Act::Press(Key::ArrowDown) => "⏷",
        Act::Command(Key::A) => "All",
        Act::Command(_) => "Undo",
        Act::Press(_) => "?",
        Act::Shift => "Shift",
        Act::Turn(Page::Letters) => "abc",
        Act::Turn(Page::Signs) => "{ } +",
        Act::Turn(Page::Marks) => "ąęö",
        Act::Copy => "Copy",
        Act::Cut => "Cut",
        Act::Paste => "Paste",
        Act::Hide => "Hide",
    };
    fixed.to_string()
}

impl Keyboard {
    /// Called after every frame: whether a field has the focus.
    pub fn follow(&mut self, wanted: bool) {
        if !wanted {
            self.hidden = false;
        }
        self.wanted = wanted;
    }

    pub fn is_open(&self) -> bool {
        self.wanted && !self.hidden
    }

    pub fn is_held(&self) -> bool {
        !self.held.is_empty()
    }

    /// A real keyboard is there, or somebody pressed "back".
    pub fn hide(&mut self) {
        self.hidden = self.wanted;
    }

    /// Takes the bottom of the screen for itself while it is needed.
    pub fn show(&mut self, ui: &mut egui::Ui) {
        self.now = ui.input(|i| i.time);
        if !self.is_open() {
            self.rect = None;
            self.held.clear();
            return;
        }
        let screen = ui.ctx().content_rect();
        let high = (screen.height() * 0.46).min(ROWS * 50.0);
        // No panel: it would count as a new part of the screen, all after it would get new names,
        // and the field would lose the focus.
        let mut rect = ui.max_rect();
        ui.set_max_height(rect.height() - high);
        rect.min.y = rect.max.y - high;
        let rect = rect.shrink(3.0);
        self.rect = Some(rect);
        // Over the windows of the editor.
        let layer = egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("screen_keyboard"));
        let painter = ui.ctx().layer_painter(layer);
        painter.rect_filled(rect.expand(3.0), 0.0, Color32::from_rgb(20, 22, 26));
        let big = self.shift != Shift::Off;
        for cap in caps(rect, self.page) {
            let held = self.held.values().any(|held| held.act == cap.act);
            let shifted = cap.act == Act::Shift && big;
            let fill = match cap.act {
                _ if held || shifted => Color32::from_rgb(64, 120, 200),
                Act::Type(_) => Color32::from_rgb(58, 62, 70),
                _ => Color32::from_rgb(38, 41, 48),
            };
            let place = cap.rect.shrink2(Vec2::new(2.5, 3.0));
            painter.rect_filled(place, 6.0, fill);
            if self.shift == Shift::Locked && cap.act == Act::Shift {
                painter.rect_stroke(place, 6.0, Stroke::new(2.0, Color32::WHITE), StrokeKind::Inside);
            }
            let text = label(cap.act, big);
            let size = if text.chars().count() > 1 { 14.0 } else { 20.0 };
            painter.text(place.center(), Align2::CENTER_CENTER, text, FontId::proportional(size), Color32::WHITE);
        }
        if !self.held.is_empty() {
            ui.ctx().request_repaint();
        }
    }

    /// What it leaves free of the screen.
    pub fn room(&self, ctx: &egui::Context) -> Rect {
        let mut screen = ctx.content_rect();
        if let Some(rect) = self.rect {
            screen.max.y = rect.top();
        }
        screen
    }

    /// True if the finger is the keyboard's.
    pub fn finger(&mut self, id: u64, phase: Phase, at: Pos2) -> bool {
        match phase {
            Phase::Down => {
                let Some(rect) = self.rect.filter(|rect| rect.contains(at)) else {
                    return false;
                };
                if let Some(cap) = caps(rect, self.page).into_iter().find(|cap| cap.rect.contains(at)) {
                    self.act(cap.act);
                    self.held.insert(id, Held { act: cap.act, again: self.now + REPEAT.0 });
                }
                true
            }
            Phase::Move => self.held.contains_key(&id),
            Phase::Up => self.held.remove(&id).is_some(),
        }
    }

    fn act(&mut self, act: Act) {
        match act {
            Act::Type(c) => {
                let big = self.shift != Shift::Off;
                let text = if big { c.to_uppercase().collect() } else { c.to_string() };
                self.events.push(Event::Text(text));
                if self.shift == Shift::Once && c.is_alphabetic() {
                    self.shift = Shift::Off;
                }
            }
            Act::Press(key) => self.press(key, Modifiers::NONE),
            Act::Command(key) => self.press(key, Modifiers::COMMAND),
            Act::Shift => {
                self.shift = match self.shift {
                    Shift::Off => Shift::Once,
                    Shift::Once => Shift::Locked,
                    Shift::Locked => Shift::Off,
                }
            }
            Act::Turn(page) => self.page = page,
            Act::Copy => self.events.push(Event::Copy),
            Act::Cut => self.events.push(Event::Cut),
            Act::Paste => self.paste = true,
            Act::Hide => self.hide(),
        }
    }

    fn press(&mut self, key: Key, modifiers: Modifiers) {
        for pressed in [true, false] {
            self.events.push(Event::Key { key, physical_key: None, pressed, repeat: false, modifiers });
        }
    }

    /// What was typed since the last call, for egui.
    pub fn take_events(&mut self, clipboard: impl FnOnce() -> Option<String>) -> Vec<Event> {
        let now = self.now;
        let due = |held: &&mut Held| {
            let typing = matches!(held.act, Act::Type(_) | Act::Press(_));
            typing && held.act != Act::Press(Key::Enter) && held.act != Act::Press(Key::Tab) && now >= held.again
        };
        let mut again = Vec::new();
        for held in self.held.values_mut().filter(due) {
            held.again = now + REPEAT.1;
            again.push(held.act);
        }
        for act in again {
            self.act(act);
        }
        if std::mem::take(&mut self.paste) {
            self.events.extend(clipboard().map(Event::Paste));
        }
        std::mem::take(&mut self.events)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open() -> Keyboard {
        let rect = Rect::from_min_size(Pos2::new(0.0, 400.0), Vec2::new(1000.0, 300.0));
        Keyboard { wanted: true, rect: Some(rect), ..Default::default() }
    }

    fn tap(keyboard: &mut Keyboard, act: Act) {
        let caps = caps(keyboard.rect.unwrap(), keyboard.page);
        let at = caps.iter().find(|cap| cap.act == act).unwrap().rect.center();
        assert!(keyboard.finger(1, Phase::Down, at));
        assert!(keyboard.finger(1, Phase::Up, at));
    }

    fn typed(keyboard: &mut Keyboard) -> String {
        let events = keyboard.take_events(|| Some("pasted".into()));
        let text = events.into_iter().filter_map(|event| match event {
            Event::Text(text) | Event::Paste(text) => Some(text),
            _ => None,
        });
        text.collect()
    }

    #[test]
    fn it_types_letters_signs_and_marks() {
        let mut keyboard = open();
        tap(&mut keyboard, Act::Shift);
        tap(&mut keyboard, Act::Type('l'));
        tap(&mut keyboard, Act::Type('u'));
        tap(&mut keyboard, Act::Turn(Page::Signs));
        tap(&mut keyboard, Act::Type('('));
        tap(&mut keyboard, Act::Turn(Page::Marks));
        tap(&mut keyboard, Act::Type('ż'));
        tap(&mut keyboard, Act::Paste);
        assert_eq!(typed(&mut keyboard), "Lu(żpasted");
    }

    #[test]
    fn a_held_key_repeats_and_fingers_elsewhere_are_not_taken() {
        let mut keyboard = open();
        let place = caps(keyboard.rect.unwrap(), Page::Letters);
        let at = place.iter().find(|cap| cap.act == Act::Press(Key::Backspace)).unwrap().rect.center();
        assert!(keyboard.finger(1, Phase::Down, at));
        assert_eq!(keyboard.take_events(|| None).len(), 2);
        assert!(keyboard.take_events(|| None).is_empty());
        keyboard.now += 1.0;
        assert_eq!(keyboard.take_events(|| None).len(), 2);
        assert!(!keyboard.finger(2, Phase::Down, Pos2::new(500.0, 100.0)));
        assert!(!keyboard.finger(2, Phase::Up, Pos2::new(500.0, 450.0)));
    }

    #[test]
    fn every_key_lies_on_the_keyboard_and_none_over_another() {
        for page in [Page::Letters, Page::Signs, Page::Marks] {
            let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(700.0, 280.0));
            let caps = caps(rect, page);
            for (i, a) in caps.iter().enumerate() {
                assert!(rect.expand(0.1).contains_rect(a.rect), "{:?}", a.act);
                assert!(a.rect.width() > 40.0, "{:?} is too narrow for a finger", a.act);
                for b in &caps[i + 1..] {
                    assert!(!a.rect.shrink(0.1).intersects(b.rect.shrink(0.1)), "{:?} {:?}", a.act, b.act);
                }
            }
        }
    }

    #[test]
    fn it_comes_with_a_field_and_can_be_put_away() {
        let mut keyboard = Keyboard::default();
        assert!(!keyboard.is_open());
        keyboard.follow(true);
        assert!(keyboard.is_open());
        keyboard.hide();
        keyboard.follow(true);
        assert!(!keyboard.is_open());
        keyboard.follow(false);
        keyboard.follow(true);
        assert!(keyboard.is_open());
    }
}
