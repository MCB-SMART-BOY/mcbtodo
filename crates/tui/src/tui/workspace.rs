use std::{path::Path, sync::Arc};

use anyhow::Result;
use chrono_tz::Tz;
use mcbtodo_application::{OutlineItem, project_outline};
use mcbtodo_platform::WorkspacePaths;
use mcbtodo_vault::Vault;

use super::daemon_views::DaemonViews;

pub(super) enum Workspace {
    Local(Arc<Vault>),
    Daemon {
        timezone: Tz,
        views: Box<DaemonViews>,
    },
}

impl Workspace {
    pub(super) fn open(root: &Path, timezone: Tz, paths: &WorkspacePaths) -> Result<Self> {
        if mcbtodo_client::daemon_client::owns_vault(paths, root)? {
            Ok(Self::daemon(timezone, paths.clone()))
        } else {
            Self::load(root, timezone)
        }
    }

    pub(super) fn load(root: &Path, timezone: Tz) -> Result<Self> {
        Vault::load(root, timezone).map(|vault| Self::Local(Arc::new(vault)))
    }

    pub(super) fn daemon(timezone: Tz, paths: WorkspacePaths) -> Self {
        Self::Daemon {
            timezone,
            views: Box::new(DaemonViews::new(paths)),
        }
    }

    pub(super) fn timezone(&self) -> Tz {
        match self {
            Self::Local(vault) => vault.timezone(),
            Self::Daemon { timezone, .. } => *timezone,
        }
    }

    pub(super) fn outline(&self) -> Result<Arc<Vec<OutlineItem>>> {
        match self {
            Self::Local(vault) => Ok(Arc::new(project_outline(vault))),
            Self::Daemon { timezone, views } => views.outline(*timezone),
        }
    }

    pub(super) fn cached_outline(&self) -> Option<Arc<Vec<OutlineItem>>> {
        match self {
            Self::Local(vault) => Some(Arc::new(project_outline(vault))),
            Self::Daemon { timezone, views } => views.cached_outline(*timezone),
        }
    }

    pub(super) fn outline_for_action(&self) -> Result<Arc<Vec<OutlineItem>>> {
        match self {
            Self::Local(_) => self.outline(),
            Self::Daemon { timezone, views } => views.outline_for_action(*timezone),
        }
    }

    pub(super) fn invalidate_daemon_views(&mut self) {
        if let Self::Daemon { views, .. } = self {
            views.invalidate();
        }
    }

    pub(super) fn has_pending_read(&self) -> bool {
        matches!(self, Self::Daemon { views, .. } if views.has_pending_read())
    }

    #[cfg(test)]
    pub(super) fn local(&self) -> &Vault {
        match self {
            Self::Local(vault) => vault,
            Self::Daemon { .. } => panic!("expected a local Vault"),
        }
    }
}
