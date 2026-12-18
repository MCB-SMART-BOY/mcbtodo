use anyhow::{Result, ensure};
use rusqlite::Connection;

pub(crate) const FOCUS: Schema = Schema {
    name: "focus",
    version: 1,
};
pub(crate) const WORKFLOW: Schema = Schema {
    name: "workflow",
    version: 2,
};

pub(crate) struct Schema {
    name: &'static str,
    pub(crate) version: i32,
}

impl Schema {
    /// Version zero is only available for initialization inside the opening
    /// transaction, never for an existing schema or a staged snapshot.
    pub(crate) fn check(&self, db: &Connection, allow_empty: bool) -> Result<i32> {
        let version: i32 = db.pragma_query_value(None, "user_version", |row| row.get(0))?;
        let empty = allow_empty
            && version == 0
            && db.query_row(
                "SELECT NOT EXISTS(SELECT 1 FROM sqlite_schema)",
                [],
                |row| row.get::<_, bool>(0),
            )?;
        ensure!(
            (1..=self.version).contains(&version) || empty,
            "unsupported {} database schema version {version}",
            self.name
        );
        Ok(version)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{focus::FocusStore, run_store::RunStore};

    #[test]
    fn initialization_requires_an_empty_schema_in_both_stores() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("unknown.sqlite3");
        mcbtodo_platform::private_file::open_private_file(&path)?;
        let db = Connection::open(&path)?;
        assert!(FOCUS.check(&db, false).is_err());
        assert!(WORKFLOW.check(&db, false).is_err());
        db.execute_batch("CREATE VIEW marker AS SELECT 1")?;
        drop(db);
        let original = std::fs::read(&path)?;
        assert!(FocusStore::open(&path).is_err());
        assert!(RunStore::open(&path).is_err());
        assert_eq!(std::fs::read(&path)?, original);
        Ok(())
    }
}
