//! Stdin JSON reading and field extraction.
//!
//! Hooks receive one JSON object on stdin. It is parsed once into a
//! `HookInput` and fields are read from that.

use std::io::Read;

use serde_json::Value;

/// Parsed hook input. Missing or non-object input behaves like `{}`.
pub struct HookInput {
    v: Value,
}

impl HookInput {
    /// Read all of stdin and parse it as JSON.
    pub fn from_stdin() -> HookInput {
        let mut buf = Vec::new();
        let _ = std::io::stdin().lock().read_to_end(&mut buf);
        Self::parse(&String::from_utf8_lossy(&buf))
    }

    pub fn parse(s: &str) -> HookInput {
        HookInput {
            v: serde_json::from_str(s).unwrap_or(Value::Null),
        }
    }

    /// A top-level string field, or "" if missing / not a string.
    pub fn str(&self, key: &str) -> String {
        self.v
            .get(key)
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string()
    }

    /// Length of a top-level array field, or 0 if missing / not an array.
    pub fn array_len(&self, key: &str) -> usize {
        self.v
            .get(key)
            .and_then(|v| v.as_array())
            .map(|a| a.len())
            .unwrap_or(0)
    }

    /// First question text from an AskUserQuestion tool's tool_input.
    /// Schema: `{ "tool_input": { "questions": [ { "question": "...", "header": "..." } ] } }`
    pub fn first_question(&self) -> String {
        self.v
            .get("tool_input")
            .and_then(|ti| ti.get("questions"))
            .and_then(|qs| qs.get(0))
            .and_then(|q| q.get("question").or_else(|| q.get("header")))
            .and_then(|s| s.as_str())
            .unwrap_or("")
            .to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_fields() {
        let i = HookInput::parse(
            r#"{"session_id":"s","background_tasks":[{"id":"a"}],"tool_input":{"questions":[{"question":"Q?"}]}}"#,
        );
        assert_eq!(i.str("session_id"), "s");
        assert_eq!(i.str("missing"), "");
        assert_eq!(i.array_len("background_tasks"), 1);
        assert_eq!(i.array_len("session_crons"), 0);
        assert_eq!(i.first_question(), "Q?");
    }

    #[test]
    fn bad_json_is_empty() {
        let i = HookInput::parse("not json");
        assert_eq!(i.str("session_id"), "");
        assert_eq!(i.first_question(), "");
    }
}
