//! Project development clients. No product Agent permissions are involved.
mod registry;
pub use registry::validate;
use registry::{Harness, Registry, read_document};

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::{
    env,
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context, Result, ensure};
use clap::{Args, Subcommand};
use mcbtodo_platform::WorkspacePaths;
use sha2::{Digest, Sha256};

// Leave room for other arguments and platform-specific quoting.
#[cfg(not(windows))]
const MAX_PROMPT_BYTES: usize = 120 * 1024;
#[cfg(windows)]
const MAX_PROMPT_BYTES: usize = 12 * 1024;

#[derive(Subcommand)]
pub enum Task {
    /// Check the local registry, routes, skill metadata and index without launching a client.
    Validate,
    /// List workflows with their roles and default skills without writing a cache.
    List,
    /// Assemble only the selected local instructions and print their private cache path.
    Prepare(Selection),
    /// Launch an installed client with the selected local instructions and task.
    Run {
        #[command(flatten)]
        selection: Selection,
        /// Task to send to the selected agent.
        task: String,
    },
}

#[derive(Args)]
pub struct Selection {
    /// Select a client explicitly or auto-detect from the session and PATH.
    #[arg(long, default_value = "auto")]
    harness: String,
    /// Workflow name from .agents/registry.toml.
    #[arg(long)]
    workflow: Option<String>,
    /// Add a registered skill to this workflow. May be repeated.
    #[arg(long = "skill")]
    skills: Vec<String>,
}

pub fn run(root: &Path, command: Task) -> Result<()> {
    let (selection, task) = match command {
        Task::Validate => {
            validate(root)?;
            println!("agent registry valid");
            return Ok(());
        }
        Task::List => {
            let registry = Registry::load(root)?;
            println!("workflow\trole\tskill");
            for (name, route) in &registry.workflows {
                println!(
                    "{name}\t{}\t{}",
                    route.role,
                    route.skill.as_deref().unwrap_or("-")
                );
            }
            return Ok(());
        }
        Task::Prepare(selection) => (selection, None),
        Task::Run { selection, task } => (selection, Some(task)),
    };
    let registry = Registry::load(root)?;
    let (name, harness) = select_harness(
        &registry,
        &selection.harness,
        env::var("MCBTODO_HARNESS").ok().as_deref(),
        task.is_some(),
        |key| env::var_os(key).is_some_and(|value| !value.is_empty()),
        |name| executable(name).is_some(),
    )?;
    let workflow = selection
        .workflow
        .or_else(|| env::var("MCBTODO_WORKFLOW").ok().filter(|s| !s.is_empty()))
        .unwrap_or_else(|| registry.default_workflow.clone());
    let sources = registry.route(name, &workflow, &selection.skills)?;
    let mut parts = vec![read_document(root, "AGENTS.md")?];
    for source in sources {
        parts.push(read_document(&root.join(".agents"), &source)?);
    }
    let context = parts.join("\n\n");
    eprintln!("Agent harness {name} · workflow {workflow}");
    let Some(task) = task else {
        println!("{}", prepare_context(&context)?.display());
        return Ok(());
    };
    let command = harness.executable.as_deref().with_context(|| {
        format!("agent harness {name:?} has no executable. Use agent prepare or select an installed harness")
    })?;
    let program = executable(command)
        .with_context(|| format!("agent executable {command:?} was not found on PATH"))?;
    let prompt = format!(
        "Follow the repository instructions, harness guide and workflow below.\n\n{context}\n\nTask:\n{task}"
    );
    let prompt = if prompt.len() > MAX_PROMPT_BYTES {
        let path = prepare_context(&context)?;
        format!(
            "Read and follow the repository instructions, harness guide and workflow in {}.\n\nTask:\n{task}",
            path.display()
        )
    } else {
        prompt
    };
    let status = Command::new(program)
        .current_dir(root)
        .env("MCBTODO_HARNESS", name)
        .env("MCBTODO_WORKFLOW", &workflow)
        .args(&harness.args)
        .arg(prompt)
        .status()
        .with_context(|| format!("starting {command}"))?;
    ensure!(status.success(), "{command} exited with {status}");
    Ok(())
}

