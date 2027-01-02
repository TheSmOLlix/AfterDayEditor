//! Works the interface for the AI. egui tells what is on the screen in the same tree that screen
//! readers use, and takes their actions and any input of mouse and keyboard.

use std::collections::{HashMap, VecDeque};
use std::fmt::Write;

use egui::accesskit::{
    Action, ActionData, ActionRequest, Node, NodeId, Role, Toggled, TreeId, TreeUpdate,
};
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Vec2};

/// So many lines of the screen are told at once.
const MOST: usize = 500;

/// What goes into one frame.
pub type Step = Vec<Event>;

#[derive(Default)]
pub struct Remote {
    /// Short numbers for the widgets, the same for as long as the chat.
    numbers: HashMap<NodeId, u32>,
    widgets: HashMap<u32, NodeId>,
    steps: VecDeque<Step>,
}

impl Remote {
    pub fn is_busy(&self) -> bool {
        !self.steps.is_empty()
    }

    pub fn next_step(&mut self) -> Option<Step> {
        self.steps.pop_front()
    }

    pub fn stop(&mut self) {
        self.steps.clear();
    }

    fn number(&mut self, node: NodeId) -> u32 {
        let next = self.numbers.len() as u32 + 1;
        let number = *self.numbers.entry(node).or_insert(next);
        self.widgets.insert(number, node);
        number
    }

    fn node(&self, number: u32) -> Result<NodeId, String> {
        self.widgets
            .get(&number)
            .copied()
            .ok_or_else(|| format!("There is no widget {number}; use ui_look"))
    }

    /// The widgets on the screen, one in a line, without the part below `skip`.
    pub fn look(&mut self, tree: &TreeUpdate, skip: Option<NodeId>, search: &str) -> String {
        let nodes: HashMap<NodeId, &Node> =
            tree.nodes.iter().map(|(id, node)| (*id, node)).collect();
        let Some(root) = tree.tree.as_ref().map(|t| t.root) else {
            return "Nothing is on the screen".into();
        };
        let search = search.to_lowercase();
        let (mut text, mut lines, mut more) = (String::new(), 0, 0);
        let mut open = vec![root];
        while let Some(id) = open.pop() {
            if Some(id) == skip {
                continue;
            }
            let Some(node) = nodes.get(&id) else { continue };
            open.extend(node.children().iter().rev());
            let Some(line) = describe(node) else { continue };
            if !search.is_empty() && !line.to_lowercase().contains(&search) {
                continue;
            }
            if lines == MOST {
                more += 1;
                continue;
            }
            lines += 1;
            let _ = writeln!(text, "{} {line}", self.number(id));
        }
        if more > 0 {
            let _ = writeln!(text, "... and {more} more; give `search` to find them");
        }
        if text.is_empty() {
            text = "Nothing was found".into();
        }
        text
    }

    fn push(&mut self, events: Vec<Event>) {
        self.steps.push_back(events);
    }

    fn act(&mut self, node: NodeId, action: Action, data: Option<ActionData>) {
        let request = ActionRequest {
            action,
            target_tree: TreeId::ROOT,
            target_node: node,
            data,
        };
        self.push(vec![Event::AccessKitActionRequest(request)]);
    }

    pub fn click(&mut self, number: u32) -> Result<(), String> {
        let node = self.node(number)?;
        self.act(node, Action::ScrollIntoView, None);
        self.act(node, Action::Click, None);
        Ok(())
    }

    /// A new value for a slider, a number or a text field.
    pub fn set(&mut self, number: u32, value: &serde_json::Value) -> Result<(), String> {
        let node = self.node(number)?;
        let data = match value {
            serde_json::Value::Number(n) => ActionData::NumericValue(n.as_f64().unwrap_or(0.0)),
            serde_json::Value::String(text) => ActionData::Value(text.as_str().into()),
            _ => return Err("The value has to be a number or a text".into()),
        };
        self.act(node, Action::ScrollIntoView, None);
        self.act(node, Action::SetValue, Some(data));
        Ok(())
    }

    pub fn focus(&mut self, number: u32) -> Result<(), String> {
        let node = self.node(number)?;
        self.act(node, Action::Focus, None);
        Ok(())
    }

    pub fn write(&mut self, text: &str) {
        self.push(vec![Event::Text(text.to_string())]);
    }

    pub fn key(&mut self, key: &str, modifiers: Modifiers) -> Result<(), String> {
        let key = Key::from_name(key).ok_or_else(|| format!("There is no key {key}"))?;
        let event = |pressed| Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        };
        self.push(vec![Event::ModifiersChanged(modifiers), event(true)]);
        self.push(vec![event(false), Event::ModifiersChanged(Modifiers::NONE)]);
        Ok(())
    }

    fn button(at: Pos2, button: PointerButton, pressed: bool) -> Event {
        Event::PointerButton {
            pos: at,
            button,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }

    pub fn click_at(&mut self, at: Pos2, button: PointerButton, times: u32) {
        for _ in 0..times {
            self.push(vec![
                Event::PointerMoved(at),
                Self::button(at, button, true),
            ]);
            self.push(vec![Self::button(at, button, false)]);
        }
    }

    pub fn drag(&mut self, from: Pos2, to: Pos2) {
        let left = PointerButton::Primary;
        self.push(vec![
            Event::PointerMoved(from),
            Self::button(from, left, true),
        ]);
        for part in 1..=8 {
            let at = from + (to - from) * (part as f32 / 8.0);
            self.push(vec![Event::PointerMoved(at)]);
        }
        self.push(vec![Self::button(to, left, false)]);
    }

    pub fn scroll(&mut self, at: Pos2, delta: Vec2) {
        let wheel = Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: Modifiers::NONE,
        };
        self.push(vec![Event::PointerMoved(at), wheel]);
    }
}

