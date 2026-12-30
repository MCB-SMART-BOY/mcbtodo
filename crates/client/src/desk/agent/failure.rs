//! Only closed categories cross the adapter boundary. The static anyhow
//! context identifies the operation. Neither determines delivery or retry.
use super::Desk;

impl Desk {
    /// A safe diagnostic for a native Agent failure, including through anyhow
    /// context. Use question_progress separately for delivery and recovery.
    pub fn agent_failure_code(error: &anyhow::Error) -> Option<&'static str> {
        #[cfg(all(target_os = "linux", feature = "native-agent"))]
        if let Some(code) =
            mcbtodo_agent_pi::failure_code(error).or_else(|| mcbtodo_agent_omp::failure_code(error))
        {
            return Some(code);
        }
        #[cfg(all(target_os = "linux", feature = "native-agent"))]
        {
            use mcbtodo_agent_codex::app_server::InterruptReceipt;
            if let Some(receipt) = error.downcast_ref::<InterruptReceipt>() {
                return Some(match receipt {
                    InterruptReceipt::Confirmed => "interrupt_confirmed",
                    InterruptReceipt::Unconfirmed => "interrupt_unconfirmed",
                });
            }
        }
        error.downcast_ref::<Kind>().map(|kind| kind.code())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[cfg_attr(
    not(all(target_os = "linux", feature = "native-agent")),
    allow(dead_code)
)]
#[error("Agent 请求未完成")]
pub(super) enum Kind {
    Auth,
    RateLimit,
    Quota,
    Context,
    Model,
    Service,
    Timeout,
    Cancelled,
    Session,
    SessionExpired,
    HistoryUnconfirmed,
    WriteUnconfirmed,
    Incomplete,
    Refusal,
    Protocol,
    Unknown,
}

impl Kind {
    fn code(self) -> &'static str {
        match self {
            Self::Auth => "auth",
            Self::RateLimit => "rate_limit",
            Self::Quota => "quota",
            Self::Context => "context",
            Self::Model => "model",
            Self::Service => "service",
            Self::Timeout => "timeout",
            Self::Cancelled => "cancelled",
            Self::Session => "session",
            Self::SessionExpired => "session_expired",
            Self::HistoryUnconfirmed => "history_unconfirmed",
            Self::WriteUnconfirmed => "write_unconfirmed",
            Self::Incomplete => "incomplete",
            Self::Refusal => "refusal",
            Self::Protocol => "protocol",
            Self::Unknown => "unknown",
        }
    }

    #[cfg(all(target_os = "linux", feature = "native-agent"))]
    pub(super) fn at(self, stage: &'static str) -> anyhow::Error {
        anyhow::Error::new(self).context(stage)
    }
}

#[cfg(all(test, target_os = "linux", feature = "native-agent"))]
#[test]
fn write_unconfirmed_is_a_closed_diagnostic_through_context() {
    let error = Kind::WriteUnconfirmed.at("写入结果待核对").context("外层");
    assert_eq!(Desk::agent_failure_code(&error), Some("write_unconfirmed"));
    assert_eq!(
        Desk::agent_failure_code(&anyhow::anyhow!("write_unconfirmed")),
        None
    );
}
