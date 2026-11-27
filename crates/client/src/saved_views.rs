//! Shared checked configuration for CLI and TUI WorkItem views.

use std::{collections::BTreeMap, path::Path, sync::Arc};

use anyhow::{Context, Result, anyhow, ensure};
use mcbtodo_application::work_query::{Preset, ValidatedQuery};
use mcbtodo_platform::{ConfigSnapshot, WorkspacePaths};
use serde::{Deserialize, Serialize};

const MAX_VIEWS: usize = 64;

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Layout {
    #[default]
    List,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
struct Spec {
    name: String,
    #[serde(default)]
    layout: Layout,
    query_json: String,
}

#[derive(Clone)]
pub struct Definition {
    spec: Spec,
    query: Arc<ValidatedQuery>,
}

impl Definition {
    fn validate(id: &str, spec: Spec) -> Result<Self> {
        check_custom_id(id)?;
        ensure!(
            !spec.name.is_empty()
                && spec.name.len() <= 96
                && spec.name.trim() == spec.name
                && !spec.name.chars().any(char::is_control),
            "Saved view {id:?} name must be 1–96 UTF-8 bytes without surrounding spaces or control characters"
        );
        let query = ValidatedQuery::from_json(&spec.query_json)
            .with_context(|| format!("Invalid query AST for saved view {id:?}"))?;
        Ok(Self {
            spec,
            query: Arc::new(query),
        })
    }

    pub fn name(&self) -> &str {
        &self.spec.name
    }

    pub fn layout(&self) -> Layout {
        self.spec.layout
    }

    pub fn query_json(&self) -> &str {
        &self.spec.query_json
    }

    pub fn query(&self) -> &Arc<ValidatedQuery> {
        &self.query
    }
}

impl PartialEq for Definition {
    fn eq(&self, other: &Self) -> bool {
        self.spec == other.spec
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields, bound(deserialize = "V: Deserialize<'de>"))]
struct File<V> {
    version: u8,
    #[serde(default)]
    views: BTreeMap<String, V>,
}

#[derive(Clone, Default, PartialEq)]
struct Config(BTreeMap<String, Definition>);

impl Config {
    fn parse(contents: &str, _path: &Path) -> Result<Self> {
        let file: File<Spec> = toml::from_str(contents)
            .map_err(|error| anyhow!("Invalid Saved Views TOML · {}", error.message()))?;
        ensure!(
            file.version == 1,
            "Unsupported Saved Views version {}",
            file.version
        );
        ensure!(
            file.views.len() <= MAX_VIEWS,
            "Saved Views supports at most {MAX_VIEWS} entries"
        );
        let mut definitions = BTreeMap::new();
        for (id, spec) in file.views {
            let definition = Definition::validate(&id, spec)?;
            definitions.insert(id, definition);
        }
        Ok(Self(definitions))
    }

    fn encode(&self) -> Result<String> {
        let views = self
            .0
            .iter()
            .map(|(id, definition)| (id.clone(), &definition.spec))
            .collect();
        Ok(toml::to_string(&File { version: 1, views })?)
    }
}

/// The registry's original bytes and validated definitions. Keep this snapshot
/// while displaying a saved view to reject edits to a stale definition.
pub struct Catalog(ConfigSnapshot<Config>);

impl Catalog {
    pub fn read(paths: &WorkspacePaths) -> Result<Self> {
        let path = paths.saved_views_path();
        let snapshot = paths
            .read_config_snapshot(path.clone(), Config::parse)
            .context("Cannot read saved-views.toml")?;
        snapshot.value().map_err(|error| anyhow!("{error:#}"))?;
        Ok(Self(snapshot))
    }

    fn config(&self) -> &Config {
        self.0.value().expect("Catalog holds only validated config")
    }

    pub fn definitions(&self) -> impl Iterator<Item = (&str, &Definition)> {
        self.config()
            .0
            .iter()
            .map(|(id, definition)| (id.as_str(), definition))
    }

    pub fn get(&self, id: &str) -> Result<&Definition> {
        check_id(id)?;
        self.config()
            .0
            .get(id)
            .with_context(|| format!("Unknown saved view {id:?}"))
    }

    pub fn create(
        &self,
        paths: &WorkspacePaths,
        id: &str,
        name: &str,
        query_json: &str,
    ) -> Result<()> {
        check_custom_id(id)?;
        let mut draft = self.config().clone();
        ensure!(
            !draft.0.contains_key(id),
            "Saved view {id:?} already exists"
        );
        ensure!(
            draft.0.len() < MAX_VIEWS,
            "Saved Views supports at most {MAX_VIEWS} entries"
        );
        draft.0.insert(
            id.into(),
            Definition::validate(
                id,
                Spec {
                    name: name.into(),
                    layout: Layout::List,
                    query_json: query_json.into(),
                },
            )?,
        );
        self.publish(paths, &draft)
    }

    pub fn update(
        &self,
        paths: &WorkspacePaths,
        id: &str,
        name: Option<&str>,
        query_json: Option<&str>,
    ) -> Result<()> {
        check_custom_id(id)?;
        let mut spec = self.get(id)?.spec.clone();
        if let Some(name) = name {
            spec.name = name.into();
        }
        if let Some(query_json) = query_json {
            spec.query_json = query_json.into();
        }
        let mut draft = self.config().clone();
        draft.0.insert(id.into(), Definition::validate(id, spec)?);
        self.publish(paths, &draft)
    }

    pub fn remove(&self, paths: &WorkspacePaths, id: &str) -> Result<()> {
        check_custom_id(id)?;
        self.get(id)?;
        let mut draft = self.config().clone();
        draft.0.remove(id);
        self.publish(paths, &draft)
    }

    fn publish(&self, paths: &WorkspacePaths, draft: &Config) -> Result<()> {
        self.0.save(paths, draft, Config::encode)?;
        Ok(())
    }
}

pub fn check_id(id: &str) -> Result<()> {
    ensure!(
        !id.is_empty()
            && id.len() <= 48
            && id.as_bytes()[0].is_ascii_lowercase()
            && id
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
            && !id.ends_with('-'),
        "Invalid saved view ID {id:?} · Use 1–48 lowercase ASCII letters, digits or hyphens, starting with a letter and ending with a letter or digit"
    );
    Ok(())
}

fn check_custom_id(id: &str) -> Result<()> {
    check_id(id)?;
    ensure!(
        !Preset::NAMES.contains(&id),
        "Saved view ID {id:?} is reserved for a built-in view"
    );
    Ok(())
}
