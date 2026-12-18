//! Calls numbered the way Claude Code numbers them: one session, a
//! `tool_use_id` per call, an `agent_id` inside a subagent. `drive` runs one
//! line as the only call there is; the shapes that need two calls alive at
//! once (a scout's call beside the parent's commit, a background line beside
//! another session's commit) are driven event by event from here.

use std::path::Path;
use std::process::Stdio;

use super::drive::hook_bin;
use super::world::World;

pub(crate) struct Session<'a> {
    world: &'a World,
    id: &'a str,
}

pub(crate) struct Call<'a> {
    pub id: &'a str,
    pub cwd: &'a Path,
    pub command: &'a str,
    /// `agent_id` of the subagent that made the call; `None` for the main thread.
    pub agent: Option<&'a str>,
    pub background: bool,
}

impl<'a> Call<'a> {
    pub(crate) fn new(id: &'a str, cwd: &'a Path, command: &'a str) -> Self {
        Self {
            id,
            cwd,
            command,
            agent: None,
            background: false,
        }
    }

    pub(crate) fn by(mut self, agent: &'a str) -> Self {
        self.agent = Some(agent);
        self
    }

    pub(crate) fn in_background(mut self) -> Self {
        self.background = true;
        self
    }
}

impl<'a> Session<'a> {
    pub(crate) fn new(world: &'a World, id: &'a str) -> Self {
        Self { world, id }
    }

    fn fire(&self, call: &Call, event: &str, response: Option<serde_json::Value>) -> String {
        let mut input = serde_json::json!({ "command": call.command });
        if call.background {
            input["run_in_background"] = true.into();
        }
        let mut payload = serde_json::json!({
            "session_id": self.id,
            "transcript_path": self.world.root().join(format!("{}.jsonl", self.id)),
            "cwd": call.cwd,
            "hook_event_name": if event == "pretooluse" { "PreToolUse" } else { "PostToolUse" },
            "tool_name": "Bash",
            "tool_input": input,
            "tool_use_id": call.id,
        });
        if let Some(agent) = call.agent {
            payload["agent_id"] = agent.into();
            payload["agent_type"] = "Explore".into();
        }
        if let Some(response) = response {
            payload["tool_response"] = response;
        }
        let mut child = self
            .world
            .command(hook_bin())
            .args(["hook", event])
            .current_dir(call.cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("HARNESS: spawn the hook");
        std::io::Write::write_all(
            &mut child.stdin.take().expect("HARNESS: hook stdin"),
            payload.to_string().as_bytes(),
        )
        .expect("HARNESS: feed the hook");
        let out = child
            .wait_with_output()
            .expect("HARNESS: wait for the hook");
        assert_eq!(out.status.code(), Some(0), "{event} of `{}`", call.command);
        context_of(&String::from_utf8_lossy(&out.stdout))
    }

    /// What the hook puts in front of the agent before the line runs.
    pub(crate) fn pre(&self, call: &Call) -> String {
        self.fire(call, "pretooluse", None)
    }

    /// What it puts there once the line ran and printed `stdout`.
    pub(crate) fn post(&self, call: &Call, stdout: &str) -> String {
        let response = serde_json::json!({ "stdout": stdout, "stderr": "", "interrupted": false });
        self.fire(call, "posttooluse", Some(response))
    }

    /// A background line's `PostToolUse`: at launch, before it did anything.
    pub(crate) fn launched(&self, call: &Call) -> String {
        let response = serde_json::json!({ "backgroundTaskId": "bg1", "stdout": "", "stderr": "" });
        self.fire(call, "posttooluse", Some(response))
    }

    /// The whole call in the foreground: `PreToolUse`, the line under bash,
    /// `PostToolUse`. Returns what both printed, in that order.
    pub(crate) fn line(&self, call: &Call) -> String {
        let before = self.pre(call);
        let out = self
            .world
            .command("bash")
            .arg("-c")
            .arg(call.command)
            .current_dir(call.cwd)
            .stdin(Stdio::null())
            .output()
            .expect("HARNESS: run the line");
        let after = self.post(call, &String::from_utf8_lossy(&out.stdout));
        format!("{before}{after}")
    }
}

/// The `additionalContext` of a hook's stdout; empty for silence.
fn context_of(stdout: &str) -> String {
    if stdout.trim().is_empty() {
        return String::new();
    }
    let doc: serde_json::Value = serde_json::from_str(stdout.trim())
        .unwrap_or_else(|_| panic!("HARNESS: the hook printed no JSON: {stdout:?}"));
    doc["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap_or_else(|| panic!("HARNESS: no additionalContext in {stdout:?}"))
        .to_string()
}
