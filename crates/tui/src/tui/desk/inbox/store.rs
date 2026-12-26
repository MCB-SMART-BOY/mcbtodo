//! Same private device format and optimistic lock as the desktop inbox.
//! Only the subject is submitted to the shared workspace.
use super::*;
use mcbtodo_platform::WorkspacePaths;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Origin {
    #[default]
    Mail,
    Github,
    Local,
    Compute,
}
impl Origin {
    pub fn label(self) -> &'static str {
        match self {
            Self::Mail => "邮件与日历",
            Self::Github => "GitHub",
            Self::Local => "本地资料",
            Self::Compute => "计算节点",
        }
    }
    pub fn next(self) -> Option<Self> {
        match self {
            Self::Mail => Some(Self::Github),
            Self::Github => Some(Self::Local),
            Self::Local => Some(Self::Compute),
            Self::Compute => None,
        }
    }
}

#[derive(Clone, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Evidence {
    pub origin: Origin,
    pub author: String,
    pub text: String,
    pub reported: bool,
    pub example: bool,
}
#[derive(Clone, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Letter {
    pub address: String,
    pub subject: String,
    pub body: String,
}

impl std::fmt::Debug for Evidence {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Local evidence")
    }
}

pub(super) fn encode<T: Serialize + ?Sized>(value: &T) -> Result<String> {
    let bytes = serde_json::to_string(value)?;
    ensure!(
        bytes.len() <= 4096,
        "含元数据的本机记录不得超过 4 KB，请精简后再保存"
    );
    Ok(bytes)
}

pub(super) struct Storage {
    paths: WorkspacePaths,
    identity: String,
}
impl Storage {
    pub fn new(desk: &Desk) -> Result<Self> {
        let home = std::env::home_dir().context("无法确定本机主目录")?;
        #[cfg(windows)]
        let home = home.canonicalize()?;
        let cursor = &desk.view.cursor;
        Ok(Self {
            paths: WorkspacePaths::from_home(home),
            identity: format!("{}-{}-{}", cursor.root, cursor.epoch, desk.user_id()),
        })
    }
    fn file(&self, id: Id, kind: &str) -> PathBuf {
        self.paths
            .state_dir()
            .join(format!("desktop-{kind}-{}-{id}.json", self.identity))
    }
    pub fn sources(&self, id: Id) -> Result<(Vec<Evidence>, Option<String>)> {
        self.load(id, "sources")
    }
    pub fn reply(&self, id: Id) -> Result<(Letter, Option<String>)> {
        self.load(id, "reply")
    }
    fn load<T: serde::de::DeserializeOwned + Default>(
        &self,
        id: Id,
        kind: &str,
    ) -> Result<(T, Option<String>)> {
        let path = self.file(id, kind);
        if !path.try_exists()? {
            return Ok((T::default(), None));
        }
        let raw = self.paths.read_state_file(&path)?;
        Ok((serde_json::from_str(&raw)?, Some(raw)))
    }
    pub fn save<T: Serialize + ?Sized>(
        &self,
        id: Id,
        kind: &str,
        prior: Option<&str>,
        value: &T,
    ) -> Result<()> {
        let raw = encode(value)?;
        self.paths.prepare_state()?;
        self.paths
            .compare_write_state(&self.file(id, kind), prior, raw.as_bytes())
            .context("本机版本已变化或无法写入。请保留文字并重新核对")
    }
}

impl Inbox {
    pub(super) fn read_sources(&mut self, desk: &Desk) {
        if !self.current(desk) {
            return;
        }
        let Ok(store) = Storage::new(desk) else {
            self.failed.extend(self.rows.iter().map(|e| e.id));
            return;
        };
        for row in &self.rows {
            match store.sources(row.id) {
                Ok((sources, Some(_))) => {
                    self.sources.insert(row.id, sources);
                }
                Err(_) => {
                    self.failed.insert(row.id);
                }
                _ => {}
            }
        }
    }
    pub(super) fn apply(&mut self, origin: Option<Origin>) {
        let id = self.selected().map(|e| e.id);
        if self.origin.is_some() {
            self.rows = std::mem::take(&mut self.all);
        }
        if let Some(origin) = origin {
            self.all = std::mem::take(&mut self.rows);
            self.rows = self
                .all
                .iter()
                .filter(|row| {
                    self.sources
                        .get(&row.id)
                        .is_some_and(|set| set.iter().any(|s| s.origin == origin))
                })
                .cloned()
                .collect();
        }
        self.index = self
            .rows
            .iter()
            .position(|e| Some(e.id) == id)
            .unwrap_or_default();
        self.origin = origin;
    }
    pub(super) fn filter(&mut self) {
        self.apply(self.origin.map_or(Some(Origin::Mail), Origin::next));
    }
}
