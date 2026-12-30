//! One address, one label and separate model choices. Binding identities are
//! deliberately not service identifiers: unlink/relink cannot revive a turn.
use super::*;
use std::collections::BTreeMap;

const CLIENTS: [&str; 4] = ["opencode", "codex", "pi", "omp"];

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Pool {
    rows: Vec<Row>,
    existing: BTreeMap<String, String>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Row {
    id: Id,
    name: String,
    endpoint: String,
    bindings: BTreeMap<String, Binding>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Binding {
    id: Id,
    model: String,
    default: bool,
}

impl Row {
    fn view(&self, agent: &str) -> ModelService {
        let binding = self.bindings.get(agent);
        ModelService {
            id: binding.map_or(self.id, |b| b.id),
            name: self.name.clone(),
            endpoint: self.endpoint.clone(),
            model: binding.map(|b| b.model.clone()).unwrap_or_default(),
            default: binding.is_some_and(|b| b.default),
        }
    }

    fn peers(&self, agent: &str) -> Vec<String> {
        self.bindings
            .keys()
            .filter(|s| s.as_str() != agent)
            .cloned()
            .collect()
    }
}

impl Pool {
    fn project(&self, agent: &str) -> Catalogue {
        Catalogue {
            services: self
                .rows
                .iter()
                .filter(|r| r.bindings.contains_key(agent))
                .map(|r| r.view(agent))
                .collect(),
            existing: self.existing.get(agent).cloned(),
        }
    }

    fn validate(&self) -> Result<()> {
        let mut names = BTreeSet::new();
        let mut endpoints = BTreeSet::new();
        let mut ids = BTreeSet::new();
        ensure!(
            self.existing
                .keys()
                .all(|a| matches!(a.as_str(), "opencode" | "codex")),
            "未知的默认程序"
        );
        for row in &self.rows {
            ensure!(
                names.insert(row.name.to_ascii_lowercase()),
                "此服务名称已使用"
            );
            ensure!(
                endpoints.insert(&row.endpoint),
                "此地址已有服务，请选择已有条目"
            );
            ensure!(
                !row.bindings.is_empty()
                    && row.bindings.keys().all(|a| CLIENTS.contains(&a.as_str())),
                "服务绑定无效"
            );
            for id in std::iter::once(row.id).chain(row.bindings.values().map(|v| v.id)) {
                ensure!(!id.is_nil() && ids.insert(id), "服务或绑定标识无效");
            }
        }
        for agent in CLIENTS {
            self.project(agent).validate()?;
        }
        Ok(())
    }

    fn choose(&mut self, agent: &str, label: Option<String>) {
        self.existing.remove(agent);
        if let Some(label) = label {
            self.existing.insert(agent.to_owned(), label);
        }
        for row in &mut self.rows {
            if let Some(b) = row.bindings.get_mut(agent) {
                b.default = false;
            }
        }
    }

    fn position(&self, agent: &str, prior: &ModelService) -> Result<usize> {
        self.rows
            .iter()
            .position(|r| r.view(agent) == *prior)
            .context("服务或绑定已变更，请重新检测后再编辑")
    }

    fn save(
        &mut self,
        agent: &str,
        prior: Option<&ModelService>,
        value: &ModelService,
        reviewed: &[String],
    ) -> Result<ModelService> {
        let endpoint = value.endpoint.trim().trim_end_matches('/');
        let name = value.name.trim();
        let index = match prior {
            None => {
                ensure!(
                    !self.rows.iter().any(|r| r.endpoint == endpoint),
                    "此地址已有服务，请选择已有条目"
                );
                self.rows.push(Row {
                    id: Id::new_v4(),
                    name: name.into(),
                    endpoint: endpoint.into(),
                    bindings: BTreeMap::new(),
                });
                self.rows.len() - 1
            }
            Some(old) => self.position(agent, old)?,
        };
        if value.default {
            self.choose(agent, None);
        }
        let row = &mut self.rows[index];
        if name != row.name || endpoint != row.endpoint {
            ensure!(
                row.bindings.contains_key(agent),
                "请先绑定服务，再修改共享名称或地址"
            );
            ensure!(
                row.peers(agent) == reviewed,
                "该服务还有其他程序在用，请重新核对影响范围"
            );
            if endpoint != row.endpoint {
                row.id = Id::new_v4();
                row.endpoint = endpoint.into();
                for b in row.bindings.values_mut() {
                    b.id = Id::new_v4();
                    b.default = false;
                }
            }
            row.name = name.into();
        }
        let id = row.bindings.get(agent).map_or_else(Id::new_v4, |b| b.id);
        row.bindings.insert(
            agent.into(),
            Binding {
                id,
                model: value.model.trim().into(),
                default: value.default,
            },
        );
        Ok(row.view(agent))
    }
}

impl Desk {
    pub(super) fn catalogue_key(&self) -> Result<Id> {
        let cursor = &self.view.cursor;
        Ok(Id::new_v5(
            &cursor.root,
            &serde_json::to_vec(&(cursor.epoch, self.user_id()))?,
        ))
    }

    pub(super) fn catalogue_path(&self, agent: &str) -> Result<PathBuf> {
        ensure!(CLIENTS.contains(&agent), "请选择支持本机模型服务的程序");
        let paths = self.paths.as_ref().context("请先打开工作区")?;
        Ok(paths
            .config_path()
            .with_file_name(format!("model-services-{}.json", self.catalogue_key()?)))
    }

    // Import the old per-program files only until the first explicit edit.
    // Never write or remove the originals, never fall back on a parse error.
    fn read_pool(&self, raw: &str, missing: bool) -> Result<Pool> {
        if !missing {
            let pool: Pool =
                serde_json::from_str(raw).context("无法读取共享服务，请检查配置文件")?;
            pool.validate()?;
            return Ok(pool);
        }
        let paths = self.paths.as_ref().context("请先打开工作区")?;
        let key = self.catalogue_key()?;
        let mut pool = Pool::default();
        for agent in ["opencode", "codex"] {
            let path = paths
                .state_dir()
                .join(format!("services-{key}-{agent}.json"));
            if !path.try_exists()? {
                continue;
            }
            let old: Catalogue = serde_json::from_str(&paths.read_state_file(&path)?)
                .context("无法读取原有本机服务")?;
            old.validate()?;
            if let Some(label) = old.existing {
                pool.existing.insert(agent.into(), label);
            }
            for s in old.services {
                let index = if let Some(i) = pool.rows.iter().position(|r| r.endpoint == s.endpoint)
                {
                    i
                } else {
                    let mut name = s.name.clone();
                    let mut n = 1;
                    while pool.rows.iter().any(|r| r.name.eq_ignore_ascii_case(&name)) {
                        name = format!("{} ({n})", s.name.chars().take(26).collect::<String>());
                        n += 1;
                    }
                    pool.rows.push(Row {
                        id: Id::new_v5(&s.id, b"service"),
                        name,
                        endpoint: s.endpoint,
                        bindings: BTreeMap::new(),
                    });
                    pool.rows.len() - 1
                };
                pool.rows[index].bindings.insert(
                    agent.into(),
                    Binding {
                        id: s.id,
                        model: s.model,
                        default: s.default,
                    },
                );
            }
        }
        pool.validate()?;
        Ok(pool)
    }

    fn pool(&self, agent: &str) -> Result<Pool> {
        let path = self.catalogue_path(agent)?;
        let raw = self
            .paths
            .as_ref()
            .context("请先打开工作区")?
            .read_optional_config_file(&path)?;
        self.read_pool(raw.as_deref().unwrap_or_default(), raw.is_none())
    }

    fn edit_pool<T>(&self, agent: &str, edit: impl FnOnce(&mut Pool) -> Result<T>) -> Result<T> {
        ensure!(!self.user_id().is_nil(), "请先确认当前工作区身份");
        let paths = self.paths.as_ref().context("请先打开工作区")?;
        let snapshot = paths
            .read_config_snapshot(self.catalogue_path(agent)?, |s, _| Ok(Some(s.to_owned())))?;
        let raw = snapshot
            .value()
            .map_err(|_| anyhow::anyhow!("无法读取服务设置"))?;
        let mut pool = self.read_pool(raw.as_deref().unwrap_or_default(), raw.is_none())?;
        let result = edit(&mut pool)?;
        pool.validate()?;
        snapshot.save(paths, &Some(serde_json::to_string(&pool)?), |v| {
            v.clone().context("缺少服务配置")
        })?;
        self.expire_stale_service();
        Ok(result)
    }

    pub(super) fn catalogue(&self, agent: &str) -> Result<Catalogue> {
        Ok(self.pool(agent)?.project(agent))
    }

    pub(super) fn edit_catalogue<T>(
        &self,
        agent: &str,
        edit: impl FnOnce(&mut Catalogue) -> Result<T>,
    ) -> Result<T> {
        self.edit_pool(agent, |pool| {
            let mut list = pool.project(agent);
            let result = edit(&mut list)?;
            pool.choose(agent, list.existing);
            Ok(result)
        })
    }

    /// An empty model denotes a service available for explicit binding. This
    /// projection is only for settings, never for dispatch or quick switching.
    pub fn service_options(&self, agent: &str) -> Result<Vec<(ModelService, Vec<String>)>> {
        Ok(self
            .pool(agent)?
            .rows
            .into_iter()
            .map(|r| (r.view(agent), r.peers(agent)))
            .collect())
    }

    /// Peer names are the set shown at confirmation. A concurrent new binding
    /// must be reviewed before changing a shared address or label.
    pub fn save_service_binding(
        &self,
        agent: &str,
        previous: Option<&ModelService>,
        draft: &ModelService,
        peers: &[String],
    ) -> Result<ModelService> {
        self.edit_pool(agent, |pool| pool.save(agent, previous, draft, peers))
    }

    pub fn save_service(
        &self,
        agent: &str,
        previous: Option<&ModelService>,
        name: &str,
        endpoint: &str,
        model: &str,
        default: bool,
    ) -> Result<ModelService> {
        self.save_service_binding(
            agent,
            previous,
            &ModelService {
                id: Id::nil(),
                name: name.into(),
                endpoint: endpoint.into(),
                model: model.into(),
                default,
            },
            &[],
        )
    }

    /// Remove just this program's binding. The last unlink also removes the service.
    pub fn delete_service(&self, agent: &str, previous: &ModelService) -> Result<()> {
        self.edit_pool(agent, |pool| {
            let i = pool.position(agent, previous)?;
            ensure!(
                pool.rows[i].bindings.remove(agent).is_some(),
                "该程序未绑定此服务"
            );
            if pool.rows[i].bindings.is_empty() {
                pool.rows.remove(i);
            }
            Ok(())
        })
    }
}
