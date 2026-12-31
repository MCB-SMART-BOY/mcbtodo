//! Release a reviewed pair from clean checkouts. Upstream receipts, not a
//! mutable local progress counter, determine what can be resumed.
mod actions;
mod android;
mod assets;
mod aur;
mod catalog;
pub(crate) use catalog::linux_inputs;
mod checks;
mod io;
mod publish;
mod registry;
mod windows;
#[cfg(test)]
mod workflow;

use anyhow::{Context, Result, ensure};
use clap::ValueEnum;
use io::{checked_hex, child, git, run as execute};
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
};

const CORE: &str = "MCB-SMART-BOY/mcbtodo";
const DESKTOP: &str = "MCB-SMART-BOY/mcbtodo-desktop";
const ARCHES: [&str; 2] = ["x86_64", "aarch64"];

#[derive(Clone, Copy, Debug, PartialEq, ValueEnum)]
enum Mode {
    /// Inspect local sources and list ordered operations without writing upstream.
    Plan,
    /// Read back the published pair, registry archives and all four AUR recipes.
    Audit,
    /// Publish or resume the exact pair approved with --confirm.
    Publish,
}

#[derive(clap::Args)]
pub(crate) struct Args {
    #[arg(value_enum, default_value = "plan")]
    mode: Mode,
    /// Sibling Desktop checkout (all tags and source history required).
    #[arg(long, default_value = "../mcbtodo-desktop")]
    desktop: PathBuf,
    /// Expected stable core version, without "v". Defaults to the local manifest.
    #[arg(long)]
    core_version: Option<String>,
    /// Expected Desktop version. Audit can select a tagged pair.
    #[arg(long)]
    desktop_version: Option<String>,
    /// Two reviewed commit IDs printed by plan. Required only for publish.
    #[arg(long)]
    confirm: Option<String>,
    /// Exact main SHA of a reviewed ship-only repair. Keep the original --confirm.
    #[arg(long, requires = "confirm")]
    coordinator: Option<String>,
    /// New JSON Lines file of public identifiers and receipts, outside the source trees.
    #[arg(long)]
    report: Option<PathBuf>,
}

#[derive(Clone)]
struct Product {
    repo: &'static str,
    version: String,
    sha: String,
    // When the release tooling was fixed after tagging, keep product builds,
    // packages, signatures and tag checks bound to the original source SHA.
    coordinator: Option<String>,
    root: PathBuf,
    dist: PathBuf,
}

struct Pair {
    core: Product,
    desktop: Product,
    sdk: String,
    tmp: tempfile::TempDir,
    report: Option<File>,
}

impl Pair {
    fn record(&self, stage: &str, data: Value) -> Result<()> {
        let entry =
            json!({"stage":stage,"core":self.core.sha,"desktop":self.desktop.sha,"data":data});
        if let Some(mut file) = self.report.as_ref() {
            writeln!(file, "{entry}")?;
            file.sync_data()?;
        }
        if let Some(count) = data["count"].as_u64() {
            println!("{stage} · {} · {count}", data["repository"]);
        } else {
            println!("{stage} · {data}");
        }
        Ok(())
    }

    fn approval(&self) -> String {
        format!("{}:{}", self.core.sha, self.desktop.sha)
    }

    fn android_tag(&self) -> String {
        format!("android-v{}", self.desktop.version)
    }
}

fn stable(version: &str) -> bool {
    version.split('.').count() == 3
        && version
            .split('.')
            .all(|n| n.parse::<u32>().is_ok_and(|v| v.to_string() == n))
}

fn manifest(root: &Path) -> Result<toml::Value> {
    Ok(toml::from_str(&fs::read_to_string(
        root.join("Cargo.toml"),
    )?)?)
}

impl Product {
    fn main_revision(&self) -> &str {
        self.coordinator.as_deref().unwrap_or(&self.sha)
    }

    fn main_product(&self) -> Self {
        Self {
            sha: self.main_revision().to_owned(),
            coordinator: None,
            ..self.clone()
        }
    }

    fn tag(&self) -> String {
        format!("v{}", self.version)
    }

