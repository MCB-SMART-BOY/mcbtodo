//! Device-only provider selection. Never execute personal settings, expand
//! arbitrary environment references or mount the original user's home.
use super::{Desk, Id, validate_endpoint, validate_model};
use anyhow::{Context, Result, bail, ensure};
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fs::{self, File},
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

#[derive(Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Choice {
    Local { endpoint: String, model: String },
    Existing { label: String },
    Default,
}

impl Desk {
    pub(super) fn model_path(&self, name: &str) -> Result<PathBuf> {
        ensure!(
            matches!(name, "codex" | "opencode"),
            "请选择 Codex 或 OpenCode"
        );
        let paths = self.paths.as_ref().context("请先打开工作区")?;
        let key = Id::new_v5(
            &self.view.cursor.root,
            &serde_json::to_vec(&(self.view.cursor.epoch, self.user_id()))?,
        );
        Ok(paths.state_dir().join(format!("model-{key}-{name}.json")))
    }
    pub(super) fn save_choice(&self, name: &str, choice: Choice) -> Result<()> {
        let paths = self.paths.as_ref().context("请先打开工作区")?;
        paths.write_state_file(&self.model_path(name)?, &serde_json::to_vec(&choice)?)
    }
    pub fn native_program(&self, name: &str) -> Result<()> {
        ensure!(
            matches!(name, "codex" | "opencode"),
            "请选择 Codex 或 OpenCode"
        );
        let profile = self
            .profiles()?
            .remove(name)
            .with_context(|| format!("请先安装 /usr/bin/{name}"))?;
        let program = profile.executable()?;
        ensure!(
            program.starts_with("/usr")
                && profile.args.is_empty()
                && fs::metadata(program)?.mode() & 0o111 != 0,
            "请安装可执行的 /usr/bin/{name}，无需启动参数"
        );
        ensure!(Path::new("/usr/bin/bwrap").is_file(), "请先安装 bubblewrap");
        Ok(())
    }
    pub(in crate::desk::agent) fn restore_local(&self, name: &str) -> Result<()> {
        self.save_choice(name, Choice::Default)
    }
    pub fn existing_model(&self, name: &str) -> Result<String> {
        self.native_program(name)?;
        Ok(read(self, name, false)?.label)
    }
    pub fn uses_existing(&self, name: &str) -> bool {
        self.profiles()
            .ok()
            .and_then(|mut p| p.remove(name))
            .is_some_and(|p| p.existing.is_some())
    }
    pub fn use_existing(&self, name: &str, expected: &str) -> Result<()> {
        let label = self.existing_model(name)?;
        ensure!(label == expected, "模型或服务已变化，请重新打开连接设置");
        self.save_choice(name, Choice::Existing { label })
    }
}

// No Debug, Display, Serialize or Clone. Secrets stay out of profiles,
// transcripts, the GUI and the workspace. Resolve them only on dispatch.
pub(super) struct Selection {
    pub label: String,
    pub endpoint: String,
    pub model: String,
    pub account: Option<Id>,
    pub auth: Option<String>,
}

impl Selection {
    pub(super) fn local(endpoint: &str, model: &str) -> Self {
        Self {
            label: String::new(),
            endpoint: endpoint.into(),
            model: model.into(),
            auth: None,
            account: None,
        }
    }
    fn identify(mut self, account: &str) -> Self {
        self.account = Some(Id::new_v5(&Id::NAMESPACE_OID, account.as_bytes()));
        self
    }
}

fn checked_file(path: &Path, private: bool) -> Result<fs::Metadata> {
    let meta = path.symlink_metadata()?;
    ensure!(
        meta.is_file()
            && meta.uid() == rustix::process::geteuid().as_raw()
            && meta.mode() & if private { 0o077 } else { 0o022 } == 0,
        "请检查原程序配置权限，登录文件仅允许当前用户访问"
    );
    Ok(meta)
}
fn read_text(path: &Path, private: bool) -> Result<String> {
    let expected = checked_file(path, private)?;
    let f = File::options()
        .read(true)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
        .open(path)?;
    let m = f.metadata()?;
    ensure!(
        m.ino() == expected.ino() && m.dev() == expected.dev(),
        "配置已变化，请重试"
    );
    let mut body = String::new();
    f.take(1024 * 1024 + 1).read_to_string(&mut body)?;
    ensure!(body.len() <= 1024 * 1024, "配置文件过大，请改用本机服务");
    Ok(body)
}

