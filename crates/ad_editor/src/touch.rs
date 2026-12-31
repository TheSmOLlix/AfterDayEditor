//! Plays with fingers what was made for mouse and keyboard: a finger is the mouse, and a stick
//! and some buttons on the screen press the keys.

use std::collections::{BTreeSet, HashMap};

use egui::{Align2, Color32, FontId, Key, Pos2, Rect, Stroke, Vec2};

/// The buttons: label, key, offset from the bottom right corner and radius, in parts of the
/// screen's height.
const BUTTONS: [(&str, Key, [f32; 2], f32); 4] = [
    ("JUMP", Key::Space, [0.17, 0.19], 0.105),
    ("E", Key::E, [0.39, 0.12], 0.07),
    ("F", Key::F, [0.37, 0.31], 0.07),
    ("MENU", Key::Escape, [0.56, 0.085], 0.055),
];
/// How far the stick must be pushed, in parts of its radius, before a key goes down.
const DEAD: f32 = 0.35;
/// A stick that a script draws is read as a direction: from where on it counts, and from where
/// on it counts as pushed all the way.
const PUSH: [f32; 2] = [0.14, 0.85];

/// Which fingers are not the mouse. All in points.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Layout {
    #[default]
    None,
    /// The stick and the buttons below, drawn here.
    Plain,
    /// What the game's script draws itself.
    Own {
        /// Key, middle and radius.
        buttons: Vec<(Key, Pos2, f32)>,
        /// Where a thumb may land to hold the stick, and its radius.
        stick: Option<(Rect, f32)>,
    },
}

#[derive(Clone, Copy, PartialEq)]
pub enum Phase {
    Down,
    Move,
    Up,
}

#[derive(Clone, Copy)]
enum Finger {
    Mouse,
    /// Its middle, its radius and how far it is pushed.
    Stick { middle: Pos2, radius: f32, push: Vec2 },
    Button(Key),
    /// It held a stick that is gone.
    Idle,
}

#[derive(Default)]
pub struct Touch {
    fingers: HashMap<u64, Finger>,
    events: Vec<egui::Event>,
    keys: BTreeSet<Key>,
    told: BTreeSet<Key>,
    layout: Layout,
    /// Where the finger that is the mouse was, and how far it has gone.
    looks: Option<Pos2>,
    look: Vec2,
    /// A finger is the mouse here, whatever lies beneath.
    pub over: Vec<Rect>,
}

fn stick(screen: Rect) -> (Pos2, f32) {
    let h = screen.height();
    (screen.left_bottom() + Vec2::new(0.25, -0.24) * h, 0.15 * h)
}

fn button(screen: Rect, i: usize) -> (Pos2, f32) {
    let (_, _, [x, y], r) = BUTTONS[i];
    let h = screen.height();
    (screen.right_bottom() - Vec2::new(x, y) * h, r * h)
}

impl Layout {
    fn button_at(&self, at: Pos2, screen: Rect) -> Option<Key> {
        let hit = |middle: Pos2, radius: f32| middle.distance(at) <= radius;
        match self {
            Self::None => None,
            Self::Plain => (0..BUTTONS.len())
                .find(|&i| {
                    let (middle, radius) = button(screen, i);
                    hit(middle, radius)
                })
                .map(|i| BUTTONS[i].1),
            Self::Own { buttons, .. } => buttons.iter().find(|(_, middle, radius)| hit(*middle, *radius)).map(|b| b.0),
        }
    }

    /// The middle and the radius of the stick that a finger takes there.
    fn stick_at(&self, at: Pos2, screen: Rect) -> Option<(Pos2, f32)> {
        match self {
            Self::None => None,
            Self::Plain => Some(stick(screen)).filter(|(middle, radius)| middle.distance(at) <= radius * 1.4),
            Self::Own { stick, .. } => stick.filter(|(area, _)| area.contains(at)).map(|(_, radius)| (at, radius)),
        }
    }
}

impl Touch {
    /// What is on the screen from now on.
    pub fn set_layout(&mut self, layout: Layout) {
        let gone = matches!(layout, Layout::None | Layout::Own { stick: None, .. });
        self.layout = layout;
        if gone && self.stick().is_some() {
            for finger in self.fingers.values_mut() {
                if matches!(finger, Finger::Stick { .. }) {
                    *finger = Finger::Idle;
                }
            }
            self.press();
        }
    }

