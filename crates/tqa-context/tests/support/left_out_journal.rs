//! A task's journal as the runtime writes it, with parts that its person left out.
#![allow(dead_code, reason = "each file of tests takes what it needs")]
use serde_json::{Value, json};
use tqa_context::{Message, Projection, project, project_turn};
use tqa_types::ServerFrame;

pub type Fallible<T> = Result<T, Box<dyn std::error::Error>>;
pub type TestResult = Fallible<()>;

/// Stands only in what is left out.
pub const WORD: &str = "marzipan";
/// What a call gives that failed.
pub const NO_FILE: &str = "No such file";
/// The line where the person went back to.
pub const SEAM: &str = "The person went back to this point. Files may have changed since: before you change one, look at it as it is now.";

/// A journal as the runtime writes it, event by event.
#[derive(Clone, Default)]
pub struct Journal {
    pub frames: Vec<Value>,
    pub run: Option<String>,
    pub step: u32,
}

impl Journal {
    pub fn last(&self) -> usize {
        self.frames.len()
    }
    pub fn write(&mut self, step: Option<u32>, event: &Value) -> usize {
        let seq = self.frames.len() + 1;
        self.frames.push(
            json!({"type":"event","seq":seq,"run_id":self.run,"step":step,
            "ts":"2026-12-24T00:00:00Z","event":event}),
        );
        seq
    }
    /// A person's message and the run it starts; answers the message's sequence, where a part begins.
    pub fn ask_with(&mut self, text: &str, attachments: &[&str]) -> usize {
        (self.run, self.step) = (None, 0);
        let seq = self.write(
            None,
            &json!({"type":"message.user","text":text,"attachments":attachments}),
        );
        let run = format!("r-{seq}");
        self.run = Some(run.clone());
        self.write(None, &json!({"type":"run.started","run_id":run}));
        seq
    }
    pub fn ask(&mut self, text: &str) -> usize {
        self.ask_with(text, &[])
    }
    pub fn begin(&mut self) -> Option<u32> {
        self.step += 1;
        let step = Some(self.step);
        self.write(
            step,
            &json!({"type":"step.started","step":step,"attempt":1}),
        );
        step
    }
    /// One step that calls `tool` once for each path, and what each call gave.
    pub fn calls(&mut self, tool: &str, results: &[(&str, &str)]) {
        let calls: Vec<_> = results
            .iter()
            .map(|(path, content)| (tool, json!({"path": path}), *content))
            .collect();
        self.call_all(&calls);
    }
    /// One step with these calls, each a tool, its arguments and what it gave.
    pub fn call_all(&mut self, calls: &[(&str, Value, &str)]) {
        let step = self.begin();
        let first = self.last();
        for (n, (tool, arguments, _)) in calls.iter().enumerate() {
            self.write(
                step,
                &json!({"type":"tool.call","call_id":format!("c{first}-{n}"),"name":tool,"arguments":arguments}),
            );
        }
        self.write(
            step,
            &json!({"type":"model.completed","step":step,"attempt":1,"finish_reason":"tool_calls"}),
        );
        for (n, (_, _, content)) in calls.iter().enumerate() {
            let status = if *content == NO_FILE { "error" } else { "ok" };
            self.write(
                step,
                &json!({"type":"tool.result","call_id":format!("c{first}-{n}"),"status":status,"content":content}),
            );
        }
        self.write(
            step,
            &json!({"type":"step.completed","step":step,"duration_ms":1}),
        );
    }
    pub fn read(&mut self, path: &str, content: &str) {
        self.calls("read_file", &[(path, content)]);
    }
    /// A last step with thinking and an answer; the run is done.
    pub fn answer(&mut self, text: &str, thinking: &str) {
        let step = self.begin();
        self.write(step, &json!({"type":"reasoning.delta","text":thinking}));
        self.write(step, &json!({"type":"text.delta","text":text}));
        self.write(
            step,
            &json!({"type":"model.completed","step":step,"attempt":1,"finish_reason":"stop"}),
        );
        self.write(
            step,
            &json!({"type":"step.completed","step":step,"duration_ms":1}),
        );
        let run = self.run.clone();
        self.write(None, &json!({"type":"run.completed","run_id":run}));
    }
    /// One whole turn.
    pub fn turn(&mut self, text: &str) -> usize {
        let seq = self.ask(text);
        self.read(&format!("{text}.txt"), &format!("what {text}.txt says"));
        self.answer(&format!("answer to {text}"), "");
        seq
    }
    /// One step that writes the run notes.
    pub fn notes(&mut self, text: &str) {
        self.call_all(&[("write_notes", json!({"text": text}), "Saved.")]);
    }
    /// The next request fails: `failure` as the runtime says it, or nothing, as before revision 19.
    pub fn fails(&mut self, reason: &str, failure: Option<&str>) {
        self.begin();
        let mut event =
            json!({"type":"run.failed","run_id":self.run,"reason":reason,"code":"provider_error"});
        if let Some(failure) = failure {
            event["failure"] = json!(failure);
        }
        self.write(None, &event);
    }
    pub fn summary(&mut self, through: usize, goal: &str) {
        self.write(
            None,
            &json!({"type":"compaction","through_seq":through,"source":"fallback",
                "version":tqa_types::COMPACTION_VERSION,
                "summary":{"goal":goal,"done":[],"pending":[],"decisions":[],"key_paths":[],"open_errors":[]}}),
        );
    }
    /// The person's choice, journaled just before the message that carries it: every part that is left out now.
    pub fn leave_out(&mut self, parts: &[(usize, usize)]) {
        self.run = None;
        let parts: Vec<Value> = parts
            .iter()
            .map(|(from, through)| json!({"from":from,"through":through}))
            .collect();
        self.write(None, &json!({"type":"history.left_out","parts":parts}));
    }

    pub fn read_back(&self) -> Fallible<Vec<ServerFrame>> {
        Ok(serde_json::from_value(json!(self.frames))?)
    }
    pub fn projection(&self) -> Fallible<Projection> {
        Ok(project_turn(&self.read_back()?)?)
    }
    pub fn messages(&self) -> Fallible<Vec<Message>> {
        Ok(project(&self.read_back()?)?)
    }
    /// Whether `word` stands anywhere in what the model gets.
    pub fn tells(&self, word: &str) -> Fallible<bool> {
        Ok(serde_json::to_string(&self.messages()?)?.contains(word))
    }
}