pub(super) fn read(desk: &Desk, name: &str, dispatch: bool) -> Result<Selection> {
    ensure!(
        desk.user.as_ref().is_some_and(|user| user.owner),
        "仅工作区所有者可使用本机个人登录，请改用本机服务"
    );
    let profile = desk.profiles()?.remove(name).context("找不到原生程序")?;
    let expected = Path::new("/usr/bin").join(name);
    ensure!(
        profile.program == expected && profile.args.is_empty(),
        "已有登录仅可用于 /usr/bin/{name}"
    );
    let home = desk.paths.as_ref().context("请先打开工作区")?.home_dir();
    if name == "codex" {
        codex(home, dispatch)
    } else {
        opencode(home, dispatch)
    }
}

fn codex(home: &Path, dispatch: bool) -> Result<Selection> {
    let dir = home.join(".codex");
    let path = dir.join("config.toml");
    let config: toml::Table = if path.try_exists()? {
        toml::from_str(&read_text(&path, false)?)
            .map_err(|_| anyhow::anyhow!("请检查 Codex 的 config.toml 格式"))?
    } else {
        toml::Table::new()
    };
    ensure!(
        !config.contains_key("profile"),
        "Codex 配置使用了独立 profile，请改用默认设置或本机服务"
    );
    let model = config
        .get("model")
        .and_then(toml::Value::as_str)
        .unwrap_or("");
    if !model.is_empty() {
        validate_model(model)?;
    }
    let provider = config
        .get("model_provider")
        .and_then(toml::Value::as_str)
        .unwrap_or("openai");
    if provider != "openai" {
        let selected = config
            .get("model_providers")
            .and_then(|v| v.get(provider))
            .context("请先指定 Codex 的默认提供商")?;
        let url = selected
            .get("base_url")
            .and_then(toml::Value::as_str)
            .context("Codex 提供商未设置地址")?
            .trim_end_matches('/');
        validate_model(provider)?;
        validate_model(model)?;
        validate_endpoint(url)
            .context("自定义 Codex 暂支持本机 Responses，个人登录仅连接 OpenAI")?;
        ensure!(
            selected
                .get("wire_api")
                .and_then(toml::Value::as_str)
                .is_none_or(|v| v == "responses")
                && [
                    "env_key",
                    "experimental_bearer_token",
                    "http_headers",
                    "env_http_headers",
                    "requires_openai_auth"
                ]
                .iter()
                .all(|k| selected.get(k).is_none()),
            "此 Codex 服务需要单独授权，请改用本机服务"
        );
        return Ok(Selection {
            label: format!("{provider}/{model} · {url}"),
            ..Selection::local(url, model)
        });
    }
    ensure!(
        ["openai_base_url", "chatgpt_base_url"]
            .iter()
            .all(|k| !config.contains_key(*k)),
        "已有 Codex 登录仅连接官方服务，其他地址请使用本机服务"
    );
    let file = dir.join("auth.json");
    ensure!(file.try_exists()?, "请在终端打开 Codex 并完成登录");
    checked_file(&file, true).context("请确认 ~/.codex/auth.json 仅当前用户可读")?;
    let label = if model.is_empty() {
        "OpenAI · Codex 默认模型".to_owned()
    } else {
        format!("OpenAI/{model}")
    };
    let mut selected = Selection {
        label,
        ..Selection::local("", model)
    };
    if dispatch {
        let data = read_text(&file, true)?;
        let auth: Value =
            serde_json::from_str(&data).map_err(|_| anyhow::anyhow!("请重新登录 Codex"))?;
        let tokens = &auth["tokens"];
        let projected =
            if let Some(account) = tokens["account_id"].as_str().filter(|v| !v.is_empty()) {
                ensure!(
                    tokens["access_token"]
                        .as_str()
                        .is_some_and(|s| !s.is_empty()),
                    "请在 Codex 重新登录"
                );
                selected = selected.identify(account);
                // A refresh by the short-lived client could invalidate the
                // original login, even when auth.json is mounted read-only.
                serde_json::json!({
                    "auth_mode":"chatgpt", "tokens":{
                        "account_id": account,
                        "id_token": tokens["id_token"],
                        "access_token": tokens["access_token"],
                        "refresh_token":""
                    },
                    "last_refresh": auth["last_refresh"]
                })
            } else {
                let key = auth["OPENAI_API_KEY"]
                    .as_str()
                    .filter(|v| !v.is_empty())
                    .context("请重新登录 Codex 后再发送")?;
                selected = selected.identify(key);
                serde_json::json!({"OPENAI_API_KEY":key})
            };
        selected.auth = Some(projected.to_string());
    }
    Ok(selected)
}

fn compatible_url(endpoint: &str) -> Result<()> {
    if validate_endpoint(endpoint).is_ok() {
        return Ok(());
    }
    let host = endpoint
        .strip_prefix("https://")
        .and_then(|s| s.strip_suffix("/v1"));
    ensure!(
        host.is_some_and(|host| (1..=253).contains(&host.len())
            && host.split('.').all(
                |s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            )),
        "仅支持本机 /v1 或 https://服务域名/v1，不允许内嵌密钥"
    );
    Ok(())
}

