//! Device-local routes. A route has no authority to assign a Vault identity.
use super::{ClientError, Vault, service::Service};
use crate::desk::Desk;
use anyhow::{Context, Result, ensure};
use mcbtodo_domain::Id;
use mcbtodo_platform::{WorkspacePaths, private_file::read_private_file};
use mcbtodo_protocol::vault::{Identity, Ticket, digest};
use serde::Deserialize;
use std::{
    collections::BTreeSet,
    io::Read,
    path::{Path, PathBuf},
};

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    #[serde(default)]
    source: Vec<Entry>,
}
#[derive(Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Entry {
    name: String,
    ticket: PathBuf,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Source {
    entry: Option<Entry>,
    credentials: Option<(Identity, String)>,
}

pub(super) fn private(path: &Path) -> Result<(Ticket, String)> {
    ensure!(path.is_absolute(), ClientError::InvalidRequest);
    let mut buf = Vec::new();
    read_private_file(path)?.take(65537).read_to_end(&mut buf)?;
    ensure!(buf.len() <= 65536, ClientError::Authentication);
    Ok((
        serde_json::from_slice(&buf).map_err(|_| ClientError::Authentication)?,
        digest(&[&buf]),
    ))
}

pub(super) type Route = (WorkspacePaths, PathBuf);
impl Source {
    pub(crate) fn configured(route: Option<Route>) -> Result<Vec<Self>> {
        let mut result = vec![Self {
            entry: None,
            credentials: None,
        }];
        let Some((paths, path)) = route else {
            return Ok(result);
        };
        let Some(text) = paths.read_optional_config_file(&path)? else {
            return Ok(result);
        };
        let config: Config =
            toml::from_str(&text).map_err(|_| anyhow::anyhow!("来源配置格式错误"))?;
        let mut names = BTreeSet::from([result[0].name().to_owned()]);
        for entry in config.source {
            let name = &entry.name;
            ensure!(
                !name.is_empty()
                    && name.trim() == name
                    && !name.contains(char::is_control)
                    && name.len() <= 128
                    && names.insert(name.clone()),
                "来源名称为空、重复或过长"
            );
            let credentials = private(&entry.ticket).ok().map(|(t, d)| (t.identity, d));
            result.push(Self {
                entry: Some(entry),
                credentials,
            });
        }
        Ok(result)
    }
    pub fn name(&self) -> &str {
        self.entry.as_ref().map_or("当前工作区", |e| &e.name)
    }
    /// Routing hint only. A successful exchange still has to authenticate the peer.
    pub fn expected_vault(&self) -> Option<Id> {
        self.credentials.as_ref().map(|c| c.0.vault)
    }
    pub(super) fn current(&self, route: &Route) -> Result<Ticket> {
        ensure!(
            Self::configured(Some(route.clone()))?.contains(self),
            ClientError::ContextMismatch
        );
        let path = &self
            .entry
            .as_ref()
            .context(ClientError::InvalidRequest)?
            .ticket;
        let (ticket, fingerprint) = private(path).map_err(|_| ClientError::Authentication)?;
        ensure!(
            self.credentials.as_ref() == Some(&(ticket.identity, fingerprint)),
            ClientError::ContextMismatch
        );
        Ok(ticket)
    }
    pub fn open(&self, desk: &Desk) -> Result<Box<dyn Vault>> {
        let session = desk.sdk_session()?;
        if self.entry.is_none() {
            return Ok(Box::new(session));
        }
        let route = desk.source_paths().context(ClientError::PermissionDenied)?;
        let service = Service::bound(self.clone(), route, session)?;
        Ok(Box::new(service))
    }
}
