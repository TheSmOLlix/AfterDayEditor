//! Fingers over the 3D view: one looks around, two move the camera and pinch to come closer, a
//! tap chooses a thing, and thumbs hold a stick and two buttons to fly.
//!
//! Buttons of the interface that lie over the view keep their fingers.

use egui::{Color32, Event, Pos2, Rect, Stroke, TouchPhase, Vec2};

/// Points that a finger may slip and still tap.
const SLIP: f32 = 10.0;
/// Seconds a tap may take.
const TAP: f64 = 0.35;
const MOUSE: u64 = u64::MAX;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Role {
    View,
    Stick,
    Rise,
    Sink,
}

#[derive(Clone, Copy, Debug)]
struct Finger {
    id: u64,
    role: Role,
    start: Pos2,
    at: Pos2,
    since: f64,
}

/// What a finger or the mouse does to the things in the view.
#[derive(Clone, Copy, Default, Debug)]
pub struct Hand {
    pub at: Option<Pos2>,
    /// It has just begun to drag, from here.
    pub began: Option<Pos2>,
    pub drags: bool,
    pub ended: bool,
    /// A finger hits less exactly than the mouse.
    pub thick: bool,
}

impl Hand {
    pub fn of_mouse(ui: &egui::Ui, response: &egui::Response) -> Self {
        let primary = egui::PointerButton::Primary;
        let began = response.drag_started_by(primary);
        Self {
            at: response.interact_pointer_pos(),
            began: began.then(|| ui.input(|i| i.pointer.press_origin())).flatten(),
            drags: response.dragged_by(primary),
            ended: response.drag_stopped(),
            thick: false,
        }
    }
}

/// How the camera moves, in points of the screen.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Motion {
    pub turn: Vec2,
    pub slide: Vec2,
    /// How many times closer.
    pub pinch: f32,
    /// To the right, up and forward, each at most 1.
    pub fly: [f32; 3],
}

#[derive(Default)]
pub struct Gestures {
    fingers: Vec<Finger>,
    /// Two fingers were down: the one that stays does nothing.
    was_two: bool,
    began: bool,
}

#[derive(Default)]
pub struct Read {
    pub hand: Hand,
    pub motion: Motion,
    pub tap: Option<Pos2>,
}

/// Where the thumbs find the stick and the buttons.
pub struct Controls {
    pub stick: (Pos2, f32),
    pub rise: (Pos2, f32),
    pub sink: (Pos2, f32),
}

impl Controls {
    /// None in a view that is too small for them.
    pub fn of(view: Rect) -> Option<Self> {
        if view.height() < 260.0 || view.width() < 320.0 {
            return None;
        }
        let (left, right) = (view.left_bottom(), view.right_bottom());
        Some(Self {
            stick: (left + Vec2::new(84.0, -84.0), 58.0),
            rise: (right + Vec2::new(-46.0, -112.0), 27.0),
            sink: (right + Vec2::new(-46.0, -46.0), 27.0),
        })
    }

    fn role(&self, at: Pos2) -> Role {
        let on = |(middle, radius): (Pos2, f32), more: f32| middle.distance(at) < radius * more;
        match () {
            _ if on(self.stick, 1.3) => Role::Stick,
            _ if on(self.rise, 1.2) => Role::Rise,
            _ if on(self.sink, 1.2) => Role::Sink,
            _ => Role::View,
        }
    }
}

impl Gestures {
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// `free` tells whether a finger that lands there is one for the view.
    pub fn read(&mut self, ui: &egui::Ui, controls: Option<&Controls>, free: impl Fn(Pos2) -> bool) -> Read {
        let (events, now) = ui.input(|i| (i.events.clone(), i.time));
        self.follow(&events, now, controls, free)
    }

