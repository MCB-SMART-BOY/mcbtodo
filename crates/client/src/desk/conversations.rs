//! A transcript never queues commands for replay. Persist the question and an
//! unknown outcome before native dispatch. Replace only that turn on success.
use super::{AgentSelection, Desk, DeskAction, Id, Message, agent::Adapter, number, split};
use anyhow::{Context, Result, ensure};
use mcbtodo_platform::private_file;
use serde::{Deserialize, Serialize};
mod continuity;
mod past;
pub use past::{EarlierChange, EarlierLine, EarlierText};
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{ErrorKind, Read, Write},
    path::PathBuf,
    sync::Arc,
};

const LIMIT: u64 = 16 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Tool {
    pub id: String,
    pub name: String,
    pub status: String,
    #[serde(default)]
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conversation {
    pub id: Id,
    pub title: String,
    pub count: usize,
    pub updated: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Chat {
    id: Id,
    title: Option<String>,
    updated: i64,
    messages: Vec<Message>,
    #[serde(default)]
    pending: Option<Id>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    interrupted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_model: Option<ModelHint>,
}

// Presentation only. Never use an archived hint for dispatch or access.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ModelHint {
    agent: String,
    label: String,
    personal: bool,
}

impl Conversation {
    /// Return the same label for a pending prompt and its saved transcript.
    /// Pass the original user text, never an expanded request or a tool result.
    pub fn suggested_title(message: &str) -> Option<String> {
        let line = message.trim();
        let text = line
            .strip_prefix("/ask --focus ")
            .or_else(|| line.strip_prefix("/ask "))
            .unwrap_or(line);
        // Generated attachment receipts and expanded materials do
        // not belong in the title. Keep the saved question intact.
        let text = text.split_once("\n\n【").map_or(text, |(q, _)| q);
        let text = if text.ends_with(" · 原件不随消息保存〕") {
            text.rsplit_once("\n〔本轮附件 · ").map_or(text, |(q, _)| q)
        } else {
            text
        };
        if let Some(first) = text.lines().next() {
            if first.starts_with("> 前文摘录 · ") {
                return Some("接续会话".into());
            }
            if let Some(work) = first.strip_prefix("> 工作交接 · ")
                && let Some((name, _)) = work.rsplit_once("   #")
            {
                let name: String = name.chars().filter(|c| !c.is_control()).take(31).collect();
                return Some(format!("交接 · {name}"));
            }
        }
        match split(text).0 {
            "/today" => Some("当日安排".into()),
            "/next" => Some("下一步".into()),
            "/notes" => Some("范围说明".into()),
            "/why" => Some("前置工作".into()),
            "/review" => Some("复核计划".into()),
            "/agent" | "/help" | "/focus" => None,
            _ => {
                // The label may be visible even when the transcript is hidden.
                // Treat quote-only prompts as references, not as titles.
                let source = text
                    .lines()
                    .map(str::trim)
                    .find(|s| !s.is_empty() && !s.starts_with("> ") && *s != ">")
                    .unwrap_or("引用消息");
                Some(
                    source
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(36)
                        .collect(),
                )
            }
        }
    }
}

impl Chat {
    fn new() -> Self {
        Self {
            id: Id::new_v4(),
            title: None,
            updated: 0,
            messages: vec![],
            pending: None,
            interrupted: false,
            last_model: None,
        }
    }
    fn summary(&self) -> Conversation {
        let title = self.title.clone().unwrap_or_else(|| {
            self.messages
                .iter()
                .filter(|m| m.user)
                .find_map(|m| Conversation::suggested_title(&m.text))
                .unwrap_or_else(|| "新对话".into())
        });
        Conversation {
            id: self.id,
            title,
            count: self.messages.len(),
            updated: self.updated,
        }
    }
}

// The worker owns the live state. Switching moves the view onto another
// control, never a copy of the first chat's approvals or output.
#[derive(Clone)]
struct LiveCodex {
    control: super::agent::Control,
    stream: Arc<std::sync::Mutex<Option<Message>>>,
    project: Option<Adapter>,
}
impl std::fmt::Debug for LiveCodex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("LiveCodex")
    }
}

#[derive(Clone, Debug)]
pub(super) struct Chats {
    // The first entry is active in this window. Inactive transcripts are
    // shared across cheap clones for the GUI and the background executor.
    entries: Arc<Vec<Chat>>,
    adapters: BTreeMap<Id, Adapter>,
    live: BTreeMap<Id, LiveCodex>,
    stamp: Option<Stamp>,
    warning: Option<&'static str>,
    earlier_gaps: BTreeSet<Id>,
}