fn short(text: &str) -> String {
    let mut out: String = text
        .chars()
        .take(160)
        .map(|c| if c == '\n' { '⏎' } else { c })
        .collect();
    if text.chars().count() > 160 {
        out.push('…');
    }
    out
}

/// `None` for what only holds other things.
fn describe(node: &Node) -> Option<String> {
    let secret = node.role() == Role::PasswordInput;
    let label = node.label().filter(|text| !text.is_empty());
    let value = node.value().filter(|text| !text.is_empty() && !secret);
    let acts = node.supports_action(Action::Click) || node.supports_action(Action::SetValue);
    if label.is_none() && value.is_none() && node.numeric_value().is_none() && !acts {
        return None;
    }
    let mut line = format!("{:?}", node.role());
    if let Some(label) = label {
        let _ = write!(line, " \"{}\"", short(label));
    }
    if let Some(value) = value {
        let _ = write!(line, " value=\"{}\"", short(value));
    } else if let Some(number) = node.numeric_value() {
        let _ = write!(line, " value={number}");
    }
    match node.toggled() {
        Some(Toggled::True) => line.push_str(" [on]"),
        Some(Toggled::False) => line.push_str(" [off]"),
        _ => {}
    }
    if node.is_disabled() {
        line.push_str(" [disabled]");
    }
    if let Some(bounds) = node.bounds().filter(|_| acts) {
        let (x, y) = ((bounds.x0 + bounds.x1) / 2.0, (bounds.y0 + bounds.y1) / 2.0);
        let _ = write!(line, " @{x:.0},{y:.0}");
    }
    Some(line)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One frame of an interface without a window.
    fn frame(
        ctx: &egui::Context,
        remote: &mut Remote,
        ui: &mut impl FnMut(&mut egui::Ui),
    ) -> TreeUpdate {
        let step = remote.next_step().unwrap_or_default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                Pos2::ZERO,
                Vec2::new(800.0, 600.0),
            )),
            events: step,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, &mut *ui);
        output.textures_delta.clear();
        output.platform_output.accesskit_update.unwrap()
    }

    fn number_of(seen: &str, what: &str) -> u32 {
        let line = seen
            .lines()
            .find(|line| line.contains(what))
            .unwrap_or_else(|| panic!("no {what} in\n{seen}"));
        line.split(' ').next().unwrap().parse().unwrap()
    }

    #[test]
    fn widgets_are_seen_clicked_and_filled_in() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut remote = Remote::default();
        let (mut clicks, mut name, mut size, mut secret, mut hidden) =
            (0, String::new(), 1.0_f32, "s3cret".to_string(), None);
        let mut draw = |ui: &mut egui::Ui| {
            if ui.button("Spawn").clicked() {
                clicks += 1;
            }
            ui.add(egui::TextEdit::singleline(&mut name).hint_text("Name"));
            ui.add(egui::DragValue::new(&mut size).prefix("size "));
            ui.add(egui::TextEdit::singleline(&mut secret).password(true));
            ui.scope(|ui| {
                hidden = Some(ui.unique_id().accesskit_id());
                let _ = ui.button("Chat of the AI");
            });
        };
        frame(&ctx, &mut remote, &mut draw);
        let tree = frame(&ctx, &mut remote, &mut draw);
        let seen = remote.look(&tree, None, "");
        assert!(
            seen.contains("Chat of the AI") && !seen.contains("s3cret"),
            "{seen}"
        );
        let skip = {
            let tree_without = remote.look(&tree, Some(find_parent(&tree, "Chat of the AI")), "");
            assert!(!tree_without.contains("Chat of the AI"), "{tree_without}");
            number_of(&seen, "Button \"Spawn\"")
        };
        remote.click(skip).unwrap();
        remote.focus(number_of(&seen, "TextInput")).unwrap();
        remote.write("Crate");
        remote
            .set(number_of(&seen, "SpinButton"), &serde_json::json!(4.5))
            .unwrap();
        while remote.is_busy() {
            frame(&ctx, &mut remote, &mut draw);
        }
        frame(&ctx, &mut remote, &mut draw);
        drop(draw);
        assert_eq!((clicks, name.as_str(), size), (1, "Crate", 4.5));
        assert!(hidden.is_some());
    }

    fn find_parent(tree: &TreeUpdate, label: &str) -> NodeId {
        let child = tree
            .nodes
            .iter()
            .find(|(_, n)| n.label() == Some(label))
            .unwrap()
            .0;
        tree.nodes
            .iter()
            .find(|(_, n)| n.children().contains(&child))
            .unwrap()
            .0
    }
}
