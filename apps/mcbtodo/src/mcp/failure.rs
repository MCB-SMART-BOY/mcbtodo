//! Only an allowlist of typed evidence crosses the stdio boundary. Never
//! expose a daemon message, an argument value or the local error chain.
use mcbtodo_client::workspace::Phase;
use serde::Serialize;
use serde_json::{Value, json};

#[derive(Debug)]
pub(super) struct Failure {
    pub data: Value,
    pub message: String,
}

impl Failure {
    pub fn new(
        outcome: Phase,
        code: impl Serialize,
        action: &'static str,
        advice: &'static str,
    ) -> Self {
        let mut message = format!("{outcome}. {advice}");
        if outcome == Phase::Unknown {
            message.push_str(" Do not resubmit automatically.");
        }
        Self {
            data: json!({"outcome":outcome.as_str(), "code":code, "action":action}),
            message,
        }
    }

    pub fn invalid(field: &'static str) -> Self {
        let mut failure = Self::from("Check the tool's input schema.");
        failure.data["field"] = json!(field);
        failure.message = format!("Check the {field} field against the tool's input schema.");
        failure
    }

    pub fn edits(error: anyhow::Error) -> Self {
        let mut failure = Self::invalid("edits");
        if let Some(crate::planning::InvalidRow(row)) = error.downcast_ref() {
            failure.data["row"] = json!(row);
            failure.message = format!("Check edit {row} against the tool's input schema.");
        }
        failure
    }

    pub fn read_failed() -> Self {
        Self::new(
            Phase::ReadFailed,
            "unavailable",
            "check_service",
            "Check the configured Vault and service.",
        )
    }

    pub fn result(self) -> Value {
        json!({
            "isError": true,
            "content":[{"type":"text","text":self.message},{"type":"text","text":self.data.to_string()}],
            "structuredContent":self.data
        })
    }
}

// Local input validation can use a fixed hint, never a formatted error.
impl From<&'static str> for Failure {
    fn from(advice: &'static str) -> Self {
        Self::new(Phase::NotSent, "invalid_arguments", "fix_arguments", advice)
    }
}
