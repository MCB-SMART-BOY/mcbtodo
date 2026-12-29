//! Local, display-only history. Branch boundaries adapted from gloridifice/e-agent
//! b5b6c93, crates/e-agent-store/src/storage/db.rs, branch_history.
// MIT License
//
// Copyright (c) 2026 Koiro(gloridifice)
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in all
// copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
// SOFTWARE.
use super::*;

impl Desk {
    /// The archive in this authorized reader's snapshot, including inactive tabs.
    /// Values are private to the account and scope. They are not model context.
    pub fn archived_messages(&self, chat: Id) -> Option<&[Message]> {
        self.chats
            .entries
            .iter()
            .find(|c| c.id == chat)
            .map(|c| c.messages.as_slice())
    }

    /// Start a separate local history with exactly the first chosen number of
    /// records. Use the index of a user message to edit that question anew, or
    /// the length for the settled head. No native conversation, pending call,
    /// approval, tool output or active plan is replayed or transferred.
    pub fn fork_conversation(&mut self, keep: usize, title: &str) -> Result<Id> {
        if self.user.as_ref().is_some_and(|user| !user.owner) {
            self.identity()?;
        }
        ensure!(
            !self.agent_running() && !self.confirm && !self.drafting(),
            "请先处理当前请求或草案"
        );
        ensure!(
            self.chats.warning.is_none(),
            "本机记录尚未保存，无法创建历史分支"
        );
        let _lock = self.chat_lock()?;
        let parent = &self.chats.entries[0];
        let records = &parent.messages;
        ensure!(
            !records.is_empty() && records == &self.messages,
            "请从已保存的历史创建分支"
        );
        ensure!(
            keep == records.len() || records.get(keep).is_some_and(|m| m.user),
            "请选择提问之前或最后一条回复之后"
        );
        ensure!(keep == 0 || !records[keep - 1].user, "请保留完整的轮次");
        if parent.interrupted || parent.pending.is_some() {
            ensure!(
                keep <= records.len().saturating_sub(2),
                "最后一轮待核对，只能从更早的提问处分支"
            );
        }
        let title = title.trim();
        ensure!(
            !title.is_empty()
                && title.chars().count() <= 80
                && !title.chars().any(char::is_control),
            "请填写不超过 80 字且不含控制字符的标题"
        );
        let mut child = Chat::new();
        child.title = Some(title.into());
        child.updated = chrono::Utc::now().timestamp();
        child.messages = records[..keep]
            .iter()
            .map(|m| Message {
                tools: vec![],
                plan: None,
                user: m.user,
                text: m.text.clone(),
                actor: m.actor.clone(),
                model: m.model.clone(),
            })
            .collect();
        let id = child.id;
        let source = parent.id;
        let append = |entries: &mut Vec<Chat>| -> Result<()> {
            let record = entries
                .iter()
                .find(|r| r.id == source)
                .context("原会话已不存在")?;
            // Comparing counts or timestamps alone would accept a concurrent
            // trim or a completed answer at exactly the same position.
            ensure!(
                record.messages == parent.messages
                    && record.title == parent.title
                    && record.pending == parent.pending
                    && record.interrupted == parent.interrupted,
                "原会话已更改，请刷新后重新选择分支位置"
            );
            ensure!(!entries.iter().any(|c| c.id == id), "分支编号冲突");
            entries.insert(0, child);
            Ok(())
        };
        let entries = if let Some(storage) = self.storage()? {
            let (entries, stamp, _) = storage.update(append)?;
            self.chats.stamp = Some(stamp);
            entries
        } else {
            let mut entries = self.chats.entries.as_ref().clone();
            append(&mut entries)?;
            entries
        };
        self.cancel();
        self.forget_project_agent();
        if let Some(adapter) = self.agent.take() {
            self.chats.adapters.insert(source, adapter);
        }
        self.install(entries);
        Ok(id)
    }
}
