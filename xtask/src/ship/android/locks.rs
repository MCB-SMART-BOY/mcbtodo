//! Reproduce Cargo's only permitted change to each staged lock: turn local
//! Core packages into the already verified crate versions. Never resolve new
//! transitive versions, run tagged build scripts or trust a recorded lock hash.
use super::*;
use std::fmt::Write;

const SOURCE: &str = "registry+https://github.com/rust-lang/crates.io-index";
const SECTION: &str = "\n[[package]]\n";

fn normalized(input: &str, crates: &Table) -> Result<String> {
    let mut parts = input.split(SECTION);
    let mut result = parts.next().unwrap().to_owned();
    let mut count = 0;
    for pkg in parts {
        count += 1;
        result.push_str(SECTION);
        let (first, body) = pkg.split_once('\n').context("lock name")?;
        let (second, tail) = body.split_once('\n').context("lock version")?;
        let value = |line: &str, prefix: &str| {
            line.strip_prefix(prefix)
                .and_then(|s| s.strip_suffix('"'))
                .map(str::to_owned)
        };
        let name = value(first, "name = \"").context("lock package identity")?;
        let version = value(second, "version = \"").context("lock package version")?;
        // These two remain local in Android's staged workspace.
        if matches!(name.as_str(), "mcbtodo-desktop" | "mcbtodo-gpui-linux") {
            result.push_str(pkg);
            continue;
        }
        let stamp = format!("{name}-{version}");
        if let Some(sha) = crates.get(&stamp) {
            ensure!(checked_hex(sha, 64), "invalid registry digest for {stamp}");
            let registry = format!("source = \"{SOURCE}\"\nchecksum = \"{sha}\"\n");
            if !tail.starts_with("source = ") {
                writeln!(result, "{first}\n{second}")?;
                result.push_str(&registry);
                result.push_str(tail);
                continue;
            }
            ensure!(
                tail.starts_with(&registry),
                "published version differs from {stamp}"
            );
        }
        result.push_str(pkg);
    }
    ensure!(count > 0, "expected a Cargo lockfile");
    Ok(result)
}

pub(super) fn verify(pair: &Pair, locks: &Value, crates: &Table) -> Result<Value> {
    let mut actual = Table::new();
    let mut packages = None;
    for name in LOCKS {
        let original = fs::read_to_string(pair.tmp.path().join(name))?;
        let staged = normalized(&original, crates)?;
        let hash = hex::encode(Sha256::digest(staged.as_bytes()));
        ensure!(
            locks[name] == hash,
            "Android lock differs from tagged source and registry inputs: {name}"
        );
        actual.insert(name.into(), hash);
        // Desktop on its own does not depend on the SQLite owner or the
        // application. The Android shell spans the full Android graph.
        if name == SHELL {
            packages = Some(json!(registry(&staged)?));
        }
    }
    ensure!(json!(actual) == *locks, "unexpected Android lockfile set");
    packages.context("missing Android shell inputs")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn normalizes_only_verified_core_entries_and_preserves_every_other_byte() -> Result<()> {
        let input = "version = 4\n\n[[package]]\nname = \"mcbtodo-agent-pi\"\nversion = \"1.0.0\"\ndependencies = [\n \"x\",\n]\n\n[[package]]\nname = \"mcbtodo-desktop\"\nversion = \"2.0.0\"\n";
        let h = "a".repeat(64);
        let crates = Table::from([
            ("mcbtodo-agent-pi-1.0.0".into(), h.clone()),
            ("mcbtodo-desktop-2.0.0".into(), h.clone()),
        ]);
        let stage = normalized(input, &crates)?;
        assert_eq!(
            stage,
            input.replace(
                "dependencies =",
                &format!("source = \"{SOURCE}\"\nchecksum = \"{h}\"\ndependencies =")
            )
        );
        assert_eq!(normalized(&stage, &crates)?, stage);
        assert!(normalized(&stage.replace(&h, &"c".repeat(64)), &crates).is_err());
        assert!(
            normalized(
                &stage.replace(SOURCE, "registry+https://other.invalid"),
                &crates
            )
            .is_err()
        );
        Ok(())
    }
}
