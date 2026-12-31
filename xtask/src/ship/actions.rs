use super::{Pair, Product, checks, io::*};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs,
    path::Path,
    thread,
    time::{Duration, Instant},
};

pub(super) fn main_sha(p: &Product) -> Result<String> {
    let head = get(&format!("repos/{}/git/ref/heads/main", p.repo))?;
    let sha = field(&head["object"], "sha")?;
    ensure!(
        head["object"]["type"] == "commit" && checked_hex(sha, 40),
        "expected main commit"
    );
    Ok(sha.to_owned())
}

pub(super) fn main_at(p: &Product, sha: &str) -> Result<()> {
    ensure!(
        main_sha(p)? == sha,
        "{} main has changed. Start a new plan.",
        p.repo
    );
    Ok(())
}

fn tag_target(p: &Product, tag: &str, coordinated: bool) -> Result<Option<String>> {
    let refs = get(&format!("repos/{}/git/matching-refs/tags/{tag}", p.repo))?;
    let name = format!("refs/tags/{tag}");
    let Some(r) = refs
        .as_array()
        .context("expected tag refs")?
        .iter()
        .find(|r| r["ref"] == name)
    else {
        return Ok(None);
    };
    let mut object = r["object"].clone();
    if object["type"] == "tag" {
        let sha = field(&object, "sha")?;
        ensure!(checked_hex(sha, 40), "bad tag object");
        let annotated = get(&format!("repos/{}/git/tags/{sha}", p.repo))?;
        if coordinated {
            ensure!(
                annotated["tag"] == tag
                    && field(&annotated, "message")?.trim_end() == format!("mcbtodo ship {tag}"),
                "existing tag {tag} was not created by ship"
            );
        }
        object = annotated["object"].clone();
    } else {
        ensure!(!coordinated, "cannot resume with a lightweight tag: {tag}");
    }
    let sha = field(&object, "sha")?;
    ensure!(
        object["type"] == "commit" && checked_hex(sha, 40),
        "expected a commit"
    );
    Ok(Some(sha.to_owned()))
}

pub(super) fn owned_tag(p: &Product, tag: &str) -> Result<Option<String>> {
    tag_target(p, tag, true)
}

pub(super) fn require_tag(p: &Product, tag: &str) -> Result<()> {
    ensure!(
        tag_target(p, tag, false)?.as_deref() == Some(&p.sha),
        "{} {tag} is missing or points elsewhere",
        p.repo
    );
    Ok(())
}

pub(super) fn push(p: &Product, refspec: &str) -> Result<()> {
    run(child("git")
        .current_dir(&p.root)
        .env("GH_TOKEN", secret("GH_TOKEN")?)
        .args([
            "-c",
            "credential.helper=",
            "-c",
            "credential.helper=!gh auth git-credential",
            "push",
            "--no-follow-tags",
            "--porcelain",
            &format!("https://github.com/{}.git", p.repo),
            refspec,
        ]))
}

pub(super) fn tag(pair: &Pair, p: &Product, tag: &str) -> Result<()> {
    p.require_clean()?;
    main_at(p, p.main_revision())?;
    let existing = owned_tag(p, tag)?;
    let reference = format!("refs/tags/{tag}");
    if let Some(ref other) = existing {
        ensure!(
            other == &p.sha,
            "{} {tag} belongs to a different commit. Never retag.",
            p.repo
        );
        if git(&p.root, &["tag", "--list", tag])?.is_empty() {
            git(
                &p.root,
                &[
                    "fetch",
                    "--no-tags",
                    &format!("https://github.com/{}.git", p.repo),
                    &format!("{reference}:{reference}"),
                ],
            )?;
        }
    } else {
        ensure!(
            git(&p.root, &["tag", "--list", tag])?.is_empty(),
            "unexpected local tag {tag}"
        );
        git(
            &p.root,
            &[
                "tag",
                "-a",
                tag,
                &p.sha,
                "-m",
                &format!("mcbtodo ship {tag}"),
            ],
        )?;
        let result = push(p, &format!("{reference}:{reference}"));
        if result.is_err() {
            require_tag(p, tag).context("tag push was not confirmed. Inspect before resuming")?;
        }
    }
    ensure!(
        git(&p.root, &["rev-parse", &format!("{reference}^{{commit}}")])? == p.sha,
        "local tag mismatch"
    );
    ensure!(
        owned_tag(p, tag)?.as_deref() == Some(&p.sha),
        "annotated tag {tag} changed"
    );
    pair.record(
        "tag verified",
        json!({"repo":p.repo,"tag":tag,"reused":existing.is_some()}),
    )
}