    fn follow(&mut self, events: &[Event], now: f64, controls: Option<&Controls>, free: impl Fn(Pos2) -> bool) -> Read {
        let before = self.fingers.clone();
        let mut read = Read::default();
        // The first finger comes as a mouse too.
        let fingers = events.iter().any(|event| matches!(event, Event::Touch { .. }));
        let hand_before = self.hand_finger().filter(|_| self.began);
        for event in events {
            match *event {
                Event::Touch { id, phase, pos, .. } => match phase {
                    TouchPhase::Start => self.down(id.0, pos, now, controls, &free),
                    TouchPhase::Move => self.moved(id.0, pos),
                    TouchPhase::End => self.up(id.0, pos, now, &mut read),
                    TouchPhase::Cancel => self.up(id.0, Pos2::new(-1e4, -1e4), now, &mut read),
                },
                Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, .. } if !fingers => {
                    if pressed {
                        self.down(MOUSE, pos, now, controls, &free);
                    } else {
                        self.up(MOUSE, pos, now, &mut read);
                    }
                }
                Event::PointerMoved(pos) if !fingers => self.moved(MOUSE, pos),
                _ => {}
            }
        }
        let place = |id: u64| before.iter().find(|finger| finger.id == id).map(|finger| finger.at);
        let views: Vec<Finger> = self.fingers.iter().copied().filter(|f| f.role == Role::View).collect();
        match views[..] {
            [one] if !self.was_two => {
                if !self.began && one.start.distance(one.at) > SLIP {
                    self.began = true;
                    read.hand.began = Some(one.start);
                    // The way so far counts as well, or the camera would lag behind.
                    read.motion.turn = one.at - one.start;
                } else if self.began {
                    read.motion.turn = one.at - place(one.id).unwrap_or(one.at);
                }
                read.hand.at = Some(one.at);
                read.hand.drags = self.began;
            }
            [a, b, ..] => {
                if let (Some(a0), Some(b0)) = (place(a.id), place(b.id)) {
                    read.motion.slide = ((a.at - a0) + (b.at - b0)) * 0.5;
                    let (now, then) = (a.at.distance(b.at), a0.distance(b0));
                    read.motion.pinch = if then > 20.0 && now > 20.0 { (now / then).ln() } else { 0.0 };
                }
                self.was_two = true;
            }
            _ => {}
        }
        read.hand.thick = true;
        read.hand.ended = hand_before.is_some() && !read.hand.drags;
        if let (true, Some(finger)) = (read.hand.ended, hand_before) {
            read.hand.at = Some(finger.at);
        }
        if views.is_empty() {
            (self.was_two, self.began) = (false, false);
        } else if self.was_two {
            self.began = false;
        }
        let holds = |role: Role| if self.fingers.iter().any(|f| f.role == role) { 1.0 } else { 0.0 };
        let push = controls.map_or(Vec2::ZERO, |controls| self.push(controls));
        read.motion.fly = [push.x, holds(Role::Rise) - holds(Role::Sink), -push.y];
        read
    }

    fn hand_finger(&self) -> Option<Finger> {
        self.fingers.iter().copied().find(|f| f.role == Role::View)
    }

    /// How far the stick is pushed, at most 1.
    fn push(&self, controls: &Controls) -> Vec2 {
        let (middle, radius) = controls.stick;
        let finger = self.fingers.iter().find(|f| f.role == Role::Stick);
        let push = finger.map_or(Vec2::ZERO, |finger| (finger.at - middle) / radius);
        if push.length() > 1.0 { push.normalized() } else { push }
    }

    fn down(&mut self, id: u64, at: Pos2, now: f64, controls: Option<&Controls>, free: impl Fn(Pos2) -> bool) {
        if !free(at) {
            return;
        }
        let role = controls.map_or(Role::View, |controls| controls.role(at));
        self.fingers.retain(|finger| finger.id != id);
        self.fingers.push(Finger { id, role, start: at, at, since: now });
    }

    fn moved(&mut self, id: u64, at: Pos2) {
        if let Some(finger) = self.fingers.iter_mut().find(|finger| finger.id == id) {
            finger.at = at;
        }
    }

    fn up(&mut self, id: u64, at: Pos2, now: f64, read: &mut Read) {
        let Some(place) = self.fingers.iter().position(|finger| finger.id == id) else {
            return;
        };
        let finger = self.fingers.remove(place);
        let still = !self.began && !self.was_two && finger.start.distance(at) <= SLIP;
        let alone = !self.fingers.iter().any(|f| f.role == Role::View);
        if finger.role == Role::View && still && alone && now - finger.since < TAP {
            read.tap = Some(at);
        }
    }

    pub fn draw(&self, painter: &egui::Painter, controls: &Controls) {
        let edge = Stroke::new(1.5, Color32::from_white_alpha(110));
        let fill = |held: bool| Color32::from_black_alpha(if held { 150 } else { 70 });
        let (middle, radius) = controls.stick;
        painter.circle(middle, radius, fill(false), edge);
        painter.circle(middle + self.push(controls) * radius * 0.7, radius * 0.42, fill(true), edge);
        for ((middle, radius), role, sign) in [(controls.rise, Role::Rise, "⏶"), (controls.sink, Role::Sink, "⏷")] {
            let held = self.fingers.iter().any(|f| f.role == role);
            painter.circle(middle, radius, fill(held), edge);
            let font = egui::FontId::proportional(22.0);
            painter.text(middle, egui::Align2::CENTER_CENTER, sign, font, Color32::WHITE);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(id: u64, phase: TouchPhase, x: f32, y: f32) -> Event {
        let id = egui::TouchId(id);
        Event::Touch { device_id: egui::TouchDeviceId(0), id, phase, pos: Pos2::new(x, y), force: None }
    }

    struct Screen(Gestures, f64);

    impl Screen {
        fn frame(&mut self, events: &[Event]) -> Read {
            self.1 += 0.016;
            let view = Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 600.0));
            self.0.follow(events, self.1, Controls::of(view).as_ref(), |at| at.y > 50.0)
        }
    }

    fn screen() -> Screen {
        Screen(Gestures::default(), 0.0)
    }

    use TouchPhase::{End, Move, Start};

    #[test]
    fn a_short_touch_is_a_tap_and_a_long_way_is_none() {
        let mut screen = screen();
        assert_eq!(screen.frame(&[touch(1, Start, 500.0, 300.0)]).tap, None);
        assert_eq!(screen.frame(&[touch(1, End, 503.0, 300.0)]).tap, Some(Pos2::new(503.0, 300.0)));
        screen.frame(&[touch(1, Start, 500.0, 300.0)]);
        let read = screen.frame(&[touch(1, Move, 540.0, 300.0)]);
        assert_eq!(read.hand.began, Some(Pos2::new(500.0, 300.0)));
        assert_eq!(read.motion.turn, Vec2::new(40.0, 0.0));
        let read = screen.frame(&[touch(1, Move, 550.0, 305.0)]);
        assert!(read.hand.drags && read.hand.began.is_none());
        assert_eq!(read.motion.turn, Vec2::new(10.0, 5.0));
        let read = screen.frame(&[touch(1, End, 550.0, 305.0)]);
        assert!(read.tap.is_none() && read.hand.ended && !read.hand.drags);
        assert!(!screen.frame(&[]).hand.ended);
    }

    #[test]
    fn two_fingers_slide_and_pinch_and_the_last_one_does_nothing() {
        let mut screen = screen();
        screen.frame(&[touch(1, Start, 400.0, 300.0)]);
        screen.frame(&[touch(2, Start, 600.0, 300.0)]);
        let read = screen.frame(&[touch(1, Move, 410.0, 320.0), touch(2, Move, 610.0, 320.0)]);
        assert_eq!(read.motion, Motion { slide: Vec2::new(10.0, 20.0), ..Default::default() });
        let read = screen.frame(&[touch(1, Move, 310.0, 320.0), touch(2, Move, 710.0, 320.0)]);
        assert!((read.motion.pinch - 2.0f32.ln()).abs() < 1e-5 && read.motion.turn == Vec2::ZERO);
        screen.frame(&[touch(1, End, 310.0, 320.0)]);
        let read = screen.frame(&[touch(2, Move, 800.0, 320.0)]);
        assert_eq!(read.motion, Motion::default());
        let read = screen.frame(&[touch(2, End, 800.0, 320.0)]);
        assert!(read.tap.is_none() && !read.hand.ended);
        // The next finger is a new beginning.
        screen.frame(&[touch(3, Start, 500.0, 300.0)]);
        assert!(screen.frame(&[touch(3, End, 500.0, 300.0)]).tap.is_some());
    }

    #[test]
    fn a_thumb_flies_while_another_finger_looks_around() {
        let mut screen = screen();
        screen.frame(&[touch(1, Start, 84.0, 516.0), touch(2, Start, 600.0, 200.0)]);
        let read = screen.frame(&[touch(1, Move, 84.0, 400.0), touch(2, Move, 650.0, 200.0)]);
        assert_eq!(read.motion.fly, [0.0, 0.0, 1.0]);
        assert_eq!(read.motion.turn, Vec2::new(50.0, 0.0));
        let read = screen.frame(&[touch(1, End, 84.0, 400.0), touch(3, Start, 954.0, 554.0)]);
        assert_eq!(read.motion.fly, [0.0, -1.0, 0.0]);
    }

    #[test]
    fn fingers_on_buttons_and_the_mouse_of_a_finger_are_left_out() {
        let mut screen = screen();
        screen.frame(&[touch(1, Start, 500.0, 20.0)]);
        assert_eq!(screen.frame(&[touch(1, Move, 500.0, 300.0)]).motion, Motion::default());
        let click = |pressed| Event::PointerButton {
            pos: Pos2::new(500.0, 300.0),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        // egui tells of a finger twice.
        screen.frame(&[touch(4, Start, 500.0, 300.0), click(true)]);
        assert_eq!(screen.0.fingers.len(), 1);
        screen.frame(&[touch(4, End, 500.0, 300.0), click(false)]);
        // A real mouse taps too.
        screen.frame(&[click(true)]);
        assert!(screen.frame(&[click(false)]).tap.is_some());
    }
}
