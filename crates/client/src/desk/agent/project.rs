//! A human selects the executable and working directory together. Neither
//! a conversation archive nor a profile is authority to launch a host process.
use super::Desk;
use crate::desk::Frontend;
use anyhow::Result;
use mcbtodo_domain::Id;
use std::{
    fmt,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Clone, PartialEq, Eq)]
pub struct AgentProject {
    name: String,
    directory: PathBuf,
    executable: PathBuf,
    #[cfg(all(target_os = "linux", feature = "native-agent"))]
    binding: local::Binding,
    // Never persist a reference into the user's native history or look up
    // a thread by matching text. A new selection starts a fresh thread.
    threads: Arc<Threads>,
    pub(super) selection: Id,
}

#[derive(Default)]
struct Threads(
    #[cfg(all(target_os = "linux", feature = "native-agent"))]
    std::sync::Mutex<std::collections::BTreeMap<Id, String>>,
);

impl Eq for Threads {}
impl PartialEq for Threads {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}

impl fmt::Debug for AgentProject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AgentProject")
            .field("agent", &self.name)
            .finish_non_exhaustive()
    }
}

impl AgentProject {
    pub fn agent(&self) -> &str {
        &self.name
    }
    pub fn path(&self) -> &Path {
        &self.directory
    }
    pub fn program(&self) -> &Path {
        &self.executable
    }
}

impl Desk {
    /// Host execution is only available to a local desktop owner. This
    /// reports eligibility, not permission to send a particular question.
    pub fn can_select_project_agent(&self) -> bool {
        self.supports_project_program_selection()
            && self.frontend == Frontend::Desktop
            && self.is_owner()
            && self.session_id().is_none()
            && self.remote_address().is_none()
            && self.sdk.is_some()
    }

    pub fn agent_project(&self) -> Option<&AgentProject> {
        #[cfg(all(target_os = "linux", feature = "native-agent"))]
        if let Some(super::Model::Project(project)) = &self.agent.as_ref()?.picked {
            return Some(project);
        }
        None
    }

    /// Build capability only. Check can_select_project_agent() separately
    /// before offering this choice to a user.
    pub fn supports_project_program_selection(&self) -> bool {
        cfg!(all(target_os = "linux", feature = "native-agent"))
    }

    /// Open the exact directory confirmed for this local desktop conversation.
    /// The caller must keep lookups beneath the returned descriptor. Do not
    /// persist this handle or reuse it when the picker or conversation changes.
    #[cfg(all(target_os = "linux", feature = "native-agent"))]
    pub fn project_picker_root(&self) -> Result<std::fs::File> {
        use anyhow::{Context, ensure};
        let selected = self.agent_project().context("请先选择本机项目")?;
        let access = self.agent_access();
        ensure!(access.send && access.focus, "当前接收方无权接收附件");
        self.check_agent_rules(access)?;
        selected.verify(self)?;
        selected.open_directory()
    }

    /// Resolve a local program on PATH and a directory chosen by the user.
    /// Show both resolved paths before calling select_project_agent.
    pub fn review_agent_project(&self, agent: &str, project: &Path) -> Result<AgentProject> {
        #[cfg(all(target_os = "linux", feature = "native-agent"))]
        {
            local::review(self, agent, project, None)
        }
        #[cfg(not(all(target_os = "linux", feature = "native-agent")))]
        {
            let _ = (agent, project);
            Self::unsupported_agent()
        }
    }

    /// Review a specific local Codex or OpenCode executable without starting
    /// it. Show the chosen absolute entry, the resolved program() and path()
    /// before selection. On change, ask for a new review. Never try PATH.
    pub fn review_agent_project_at(
        &self,
        agent: &str,
        project: &Path,
        program: &Path,
    ) -> Result<AgentProject> {
        #[cfg(all(target_os = "linux", feature = "native-agent"))]
        {
            local::review(self, agent, project, Some(program))
        }
        #[cfg(not(all(target_os = "linux", feature = "native-agent")))]
        {
            let _ = (agent, project, program);
            Self::unsupported_agent()
        }
    }

    pub(in crate::desk) fn forget_project_agent(&mut self) {
        if self.agent_project().is_some() {
            self.agent = None;
        }
    }

    pub(in crate::desk) fn install_project(&mut self, project: AgentProject) -> Result<()> {
        #[cfg(all(target_os = "linux", feature = "native-agent"))]
        {
            local::install(self, project)
        }
        #[cfg(not(all(target_os = "linux", feature = "native-agent")))]
        {
            let _ = project;
            Self::unsupported_agent()
        }
    }
}

#[cfg(all(target_os = "linux", feature = "native-agent"))]
mod local {
    use super::{AgentProject, Desk, Id, Path};
    use crate::desk::agent::{Adapter, Model, Profile, Protocol};
    use anyhow::{Context, Result, ensure};
    use std::{env, fs, os::unix::fs::MetadataExt, path::PathBuf, sync::Arc};

    type Identity = (u64, u64, i64, i64);

    fn identity(file: &fs::Metadata) -> Identity {
        (file.dev(), file.ino(), file.ctime(), file.ctime_nsec())
    }

    // Re-resolve the user's entry as well as checking the final file.
    // A symlink can be replaced without touching the executable.
    #[derive(Clone, PartialEq, Eq)]
    struct Manual {
        project: PathBuf,
        program: PathBuf,
        entry: Identity,
    }

    #[derive(Clone, PartialEq, Eq)]
    pub(super) struct Binding {
        context: crate::session::Context,
        chat: Id,
        revision: Id,
        directory: (u64, u64),
        executable: Identity,
        manual: Option<Manual>,
    }