    /// While a finger holds the stick that a script draws: how far it is pushed, at most 1, and
    /// where its middle is.
    pub fn stick(&self) -> Option<(Vec2, Pos2)> {
        if self.layout == Layout::Plain {
            return None;
        }
        self.fingers.values().find_map(|finger| match *finger {
            Finger::Stick { middle, radius, push } => {
                let far = push.length() / radius.max(1.0);
                let strength = ((far - PUSH[0]) / (PUSH[1] - PUSH[0])).clamp(0.0, 1.0);
                Some((push.normalized() * strength, middle))
            }
            _ => None,
        })
    }

    /// `at` and `screen` are in points.
    pub fn finger(&mut self, id: u64, phase: Phase, at: Pos2, screen: Rect) {
        let click = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        match phase {
            Phase::Down => {
                let over = self.over.iter().any(|place| place.contains(at));
                let held = over || self.fingers.values().any(|f| matches!(f, Finger::Stick { .. }));
                let finger = if let Some(key) = self.layout.button_at(at, screen).filter(|_| !over) {
                    Finger::Button(key)
                } else if let Some((middle, radius)) = self.layout.stick_at(at, screen).filter(|_| !held) {
                    Finger::Stick { middle, radius, push: at - middle }
                } else if self.fingers.values().any(|f| matches!(f, Finger::Mouse)) {
                    return;
                } else {
                    self.events.push(egui::Event::PointerMoved(at));
                    self.events.push(click(true));
                    self.looks = Some(at).filter(|_| !over);
                    Finger::Mouse
                };
                self.fingers.insert(id, finger);
            }
            Phase::Move => match self.fingers.get_mut(&id) {
                Some(Finger::Mouse) => {
                    self.events.push(egui::Event::PointerMoved(at));
                    if let Some(before) = &mut self.looks {
                        self.look += at - std::mem::replace(before, at);
                    }
                }
                Some(Finger::Stick { middle, push, .. }) => *push = at - *middle,
                _ => {}
            },
            // No `PointerGone`: the screens want to know where the button was let go.
            Phase::Up => {
                if let Some(Finger::Mouse) = self.fingers.remove(&id) {
                    self.events.push(egui::Event::PointerMoved(at));
                    self.events.push(click(false));
                }
            }
        }
        self.press();
    }

    /// How far a finger turned the player since the last call. Scripts that draw their own stick
    /// turn it themselves.
    pub fn take_look(&mut self) -> Vec2 {
        let look = std::mem::take(&mut self.look);
        if self.layout == Layout::Plain { look } else { Vec2::ZERO }
    }

    /// The keys that went down or up since the last call.
    pub fn changed_keys(&mut self) -> Vec<(Key, bool)> {
        let before = std::mem::replace(&mut self.told, self.keys.clone());
        let up = before.difference(&self.keys).map(|key| (*key, false));
        up.chain(self.keys.difference(&before).map(|key| (*key, true))).collect()
    }