impl Default for Chats {
    fn default() -> Self {
        Self {
            entries: Arc::new(vec![Chat::new()]),
            adapters: Default::default(),
            live: Default::default(),
            stamp: None,
            warning: None,
            earlier_gaps: BTreeSet::new(),
        }
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Key {
    root: Id,
    epoch: Id,
    user: Id,
    scope: Id,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Archive {
    key: Key,
    entries: Vec<Chat>,
}

#[cfg(windows)]
type Stamp = (u64, u64);
#[cfg(unix)]
type Stamp = (u64, i64, i64);
#[cfg(unix)]
fn fingerprint(m: &std::fs::Metadata) -> Stamp {
    (m.ino(), m.ctime(), m.ctime_nsec())
}

// A concurrent fork can keep a duplicate of the open file description alive
// until exec. Release flock explicitly at the end of the turn in all paths.
struct ChatLock(File);

impl ChatLock {
    fn acquire(file: File) -> Result<Self> {
        file.try_lock()
            .context("另一窗口正在使用此对话，请稍后再试或新建对话")?;
        Ok(Self(file))
    }
}

impl Drop for ChatLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

struct Storage {
    file: PathBuf,
    key: Key,
}

impl Storage {
    fn read(&self) -> Result<Vec<Chat>> {
        let file = match private_file::read_private_file(&self.file) {
            Ok(f) => f,
            Err(e)
                if e.downcast_ref::<std::io::Error>()
                    .is_some_and(|i| i.kind() == ErrorKind::NotFound) =>
            {
                return Ok(vec![]);
            }
            Err(e) => return Err(e),
        };
        let mut bytes = Vec::new();
        file.take(LIMIT + 1).read_to_end(&mut bytes)?;
        ensure!(bytes.len() as u64 <= LIMIT, "对话记录过大");
        let data: Archive = serde_json::from_slice(&bytes)?;
        let mut seen = BTreeSet::new();
        ensure!(
            data.key == self.key
                && !data.entries.is_empty()
                && data.entries.iter().all(|entry| !entry.id.is_nil()
                    && seen.insert(entry.id)
                    && entry.messages.len() <= 100),
            "对话记录与当前工作环境不符"
        );
        Ok(data.entries)
    }

    fn lock(&self) -> Result<ChatLock> {
        let directory = self.file.parent().context("缺少状态目录")?;
        // Lock the stable sidecar: atomic replacement changes the data inode.
        #[cfg(windows)]
        let _directory = private_file::private_directory(directory)?;
        let lock = private_file::open_private_file(&directory.join("chats.lock"))?;
        lock.lock()?;
        Ok(ChatLock(lock))
    }

    fn update(
        &self,
        op: impl FnOnce(&mut Vec<Chat>) -> Result<()>,
    ) -> Result<(Vec<Chat>, Stamp, Option<Id>)> {
        let directory = self.file.parent().context("缺少状态目录")?;
        #[cfg(windows)]
        let _directory = private_file::private_directory(directory)?;
        let _archive_lock = self.lock()?;
        let mut entries = self.read()?;
        op(&mut entries)?;
        let earlier = trim(&mut entries);
        let data = Archive {
            key: self.key.clone(),
            entries,
        };
        let bytes = serde_json::to_vec(&data)?;
        ensure!(bytes.len() as u64 <= LIMIT, "对话记录超过 16 MiB");
        let mut temp = tempfile::NamedTempFile::new_in(directory)?;
        temp.write_all(&bytes)?;
        temp.as_file().sync_all()?;
        #[cfg(unix)]
        let stamp = {
            let saved = temp.persist(&self.file)?;
            File::open(directory)?.sync_all()?;
            fingerprint(&saved.metadata()?)
        };
        #[cfg(windows)]
        let stamp = {
            // Remember the file we wrote, never a later replacement selected
            // through the same path by a concurrent window.
            let stamp = private_file::handle_id(temp.as_file())?;
            private_file::persist(temp, &self.file)?;
            stamp
        };
        // Publish recent history first. An optional history failure must
        // never turn a completed request into a retryable submission.
        let gap = earlier.and_then(|(id, older)| self.extend_earlier(id, older).err().map(|_| id));
        Ok((data.entries, stamp, gap))
    }
}

fn trim(entries: &mut [Chat]) -> Option<(Id, Vec<Message>)> {
    let active = entries.first_mut()?;
    let count = active.messages.len().checked_sub(100)?;
    (count != 0).then(|| (active.id, active.messages.drain(..count).collect()))
}

impl Desk {
    pub fn conversations(&self) -> Vec<Conversation> {
        self.chats.entries.iter().map(Chat::summary).collect()
    }

    /// Read-only record of the interrupted turn. This may contain expanded
    /// private material and focus flags. It is never editable recovery text.
    pub fn interrupted_prompt(&self) -> Option<&str> {
        let chat = &self.chats.entries[0];
        if !chat.interrupted && chat.pending.is_none() {
            return None;
        }
        let [.., question, reply] = chat.messages.as_slice() else {
            return None;
        };
        (question.user && !reply.user && reply.actor.is_some()).then_some(&question.text)
    }

    pub fn conversation_id(&self) -> Id {
        self.chats.entries[0].id
    }

    /// Last native model used here, for explicit re-selection after restart.
    /// No private credential or automatic connection accompanies this hint.
    pub fn last_model(&self) -> Option<(&str, &str, bool)> {
        let hint = self.chats.entries[0].last_model.as_ref()?;
        Some((&hint.agent, &hint.label, hint.personal))
    }

    pub fn conversation_warning(&self) -> Option<&str> {
        self.chats.warning
    }

    pub fn streaming(&self) -> Option<Message> {
        self.current_turn().then_some(())?;
        self.stream.lock().ok()?.clone()
    }

    fn storage(&self) -> Result<Option<Storage>> {
        let Some(paths) = &self.paths else {
            return Ok(None);
        };
        let cursor = &self.view.cursor;
        let key = Key {
            root: cursor.root,
            epoch: cursor.epoch,
            user: self.user_id(),
            scope: self.scope,
        };
        let file = paths.state_dir().join(format!(
            "chats-{}-{}-{}-{}.json",
            key.root, key.epoch, key.user, key.scope
        ));
        Ok(Some(Storage { file, key }))
    }

    // Atomic transcript replacement changes the file ID even when message count
    // and wall clock second are unchanged. Never select another window's tab.
    fn chat_stamp(&self) -> Option<Stamp> {
        let path = self.storage().ok()??.file;
        #[cfg(unix)]
        {
            Some(fingerprint(&path.symlink_metadata().ok()?))
        }
        #[cfg(windows)]
        private_file::file_id(&path).ok()
    }
    pub(super) fn chats_changed(&self) -> bool {
        self.chats.warning.is_none()
            && !self.agent_running()
            && self.chat_stamp() != self.chats.stamp
    }

    pub(super) fn refresh_chats(&mut self) -> bool {
        if self.chats.warning.is_some() || self.agent_running() {
            return false;
        }
        let stamp = self.chat_stamp();
        if stamp == self.chats.stamp {
            return false;
        }
        let active = self.conversation_id();
        let Ok(Some(mut entries)) = self.storage().and_then(|s| s.map(|s| s.read()).transpose())
        else {
            self.chats.warning = Some("本机记录无法读取 · 本次仅保留在窗口");
            return true;
        };
        if let Some(pos) = entries.iter().position(|c| c.id == active) {
            let chat = entries.remove(pos);
            entries.insert(0, chat);
        } else {
            entries.insert(0, self.chats.entries[0].clone());
        }
        self.chats.stamp = stamp;
        let previous = std::mem::take(&mut self.messages);
        self.install(entries);
        self.chats.stamp.is_some() || previous != self.messages
    }
    pub(super) fn load_chats(&mut self) {
        if self
            .paths
            .as_ref()
            .is_some_and(|paths| paths.prepare_state().is_err())
        {
            self.chats.warning = Some("未能打开本机记录 · 本次仅保留在窗口");
            return;
        }
        self.chats.stamp = self.chat_stamp();
        match self.storage().and_then(|s| s.map(|s| s.read()).transpose()) {
            Ok(Some(entries)) if !entries.is_empty() => self.install(entries),
            Err(_) => self.chats.warning = Some("本机记录无法读取 · 本次仅保留在窗口"),
            _ => {}
        }
    }

    fn install(&mut self, entries: Vec<Chat>) {
        self.messages = entries[0].messages.clone();
        if entries[0].pending.is_some()
            && let Some(paths) = &self.paths
            && let Ok(file) = private_file::read_private_file(
                &paths
                    .state_dir()
                    .join(format!("chat-{}.lock", entries[0].id)),
            )
            && ChatLock::acquire(file).is_err()
            && let Some(msg) = self.messages.last_mut()
        {
            msg.text = "另一窗口正在处理本轮提问…".into();
            self.chats.stamp = None;
        }
        self.chats.entries = Arc::new(entries);
    }

    // Never serialize a stale window snapshot over a concurrent writer's turns.
    // Reapply just this edit under the lock, then adopt the resulting history.
    fn record(
        &mut self,
        mut target: Chat,
        title: Option<String>,
        additions: Vec<Message>,
        turn: Option<(Id, bool)>,
        interrupted: bool,
    ) {
        let original = &self.chats.entries[0];
        let hint = if matches!(turn, Some((_, false)))
            && additions.last().is_some_and(|reply| reply.model.is_some())
        {
            self.active_model().map(|(label, personal)| ModelHint {
                agent: self.agent_name().into(),
                label: label
                    .split_once(" · http")
                    .map_or(label, |(name, _)| name)
                    .into(),
                personal,
            })
        } else {
            None
        };
        let update = |entries: &mut Vec<Chat>| -> Result<()> {
            // An untouched first tab may already own an unsent GUI draft.
            if target.id != original.id
                && original.updated == 0
                && !entries.iter().any(|chat| chat.id == original.id)
            {
                entries.push(original.clone());
            }
            if let Some(pos) = entries.iter().position(|c| c.id == target.id) {
                target = entries.remove(pos);
            }
            if title.is_some() {
                target.title = title.clone();
            }
            if target.updated == 0 || title.is_some() || !additions.is_empty() {
                target.updated = chrono::Utc::now().timestamp();
            }
            if let Some((id, starting)) = turn {
                if starting {
                    target.pending = Some(id);
                } else {
                    ensure!(target.pending == Some(id), "对话已经变化");
                    if let Some(hint) = hint {
                        target.last_model = Some(hint);
                    }
                    target.pending = None;
                    // A failed identity check can suppress every reply. In that
                    // case retain only the pre-dispatch question and placeholder.
                    if !interrupted || !additions.is_empty() {
                        target
                            .messages
                            .truncate(target.messages.len().saturating_sub(2));
                    }
                }
            } else if !additions.is_empty() {
                target.pending = None;
            }
            if !additions.is_empty() || turn.is_some() {
                target.interrupted = interrupted;
            }
            target.messages.extend_from_slice(&additions);
            entries.insert(0, target);
            Ok(())
        };
        if self.chats.warning.is_none() {
            match self
                .storage()
                .and_then(|s| s.map(|s| s.update(update.clone())).transpose())
            {
                Ok(Some((entries, stamp, gap))) => {
                    self.chats.earlier_gaps.extend(gap);
                    self.chats.stamp = Some(stamp);
                    return self.install(entries);
                }
                Ok(None) => {}
                Err(_) => self.chats.warning = Some("未能保存本机记录 · 本次仅保留在窗口"),
            }
        }
        let mut entries = self.chats.entries.as_ref().clone();
        update(&mut entries).expect("memory edit cannot fail");
        trim(&mut entries);
        self.install(entries);
    }

    /// Only the current chat can answer questions or approve operations.
    pub fn conversation_running(&self, id: Id) -> bool {
        if id == self.conversation_id() {
            self.agent_running()
        } else {
            self.chats
                .live
                .get(&id)
                .is_some_and(|lane| lane.control.owns_chat(self, id, lane.project.as_ref()))
        }
    }

    pub(super) fn other_chat_running(&self) -> bool {
        self.chats.live.values().any(|lane| lane.control.running())
    }

    pub(super) fn manage_chat(&mut self, action: DeskAction) -> Result<()> {
        if self.user.as_ref().is_some_and(|user| !user.owner) {
            self.identity()?;
        }
        if action == DeskAction::Sessions {
            let list = self
                .conversations()
                .iter()
                .enumerate()
                .map(|(n, chat)| {
                    format!(
                        "{} · {} · {} 条 · {}",
                        n + 1,
                        chat.title,
                        chat.count,
                        chat.id
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");
            self.say(list);
            return Ok(());
        }
        let detach = self.agent_running();
        ensure!(
            !detach
                || (self.can_switch_live_codex()
                    && matches!(action, DeskAction::Switch(_) | DeskAction::NewChat(_))
                    && !self.confirm
                    && !self.drafting()
                    && self.chats.warning.is_none()),
            "请先停止当前回复再修改或切换对话"
        );
        self.chats.live.retain(|_, lane| lane.control.running());
        let mut title = None;
        let target = match action {
            DeskAction::Switch(id) => self
                .chats
                .entries
                .iter()
                .find(|c| c.id == id)
                .context("当前范围没有该对话")?
                .clone(),
            DeskAction::NewChat(ref value) | DeskAction::ChatTitle(ref value) => {
                let new = matches!(action, DeskAction::NewChat(_));
                let value = value.trim();
                ensure!(new || !value.is_empty(), "请输入对话标题");
                ensure!(
                    value.chars().count() <= 80 && !value.chars().any(char::is_control),
                    "标题过长或包含控制字符"
                );
                title = (!value.is_empty()).then(|| value.to_owned());
                if new {
                    Chat::new()
                } else {
                    self.chats.entries[0].clone()
                }
            }
            _ => unreachable!("only chat controls reach this path"),
        };
        if let Some(lane) = self.chats.live.get(&target.id) {
            ensure!(
                !lane.control.running()
                    || lane
                        .control
                        .owns_chat(self, target.id, lane.project.as_ref()),
                "后台会话身份已变化"
            );
        } else if detach && target.id != self.conversation_id() {
            ensure!(
                self.chats.live.len() < 32,
                "请先等待后台回复完成或返回正在生成的会话"
            );
        }
        self.cancel();
        let old = self.conversation_id();
        if old != target.id {
            self.drafting = false;
            let incoming = self.chats.live.remove(&target.id);
            if detach {
                let project = if self.agent_project().is_some() {
                    self.agent.take()
                } else {
                    None
                };
                self.chats.live.insert(
                    old,
                    LiveCodex {
                        control: std::mem::take(&mut self.turn),
                        stream: std::mem::take(&mut self.stream),
                        project,
                    },
                );
            }
            self.forget_project_agent();
            if let Some(adapter) = self.agent.take() {
                self.chats.adapters.insert(old, adapter);
            }
            self.agent = self.chats.adapters.remove(&target.id);
            if let Some(lane) = incoming {
                self.turn = lane.control;
                self.stream = lane.stream;
                if lane.project.is_some() && self.agent_running() {
                    self.agent = lane.project;
                }
            }
            self.reset_turn_progress();
        }
        self.record(target, title, vec![], None, false);
        Ok(())
    }

    fn chat_lock(&self) -> Result<Option<ChatLock>> {
        let Some(paths) = self.paths.as_ref() else {
            return Ok(None);
        };
        paths.prepare_state()?;
        let path = paths
            .state_dir()
            .join(format!("chat-{}.lock", self.conversation_id()));
        Ok(Some(ChatLock::acquire(private_file::open_private_file(
            &path,
        )?)?))
    }

    // The desktop also invokes connection changes outside the transcript.
    // Always serialize those changes with a pending turn in another window.
    pub(super) fn select_chat_agent(&mut self, arg: &str) -> Result<()> {
        let _lock = self.chat_lock()?;
        self.select_agent(arg)
    }

    /// Activate a locally reviewed project only for this desktop chat.
    /// This does not modify saved providers, tickets or workspace access.
    pub fn select_project_agent(&mut self, project: super::AgentProject) -> Result<()> {
        let _lock = self.chat_lock()?;
        self.install_project(project)
    }

    pub(super) fn change_agent(&mut self, selection: AgentSelection) -> Result<()> {
        let _lock = self.chat_lock()?;
        self.select_agent_choice(selection)
    }

    /// Submit a control with the same local history and recovery rules as chat.
    pub fn execute_recorded(&mut self, action: DeskAction) -> Result<()> {
        if matches!(action, DeskAction::Ask { .. }) {
            self.reset_turn_progress();
        }
        let shared = match &action {
            DeskAction::NewChat(_)
            | DeskAction::ChatTitle(_)
            | DeskAction::Sessions
            | DeskAction::Switch(_)
            | DeskAction::Scope(_)
            | DeskAction::Agent(_) => return self.execute(action),
            DeskAction::Notes if self.user.as_ref().is_some_and(|u| !u.owner) => {
                return self.execute(action);
            }
            DeskAction::Ask { prompt, focus } if !prompt.trim().is_empty() => Some(*focus),
            _ => None,
        };
        let label = action.checked_label()?;
        self.record_turn(&label, shared, |desk| desk.execute_control(action, &label))
    }

    /// Interpret text entered by a user. Programmatic actions use execute or
    /// execute_recorded and never go through this command parser.
    pub fn send(&mut self, input: &str) -> Result<()> {
        if split(input.trim()).0 == "/ask" {
            self.reset_turn_progress();
        }
        ensure!(input.trim().len() <= 4096, "请输入 1 至 4096 字节的内容");
        let (cmd, arg) = split(input.trim());
        match cmd {
            "/fork" => {
                let (point, title) = split(arg);
                let keep = if point == "end" {
                    self.messages.len()
                } else {
                    number(point)?
                };
                self.fork_conversation(
                    keep,
                    if title.is_empty() {
                        "会话分支"
                    } else {
                        title
                    },
                )?;
                return Ok(());
            }
            "/chat-new" => return self.manage_chat(DeskAction::NewChat(arg.to_owned())),
            "/chat-title" => return self.manage_chat(DeskAction::ChatTitle(arg.to_owned())),
            "/sessions" => return self.manage_chat(DeskAction::Sessions),
            "/switch" => {
                let id = match arg.parse::<Id>() {
                    Ok(id) => id,
                    Err(_) => {
                        if self.user.as_ref().is_some_and(|user| !user.owner) {
                            self.identity()?;
                        }
                        self.chats
                            .entries
                            .get(number(arg)?)
                            .context("当前范围没有该对话")?
                            .id
                    }
                };
                return self.manage_chat(DeskAction::Switch(id));
            }
            _ => {}
        }
        if cmd == "/recover" {
            self.identity()?;
            let prompt = self.interrupted_prompt().context("没有未完成的提问")?;
            self.say(format!("上次提问（未重发）\n{prompt}"));
            return Ok(());
        }
        // Connection controls may show endpoint details. Keep them, navigation,
        // and restricted notes out of the durable conversation.
        if (cmd == "/scope" && !arg.is_empty())
            || matches!(
                cmd,
                "/agent" | "/agent-tui" | "/agent-access" | "/agent-root" | "/agent-cli"
            )
            || (cmd == "/notes" && self.user.as_ref().is_some_and(|u| !u.owner))
        {
            return self.send_ephemeral(input);
        }
        let shared = (cmd == "/ask" && !arg.is_empty()).then(|| Self::shares_focus(input));
        self.record_turn(input, shared, |desk| desk.send_ephemeral(input))
    }

    fn record_turn(
        &mut self,
        input: &str,
        ask: Option<bool>,
        dispatch: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<()> {
        // Hold the per-chat lock through dispatch, draft publication and the
        // final transcript update. Unrelated conversations remain independent.
        let _lock = self.chat_lock()?;
        self.record_locked(input, ask, dispatch)
    }

    /// Hold the cross-process lock through validation, optional timing start,
    /// dispatch and recording. The callback can only advance the workspace,
    /// not redirect the question. Recheck the payload and recipient afterwards.
    pub fn ask_checked(
        &mut self,
        action: DeskAction,
        skills: &[super::VaultSkill],
        before: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<()> {
        self.dispatch_checked(action, skills, &[], false, before)
    }

    /// Like ask_checked, for clients that service incoming questions on another
    /// thread. Command-line and background callers never wait on a missing UI.
    pub fn ask_interactive(
        &mut self,
        action: DeskAction,
        skills: &[super::VaultSkill],
        before: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<()> {
        self.ask_with_attachments(action, skills, &[], before)
    }

    /// Like ask_interactive. Files are immutable, visible, foreground-only
    /// snapshots. The transcript records counts, not a resendable payload.
    pub fn ask_with_attachments(
        &mut self,
        action: DeskAction,
        skills: &[super::VaultSkill],
        parts: &[super::TurnAttachment],
        before: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<()> {
        self.dispatch_checked(action, skills, parts, true, before)
    }

    fn dispatch_checked(
        &mut self,
        action: DeskAction,
        skills: &[super::VaultSkill],
        parts: &[super::TurnAttachment],
        interactive: bool,
        before: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<()> {
        self.reset_turn_progress();
        let DeskAction::Ask { ref prompt, focus } = action else {
            anyhow::bail!("请提交提问");
        };
        let label = action.checked_label()? + &super::agent::attachments::summary(parts);
        let _lock = self.chat_lock()?;
        let prepare = |desk: &Desk, prompt: &str| {
            desk.check_attachments(parts)?;
            super::agent::attachments::augment(desk.prepare_question(prompt, focus, skills)?, parts)
        };
        let payload = prepare(self, prompt)?;
        let origin = |d: &Desk| {
            (
                d.view.cursor.root,
                d.view.cursor.epoch,
                d.user_id(),
                d.session_id(),
                d.scope,
                d.conversation_id(),
            )
        };
        let binding = |d: &Desk| {
            (
                d.focus,
                d.agent_name().to_owned(),
                d.active_model()
                    .map(|(m, personal)| (m.to_owned(), personal)),
                d.active_endpoint().map(str::to_owned),
                (d.active_service_id(), d.agent_project().cloned()),
            )
        };
        let target = binding(self);
        self.record_locked(&label, Some(focus), |desk| {
            // Keep the locked transcript on its original window even when
            // a callback replaces its worker with a stale or unrelated clone.
            let mut updated = desk.clone();
            let result = updated.with_feedback(before);
            ensure!(
                Arc::ptr_eq(&desk.stream, &updated.stream) && origin(desk) == origin(&updated),
                "工作区、窗口或对话已变化，未发送"
            );
            updated.reset_turn_progress();
            updated.messages.clear();
            *desk = updated;
            result?;
            ensure!(
                binding(desk) == target
                    && prepare(
                        desk,
                        match &action {
                            DeskAction::Ask { prompt, .. } => prompt,
                            _ => unreachable!(),
                        },
                    )? == payload,
                "提问接收方、权限或附件已变化，未发送"
            );
            desk.with_turn_skills(skills, |desk| {
                let DeskAction::Ask { prompt, focus } = action else {
                    unreachable!()
                };
                desk.begin_action(label.clone());
                desk.ask_question(prompt.trim(), focus, true, interactive, parts)
            })
        })
    }

    fn record_locked(
        &mut self,
        input: &str,
        ask: Option<bool>,
        dispatch: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<()> {
        let mut pending = None;
        if let Some(focus) = ask
            && self.agent_has_sessions()
        {
            self.authorize_agent(focus)?;
            let id = Id::new_v4();
            let actor = self.agent_name().to_owned();
            let question = Message {
                model: None,
                user: true,
                text: input.trim().into(),
                plan: None,
                actor: None,
                tools: vec![],
            };
            let unknown = Message {
                model: None,
                user: false,
                text: "本轮未完成 · 未收到完整结果，请先核对工具和共享计划。".into(),
                plan: None,
                actor: Some(actor),
                tools: vec![],
            };
            self.record(
                self.chats.entries[0].clone(),
                None,
                vec![question, unknown],
                Some((id, true)),
                false,
            );
            ensure!(self.chats.warning.is_none(), "无法保存对话，尚未发送");
            pending = Some(id);
        }
        self.capture_turn(ask.is_some(), pending, dispatch)
    }

    fn capture_turn(
        &mut self,
        question: bool,
        pending_id: Option<Id>,
        dispatch: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<()> {
        let pending = pending_id.map(|id| (id, false));
        let prior = std::mem::take(&mut self.messages);
        // Explicitly recorded actions own their replies even inside a control
        // turn. Restore the caller's feedback destination on either outcome.
        let capture = std::mem::take(&mut self.capture_feedback);
        let result = dispatch(self);
        self.capture_feedback = capture;
        let additions = std::mem::replace(&mut self.messages, prior);
        if result.is_ok()
            || (question
                && additions
                    .last()
                    .is_some_and(|m| !m.user && m.actor.is_some()))
        {
            self.record(
                self.chats.entries[0].clone(),
                None,
                additions,
                pending,
                question && self.question == super::QuestionProgress::Unknown,
            );
        } else if pending.is_some() {
            self.record(
                self.chats.entries[0].clone(),
                None,
                vec![],
                pending,
                self.question != super::QuestionProgress::NotSent,
            );
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    mod continuity;
    mod past;
    use mcbtodo_domain::workspace::{Cursor, access::UserView as User, service::View};
    use mcbtodo_platform::WorkspacePaths;
    use std::{fs, path::Path};

    fn open(home: &Path, cursor: Cursor, user: Id, scope: Id) -> Desk {
        let paths = WorkspacePaths::from_home(home.to_owned());
        let mut desk = Desk::from_view(
            paths.socket_path(),
            paths.vault_root(),
            chrono_tz::UTC,
            None,
            View {
                cursor,
                date: "2026-12-19".parse().unwrap(),
                timezone: "UTC".into(),
                rows: vec![],
            },
        );
        desk.user = Some(User {
            id: user,
            name: "writer".into(),
            owner: true,
        });
        desk.scope = scope;
        desk.paths = Some(paths);
        desk.load_chats();
        desk
    }
    fn cursor() -> Cursor {
        Cursor {
            root: Id::new_v4(),
            epoch: Id::new_v4(),
            seq: 2,
            digest: "head".into(),
        }
    }

    #[test]
    fn control_notifications_do_not_age_a_full_transcript_or_consume_recorded_turns() -> Result<()>
    {
        let home = tempfile::tempdir()?;
        let head = cursor();
        let who = Id::new_v4();
        let mut desk = open(home.path(), head.clone(), who, head.root);
        for i in 0..100 {
            desk.say(format!("row {i}"));
        }
        let transcript = desk.messages.clone();
        desk.with_feedback(|d| d.say("saved"));
        assert_eq!(desk.take_feedback().as_deref(), Some("saved"));
        assert_eq!(desk.take_feedback(), None);
        assert_eq!(desk.messages, transcript);
        desk.with_feedback(|d| {
            d.send("record this")?;
            d.say("outside the transcript");
            Ok::<_, anyhow::Error>(())
        })?;
        assert_eq!(
            desk.take_feedback().as_deref(),
            Some("outside the transcript")
        );
        let restored = open(home.path(), head.clone(), who, head.root);
        assert_eq!(restored.messages.len(), 2);
        assert_eq!(restored.messages[0].text, "record this");
        Ok(())
    }

    #[test]
    fn conversation_resumes_without_replaying_or_mixing_scope_user_or_epoch() -> Result<()> {
        let home = tempfile::tempdir()?;
        let head = cursor();
        let who = Id::new_v4();
        let mut desk = open(home.path(), head.clone(), who, head.root);
        let first = desk.conversation_id();
        desk.send("/chat-new 第二条")?;
        let second = desk.conversation_id();
        assert_ne!(first, second);
        desk.send("这个文本应仅保存在设备上")?;
        desk.send("/chat-title 协作计划")?;
        desk.send_ephemeral("/help")?;
        desk.confirm = true;
        desk.send(&format!("/switch {first}"))?;
        assert!(!desk.confirm && desk.messages.is_empty());
        desk.send("初稿")?;
        let path = desk.storage()?.unwrap().file;
        private_file::check_private_file(&path.metadata()?, &path)?;
        let mut new = open(home.path(), head.clone(), who, head.root);
        assert_eq!(new.conversation_id(), first);
        assert_eq!(new.messages, desk.messages);
        new.send("/switch 2")?;
        assert_eq!(new.conversation_id(), second);
        assert_eq!(new.conversations()[0].title, "协作计划");
        assert_eq!(new.messages.len(), 2, "ephemeral content leaked");
        assert_eq!(new.agent_name(), "local");
        assert!(new.plan.is_none() && !new.confirm && new.history().is_empty());
        let mut restored = head.clone();
        restored.epoch = Id::new_v4();
        for (cursor, user, scope) in [
            (restored, who, head.root),
            (head.clone(), who, Id::new_v4()),
            (head.clone(), Id::new_v4(), head.root),
            (cursor(), who, head.root),
        ] {
            let mut other = open(home.path(), cursor, user, scope);
            assert!(other.messages.is_empty());
            assert!(other.send(&format!("/switch {first}")).is_err());
        }
        Ok(())
    }

    #[cfg(all(target_os = "linux", feature = "native-agent"))]
    #[test]
    fn last_model_is_a_per_chat_hint_and_never_reconnects_on_restart() -> Result<()> {
        use std::os::unix::fs::OpenOptionsExt;
        let home = tempfile::tempdir()?;
        let head = cursor();
        let who = Id::new_v4();
        let mut desk = open(home.path(), head.clone(), who, head.root);
        let file = desk
            .paths
            .as_ref()
            .unwrap()
            .config_path()
            .with_file_name("shell-agents.toml");
        desk.paths.as_ref().unwrap().initialize_config()?;
        fs::File::options()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&file)?;
        fs::write(
            &file,
            "[agents.opencode]\nprogram='/usr/bin/opencode'\nendpoint='http://127.0.0.1:1234/v1'\nmodel='org/first'",
        )?;
        desk.send("/agent opencode")?;
        let feedback = desk.messages.last().unwrap();
        assert!(!feedback.user && feedback.text.contains("已选择 opencode"));
        assert!(feedback.text.contains("org/first"));
        assert!(desk.chats.entries[0].messages.is_empty());
        desk.send_ephemeral("/agent opencode")?;
        assert!(desk.chats.entries[0].messages.is_empty());
        {
            let _other_window = desk.chat_lock()?;
            let action = DeskAction::Ask {
                prompt: "private".into(),
                focus: false,
            };
            let err = desk
                .ask_checked(action, &[], |_| panic!("started under lock"))
                .unwrap_err();
            assert!(err.to_string().contains("另一窗口"));
            assert_eq!(
                desk.question_progress(),
                super::super::QuestionProgress::NotSent
            );
            for switch in [
                "/agent local",
                "/agent opencode --model http://127.0.0.1:1234/v1 org/second",
                "/agent opencode --save-model http://127.0.0.1:2222/v1 org/second",
                "/agent opencode --save-existing sample/second · http://127.0.0.1:2222/v1",
            ] {
                assert!(
                    desk.send_ephemeral(switch)
                        .unwrap_err()
                        .to_string()
                        .contains("另一窗口")
                );
            }
        }
        assert_eq!(desk.active_endpoint(), Some("http://127.0.0.1:1234/v1"));
        #[cfg(target_os = "linux")]
        assert_eq!(
            desk.local_model("opencode"),
            Some(("http://127.0.0.1:1234/v1".into(), "org/first".into()))
        );
        let first = desk.conversation_id();
        let turn = Id::new_v4();
        desk.record(
            desk.chats.entries[0].clone(),
            None,
            vec![],
            Some((turn, true)),
            false,
        );
        let reply = Message {
            user: false,
            actor: Some("opencode".into()),
            model: Some("org/first".into()),
            text: "下一步".into(),
            plan: None,
            tools: vec![],
        };
        desk.record(
            desk.chats.entries[0].clone(),
            None,
            vec![reply],
            Some((turn, false)),
            false,
        );
        assert_eq!(desk.last_model(), Some(("opencode", "org/first", false)));
        desk.send("/chat-new 隔离")?;
        assert_eq!(desk.last_model(), None);
        assert_eq!(desk.agent_name(), "local");
        desk.send(&format!("/switch {first}"))?;
        assert_eq!(desk.active_model(), Some(("org/first", false)));
        let reopened = open(home.path(), head.clone(), who, head.root);
        assert_eq!(
            reopened.last_model(),
            Some(("opencode", "org/first", false))
        );
        assert_eq!(reopened.agent_name(), "local");
        assert_eq!(reopened.active_model(), None);
        assert_eq!(reopened.messages.len(), 1);
        assert_eq!(reopened.messages[0].model.as_deref(), Some("org/first"));
        assert!(!fs::read_to_string(reopened.storage()?.unwrap().file)?.contains("http://"));
        Ok(())
    }

    #[test]
    fn finished_turn_unlocks_even_while_a_duplicate_handle_exists() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let paths = WorkspacePaths::from_home(dir.path().to_owned());
        paths.prepare_state()?;
        let path = paths.state_dir().join("chat.lock");
        let turn = ChatLock::acquire(private_file::open_private_file(&path)?)?;
        let duplicate = turn.0.try_clone()?;
        assert!(ChatLock::acquire(private_file::open_private_file(&path)?).is_err());
        drop(turn);
        let _next = ChatLock::acquire(private_file::open_private_file(&path)?)?;
        drop(duplicate);
        Ok(())
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn independent_window_polls_separately_and_cannot_confirm_a_review() -> Result<()> {
        use super::super::{BoardUpdate, DayPlan, PlanStatus};
        let home = tempfile::tempdir()?;
        let mut source = open(home.path(), cursor(), Id::new_v4(), Id::new_v4());
        let mut plan = DayPlan {
            basis: None,
            id: Id::new_v4(),
            status: PlanStatus::Applied,
            source: "shared".into(),
            proof: "first".into(),
            rows: vec![],
            issues: vec![],
            conflicts: vec![],
        };
        source.record_decision(&plan, Default::default());
        source.send_ephemeral("/new")?;
        plan.id = Id::new_v4();
        plan.status = PlanStatus::Draft;
        source.plans.push(plan.summary());
        source.plan = Some(plan);
        source.send_ephemeral("/review")?;

        let mut window = source.independent_view();
        assert!(Arc::ptr_eq(&source.view, &window.view));
        assert_eq!(window.plans, source.plans);
        assert!(window.history().is_empty() && window.plan.is_none());
        assert!(!window.confirm && !window.drafting());
        assert!(
            window
                .send_ephemeral("/confirm")
                .unwrap_err()
                .to_string()
                .contains("/review")
        );
        assert!(source.confirm && source.drafting() && !source.history().is_empty());
        let mut view = (*source.view).clone();
        view.cursor.seq += 1;
        view.cursor.digest = "next".into();
        assert!(window.apply_board(BoardUpdate {
            view,
            reset: false,
            plans: None,
            scopes: None,
            removed: vec![],
        })?);
        assert_eq!(source.view.cursor.seq + 1, window.view.cursor.seq);
        Ok(())
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn independent_window_keeps_saved_chats_without_adopting_a_turn() -> Result<()> {
        let home = tempfile::tempdir()?;
        let mut source = open(home.path(), cursor(), Id::new_v4(), Id::new_v4());
        source.send("已保存的记录")?;
        let saved = source.conversations();
        let file = source.storage()?.unwrap().file;
        let bytes = fs::read(&file)?;
        source.send_ephemeral("/help")?;
        *source.stream.lock().unwrap() = source.messages.last().cloned();

        let mut window = source.independent_view();
        assert_eq!(window.user_id(), source.user_id());
        assert_eq!(window.scope, source.scope);
        let blank = window.conversation_id();
        assert_ne!(blank, source.conversation_id());
        assert!(window.messages.is_empty() && window.streaming().is_none());
        assert_eq!(&window.conversations()[1..], saved);
        assert_eq!(fs::read(&file)?, bytes);
        source.send("继续")?;
        assert!(window.refresh_chats());
        assert_eq!(window.conversation_id(), blank);
        window.send(&format!("/switch {}", source.conversation_id()))?;
        assert_eq!(window.messages, source.messages);
        Ok(())
    }

    #[test]
    fn another_window_observes_turn_completion_without_losing_its_tab() -> Result<()> {
        let home = tempfile::tempdir()?;
        let head = cursor();
        let who = Id::new_v4();
        let mut writer = open(home.path(), head.clone(), who, head.root);
        writer.send("开始")?;
        let mut reader = open(home.path(), head.clone(), who, head.root);
        let id = reader.conversation_id();
        writer.send("继续")?;
        assert!(reader.refresh_chats());
        assert_eq!(reader.messages, writer.messages);
        assert!(!reader.refresh_chats());
        writer.send("/chat-new 另一个")?;
        assert!(reader.refresh_chats());
        assert_eq!(reader.conversation_id(), id);
        assert_eq!(reader.conversations().len(), 2);
        Ok(())
    }

    #[test]
    fn stale_windows_append_once_and_invalid_archives_are_preserved() -> Result<()> {
        let home = tempfile::tempdir()?;
        let head = cursor();
        let who = Id::new_v4();
        let mut desk = open(home.path(), head.clone(), who, head.root);
        desk.send("一个")?;
        let mut stale = desk.clone();
        desk.send("两个")?;
        stale.send("三个")?;
        let reopened = open(home.path(), head.clone(), who, head.root);
        assert_eq!(
            reopened
                .messages
                .iter()
                .filter(|m| m.user)
                .map(|m| m.text.as_str())
                .collect::<Vec<_>>(),
            ["一个", "两个", "三个"]
        );
        let file = desk.storage()?.unwrap().file;
        // Refuse an oversized file without interpreting a valid prefix.
        File::options()
            .write(true)
            .open(&file)?
            .set_len(LIMIT + 1)?;
        let mut full = open(home.path(), head.clone(), who, head.root);
        assert!(full.conversation_warning().is_some());
        full.send("do not truncate")?;
        assert_eq!(file.metadata()?.len(), LIMIT + 1);
        fs::write(&file, b"broken")?;
        let mut offline = open(home.path(), head.clone(), who, head.root);
        assert!(offline.conversation_warning().is_some());
        offline.send("only in memory")?;
        assert_eq!(fs::read(&file)?, b"broken");
        fs::remove_file(&file)?;
        let secret = home.path().join("unrelated");
        fs::write(&secret, "private")?;
        #[cfg(unix)]
        std::os::unix::fs::symlink(&secret, &file)?;
        #[cfg(windows)]
        fs::hard_link(&secret, &file)?;
        stale.send("must not follow links")?;
        assert!(stale.conversation_warning().is_some());
        assert_eq!(fs::read(&secret)?, b"private");
        #[cfg(unix)]
        assert!(file.is_symlink());
        #[cfg(windows)]
        assert!(private_file::read_private_file(&file).is_err());
        Ok(())
    }
}

#[cfg(test)]
mod control_tests {
    use super::*;
    use crate::desk::{AgentSelection, DeskAction};
    use mcbtodo_domain::workspace::{Cursor, service::View};
    fn workbench() -> Result<Desk> {
        Ok(Desk::from_view(
            "socket".into(),
            "root".into(),
            chrono_tz::UTC,
            None,
            View {
                cursor: Cursor {
                    root: Id::new_v4(),
                    epoch: Id::new_v4(),
                    seq: 0,
                    digest: String::new(),
                },
                rows: vec![],
                date: "2026-12-19".parse()?,
                timezone: "UTC".into(),
            },
        ))
    }

    #[test]
    fn a_literal_prompt_cannot_turn_into_a_focus_disclosure_on_recovery() -> Result<()> {
        let mut desk = workbench()?;
        for prompt in ["--focus", " --focus test", "--focus\n说明", "--focus\t"] {
            let ask = DeskAction::Ask {
                prompt: prompt.into(),
                focus: false,
            };
            assert!(
                desk.execute_recorded(ask.clone())
                    .unwrap_err()
                    .to_string()
                    .contains("--focus")
            );
            assert!(
                desk.execute(ask)
                    .unwrap_err()
                    .to_string()
                    .contains("--focus")
            );
            assert!(desk.messages.is_empty());
            assert!(desk.interrupted_prompt().is_none());
            assert_eq!(desk.conversations()[0].count, 0);
        }
        Ok(())
    }

    #[test]
    fn control_and_typed_chat_commands_share_semantics_and_history_rules() -> Result<()> {
        let mut desk = workbench()?;
        let first = desk.conversation_id();
        desk.execute_recorded(DeskAction::ChatTitle("/done".into()))?;
        assert_eq!(desk.conversations()[0].title, "/done");
        desk.execute_recorded(DeskAction::NewChat("另一个".into()))?;
        assert_ne!(desk.conversation_id(), first);
        desk.execute_recorded(DeskAction::Switch(first))?;
        assert_eq!(desk.conversation_id(), first);
        desk.execute(DeskAction::NewPlan)?;
        assert!(desk.drafting());
        assert_eq!(desk.conversations()[0].count, 0);
        desk.execute_recorded(DeskAction::Cancel)?;
        assert!(!desk.drafting());
        assert_eq!(desk.conversations()[0].count, 2);
        let archived = desk.chats.entries[0].messages.clone();
        desk.execute_recorded(DeskAction::Agent(AgentSelection::Select("local".into())))?;
        assert_eq!(archived, desk.chats.entries[0].messages);
        let mut text = workbench()?;
        text.send("/cancel")?;
        assert_eq!(text.chats.entries[0].messages, archived);
        Ok(())
    }
}