struct Workflow<'a> {
    product: &'a Product,
    file: &'a str,
    branch: &'a str,
    title: Option<&'a str>,
    jobs: usize,
}

impl Workflow<'_> {
    fn event(&self) -> &str {
        if self.title.is_some() {
            "workflow_dispatch"
        } else {
            "push"
        }
    }

    fn matches(&self, v: &Value) -> bool {
        v["repository"]["full_name"] == self.product.repo
            && v["event"] == self.event()
            && v["head_sha"] == self.product.sha
            && v["head_branch"] == self.branch
            && v["path"] == format!(".github/workflows/{}", self.file)
            && self.title.is_none_or(|s| v["display_title"] == s)
    }

    fn find(&self) -> Result<Option<u64>> {
        let url = format!(
            "repos/{}/actions/workflows/{}/runs?head_sha={}&event={}&per_page=100",
            self.product.repo,
            self.file,
            self.product.sha,
            self.event()
        );
        self.select(&get(&url)?)
    }

    fn select(&self, page: &Value) -> Result<Option<u64>> {
        let runs = page["workflow_runs"].as_array().context("expected runs")?;
        ensure!(
            runs.len() <= 100 && page["total_count"] == runs.len(),
            "incomplete workflow history"
        );
        let mut matching = runs.iter().filter(|r| self.matches(r));
        let result = matching.next().map(id).transpose()?;
        ensure!(
            matching.next().is_none(),
            "ambiguous runs for {}. Inspect in Actions.",
            self.file
        );
        Ok(result)
    }

    fn accept_jobs(&self, jobs: &Value) -> Result<()> {
        let rows = jobs["jobs"].as_array().context("missing jobs")?;
        let mut names = BTreeSet::new();
        ensure!(
            rows.len() == self.jobs && jobs["total_count"] == self.jobs,
            "unexpected job count"
        );
        for row in rows {
            let name = field(row, "name")?;
            ensure!(names.insert(name), "duplicate job {name}");
            if self.branch == "main"
                && self.file == "ci.yml"
                && self.product.repo == super::DESKTOP
                && name == "publish"
            {
                ensure!(
                    row["conclusion"] == "skipped",
                    "unexpected release from Desktop main"
                );
            } else {
                ensure!(row["conclusion"] == "success", "unsuccessful job {name}");
            }
        }
        Ok(())
    }

    fn wait(&self, pair: &Pair, inputs: Option<Value>) -> Result<u64> {
        let repo = self.product.repo;
        let mut found = self.find()?;
        if found.is_none()
            && let Some(inputs) = inputs
        {
            main_at(self.product, &self.product.sha)?;
            let path = format!("repos/{repo}/actions/workflows/{}/dispatches", self.file);
            let result = write_api("POST", &path, &json!({"ref":"main","inputs":inputs}));
            match result {
                Ok(v) => {
                    found = v["workflow_run_id"]
                        .as_u64()
                        .or_else(|| v["run_id"].as_u64())
                }
                Err(_) => eprintln!(
                    "Dispatch outcome uncertain, checking the matching run without resending"
                ),
            }
        }
        let start = Instant::now();
        let run_id = loop {
            if let Some(i) = found {
                break i;
            }
            ensure!(
                start.elapsed().as_secs() < 240,
                "no exact {} run for {} at {}. Inspect Actions before resuming",
                self.file,
                self.branch,
                self.product.sha
            );
            thread::sleep(Duration::from_secs(8));
            found = self.find()?;
        };
        let path = format!("repos/{repo}/actions/runs/{run_id}");
        pair.record("workflow",json!({"url":format!("https://github.com/{repo}/actions/runs/{run_id}"), "file":self.file}))?;
        loop {
            let data = get(&path)?;
            ensure!(
                self.matches(&data) && id(&data)? == run_id,
                "{} run identity changed",
                self.file
            );
            if data["status"] == "completed" {
                if data["conclusion"] != "success" {
                    bail!(
                        "{} #{run_id} {}. Fix or rerun the original job, then resume.",
                        self.file,
                        data["conclusion"]
                    );
                }
                let jobs = get(&format!("{path}/jobs?filter=latest&per_page=100"))?;
                self.accept_jobs(&jobs)
                    .with_context(|| format!("workflow {run_id}"))?;
                pair.record("workflow passed",json!({"repository":repo,"name":self.file,"id":run_id,"attempt":data["run_attempt"]}))?;
                return Ok(run_id);
            }
            ensure!(
                start.elapsed().as_secs() < 7200,
                "run #{run_id} still pending, resume once complete"
            );
            thread::sleep(Duration::from_secs(30));
        }
    }
}