    /// A key from somewhere else, such as the phone's "back".
    pub fn key(&mut self, key: Key, pressed: bool) {
        self.events.push(egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Default::default(),
        });
    }

    fn press(&mut self) {
        let mut keys = BTreeSet::new();
        for finger in self.fingers.values() {
            match *finger {
                Finger::Mouse | Finger::Idle => {}
                Finger::Button(key) => {
                    keys.insert(key);
                }
                // A script reads the direction instead.
                Finger::Stick { .. } if self.layout != Layout::Plain => {}
                Finger::Stick { radius, push, .. } => {
                    let push = push / radius;
                    for (down, key) in [
                        (push.y < -DEAD, Key::W),
                        (push.y > DEAD, Key::S),
                        (push.x < -DEAD, Key::A),
                        (push.x > DEAD, Key::D),
                    ] {
                        if down {
                            keys.insert(key);
                        }
                    }
                }
            }
        }
        let before = std::mem::replace(&mut self.keys, keys);
        for key in before.difference(&self.keys.clone()) {
            self.key(*key, false);
        }
        for key in self.keys.clone().difference(&before) {
            self.key(*key, true);
        }
    }

    /// Lets go of everything, as when the game goes to the background.
    pub fn clear(&mut self, screen: Rect) {
        for id in self.fingers.keys().copied().collect::<Vec<_>>() {
            let at = Pos2::new(-1e4, -1e4);
            self.finger(id, Phase::Up, at, screen);
        }
    }

    /// What happened since the last call, for egui.
    pub fn take_events(&mut self) -> Vec<egui::Event> {
        std::mem::take(&mut self.events)
    }

    pub fn draw(&self, ctx: &egui::Context, screen: Rect) {
        if self.layout != Layout::Plain {
            return;
        }
        let layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("touch"));
        let painter = ctx.layer_painter(layer);
        let fill = |held| Color32::from_black_alpha(if held { 170 } else { 80 });
        let edge = Stroke::new(2.0, Color32::from_white_alpha(150));
        let (middle, radius) = stick(screen);
        let push = self.fingers.values().find_map(|f| match f {
            Finger::Stick { push, .. } => Some(*push),
            _ => None,
        });
        painter.circle(middle, radius, fill(false), edge);
        let mut knob = push.unwrap_or_default();
        if knob.length() > radius {
            knob *= radius / knob.length();
        }
        painter.circle(middle + knob, radius * 0.4, fill(true), edge);
        for (i, (label, key, ..)) in BUTTONS.iter().enumerate() {
            let (middle, radius) = button(screen, i);
            painter.circle(middle, radius, fill(self.keys.contains(key)), edge);
            let font = FontId::proportional(radius * if label.len() > 2 { 0.4 } else { 0.8 });
            painter.text(middle, Align2::CENTER_CENTER, label, font, Color32::WHITE);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_script_places_the_stick_and_the_buttons() {
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 500.0));
        let left = Rect::from_min_max(Pos2::new(0.0, 200.0), Pos2::new(400.0, 500.0));
        let rod = Pos2::new(900.0, 400.0);
        let layout = Layout::Own { buttons: vec![(Key::Space, rod, 60.0)], stick: Some((left, 100.0)) };
        let mut touch = Touch::default();
        touch.set_layout(layout.clone());
        // The stick is where the thumb lands.
        let thumb = Pos2::new(150.0, 350.0);
        touch.finger(1, Phase::Down, thumb, screen);
        assert_eq!(touch.stick(), Some((Vec2::ZERO, thumb)));
        touch.finger(1, Phase::Move, thumb + Vec2::new(0.0, -200.0), screen);
        assert_eq!(touch.stick(), Some((Vec2::new(0.0, -1.0), thumb)));
        assert!(touch.keys.is_empty() && touch.take_events().is_empty());
        touch.finger(1, Phase::Move, thumb + Vec2::new(50.0, 0.0), screen);
        let (push, _) = touch.stick().unwrap();
        assert!(push.x > 0.4 && push.x < 0.6 && push.y == 0.0);
        // Both thumbs at once, and a third finger is the mouse, also on the stick's side.
        touch.finger(2, Phase::Down, rod, screen);
        assert_eq!(touch.keys, BTreeSet::from([Key::Space]));
        touch.finger(3, Phase::Down, Pos2::new(300.0, 300.0), screen);
        assert!(touch.fingers.values().any(|f| matches!(f, Finger::Mouse)));
        // A window opens: the player stops.
        touch.set_layout(Layout::None);
        assert_eq!(touch.stick(), None);
        touch.set_layout(layout);
        assert_eq!(touch.stick(), None);
        for id in 1..4 {
            touch.finger(id, Phase::Up, thumb, screen);
        }
        assert!(touch.fingers.is_empty() && touch.keys.is_empty());
    }

    #[test]
    fn fingers_move_click_and_press_keys() {
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 500.0));
        let mut touch = Touch {
            layout: Layout::Plain,
            ..Default::default()
        };
        let (middle, radius) = stick(screen);
        touch.finger(1, Phase::Down, middle, screen);
        assert!(touch.take_events().is_empty());
        touch.finger(1, Phase::Move, middle - Vec2::new(0.0, radius), screen);
        assert_eq!(touch.keys, BTreeSet::from([Key::W]));
        // A second finger is the mouse, a third one a button.
        touch.finger(2, Phase::Down, screen.center(), screen);
        touch.finger(2, Phase::Move, screen.center() + Vec2::new(30.0, 5.0), screen);
        assert_eq!(touch.take_look(), Vec2::new(30.0, 5.0));
        assert_eq!(touch.take_look(), Vec2::ZERO);
        touch.finger(3, Phase::Down, button(screen, 0).0, screen);
        assert_eq!(touch.keys, BTreeSet::from([Key::W, Key::Space]));
        touch.finger(2, Phase::Up, screen.center(), screen);
        let events = touch.take_events();
        let gone = events.iter().any(|e| matches!(e, egui::Event::PointerGone));
        assert!(!gone);
        touch.clear(screen);
        assert!(touch.keys.is_empty() && touch.fingers.is_empty());
        // Outside a level every finger is the mouse.
        touch.set_layout(Layout::None);
        touch.finger(4, Phase::Down, middle, screen);
        assert!(touch.keys.is_empty() && !touch.take_events().is_empty());
    }
}