    fn read(
        dir: &Path,
        repo: &'static str,
        version: Option<&str>,
        mode: Mode,
        tmp: &Path,
    ) -> Result<Self> {
        let input = manifest(dir)?;
        let package = |doc: &toml::Value| -> Result<String> {
            let table = if repo == CORE { &doc["workspace"] } else { doc };
            Ok(table["package"]["version"]
                .as_str()
                .context("package version")?
                .to_owned())
        };
        let version = version.map(str::to_owned).unwrap_or(package(&input)?);
        ensure!(stable(&version), "expected a stable version without v");
        let tag = format!("refs/tags/v{version}^{{commit}}");
        let reference = if mode == Mode::Audit { &tag } else { "HEAD" };
        let sha = git(dir, &["rev-parse", "--verify", reference])?;
        ensure!(checked_hex(&sha, 40), "expected a full Git commit");
        let name = repo.split_once('/').unwrap().1;
        let root = tmp.join(name);
        // No release operation rewrites a user's checkout, including the generated
        // Desktop pins and the four core AUR files.
        execute(
            child("git")
                .args(["clone", "-q", "--local", "--no-hardlinks", "--no-checkout"])
                .arg(dir)
                .arg(&root),
        )?;
        git(&root, &["checkout", "-q", "--detach", &sha])?;
        ensure!(
            package(&manifest(&root)?)? == version,
            "{repo} manifest does not match {version}"
        );
        let dist = tmp.join(format!("dist-{name}"));
        fs::create_dir(&dist)?;
        Ok(Self {
            repo,
            version,
            sha,
            coordinator: None,
            root,
            dist,
        })
    }

    fn require_clean(&self) -> Result<()> {
        ensure!(
            git(&self.root, &["rev-parse", "HEAD"])? == self.sha
                && git(
                    &self.root,
                    &["status", "--porcelain", "--untracked-files=all"]
                )?
                .is_empty(),
            "{} changed during publication",
            self.repo
        );
        Ok(())
    }
}

fn plan(pair: &Pair) -> Result<()> {
    pair.record(
        "sources",
        json!({
            "core":pair.core.version, "sdk":pair.sdk,"desktop":pair.desktop.version,
            "android":pair.android_tag(), "code":crate::android_device::VERSION_CODE
        }),
    )?;
    let mut blocked = Vec::new();
    for product in [&pair.core, &pair.desktop] {
        for tag in [product.tag(), pair.android_tag()] {
            let local = git(&product.root, &["tag", "--list", &tag])?;
            let target = if local.is_empty() {
                None
            } else {
                Some(git(
                    &product.root,
                    &["rev-parse", &format!("refs/tags/{tag}^{{commit}}")],
                )?)
            };
            if target.is_some() {
                blocked.push(format!(
                    "{} {tag} exists. To resume use the original confirmation",
                    product.repo
                ));
            }
            pair.record(
                "tag",
                json!({"repository":product.repo,"tag":tag,"existing":target,
                "conflict":target.as_ref().is_some_and(|s| s!=&product.sha)}),
            )?;
        }
    }
    let packages = registry::packages(pair)?;
    pair.record(
        "crates.io",
        json!(packages.iter().map(|p| p.stem()).collect::<Vec<_>>()),
    )?;
    pair.record("steps",json!([
        "Core CI / atomic version + Android tags / Android CI + Linux + Windows + Nix + source",
        "crates.io in dependency order / core release",
        "Desktop SDK locks + core fixture / CI / atomic version + Android tags / crates.io / Desktop release",
        "Linux DEB + RPM / native Windows MSIX x64 + ARM64 / public install",
        "Recheck both tag pairs / SDK build / original signing key / private upload / API 35 / public APK",
        "AUR source + binary x 2 / independent public audit / mirror verified core recipes"
    ]))?;
    if pair.desktop.version != crate::android_device::VERSION {
        blocked.push("Update the reviewed Android version and version code".into());
    }
    if blocked.is_empty() {
        pair.record("confirmation", json!({"approval":pair.approval()}))
    } else {
        pair.record("blocked", json!({"reasons":blocked, "next":"Audit the published pair or prepare new versions. Never retag."}))
    }
}

fn report(path: &Path, core: &Path, desktop: &Path) -> Result<File> {
    let file = std::path::absolute(path)?;
    let dir = file
        .parent()
        .context("report must name a file")?
        .canonicalize()?;
    ensure!(
        !dir.starts_with(core) && !dir.starts_with(desktop),
        "place the report outside both checkouts"
    );
    File::create_new(&file).with_context(|| format!("new report {}", path.display()))
}