pub(super) fn pushed(
    pair: &Pair,
    p: &Product,
    file: &str,
    branch: &str,
    jobs: usize,
) -> Result<u64> {
    Workflow {
        product: p,
        file,
        branch,
        title: None,
        jobs,
    }
    .wait(pair, None)
}

pub(super) fn dispatch(
    pair: &Pair,
    p: &Product,
    file: &str,
    title: &str,
    inputs: Value,
    jobs: usize,
) -> Result<u64> {
    // A dispatch runs on main. A tag push, in contrast, always builds p.sha.
    let main = p.main_product();
    let request = Workflow {
        product: &main,
        file,
        branch: "main",
        title: Some(title),
        jobs,
    };
    if p.coordinator.is_some() {
        main_at(p, &main.sha)?;
        // An earlier attempt can have sent this exact request before ship
        // was repaired. The validated linear range excludes builder changes.
        let mut prior = None;
        let range = format!("{}..{}", p.sha, main.sha);
        let commits = git(&p.root, &["rev-list", &range])?;
        for rev in commits.lines().chain([p.sha.as_str()]) {
            let candidate = Product {
                sha: rev.into(),
                ..main.clone()
            };
            let check = Workflow {
                product: &candidate,
                ..request
            };
            if check.find()?.is_some() {
                ensure!(prior.is_none(), "multiple previous {file} dispatches");
                prior = Some(candidate);
            }
        }
        if let Some(previous) = prior {
            return Workflow {
                product: &previous,
                ..request
            }
            .wait(pair, None);
        }
    }
    request.wait(pair, Some(inputs))
}

/// Never let a hosted ZIP choose a filesystem path or follow a symlink.
/// Linux and Windows artifacts are flat regular files, with identical overlap
/// permitted only for the two copies of the same portable SDK.
pub(super) fn unpack(file: &Path, dir: &Path) -> Result<()> {
    let listing = text(child("unzip").arg("-Z1").arg(file))?;
    let mut seen = BTreeSet::new();
    for name in listing.lines() {
        ensure!(
            checks::safe_name(name) && seen.insert(name) && seen.len() <= 64,
            "unexpected ZIP member {name:?}"
        );
        let tmp = tempfile::NamedTempFile::new_in(dir)?;
        run(child("unzip")
            .arg("-p")
            .arg(file)
            .arg(name)
            .stdout(tmp.reopen()?))?;
        ensure!(
            (1..=536870912).contains(&tmp.as_file().metadata()?.len()),
            "bad member size"
        );
        let dest = dir.join(name);
        if dest.try_exists()? {
            ensure!(
                digest(tmp.path())? == digest(&dest)?,
                "conflicting artifact {name}"
            );
        } else {
            tmp.persist_noclobber(dest)?;
        }
    }
    ensure!(!seen.is_empty(), "empty build");
    Ok(())
}

pub(super) fn artifact(p: &Product, run: u64, name: &str, dir: &Path) -> Result<()> {
    let page = get(&format!(
        "repos/{}/actions/runs/{run}/artifacts?per_page=100",
        p.repo
    ))?;
    let all = page["artifacts"]
        .as_array()
        .context("expected workflow artifacts")?;
    ensure!(
        page["total_count"] == all.len(),
        "incomplete list of build artifacts"
    );
    let mut found = all.iter().filter(|a| a["name"] == name);
    let row = found
        .next()
        .with_context(|| format!("missing workflow artifact {name}"))?;
    ensure!(
        found.next().is_none()
            && row["expired"] == false
            && row["workflow_run"]["id"] == run
            && row["workflow_run"]["head_sha"] == p.sha,
        "ambiguous or expired artifact {name}"
    );
    let sha = field(row, "digest")?
        .strip_prefix("sha256:")
        .context("expected SHA-256")?;
    let zip = tempfile::NamedTempFile::new()?;
    download_api(
        &format!("repos/{}/actions/artifacts/{}/zip", p.repo, id(row)?),
        zip.path(),
        sha,
    )?;
    fs::create_dir_all(dir)?;
    unpack(zip.path(), dir)
}

#[cfg(test)]
mod tests;