// Read just the active API key. Never export all logins, import OAuth
// refresh tokens or let the isolated client open the personal session DB.
fn opencode_key(file: &Path) -> Result<String> {
    checked_file(file, true)?;
    let conn = Connection::open_with_flags(
        file,
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_NO_MUTEX
            | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let raw: String = conn.query_row(
        "SELECT min(CASE WHEN length(value)<65536 THEN value END) FROM credential WHERE integration_id='openai' AND active=1
         HAVING count(*)=1",
        [],
        |r| r.get(0)
    )?;
    let parsed: Value = serde_json::from_str(&raw)?;
    ensure!(parsed["type"] == "key", "请在 OpenCode 选择 API 密钥登录");
    Ok(parsed["key"].as_str().context("请先登录 OpenCode")?.into())
}

fn opencode(home: &Path, dispatch: bool) -> Result<Selection> {
    let dir = home.join(".config/opencode");
    let config_file = ["opencode.json", "opencode.jsonc"]
        .into_iter()
        .map(|name| dir.join(name))
        .find(|p| p.is_file())
        .context("请在终端打开 OpenCode 并设置默认模型，或选择本机服务")?;
    let config: Value = serde_json::from_str(&read_text(&config_file, false)?)
        .map_err(|_| anyhow::anyhow!("无法读取 OpenCode 配置，请使用标准 JSON 或本机服务"))?;
    let providers = config["providers"]
        .as_object()
        .or_else(|| config["provider"].as_object());
    let (id, alias) = if let Some(model) = config["model"].as_str() {
        model
            .split_once('/')
            .context("请在 OpenCode 选择默认模型")?
    } else {
        let Some(list) = providers.filter(|p| p.len() == 1) else {
            bail!("请在 OpenCode 指定默认模型，或选择本机服务")
        };
        let (id, value) = list.iter().next().unwrap();
        let model = value["models"]
            .as_object()
            .filter(|m| m.len() == 1)
            .and_then(|m| m.keys().next())
            .context("OpenCode 有多个模型，请先指定默认模型")?;
        (id.as_str(), model.as_str())
    };
    validate_model(id)?;
    let provider = providers.and_then(|p| p.get(id));
    let mut auth = None;
    let (url, model) = if let Some(provider) = provider {
        let kind = provider["package"]
            .as_str()
            .or_else(|| provider["npm"].as_str());
        ensure!(
            matches!(
                kind,
                Some("@opencode/ai/providers/openai-compatible" | "@ai-sdk/openai-compatible")
            ),
            "此 OpenCode 提供商未启用，需兼容 Chat Completions 的服务"
        );
        let settings = provider
            .get("settings")
            .or_else(|| provider.get("options"))
            .context("请在 OpenCode 配置服务地址")?;
        let url = settings["baseURL"]
            .as_str()
            .context("请在 OpenCode 配置服务地址")?
            .trim_end_matches('/');
        compatible_url(url)?;
        if let Some(key) = settings["apiKey"].as_str().filter(|k| !k.is_empty()) {
            checked_file(&config_file, true)?;
            ensure!(
                !key.contains('{') && !key.contains('}'),
                "暂不展开 OpenCode 的密钥占位符，请改用本机服务"
            );
            if dispatch {
                auth = Some(key.to_owned())
            }
        }
        let model = provider["models"][alias]["modelID"]
            .as_str()
            .unwrap_or(alias);
        (url, model)
    } else if id == "openai" {
        let db = home.join(".local/share/opencode/opencode.db");
        let hint = "请在 OpenCode 选择 OpenAI API 密钥登录，或使用本机服务";
        ensure!(db.try_exists()?, "请在终端打开 OpenCode 并登录 OpenAI");
        checked_file(&db, true).context("请确认 OpenCode 登录库仅当前用户可读")?;
        if dispatch {
            auth = Some(opencode_key(&db).context(hint)?)
        }
        ("https://api.openai.com/v1", alias)
    } else {
        bail!("请配置一个兼容 Chat Completions 的 OpenCode 提供商")
    };
    validate_model(model)?;
    let mut selection = Selection {
        label: format!("{id}/{model} · {url}"),
        ..Selection::local(url, model)
    };
    if let Some(key) = auth {
        ensure!(
            (1..=8192).contains(&key.len())
                && key
                    .bytes()
                    .all(|b| b.is_ascii_graphic() && !matches!(b, b'{' | b'}')),
            "请在 OpenCode 检查登录状态"
        );
        selection = selection.identify(&key);
        selection.auth = Some(key);
    }
    Ok(selection)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::os::unix::fs::{PermissionsExt, symlink};

    fn write(path: &Path, content: &str) -> Result<()> {
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(path, content)?;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
        Ok(())
    }

    #[test]
    fn codex_only_projects_selected_login_when_sending() -> Result<()> {
        let home = tempfile::tempdir()?;
        let home = home.path();
        let auth = home.join(".codex/auth.json");
        let config = home.join(".codex/config.toml");
        assert!(codex(home, false).is_err());
        write(
            &auth,
            r#"{"OPENAI_API_KEY":"fake","ignored":"not-for-codex"}"#,
        )?;
        let preview = codex(home, false)?;
        assert!(preview.auth.is_none() && !preview.label.contains("fake"));
        let sent = codex(home, true)?;
        assert_eq!(sent.auth.as_deref(), Some(r#"{"OPENAI_API_KEY":"fake"}"#));
        write(
            &auth,
            r#"{"tokens":{"account_id":"someone","access_token":"a","id_token":"i","refresh_token":"keep-private"},"OPENAI_API_KEY":"unused"}"#,
        )?;
        let chat = codex(home, true)?;
        assert_ne!(chat.account, sent.account);
        let projected = chat.auth.unwrap();
        assert!(!projected.contains("keep-private") && !projected.contains("unused"));
        assert!(fs::read_to_string(&auth)?.contains("keep-private"));
        write(&config, "openai_base_url = 'https://invalid.example/v1'")?;
        assert!(codex(home, true).is_err());
        write(
            &config,
            "model_provider='desk'\nmodel='probe'\n[model_providers.desk]\nbase_url='http://127.0.0.1:1234/v1'",
        )?;
        assert!(codex(home, true)?.auth.is_none());
        write(&config, "")?;
        fs::set_permissions(&auth, fs::Permissions::from_mode(0o644))?;
        assert!(codex(home, true).is_err());
        fs::rename(&auth, home.join("other"))?;
        symlink(home.join("other"), &auth)?;
        assert!(codex(home, false).is_err());
        Ok(())
    }

    #[test]
    fn opencode_requires_one_active_api_key_without_touching_other_accounts() -> Result<()> {
        let home = tempfile::tempdir()?;
        let home = home.path();
        let config = home.join(".config/opencode/opencode.json");
        let db = home.join(".local/share/opencode/opencode.db");
        write(&config, r#"{"model":"openai/test"}"#)?;
        write(&db, "")?;
        let conn = Connection::open(&db)?;
        conn.execute_batch(
            r#"
            CREATE TABLE credential(integration_id TEXT,active INT,value TEXT);
            INSERT INTO credential VALUES('openai',0,'unselected'), ('other',1,'ignored'),
                ('openai',1,'{"type":"oauth","access":"unavailable"}');
        "#,
        )?;
        assert!(opencode(home, false)?.auth.is_none());
        assert!(opencode(home, true).is_err());
        conn.execute(
            "UPDATE credential SET value=? WHERE integration_id='openai' AND active=1",
            [json!({"type":"key","key":"test-api"}).to_string()],
        )?;
        let before = fs::read(&db)?;
        assert_eq!(opencode(home, true)?.auth.as_deref(), Some("test-api"));
        assert_eq!(fs::read(&db)?, before);
        conn.execute("UPDATE credential SET active=1", [])?;
        assert!(opencode(home, true).is_err());
        Ok(())
    }

    #[test]
    fn opencode_never_expands_plugins_placeholders_or_credentials_from_urls() -> Result<()> {
        let home = tempfile::tempdir()?;
        let home = home.path();
        let config = home.join(".config/opencode/opencode.json");
        for (url, key, allowed) in [
            ("http://remote.test/v1", "test", false),
            ("https://name:pass@remote.test/v1", "test", false),
            ("https://remote.test/v1", "{file:/tmp/other}", false),
            ("https://remote.test/v1", "test", true),
        ] {
            write(
                &config,
                &json!({
                    "model":"remote/probe",
                    "providers":{"remote":{
                        "package":"@opencode/ai/providers/openai-compatible",
                        "settings":{"baseURL":url,"apiKey":key},
                        "models":{"probe":{"modelID":"chosen"}}
                    }}
                })
                .to_string(),
            )?;
            assert_eq!(opencode(home, true).is_ok(), allowed);
        }
        let preview = opencode(home, false)?;
        assert_eq!(preview.model, "chosen");
        assert!(preview.auth.is_none());
        write(
            &config,
            r#"{"provider":{"remote":{"npm":"unknown","options":{"baseURL":"https://remote.test/v1","apiKey":"test"},"models":{"probe":{}}}}}"#,
        )?;
        assert!(opencode(home, true).is_err());
        Ok(())
    }
}
