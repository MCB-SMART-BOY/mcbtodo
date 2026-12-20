//! Inventory and structural edits live on the same resident as the desk.
use super::*;
use mcbtodo_domain::workspace::Cursor;
pub use mcbtodo_domain::workspace::service::Environment;

pub fn new_id() -> Id {
    Id::new_v4()
}

impl Desk {
    /// One self-consistent metadata view. Bodies are read by exact revision.
    pub fn environment(&self) -> Result<Environment> {
        self.environment_if_current()?
            .context("工作区已更新，请刷新后重试")
    }

    /// A concurrent commit can reach the inventory before the board poll.
    /// Return no inventory in that case. Never suppress a failed request.
    pub fn environment_if_current(&self) -> Result<Option<Environment>> {
        let view = self.sdk_session()?.inventory(self.zone, self.view.date)?;
        let shown = &self.view.cursor;
        if view.cursor.seq > shown.seq
            && view.cursor.root == shown.root
            && view.cursor.epoch == shown.epoch
        {
            return Ok(None);
        }
        ensure!(
            view.cursor == *shown && view.date == self.view.date,
            "工作区版本或日期不一致，请重新打开"
        );
        Ok(Some(view))
    }

    pub fn read_resource(&self, id: Id, revision: Id) -> Result<String> {
        if self.access.scope().is_some() {
            // A grant for scope notes is not authority to read arbitrary
            // resources or older revisions. Retain the shared byte budget.
            let notes = self.scope_notes()?;
            return notes
                .notes
                .into_iter()
                .find(|n| n.resource == id && n.revision == revision)
                .context("文档不可见或版本已变化")?
                .text
                .context("文档超过范围笔记的读取上限");
        }
        self.sdk_session()?.owner_revision(id, revision)
    }

    pub fn manage(&mut self, actions: Vec<Action>) -> Result<()> {
        self.manage_at(self.view.cursor.clone(), actions)
    }

    /// Keep the original cursor while editing, even if the live board has
    /// advanced in the meantime. Never rebase a document onto another author.
    pub fn manage_at(&mut self, base: Cursor, actions: Vec<Action>) -> Result<()> {
        self.manage_edit(base, Management::Batch(actions))
    }

    pub fn rename_scope(&mut self, base: Cursor, id: Id, name: String) -> Result<()> {
        self.manage_edit(base, Management::RenameScope { id, name })
    }

    /// Only remove the description link itself. Neither endpoint is deleted.
    pub fn unlink(&mut self, base: Cursor, id: Id) -> Result<()> {
        self.manage_edit(base, Management::Unlink { id })
    }

    pub(super) fn manage_edit(&mut self, base: Cursor, edit: Management) -> Result<()> {
        ensure!(base == self.view.cursor, "工作区已更新，请重新核对改动");
        self.sdk_session()?.manage_edit(base, edit)?;
        self.cancel();
        self.refresh()
            .context("变更已保存，刷新失败，请重新打开工作区")?;
        Ok(())
    }
}
