//! The registry names local components. Only the selected route enters the prompt.
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    path::Path,
};

use anyhow::{Context, Result, ensure};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Registry {
    pub harnesses: BTreeMap<String, Harness>,
    pub workflows: BTreeMap<String, Workflow>,
    pub auto_order: Vec<String>,
    pub default_workflow: String,
    roles: Vec<String>,
    skills: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Harness {
    pub executable: Option<String>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub session_vars: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Workflow {
    pub role: String,
    pub skill: Option<String>,
}

impl Registry {
    pub fn load(root: &Path) -> Result<Self> {
        let agents = root.join(".agents");
        ensure!(
            fs::symlink_metadata(&agents)?.is_dir(),
            "expected a local .agents directory"
        );
        let registry: Self = toml::from_str(&read_document(&agents, "registry.toml")?)
            .context("parsing .agents/registry.toml")?;
        registry.check_routes()?;
        Ok(registry)
    }

    fn check_routes(&self) -> Result<()> {
        ensure!(
            self.workflows.contains_key(&self.default_workflow),
            "default workflow is not registered"
        );
        ensure!(
            self.harnesses.contains_key("generic"),
            "agent registry must define the generic fallback harness"
        );
        for (kind, names) in [
            ("harness", self.harnesses.keys().collect::<Vec<_>>()),
            ("workflow", self.workflows.keys().collect()),
            ("role", self.roles.iter().collect()),
            ("skill", self.skills.iter().collect()),
            ("harness in auto_order", self.auto_order.iter().collect()),
        ] {
            let mut seen = BTreeSet::new();
            for name in names {
                ensure!(valid_id(name), "invalid {kind} identifier {name:?}");
                ensure!(seen.insert(name), "duplicate {kind} {name:?}");
            }
        }
        for name in &self.auto_order {
            ensure!(
                self.harnesses.contains_key(name),
                "unregistered harness {name:?} in auto_order"
            );
        }
        for (name, route) in &self.workflows {
            ensure!(
                self.roles.contains(&route.role),
                "unknown role {:?} in {name:?}",
                route.role
            );
            if let Some(skill) = &route.skill {
                ensure!(
                    self.skills.contains(skill),
                    "unknown skill {skill:?} in {name:?}"
                );
            }
        }
        Ok(())
    }

    pub fn route(&self, harness: &str, workflow: &str, extra: &[String]) -> Result<Vec<String>> {
        let route = self
            .workflows
            .get(workflow)
            .with_context(|| format!("unknown agent workflow {workflow:?}"))?;
        let mut result = vec![
            "instructions.md".into(),
            format!("harness/{harness}.md"),
            format!("roles/{}.md", route.role),
            format!("workflows/{workflow}.md"),
        ];
        let mut seen = BTreeSet::new();
        for skill in route.skill.iter().chain(extra) {
            ensure!(self.skills.contains(skill), "unknown skill {skill:?}");
            if seen.insert(skill) {
                result.push(format!("skills/{skill}/SKILL.md"));
            }
        }
        Ok(result)
    }
}

// Registry keys become path components. Paths in task text are never resolved.
fn valid_id(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

pub(super) fn read_document(root: &Path, source: &str) -> Result<String> {
    const MAX_BYTES: u64 = 128 * 1024;
    let path = root.join(source);
    let resolved = path
        .canonicalize()
        .with_context(|| format!("resolving local source {}", path.display()))?;
    ensure!(
        resolved.starts_with(root.canonicalize()?),
        "{} escapes {}",
        path.display(),
        root.display()
    );
    ensure!(resolved.is_file(), "expected a file at {}", path.display());
    let mut bytes = Vec::new();
    fs::File::open(&resolved)?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_BYTES,
        "agent source is too large: {source}"
    );
    let text =
        String::from_utf8(bytes).with_context(|| format!("{} must be UTF-8", path.display()))?;
    ensure!(!text.trim().is_empty(), "empty agent source {source}");
    if let Some(name) = source
        .strip_prefix("skills/")
        .and_then(|s| s.strip_suffix("/SKILL.md"))
    {
        check_skill(name, &text)?;
    }
    Ok(text)
}

// Keep local skill metadata to the two portable single-line fields.
fn check_skill(name: &str, text: &str) -> Result<()> {
    let mut lines = text.lines();
    let heading = lines.next();
    let declared = lines.next().and_then(|line| line.strip_prefix("name: "));
    let description = lines
        .next()
        .and_then(|line| line.strip_prefix("description: "));
    ensure!(
        heading == Some("---")
            && declared == Some(name)
            && description.is_some_and(|value| !value.trim().is_empty())
            && lines.next() == Some("---")
            && lines.any(|line| !line.trim().is_empty()),
        "invalid skill {name:?}: expected matching name, description and body"
    );
    Ok(())
}

pub fn validate(root: &Path) -> Result<()> {
    read_document(root, "AGENTS.md")?;
    let agents = root.join(".agents");
    let registry = Registry::load(root)?;
    let index = read_document(&agents, "README.md")?;
    for source in [
        "instructions.md",
        "context/index.md",
        "protocols/collaboration.md",
    ] {
        read_document(&agents, source)?;
        ensure!(
            index.contains(&format!("]({source})")),
            "missing link to {source} in .agents/README.md"
        );
    }
    for (folder, ids) in [
        ("harness", registry.harnesses.keys().collect::<Vec<_>>()),
        ("workflows", registry.workflows.keys().collect()),
        ("roles", registry.roles.iter().collect()),
        ("skills", registry.skills.iter().collect()),
    ] {
        let mut expected = BTreeSet::new();
        for id in ids {
            let (entry, path) = if folder == "skills" {
                (id.clone(), format!("skills/{id}/SKILL.md"))
            } else {
                (format!("{id}.md"), format!("{folder}/{id}.md"))
            };
            expected.insert(entry);
            read_document(&agents, &path)?;
            ensure!(
                index.contains(&format!("[`{id}`]({path})")),
                "missing or stale {id:?} link in .agents/README.md"
            );
        }
        for child in fs::read_dir(agents.join(folder))? {
            let entry = child?.file_name();
            ensure!(
                expected.contains(entry.to_string_lossy().as_ref()),
                "unregistered {folder} entry {entry:?}"
            );
        }
    }
    Ok(())
}
