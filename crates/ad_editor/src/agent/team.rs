//! Sub-agents: parts of the work given to more of the AI. Each has a conversation of its own and
//! knows only its task. They think side by side; what they do in the editor is done by one of them
//! at a time, so that none gets between the steps of another.

use std::collections::VecDeque;
use std::sync::mpsc::{channel, Receiver, TryRecvError};

use serde_json::Value;

use super::api::{self, Call, Output, Reply, Service};
use super::{tools, Line, Work};

/// More than this at once are refused.
pub const MOST_AT_ONCE: usize = 6;
/// Answers of one sub-agent to its task.
const MOST_TURNS: u32 = 40;

const SYSTEM: &str = "\n\nYou are a sub-agent: another agent gave you one part of its work. Do that task and \
nothing else. Nobody can answer questions, so decide what is unclear yourself. Others may be changing the same \
scene: touch only what your task is about. End with a short report of what you did and what is left.";

enum State {
    Asking(Receiver<Result<Reply, String>>),
    Working(Work),
    Done(Result<String, String>),
}

struct Sub {
    /// The call of the leading agent that this one answers.
    call: String,
    number: usize,
    history: Vec<Value>,
    turns: u32,
    state: State,
}

impl Sub {
    fn ask(&mut self, service: &Service) {
        if self.turns == MOST_TURNS {
            self.state = State::Done(Err(format!("Not finished after {MOST_TURNS} steps")));
            return;
        }
        self.turns += 1;
        let (tx, rx) = channel();
        let (service, history) = (service.clone(), self.history.clone());
        std::thread::spawn(move || {
            let system = format!("{}{SYSTEM}", tools::SYSTEM);
            let tools = tools::for_sub_agent(service.sees);
            let _ = tx.send(api::send(&service, &system, &tools, &history));
        });
        self.state = State::Asking(rx);
    }

    fn answered(&mut self, reply: Result<Reply, String>, lines: &mut Vec<Line>) {
        let reply = match reply {
            Ok(reply) => reply,
            Err(why) => return self.end(Err(why), lines),
        };
        let Some(message) = reply.message else {
            return self.end(
                Err(reply.problem.unwrap_or_else(|| "No answer".into())),
                lines,
            );
        };
        self.history.push(message);
        if reply.calls.is_empty() {
            self.end(Ok(reply.text), lines);
        } else {
            self.state = State::Working(Work::new(reply.calls.into()));
        }
    }

    fn end(&mut self, report: Result<String, String>, lines: &mut Vec<Line>) {
        let told = match &report {
            Ok(text) => format!("Sub-agent {} is done: {}", self.number, short(text, 200)),
            Err(why) => format!("Sub-agent {} failed: {why}", self.number),
        };
        lines.push(if report.is_ok() {
            Line::Tool(told)
        } else {
            Line::Problem(told)
        });
        self.state = State::Done(report);
    }
}

fn short(text: &str, most: usize) -> String {
    let mut short: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if let Some((at, _)) = short.char_indices().nth(most) {
        short.truncate(at);
        short.push('…');
    }
    short
}

pub struct Team {
    service: Service,
    subs: Vec<Sub>,
    /// The one that is in the middle of its steps in the editor.
    holder: Option<usize>,
}

impl Team {
    /// Starts one sub-agent for each of the calls. Calls that cannot be followed are answered at
    /// once, into `outputs`.
    pub fn start(
        calls: Vec<Call>,
        service: Service,
        lines: &mut Vec<Line>,
        outputs: &mut Vec<Output>,
    ) -> Self {
        let mut subs: Vec<Sub> = Vec::new();
        for call in calls {
            let task = call
                .input
                .and_then(|input| match input["task"].as_str().map(str::trim) {
                    Some(task) if !task.is_empty() => Ok(task.to_string()),
                    _ => Err("Give the sub-agent a `task`".into()),
                });
            match task {
                Ok(_) if subs.len() == MOST_AT_ONCE => outputs.push(super::failed(
                    call.id,
                    &format!("No more than {MOST_AT_ONCE} at once"),
                )),
                Ok(task) => {
                    let number = subs.len() + 1;
                    lines.push(Line::Tool(format!(
                        "Sub-agent {number} ({}): {}",
                        service.model,
                        short(&task, 120)
                    )));
                    let mut sub = Sub {
                        call: call.id,
                        number,
                        history: vec![api::user(&task)],
                        turns: 0,
                        state: State::Done(Err(String::new())),
                    };
                    sub.ask(&service);
                    subs.push(sub);
                }
                Err(why) => outputs.push(super::failed(call.id, &why)),
            }
        }
        Self {
            service,
            subs,
            holder: None,
        }
    }

    /// Takes in the answers that have arrived and lets one sub-agent do its next step. True when
    /// all of them have finished.
    pub fn step(
        &mut self,
        lines: &mut Vec<Line>,
        run: impl FnOnce(&mut Work, &mut Vec<Line>) -> bool,
    ) -> bool {
        for sub in &mut self.subs {
            let State::Asking(answer) = &sub.state else {
                continue;
            };
            match answer.try_recv() {
                Ok(reply) => sub.answered(reply, lines),
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    sub.answered(Err("Asking the AI failed".into()), lines)
                }
            }
        }
        if self.holder.is_none() {
            self.holder = self
                .subs
                .iter()
                .position(|sub| matches!(sub.state, State::Working(_)));
        }
        if let Some(number) = self.holder {
            let sub = &mut self.subs[number];
            if let State::Working(work) = &mut sub.state {
                if run(work, lines) {
                    let outputs = std::mem::take(&mut work.outputs);
                    sub.history
                        .extend(api::results(self.service.protocol, &outputs));
                    sub.ask(&self.service);
                    self.holder = None;
                }
            }
        }
        self.subs
            .iter()
            .all(|sub| matches!(sub.state, State::Done(_)))
    }

    /// The results for the leading agent: the reports, or why there is none.
    pub fn reports(self, unfinished: &str) -> VecDeque<Output> {
        self.subs
            .into_iter()
            .map(|sub| match sub.state {
                State::Done(Ok(text)) => Output {
                    id: sub.call,
                    text,
                    failed: false,
                    picture: None,
                },
                State::Done(Err(why)) => super::failed(sub.call, &why),
                _ => super::failed(sub.call, unfinished),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_task_is_needed_and_the_report_answers_the_call() {
        let call = |id: &str, input| Call {
            id: id.into(),
            name: "sub_agent".into(),
            input: Ok(input),
        };
        let (mut lines, mut outputs) = (Vec::new(), Vec::new());
        let service = Service {
            url: "http://127.0.0.1:1".into(),
            ..Service::default()
        };
        let calls = vec![
            call("a", json!({})),
            call("b", json!({ "task": "add a box" })),
        ];
        let mut team = Team::start(calls, service, &mut lines, &mut outputs);
        assert!(outputs.len() == 1 && outputs[0].failed && outputs[0].id == "a");
        let reply = Reply {
            message: Some(json!({})),
            text: "done".into(),
            calls: Vec::new(),
            problem: None,
        };
        team.subs[0].answered(Ok(reply), &mut lines);
        assert!(team.step(&mut lines, |_, _| true));
        let report = team.reports("stopped").pop_front().unwrap();
        assert!((report.id.as_str(), report.text.as_str(), report.failed) == ("b", "done", false));
    }
}