fn prepare_context(context: &str) -> Result<PathBuf> {
    let paths = WorkspacePaths::discover()?;
    let name = hex::encode(Sha256::digest(context.as_bytes()));
    let relative = Path::new("agents/context").join(format!("{name}.md"));
    paths.write_cache_file(&relative, context.as_bytes())?;
    ensure!(
        paths.read_cache_file(&relative)? == context.as_bytes(),
        "agent context changed during publication"
    );
    Ok(paths.cache_dir().join(relative))
}

fn select_harness<'a>(
    registry: &'a Registry,
    explicit: &str,
    env_override: Option<&str>,
    require_executable: bool,
    in_session: impl Fn(&str) -> bool,
    on_path: impl Fn(&str) -> bool,
) -> Result<(&'a str, &'a Harness)> {
    let lookup = |name: &str| {
        registry
            .harnesses
            .get_key_value(name)
            .map(|(name, harness)| (name.as_str(), harness))
            .with_context(|| format!("unknown agent harness {name:?}"))
    };
    if explicit != "auto" {
        return lookup(explicit);
    }
    if let Some(name) = env_override.filter(|name| !name.is_empty() && *name != "auto") {
        return lookup(name);
    }
    let ordered = registry
        .auto_order
        .iter()
        .map(|name| lookup(name))
        .collect::<Result<Vec<_>>>()?;
    let can_launch = |harness: &Harness| harness.executable.as_deref().is_some_and(&on_path);
    if let Some(&selected) = ordered.iter().find(|(_, harness)| {
        harness.session_vars.iter().any(|key| in_session(key))
            && (!require_executable || can_launch(harness))
    }) {
        return Ok(selected);
    }
    if let Some(&selected) = ordered.iter().find(|(_, harness)| can_launch(harness)) {
        return Ok(selected);
    }
    lookup("generic")
}

fn executable(name: &str) -> Option<PathBuf> {
    if Path::new(name).file_name() != Some(OsStr::new(name)) || name.contains(['\\', ':']) {
        return None;
    }
    #[cfg(windows)]
    let name = if name.to_ascii_lowercase().ends_with(".exe") {
        name.to_owned()
    } else {
        format!("{name}.exe")
    };
    #[cfg(windows)]
    let name = name.as_str();
    let path = env::var_os("PATH")?;
    env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|file| {
            fs::metadata(file).is_ok_and(|meta| {
                #[cfg(unix)]
                return meta.is_file() && (meta.permissions().mode() & 0o111) != 0;
                #[cfg(not(unix))]
                meta.is_file()
            })
        })
        .and_then(|file| {
            if file.is_absolute() {
                Some(file)
            } else {
                Some(env::current_dir().ok()?.join(file))
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn harness_precedence_and_launch_requirements() {
        let registry = toml::from_str(
            r#"
            auto_order = ["first", "second"]
            default_workflow = "example"
            roles = ["one"]
            skills = []
            [workflows]
            example = { role = "one" }
            [harnesses.first]
            executable = "one"
            session_vars = ["SESSION"]
            [harnesses.second]
            executable = "two"
            [harnesses.generic]
            "#,
        )
        .unwrap();
        let selected = |explicit, selection, require_executable, active, installed| {
            select_harness(
                &registry,
                explicit,
                selection,
                require_executable,
                |key| key == active,
                |program| program == installed,
            )
            .unwrap()
            .0
        };
        assert_eq!(
            selected("second", Some("first"), false, "SESSION", "one"),
            "second"
        );
        assert_eq!(
            selected("auto", Some("second"), false, "SESSION", "one"),
            "second"
        );
        assert_eq!(selected("auto", None, false, "SESSION", "two"), "first");
        assert_eq!(selected("auto", None, true, "SESSION", "two"), "second");
        assert_eq!(selected("first", None, true, "SESSION", "two"), "first");
        assert_eq!(selected("auto", None, false, "", "two"), "second");
        assert_eq!(selected("auto", None, false, "", ""), "generic");
    }
}