pub(crate) fn run(root: &Path, args: Args) -> Result<()> {
    ensure!(
        args.confirm.is_some() == (args.mode == Mode::Publish),
        "only publish requires --confirm CORE_SHA:DESKTOP_SHA (see plan)"
    );
    let desktop = root
        .join(args.desktop)
        .canonicalize()
        .context("Desktop checkout")?;
    if args.mode != Mode::Audit {
        for dir in [root, desktop.as_path()] {
            ensure!(
                git(dir, &["status", "--porcelain", "--untracked-files=all"])?.is_empty(),
                "commit or isolate edits before planning or publishing: {}",
                dir.display()
            );
        }
    }
    let tmp = tempfile::tempdir()?;
    let core = Product::read(
        root,
        CORE,
        args.core_version.as_deref(),
        args.mode,
        tmp.path(),
    )?;
    let desktop_input = desktop;
    let desktop = Product::read(
        &desktop_input,
        DESKTOP,
        args.desktop_version.as_deref(),
        args.mode,
        tmp.path(),
    )?;
    let sdk = manifest(&core.root.join("crates/client"))?["package"]["version"]
        .as_str()
        .context("explicit SDK version")?
        .to_owned();
    ensure!(
        stable(&sdk)
            && manifest(&desktop.root)?["workspace"]["dependencies"]["mcbtodo-client"]["version"]
                .as_str()
                == Some(&format!("={sdk}")),
        "Desktop must pin this exact SDK in Cargo.toml"
    );
    let report = args
        .report
        .map(|file| report(&file, root, &desktop_input))
        .transpose()?;
    let mut pair = Pair {
        core,
        desktop,
        sdk,
        tmp,
        report,
    };
    match args.mode {
        Mode::Plan => plan(&pair),
        Mode::Audit | Mode::Publish => {
            let previous = if let Some(approved) = args.confirm {
                publish::start(&mut pair, &approved, args.coordinator.as_deref())?
            } else {
                None
            };
            let crates = audit(&pair)?;
            if args.mode == Mode::Publish {
                publish::finish(&pair, previous.as_deref())?;
            }
            pair.record(
                "complete",
                json!({"crates":crates,"aur":4,
                "core":pair.core.sha,"desktop":pair.desktop.sha}),
            )
        }
    }
}

fn audit(pair: &Pair) -> Result<usize> {
    pair.record(
        "audit",
        json!({"core":pair.core.tag(),"desktop":pair.desktop.tag()}),
    )?;
    for product in [&pair.core, &pair.desktop] {
        actions::require_tag(product, &product.tag())?;
        actions::require_tag(product, &pair.android_tag())?;
        assets::public(pair, product)?;
    }
    checks::native(pair, &pair.core)?;
    checks::native(pair, &pair.desktop)?;
    checks::fixture(pair)?;
    windows::verify(pair)?;
    let packages = registry::check(pair, None, checks::Table::new())?;
    android::verify(pair, &pair.desktop.dist, &packages)?;
    aur::check(pair, false)?;
    Ok(packages.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tag_inputs_are_canonical() {
        assert!(stable("0.17.0"));
        for s in [
            "",
            "0.17",
            "1.0.0-rc1",
            "+0.1.0",
            "0.01.0",
            "1.0.0/other",
            "1.0.0\n",
        ] {
            assert!(!stable(s));
        }
    }

    #[test]
    fn reports_cannot_replace_evidence_or_modify_either_checkout() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let core = root.join("core");
        let desktop = root.join("desktop");
        fs::create_dir(&core)?;
        fs::create_dir(&desktop)?;
        let log = root.join("log");
        report(&log, &core, &desktop)?;
        assert!(report(&log, &core, &desktop).is_err());
        std::os::unix::fs::symlink(&desktop, root.join("alias"))?;
        for path in [core.join("a"), desktop.join("b"), root.join("alias/c")] {
            assert!(report(&path, &core, &desktop).is_err());
            assert!(!path.exists());
        }
        Ok(())
    }

    #[test]
    fn only_explicit_publication_accepts_and_requires_confirmation() {
        for mode in [Mode::Plan, Mode::Audit, Mode::Publish] {
            let args = Args {
                mode,
                core_version: None,
                desktop_version: None,
                desktop: "no-checkout".into(),
                report: None,
                coordinator: None,
                confirm: (mode != Mode::Publish).then(|| "unused".into()),
            };
            let err = run(Path::new("."), args).unwrap_err();
            assert!(err.to_string().contains("--confirm"));
        }
    }
}