    fn visible(path: &Path) -> bool {
        path.to_str().is_some_and(|p| {
            !p.chars().any(|c| {
                c.is_control() || matches!(c,'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
            })
        })
    }

    pub(super) fn review(
        desk: &Desk,
        name: &str,
        path: &Path,
        program: Option<&Path>,
    ) -> Result<AgentProject> {
        ensure!(
            desk.can_select_project_agent(),
            "仅限本机桌面的工作区所有者选择项目"
        );
        ensure!(
            matches!(name, "codex" | "opencode"),
            "请选择 Codex 或 OpenCode"
        );
        ensure!(path.is_absolute(), "请选择项目的绝对路径");
        let directory = path.canonicalize().context("请重新选择可访问的项目目录")?;
        let dir = directory.metadata()?;
        ensure!(visible(&directory) && dir.is_dir(), "项目目录无效");
        let (executable, manual) = if let Some(entry) = program {
            use rustix::fs::{Access, AtFlags, CWD, accessat};
            ensure!(
                entry.is_absolute() && visible(entry) && visible(path),
                "请选择可显示的绝对路径"
            );
            let chosen = Manual {
                project: path.into(),
                program: entry.into(),
                entry: identity(&entry.symlink_metadata().context("请重新选择本机程序入口")?),
            };
            let file = entry.canonicalize().context("请检查本机程序链接")?;
            accessat(CWD, &file, Access::EXEC_OK, AtFlags::EACCESS)
                .context("所选本机程序不可执行")?;
            (file, Some(chosen))
        } else {
            let path = env::var_os("PATH").context("请检查本机 Agent 的搜索路径")?;
            let file = env::split_paths(&path)
                .filter(|p| p.is_absolute())
                .map(|p| p.join(name))
                .find(|p| {
                    p.metadata()
                        .is_ok_and(|m| m.is_file() && m.mode() & 0o111 != 0)
                })
                .with_context(|| format!("请安装 {name} 并检查桌面应用的 PATH"))?
                .canonicalize()?;
            (file, None)
        };
        let file = executable.metadata()?;
        ensure!(
            visible(&executable) && file.is_file() && file.mode() & 0o111 != 0,
            "请重新核对程序位置与执行权限"
        );
        let context = desk.sdk_session()?.context;
        ensure!(
            context.root.0 == desk.view.cursor.root
                && context.epoch.0 == desk.view.cursor.epoch
                && context.user.0 == desk.user_id()
                && context.scope.0 == desk.scope
                && context.session.is_none(),
            "工作区身份已变化，请重新选择"
        );
        Ok(AgentProject {
            name: name.into(),
            directory,
            executable,
            binding: Binding {
                context,
                chat: desk.conversation_id(),
                revision: desk.agent_access().revision,
                directory: (dir.dev(), dir.ino()),
                executable: identity(&file),
                manual,
            },
            threads: Arc::default(),
            selection: Id::new_v4(),
        })
    }

    impl AgentProject {
        pub(in crate::desk::agent) fn thread(&self, key: Id) -> Option<String> {
            self.threads
                .0
                .lock()
                .expect("project threads")
                .get(&key)
                .cloned()
        }
        pub(in crate::desk::agent) fn remember_thread(&self, key: Id, id: &str) -> Result<()> {
            let mut ids = self.threads.0.lock().expect("project threads");
            let saved = ids.entry(key).or_insert_with(|| id.into());
            ensure!(saved == id, "本机项目会话已变化");
            Ok(())
        }

        pub(in crate::desk::agent) fn verify(&self, desk: &Desk) -> Result<()> {
            let current = match &self.binding.manual {
                Some(choice) => review(desk, self.agent(), &choice.project, Some(&choice.program)),
                None => review(desk, self.agent(), self.path(), None),
            }?;
            ensure!(
                current.binding == self.binding
                    && current.directory == self.directory
                    && current.executable == self.executable,
                "项目、程序、对话或权限已变化，请重新选择"
            );
            Ok(())
        }

        pub(in crate::desk::agent) fn open_directory(&self) -> Result<fs::File> {
            let directory = fs::File::open(self.path())?;
            let meta = directory.metadata()?;
            ensure!(
                (meta.dev(), meta.ino()) == self.binding.directory,
                "项目目录已变化，请重新选择"
            );
            Ok(directory)
        }
    }

    pub(super) fn install(desk: &mut Desk, mut project: AgentProject) -> Result<()> {
        ensure!(!desk.agent_running(), "请先停止当前回复再切换程序");
        project.verify(desk)?;
        let access = desk.authorize_agent(false)?;
        desk.check_agent_rules(access)?;
        ensure!(
            access.enabled(crate::desk::AgentCapability::Tools) == Some(true)
                && desk.has_right(crate::desk::ScopeRight::Tool),
            "已关闭工具，请选择受限模式或核对权限"
        );
        let name = project.name.clone();
        let profile = Profile {
            program: project.executable.clone(),
            protocol: if name == "codex" {
                Protocol::Codex
            } else {
                Protocol::OpenCode
            },
            args: vec![],
            env: vec![],
            tools: true,
            timeout_ms: None,
            model: None,
            endpoint: None,
        };
        project.threads = Arc::default();
        project.selection = Id::new_v4();
        desk.agent = Some(Adapter {
            name,
            profile: Arc::new(profile),
            skills: vec![],
            continuity: Default::default(),
            picked: Some(Model::Project(Box::new(project))),
        });
        Ok(())
    }
}
