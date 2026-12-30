//! Metadata, never an instruction or approval. Drop at the next turn. No raw
//! RPC frame, path, permission request or skill body belongs in this projection.
#[cfg(all(target_os = "linux", feature = "native-agent"))]
use super::Control;
use super::{Arc, Desk, Id};

type Entry = (String, String, Option<String>);

#[derive(Default)]
pub(super) struct Catalog {
    profile: Option<Arc<crate::desk::agent::Profile>>,
    policy: Option<(Id, bool, bool)>,
    entries: Arc<[Entry]>,
}

impl Catalog {
    fn policy(desk: &Desk) -> Option<(Id, bool, bool)> {
        let access = desk.agent_access();
        access
            .send
            .then_some((access.revision, access.focus, access.tools))
    }

    pub(super) fn new(desk: &Desk) -> Self {
        Self {
            policy: Self::policy(desk),
            profile: desk.agent.as_ref().map(|agent| agent.profile.clone()),
            ..Default::default()
        }
    }
}

impl Desk {
    /// Visit the last list advertised to this foreground conversation. The
    /// spelling includes "/" or "$". Display description and argument hint as
    /// untrusted plain text. Never insert them in a prompt. This method has no
    /// I/O, and it releases the turn lock before calling user code.
    pub fn visit_agent_completions(&self, mut visit: impl FnMut(&str, &str, Option<&str>)) {
        let entries = {
            let s = self.turn.0.lock().expect("turn");
            let catalog = &s.dialogue.catalog;
            if s.stopped
                || catalog.entries.is_empty()
                || catalog.policy.is_none()
                || catalog.policy != Catalog::policy(self)
                || catalog.profile.as_deref()
                    != self.agent.as_ref().map(|agent| agent.profile.as_ref())
                || !s.dialogue.matches(self)
            {
                return;
            }
            catalog.entries.clone()
        };
        for (word, help, hint) in entries.iter() {
            visit(word, help, hint.as_deref());
        }
    }
}

#[cfg(all(target_os = "linux", feature = "native-agent"))]
impl Control {
    pub(in crate::desk::agent) fn valid_completion_name(name: &str) -> bool {
        // Hangul fillers are alphabetic in Rust but can render as blanks.
        name.len() <= 96
            && name.starts_with(char::is_alphanumeric)
            && name.chars().all(|c| {
                !matches!(c, '\u{115f}' | '\u{1160}' | '\u{3164}' | '\u{ffa0}')
                    && (c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'))
            })
    }

    pub(in crate::desk::agent) fn replace_completions(&self, entries: Vec<Entry>) {
        let entries = sanitize(entries);
        let mut s = self.0.lock().expect("turn");
        if !s.stopped && s.origin.is_some() && s.dialogue.recipient.is_some() {
            s.dialogue.catalog.entries = entries;
        }
    }
}

#[cfg(all(target_os = "linux", feature = "native-agent"))]
fn sanitize(mut entries: Vec<Entry>) -> Arc<[Entry]> {
    fn label(text: &str) -> String {
        if text.len() > 4096 || text.chars().any(|c| {
            (c.is_control() && !c.is_whitespace())
                || matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
        }) {
            return String::new();
        }
        text.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(144)
            .collect()
    }
    let mut seen = std::collections::BTreeSet::new();
    entries.truncate(128);
    entries.retain_mut(|(word, help, hint)| {
        let Some(name) = word.strip_prefix(['/', '$']) else {
            return false;
        };
        if !Control::valid_completion_name(name) || !seen.insert(word.to_lowercase()) {
            return false;
        }
        *help = label(help);
        *hint = hint.as_deref().map(label).filter(|h| !h.is_empty());
        true
    });
    entries.into()
}

#[cfg(all(test, target_os = "linux", feature = "native-agent"))]
#[test]
fn commands_are_words_not_paths_templates_or_terminal_escapes() {
    let rows = [
        "/film:check",
        "/Film:check",
        "$日程-1",
        "no",
        "/foo/bar",
        "/\u{3164}",
        "/test\u{ffa0}",
        "$edit\u{115f}",
        "$\u{1160}edit",
        "/../",
        "/ x",
        "/x\n",
        "/x\u{202e}",
        "/${a}",
        "$",
    ]
    .into_iter()
    .map(|s| {
        (
            s.to_owned(),
            "  中文\n 描述".into(),
            Some("\u{1b}[m".into()),
        )
    })
    .collect();
    let words = sanitize(rows);
    assert_eq!(words.len(), 2);
    assert_eq!(words[0], ("/film:check".into(), "中文 描述".into(), None));
    assert_eq!(words[1].0, "$日程-1");
}
