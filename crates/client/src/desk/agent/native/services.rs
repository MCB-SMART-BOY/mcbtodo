//! One private catalogue per device, Vault generation, User and native client.
//! The catalogue selects a default for an explicit connection. Open conversations
//! retain the reviewed address and never look up a replacement by name.
use super::{Adapter, Desk, Id, Profile, validate};
use crate::desk::{agent::Model, split};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, path::PathBuf};

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ModelService {
    pub id: Id,
    pub name: String,
    pub endpoint: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub default: bool,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Catalogue {
    services: Vec<ModelService>,
    // A validated label includes the destination. Never cache the personal
    // provider's settings or token. Dispatch re-resolves the exact label.
    existing: Option<String>,
}

impl Catalogue {
    fn validate(&self) -> Result<()> {
        // Keep a full catalogue (including Unicode names and provider label)
        // within the 4 KiB device-local state file limit.
        ensure!(self.services.len() <= 8, "每个程序最多保存 8 个本机服务");
        let mut ids = BTreeSet::new();
        let mut names = BTreeSet::new();
        let mut endpoints = BTreeSet::new();
        let mut has_default = self.existing.is_some();
        if let Some(label) = &self.existing {
            ensure!(
                (1..=700).contains(&label.len()) && !label.chars().any(char::is_control),
                "默认模型无效，请重新选择"
            );
        }
        for service in &self.services {
            ensure!(
                !service.id.is_nil() && ids.insert(service.id),
                "服务标识无效"
            );
            ensure!(
                (1..=32).contains(&service.name.chars().count())
                    && service.name == service.name.trim()
                    && !service.name.chars().any(char::is_control),
                "请输入 1 到 32 个字符的服务名称"
            );
            ensure!(
                names.insert(service.name.to_ascii_lowercase()),
                "此服务名称已使用"
            );
            validate(&service.endpoint, &service.model)?;
            ensure!(
                endpoints.insert(&service.endpoint),
                "此地址已有服务，请编辑该服务"
            );
            ensure!(!has_default || !service.default, "只能有一个默认连接");
            has_default |= service.default;
        }
        Ok(())
    }

    fn choose(&mut self, existing: Option<String>) {
        self.existing = existing;
        for service in &mut self.services {
            service.default = false;
        }
    }

    fn position(&self, reviewed: &ModelService) -> Result<usize> {
        self.services
            .iter()
            .position(|s| s == reviewed)
            .context("服务已在另一窗口变更，请重新检测后再编辑")
    }

    fn save(
        &mut self,
        previous: Option<&ModelService>,
        service: ModelService,
    ) -> Result<ModelService> {
        let row = previous.map(|prior| self.position(prior)).transpose()?;
        if service.default {
            self.choose(None);
        }
        if let Some(index) = row {
            self.services[index] = service.clone();
        } else {
            self.services.push(service.clone());
        }
        Ok(service)
    }

    fn default_local(&self) -> Option<&ModelService> {
        self.services.iter().find(|s| s.default)
    }
}

impl Desk {
    fn catalogue_path(&self, agent: &str) -> Result<PathBuf> {
        ensure!(
            matches!(agent, "opencode" | "codex"),
            "请选择 Codex 或 OpenCode"
        );
        let paths = self.paths.as_ref().context("请先打开工作区")?;
        let cursor = &self.view.cursor;
        let key = Id::new_v5(
            &cursor.root,
            &serde_json::to_vec(&(cursor.epoch, self.user_id()))?,
        );
        Ok(paths
            .state_dir()
            .join(format!("services-{key}-{agent}.json")))
    }

    fn catalogue_snapshot(&self, agent: &str) -> Result<(Catalogue, Option<String>)> {
        let path = self.catalogue_path(agent)?;
        if !path.try_exists()? {
            return Ok((Catalogue::default(), None));
        }
        let paths = self.paths.as_ref().context("请先打开工作区")?;
        let data = paths.read_state_file(&path)?;
        let list: Catalogue =
            serde_json::from_str(&data).context("无法读取本机服务配置，请检查配置文件")?;
        list.validate()?;
        Ok((list, Some(data)))
    }

    fn catalogue(&self, agent: &str) -> Result<Catalogue> {
        Ok(self.catalogue_snapshot(agent)?.0)
    }

    fn edit_catalogue<T>(
        &self,
        agent: &str,
        edit: impl FnOnce(&mut Catalogue) -> Result<T>,
    ) -> Result<T> {
        ensure!(!self.user_id().is_nil(), "请先确认当前工作区身份");
        let paths = self.paths.as_ref().context("请先打开工作区")?;
        let (mut list, expected) = self.catalogue_snapshot(agent)?;
        let result = edit(&mut list)?;
        list.validate()?;
        paths.compare_write_state(
            &self.catalogue_path(agent)?,
            expected.as_deref(),
            &serde_json::to_vec(&list)?,
        )?;
        Ok(result)
    }
    pub fn services(&self, agent: &str) -> Result<Vec<ModelService>> {
        Ok(self.catalogue(agent)?.services)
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
        self.edit_catalogue(agent, |list| {
            list.save(
                previous,
                ModelService {
                    // Moving the address starts a new trust boundary. Even
                    // changing it back later must not revive old sessions.
                    id: previous
                        .filter(|s| s.endpoint == endpoint.trim().trim_end_matches('/'))
                        .map_or_else(Id::new_v4, |s| s.id),
                    name: name.trim().into(),
                    endpoint: endpoint.trim().trim_end_matches('/').into(),
                    model: model.trim().into(),
                    default,
                },
            )
        })
    }

    pub fn delete_service(&self, agent: &str, previous: &ModelService) -> Result<()> {
        self.edit_catalogue(agent, |list| {
            let position = list.position(previous)?;
            list.services.remove(position);
            Ok(())
        })
    }

    pub fn clear_model_default(&self, agent: &str) -> Result<()> {
        self.edit_catalogue(agent, |list| {
            list.choose(None);
            Ok(())
        })
    }

    pub fn clear_existing_default(&self, agent: &str, reviewed_label: &str) -> Result<()> {
        self.edit_catalogue(agent, |list| {
            ensure!(
                list.existing.as_deref() == Some(reviewed_label),
                "默认连接已在其他窗口更改，请重新检测"
            );
            list.choose(None);
            Ok(())
        })
    }

    pub fn default_existing(&self, agent: &str) -> Option<String> {
        self.catalogue(agent).ok()?.existing
    }

    pub fn uses_existing(&self, agent: &str) -> bool {
        self.default_existing(agent).is_some()
    }

    fn check_existing(&self, agent: &str, label: &str) -> Result<()> {
        ensure!(
            self.existing_models(agent)?.iter().any(|m| m == label),
            "模型或服务已变化，请重新选择"
        );
        Ok(())
    }

    pub fn set_default_existing(&self, agent: &str, label: &str) -> Result<()> {
        self.check_existing(agent, label)?;
        self.edit_catalogue(agent, |list| {
            list.choose(Some(label.into()));
            Ok(())
        })
    }

    pub fn local_model(&self, name: &str) -> Option<(String, String)> {
        let list = self.catalogue(name).ok()?;
        if let Some(service) = list.default_local() {
            return Some((service.endpoint.clone(), service.model.clone()));
        }
        let profile = self.profiles().ok()?.remove(name)?;
        validate(profile.endpoint.as_deref()?, profile.model.as_deref()?).ok()?;
        Some((profile.endpoint?, profile.model?))
    }

    pub fn active_service_id(&self) -> Option<Id> {
        match self.agent.as_ref()?.picked.as_ref()? {
            Model::Local { service, .. } => *service,
            Model::Existing(_) => None,
        }
    }

    pub(in crate::desk::agent) fn check_service(&self, adapter: &Adapter) -> Result<Option<Id>> {
        if let Some(Model::Local {
            endpoint,
            service: Some(id),
            ..
        }) = &adapter.picked
        {
            ensure!(
                self.services(&adapter.name)?
                    .iter()
                    .any(|s| s.id == *id && s.endpoint == *endpoint),
                "此服务已移除或地址已变化，请重新选择"
            );
            return Ok(Some(*id));
        }
        Ok(None)
    }

    // An existing provider can be reconfigured outside mcbtodo while its
    // native process starts. Check the destination once again at dispatch;
    // the periodic cancellation check only needs the small service list.
    pub(super) fn verify_dispatch(&self) -> Result<()> {
        let adapter = self.agent.as_ref().context("请重新选择 Agent")?;
        ensure!(
            self.profiles()?.get(&adapter.name) == Some(&*adapter.profile),
            "Agent 配置已变化，请重新选择"
        );
        if let Some(Model::Existing(label)) = &adapter.picked {
            self.check_existing(&adapter.name, label)?;
        }
        self.validate_active_service()
    }

    fn quick_service(&self, agent: &str, endpoint: &str, profile: &Profile) -> Result<Option<Id>> {
        if let Some(adapter) = self.agent.as_ref()
            && adapter.name == agent
            && self.active_endpoint() == Some(endpoint)
        {
            ensure!(&*adapter.profile == profile, "程序配置已变化，请重新选择");
            return self.check_service(adapter);
        }
        let list = self.catalogue(agent)?;
        if let Some(service) = list.default_local() {
            ensure!(
                service.endpoint == endpoint,
                "本机服务地址已变化，请重新选择"
            );
            return Ok(Some(service.id));
        }
        ensure!(
            list.existing.is_none() && profile.endpoint.as_deref() == Some(endpoint),
            "本机服务地址已变化，请重新选择"
        );
        Ok(None)
    }

    pub(in crate::desk::agent) fn choose_model(
        &self,
        agent: &str,
        options: &str,
        profile: &Profile,
    ) -> Result<Option<Model>> {
        let (flag, value) = split(options);
        if options.is_empty() {
            let list = self.catalogue(agent)?;
            if let Some(label) = list.existing {
                self.check_existing(agent, &label)?;
                return Ok(Some(Model::Existing(label)));
            }
            if let Some(service) = list.default_local() {
                return Ok(Some(Model::Local {
                    service: Some(service.id),
                    endpoint: service.endpoint.clone(),
                    id: service.model.clone(),
                }));
            }
        }
        match (flag, value) {
            ("", "") | ("--local", "") => {
                if let Some(model) = &profile.model {
                    validate(
                        profile
                            .endpoint
                            .as_deref()
                            .context("请先配置本机服务地址")?,
                        model,
                    )?;
                }
                if flag == "--local" {
                    self.clear_model_default(agent)?;
                }
                Ok(None)
            }
            ("--existing", "") => {
                let label = self.existing_model(agent)?;
                self.set_default_existing(agent, &label)?;
                Ok(Some(Model::Existing(label)))
            }
            ("--existing" | "--save-existing", label) => {
                if flag == "--save-existing" {
                    self.set_default_existing(agent, label)?;
                } else {
                    self.check_existing(agent, label)?;
                }
                Ok(Some(Model::Existing(label.into())))
            }
            ("--model" | "--service" | "--once" | "--save-model", args) => {
                let (key, args) = if flag == "--service" {
                    split(args)
                } else {
                    ("", args)
                };
                let (url, model) = split(args);
                let endpoint = url.trim_end_matches('/');
                self.native_program(agent)?;
                validate(endpoint, model)?;
                let service = match flag {
                    "--once" => None,
                    "--save-model" => {
                        let prior = self
                            .services(agent)?
                            .into_iter()
                            .find(|s| s.endpoint == endpoint);
                        let title = endpoint.strip_prefix("http://").context("本机地址无效")?;
                        let name = prior.as_ref().map_or(title, |s| &s.name);
                        Some(
                            self.save_service(agent, prior.as_ref(), name, endpoint, model, true)?
                                .id,
                        )
                    }
                    "--model" => self.quick_service(agent, endpoint, profile)?,
                    _ => {
                        let id: Id = key.parse().context("服务标识无效")?;
                        ensure!(
                            self.services(agent)?
                                .iter()
                                .any(|s| s.id == id && s.endpoint == endpoint),
                            "服务或地址已变化，请重新选择"
                        );
                        Some(id)
                    }
                };
                Ok(Some(Model::Local {
                    endpoint: endpoint.into(),
                    id: model.into(),
                    service,
                }))
            }
            _ => bail!("无法识别模型选项"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcbtodo_domain::workspace::{Cursor, access::User, service::View};
    use mcbtodo_platform::WorkspacePaths;
    use std::{
        fs,
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        os::unix::fs::{MetadataExt, OpenOptionsExt},
        path::Path,
        sync::Arc,
    };

    const CLIENT: &str = "opencode";
    const A: &str = "http://127.0.0.1:1234/v1";
    const B: &str = "http://127.0.0.1:5432/v1";

    fn fixture(home: &Path) -> Result<Desk> {
        let paths = WorkspacePaths::from_home(home.to_path_buf());
        let mut desk = Desk::from_view(
            paths.socket_path(),
            paths.data_dir(),
            chrono_tz::UTC,
            None,
            View {
                cursor: Cursor {
                    root: Id::new_v4(),
                    epoch: Id::new_v4(),
                    seq: 1,
                    digest: "fixture".into(),
                },
                date: "2026-12-19".parse()?,
                timezone: "UTC".into(),
                rows: vec![],
            },
        );
        desk.user = Some(User {
            id: Id::new_v4(),
            name: "user".into(),
            owner: true,
        });
        paths.initialize_config()?;
        let file = paths.config_path().with_file_name("shell-agents.toml");
        let mut cfg = fs::File::options()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(file)?;
        writeln!(cfg, "[agents.opencode]\nprogram='/usr/bin/opencode'")?;
        desk.paths = Some(paths);
        Ok(desk)
    }

    #[test]
    fn named_services_are_private_shared_between_scopes_and_never_retarget_a_turn() -> Result<()> {
        let home = tempfile::tempdir()?;
        let mut first = fixture(home.path())?;
        let mut other = first.clone();
        other.scope = Id::new_v4();
        let a = first.save_service(CLIENT, None, "推理", A, "org/a", true)?;
        assert_eq!(other.services(CLIENT)?, std::slice::from_ref(&a));
        assert_eq!(
            fs::metadata(first.catalogue_path(CLIENT)?)?.mode() & 0o077,
            0
        );
        assert!(other.services("codex")?.is_empty());
        for variant in ["root", "epoch", "user"] {
            let mut desk = first.clone();
            match variant {
                "root" => Arc::make_mut(&mut desk.view).cursor.root = Id::new_v4(),
                "epoch" => Arc::make_mut(&mut desk.view).cursor.epoch = Id::new_v4(),
                _ => desk.user.as_mut().unwrap().id = Id::new_v4(),
            }
            assert!(desk.services(CLIENT)?.is_empty());
        }
        first.select_agent(CLIENT)?;
        let b = other.save_service(CLIENT, None, "写作", B, "org/b", true)?;
        other.select_agent(CLIENT)?;
        assert_eq!(other.active_endpoint(), Some(B));
        assert_eq!(first.active_endpoint(), Some(A));
        assert_eq!(first.active_model(), Some(("org/a", false)));
        assert_eq!(
            first.check_service(first.agent.as_ref().unwrap())?,
            Some(a.id)
        );
        assert!(
            other.delete_service(CLIENT, &a).is_err(),
            "cannot remove a stale default"
        );
        let old = other.services(CLIENT)?.remove(0);
        let renamed = other.save_service(CLIENT, Some(&old), "新名称", A, "org/other", false)?;
        assert_eq!(renamed.id, a.id);
        assert_eq!(first.active_model(), Some(("org/a", false)));
        assert!(first.check_service(first.agent.as_ref().unwrap()).is_ok());
        other.delete_service(CLIENT, &renamed)?;
        let added = other.save_service(CLIENT, None, "新名称", A, "org/a", false)?;
        assert_ne!(added.id, a.id);
        assert!(first.check_service(first.agent.as_ref().unwrap()).is_err());
        assert_eq!(
            other.local_model(CLIENT),
            Some((b.endpoint.clone(), b.model.clone()))
        );
        let moved = first.save_service(
            CLIENT,
            Some(&b),
            "写作",
            "http://[::1]:1234/v1",
            "org/b",
            true,
        )?;
        assert_ne!(moved.id, b.id);
        assert!(other.check_service(other.agent.as_ref().unwrap()).is_err());
        let restored = first.save_service(CLIENT, Some(&moved), "写作", B, "org/b", true)?;
        assert_ne!(restored.id, b.id);
        assert!(other.validate_active_service().is_err());
        other.clear_model_default(CLIENT)?;
        assert!(other.local_model(CLIENT).is_none() && other.services(CLIENT)?.len() == 2);
        Ok(())
    }

    #[test]
    fn changed_native_profile_stops_an_initialized_client_before_sending() -> Result<()> {
        let home = tempfile::tempdir()?;
        let mut desk = fixture(home.path())?;
        desk.save_service(CLIENT, None, "推理", A, "org/a", true)?;
        desk.select_agent(CLIENT)?;
        desk.verify_dispatch()?;
        let file = desk
            .paths
            .as_ref()
            .unwrap()
            .config_path()
            .with_file_name("shell-agents.toml");
        fs::write(file, "[agents.opencode]\nprogram='/usr/bin/changed'")?;
        assert!(desk.verify_dispatch().is_err());
        Ok(())
    }

    #[test]
    fn clearing_a_saved_provider_requires_the_reviewed_default() -> Result<()> {
        let home = tempfile::tempdir()?;
        let desk = fixture(home.path())?;
        let old_label = "OpenAI/first";
        let current_label = "OpenAI/second";
        let a = desk.save_service(CLIENT, None, "服务", A, "org/a", true)?;
        for label in [old_label, current_label] {
            desk.edit_catalogue(CLIENT, |list| {
                list.choose(Some(label.into()));
                Ok(())
            })?;
        }
        assert!(desk.clear_existing_default(CLIENT, old_label).is_err());
        assert_eq!(
            desk.default_existing(CLIENT).as_deref(),
            Some(current_label)
        );
        assert!(!desk.services(CLIENT)?[0].default);
        desk.clear_existing_default(CLIENT, current_label)?;
        assert!(!desk.uses_existing(CLIENT));
        assert_eq!(desk.services(CLIENT)?[0].id, a.id);
        Ok(())
    }

    #[test]
    fn invalid_or_racing_edits_cannot_corrupt_the_catalogue() -> Result<()> {
        let home = tempfile::tempdir()?;
        let desk = fixture(home.path())?;
        let a = desk.save_service(CLIENT, None, "Main", A, "model", true)?;
        for (name, url, id) in [
            ("main", B, "m"),
            ("重复", A, "m"),
            ("空  ", B, ""),
            ("remote", "https://chat.example/v1", "m"),
            ("密钥", "http://api:key@127.0.0.1:1234/v1", "m"),
            ("", "http://[::1]:1/v1", "m"),
            ("a\nb", B, "m"),
        ] {
            assert!(
                desk.save_service(CLIENT, None, name, url, id, true)
                    .is_err()
            );
        }
        assert_eq!(desk.services(CLIENT)?, std::slice::from_ref(&a));
        let result = desk.edit_catalogue(CLIENT, |list| {
            desk.save_service(CLIENT, None, "其他", B, "model", false)?;
            list.services.clear();
            Ok(())
        });
        assert!(result.is_err());
        assert_eq!(desk.services(CLIENT)?.len(), 2);
        let file = desk.catalogue_path(CLIENT)?;
        fs::write(&file, b"{")?;
        assert!(desk.delete_service(CLIENT, &a).is_err());
        assert_eq!(fs::read(file)?, b"{");
        Ok(())
    }

    #[test]
    fn full_catalogue_always_fits_private_state() -> Result<()> {
        let home = tempfile::tempdir()?;
        let desk = fixture(home.path())?;
        for i in 0..8 {
            let name = char::from_u32(0x1f601 + i).unwrap().to_string().repeat(32);
            desk.save_service(
                CLIENT,
                None,
                &name,
                &format!("http://127.0.0.1:{}/v1", 65535 - i),
                &"m".repeat(180),
                false,
            )?;
        }
        desk.edit_catalogue(CLIENT, |list| {
            list.choose(Some("a".repeat(700)));
            Ok(())
        })?;
        assert!(
            desk.save_service(CLIENT, None, "第九个", A, "m", true)
                .is_err()
        );
        assert_eq!(desk.services(CLIENT)?.len(), 8);
        assert_eq!(desk.default_existing(CLIENT), Some("a".repeat(700)));
        Ok(())
    }

    #[test]
    fn explicit_discovery_only_checks_the_loopback_model_list() -> Result<()> {
        let server = TcpListener::bind("127.0.0.1:0")?;
        let address = server.local_addr()?;
        let responder = std::thread::spawn(move || -> Result<()> {
            let (mut client, _) = server.accept()?;
            let mut lines = BufReader::new(&client).lines();
            assert_eq!(lines.next().unwrap()?, "GET /v1/models HTTP/1.1");
            for line in lines {
                let line = line?.to_ascii_lowercase();
                if line.is_empty() {
                    break;
                }
                assert!(!line.contains("authorization") && !line.contains("cookie"));
            }
            let body = r#"{"data":[{"id":"org/b"},{"id":"bad id"},{"id":"org/b"},{"id":"a"}]}"#;
            write!(
                client,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )?;
            Ok(())
        });
        let models = Desk::available_models(&format!("http://{address}/v1"))?;
        responder.join().unwrap()?;
        assert_eq!(models, ["a", "org/b"]);
        Ok(())
    }
}
