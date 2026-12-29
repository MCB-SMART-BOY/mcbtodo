//! Local, opt-in reading history for text that leaves the v0.15 tail.
//! Keep it out of the command parser, plan lookup and model input.
use super::*;

const BYTES: u64 = 4 * 1024 * 1024;
const LINES: usize = 2048;
const LINE_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy)]
pub enum EarlierChange {
    Enable,
    Pause,
    /// Erase this side record and stop retaining earlier text.
    Clear,
}

/// No tool payload, control flag, plan, credential, stable model key or path
/// field. A person can still type private information into ordinary prose.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EarlierLine {
    pub user: bool,
    pub text: String,
}

impl EarlierLine {
    fn from_message(msg: Message) -> Option<Self> {
        let mut line = msg.text.trim();
        if msg.user {
            if line.starts_with('/') {
                let (verb, q) = split(line);
                if verb != "/ask" {
                    return None;
                }
                line = if Desk::shares_focus(line) {
                    q.strip_prefix("--focus")?.trim_start()
                } else {
                    q
                };
            }
            // The usual desk can include expanded materials, including a
            // human-approved handoff. Never copy their bodies to older pages.
            for marker in ["\n\n【", "\n〔本轮附件 · "] {
                if let Some((question, _)) = line.split_once(marker) {
                    line = question.trim_end();
                }
            }
        } else {
            if msg.is_note_receipt() {
                return None;
            }
            let sender = msg.actor.as_deref()?;
            if let Some(body) = line
                .strip_prefix(sender)
                .and_then(|s| s.strip_prefix(" · "))
            {
                line = body;
            }
        }
        (!line.is_empty() && !line.contains('\0')).then(|| Self {
            user: msg.user,
            text: line.into(),
        })
    }
}

/// An immutable text snapshot. Read again after another window changes it.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EarlierText {
    version: u8,
    key: Key,
    chat: Id,
    revision: Id,
    enabled: bool,
    skipped: u64,
    lines: Vec<EarlierLine>,
}

impl EarlierText {
    pub fn enabled(&self) -> bool {
        self.enabled
    }
    /// Oldest first, up to 2,048 text entries and 4 MiB encoded.
    pub fn lines(&self) -> &[EarlierLine] {
        &self.lines
    }
    /// Entries omitted due to capacity. Commands and tool details never count.
    pub fn skipped(&self) -> u64 {
        self.skipped
    }

    fn append(&mut self, messages: Vec<Message>) -> Result<()> {
        for line in messages.into_iter().filter_map(EarlierLine::from_message) {
            if line.text.len() > LINE_BYTES {
                self.skipped = self.skipped.saturating_add(1);
            } else {
                self.lines.push(line);
            }
        }
        // Account for JSON escapes. Leave room for the header, revision and
        // counts, then keep the largest whole suffix that fits.
        let mut budget = BYTES as usize - 1024;
        let mut keep = 0;
        for entry in self.lines.iter().rev().take(LINES) {
            let Some(left) = budget.checked_sub(serde_json::to_vec(entry)?.len() + 1) else {
                break;
            };
            budget = left;
            keep += 1;
        }
        let dropped = self.lines.len() - keep;
        self.lines.drain(..dropped);
        self.skipped = self.skipped.saturating_add(dropped as u64);
        Ok(())
    }
}

impl Storage {
    pub(super) fn earlier_path(&self, chat: Id) -> Result<PathBuf> {
        Ok(self
            .file
            .parent()
            .context("缺少状态目录")?
            .join(format!("earlier-v1-{chat}.json")))
    }

    fn load_earlier(&self, id: Id) -> Result<EarlierText> {
        let path = self.earlier_path(id)?;
        let f = match private_file::read_private_file(&path) {
            Ok(file) => file,
            Err(e)
                if e.downcast_ref::<std::io::Error>()
                    .is_some_and(|i| i.kind() == ErrorKind::NotFound) =>
            {
                return Ok(EarlierText {
                    version: 1,
                    key: self.key.clone(),
                    chat: id,
                    revision: Id::nil(),
                    enabled: false,
                    skipped: 0,
                    lines: vec![],
                });
            }
            Err(e) => return Err(e),
        };
        let mut bytes = Vec::new();
        f.take(BYTES + 1).read_to_end(&mut bytes)?;
        ensure!(bytes.len() as u64 <= BYTES, "往期文字超过容量上限");
        let data: EarlierText = serde_json::from_slice(&bytes)?;
        ensure!(
            data.version == 1
                && data.key == self.key
                && data.chat == id
                && !data.revision.is_nil()
                && data.lines.len() <= LINES
                && data.lines.iter().all(|s| !s.text.is_empty()
                    && !s.text.contains('\0')
                    && s.text.len() <= LINE_BYTES),
            "往期文字的版本、身份或内容有误"
        );
        Ok(data)
    }

    // All writers hold chats.lock. Never overwrite malformed or foreign data.
    fn save_earlier(&self, data: &mut EarlierText) -> Result<()> {
        data.revision = Id::new_v4();
        let path = self.earlier_path(data.chat)?;
        let dir = path.parent().context("缺少状态目录")?;
        let bytes = serde_json::to_vec(&data)?;
        ensure!(bytes.len() as u64 <= BYTES, "往期文字超过容量上限");
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        tmp.write_all(&bytes)?;
        tmp.as_file().sync_all()?;
        #[cfg(unix)]
        {
            tmp.persist(&path)?;
            File::open(dir)?.sync_all()?;
        }
        #[cfg(windows)]
        private_file::persist(tmp, &path)?;
        Ok(())
    }

    pub(super) fn extend_earlier(&self, id: Id, old: Vec<Message>) -> Result<()> {
        let mut older = self.load_earlier(id)?;
        if older.enabled {
            older.append(old)?;
            self.save_earlier(&mut older)?;
        }
        Ok(())
    }
}

impl Desk {
    fn earlier_storage(&self) -> Result<Storage> {
        if self.user.as_ref().is_some_and(|user| !user.owner) {
            self.identity()?;
        }
        self.storage()?.context("没有可用的本机记录目录")
    }

    /// Earlier prose only, scoped to this session, account, epoch and workspace.
    pub fn earlier_text(&self) -> Result<EarlierText> {
        self.earlier_storage()?.load_earlier(self.conversation_id())
    }

    /// An auxiliary record could not be updated. Recent dispatch remains authoritative.
    pub fn earlier_warning(&self) -> bool {
        self.chats.earlier_gaps.contains(&self.conversation_id())
    }

    pub fn change_earlier(
        &self,
        expected: &EarlierText,
        change: EarlierChange,
    ) -> Result<EarlierText> {
        ensure!(
            !self.agent_running() && self.chats.warning.is_none(),
            "请等当前会话完成并确认本机记录可用"
        );
        let store = self.earlier_storage()?;
        let id = self.conversation_id();
        ensure!(
            store.key == expected.key && expected.chat == id,
            "往期文字不属于当前会话"
        );
        let _chat = self.chat_lock()?;
        #[cfg(windows)]
        let _directory =
            private_file::private_directory(store.file.parent().context("缺少状态目录")?)?;
        let _lock = store.lock()?;
        let mut fresh = store.load_earlier(id)?;
        ensure!(
            fresh.revision == expected.revision,
            "其他窗口已更改往期文字，请重新查看"
        );
        fresh.enabled = matches!(change, EarlierChange::Enable);
        if matches!(change, EarlierChange::Clear) {
            fresh.skipped = 0;
            fresh.lines.clear();
        }
        store.save_earlier(&mut fresh)?;
        Ok(fresh)
    }
}
