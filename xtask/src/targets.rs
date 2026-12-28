//! Native archives shipped by this repository. Android has its own build.
use anyhow::{Result, ensure};

const TARGETS: [(&str, &str); 4] = [
    ("linux", "aarch64"),
    ("linux", "x86_64"),
    ("windows", "aarch64"),
    ("windows", "x86_64"),
];

#[cfg(any(target_os = "linux", windows))]
pub(crate) fn require_host() -> Result<()> {
    use std::env::consts::{ARCH, OS};
    ensure!(
        TARGETS.contains(&(OS, ARCH)),
        "unsupported release target {OS}-{ARCH}"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Context;
    use serde_json::Value;
    use std::path::Path;

    fn workflow(name: &str) -> Result<Value> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../.github/workflows")
            .join(name);
        Ok(serde_saphyr::from_str(&std::fs::read_to_string(path)?)?)
    }

    fn matrix<'a>(workflow: &'a Value, job: &str) -> Result<Vec<(&'static str, &'a str)>> {
        let matrix = &workflow["jobs"][job]["strategy"]["matrix"];
        ensure!(
            matrix.as_object().is_some_and(|m| m.len() == 1),
            "unexpected matrix axes in {job}"
        );
        matrix["include"]
            .as_array()
            .context("missing native matrix")?
            .iter()
            .map(|row| {
                let runner = row["runner"].as_str().context("missing native runner")?;
                if let Some(arch) = row["arch"].as_str() {
                    ensure!(
                        runner.starts_with("ubuntu-") && row.get("target").is_none(),
                        "invalid Linux runner"
                    );
                    return Ok(("linux", arch));
                }
                let arch = row["target"]
                    .as_str()
                    .and_then(|t| t.strip_suffix("-pc-windows-msvc"))
                    .context("unexpected portable target")?;
                ensure!(runner.starts_with("windows-"), "invalid Windows runner");
                Ok(("windows", arch))
            })
            .collect()
    }

    #[test]
    fn every_release_target_is_checked_and_packaged_exactly_once() -> Result<()> {
        let ci = workflow("ci.yml")?;
        let release = workflow("release-preparation.yml")?;
        for (jobs, linux, windows) in [
            (&ci, "build", "native-client"),
            (&release, "binaries", "portable"),
        ] {
            let mut targets = matrix(jobs, linux)?;
            targets.extend(matrix(jobs, windows)?);
            targets.sort_unstable();
            assert_eq!(targets, TARGETS);
        }
        for mut targets in [
            matrix(&release, "nix")?,
            matrix(&workflow("suite.yml")?, "packages")?,
        ] {
            targets.sort_unstable();
            assert!(
                targets
                    .into_iter()
                    .eq(TARGETS.into_iter().filter(|(os, _)| *os == "linux"))
            );
        }
        Ok(())
    }
}
