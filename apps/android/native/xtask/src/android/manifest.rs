//! Verify aapt's decoded resources from the finished APK. Checking the source
//! manifest alone would miss resource overlays or an incorrect link step.
use super::{ID, text};
use anyhow::{Context, Result, ensure};
use std::{path::Path, process::Command};

pub(super) fn check(aapt: &Path, apk: &Path) -> Result<()> {
    let dump = |xml: &str| {
        text(
            Command::new(aapt)
                .args(["dump", "xmltree"])
                .arg(apk)
                .arg(xml),
        )
    };
    policy(
        &dump("AndroidManifest.xml")?,
        &text(Command::new(aapt).args(["dump", "resources"]).arg(apk))?,
        &dump("res/xml/data_extraction_rules.xml")?,
    )
}

fn policy(manifest: &str, resources: &str, rules: &str) -> Result<()> {
    let mut nodes = Vec::new();
    let mut attributes = std::collections::BTreeMap::new();
    for line in manifest.lines().map(str::trim) {
        if let Some(element) = line.strip_prefix("E: ") {
            nodes.push(element.split_whitespace().next().context("empty element")?);
        } else if nodes.last() == Some(&"application")
            && let Some(attr) = line.strip_prefix("A: android:")
        {
            let (name, value) = attr
                .split_once('=')
                .context("invalid application attribute")?;
            let key = name.split('(').next().unwrap_or_default();
            ensure!(attributes.insert(key, value).is_none(), "duplicate {key}");
        }
    }
    // No permissions (including INTERNET or shared storage) or other
    // components are needed for the framework's temporary document grant.
    ensure!(
        nodes
            == [
                "manifest",
                "uses-sdk",
                "application",
                "activity",
                "meta-data",
                "intent-filter",
                "action",
                "category"
            ],
        "unexpected Android component or permission"
    );
    const FALSE: &str = "(type 0x12)0x0";
    for flag in [
        "allowBackup",
        "fullBackupContent",
        "usesCleartextTraffic",
        "extractNativeLibs",
    ] {
        ensure!(
            attributes.get(flag) == Some(&FALSE),
            "expected {flag}=false"
        );
    }
    for flag in ["debuggable", "testOnly"] {
        ensure!(
            attributes.get(flag).is_none_or(|value| *value == FALSE),
            "unexpected {flag}"
        );
    }
    let reference = attributes
        .get("dataExtractionRules")
        .and_then(|r| r.strip_prefix('@'))
        .context("missing dataExtractionRules")?;
    ensure!(
        resources
            .lines()
            .any(|line| line.trim().starts_with(&format!(
                "spec resource {reference} {ID}:xml/data_extraction_rules: "
            ))),
        "wrong dataExtractionRules reference"
    );
    verify_exclusions(rules)
}

fn verify_exclusions(rules: &str) -> Result<()> {
    // Domain, path and every exclusion must be present in both sections.
    // Fail closed on extra includes, missing exclusions or nested overrides.
    let mut lines = rules
        .lines()
        .map(|line| line.split(" (").next().unwrap_or_default());
    ensure!(
        lines.next() == Some("E: data-extraction-rules"),
        "missing rules"
    );
    for group in ["cloud-backup", "device-transfer"] {
        ensure!(
            lines.next() == Some(format!("  E: {group}").as_str()),
            "missing {group}"
        );
        for domain in ["file", "sharedpref", "database", "root"] {
            ensure!(
                lines.next() == Some("    E: exclude")
                    && lines.next() == Some(format!("      A: domain=\"{domain}\"").as_str())
                    && lines.next() == Some("      A: path=\".\""),
                "missing backup exclusion for {group}/{domain}"
            );
        }
    }
    ensure!(lines.next().is_none(), "unexpected backup rule");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_permissions_debug_backup_or_partial_exclusions() {
        let manifest = r#"E: manifest
E: uses-sdk
E: application
A: android:allowBackup(0x01010280)=(type 0x12)0x0
A: android:fullBackupContent(0x010104eb)=(type 0x12)0x0
A: android:usesCleartextTraffic(0x010104ec)=(type 0x12)0x0
A: android:extractNativeLibs(0x010104ea)=(type 0x12)0x0
A: android:dataExtractionRules(0x0101063e)=@0x7f090000
E: activity
E: meta-data
E: intent-filter
E: action
E: category"#;
        let resources = format!("spec resource 0x7f090000 {ID}:xml/data_extraction_rules: flags=0");
        let mut rules = String::from("E: data-extraction-rules (line=2)\n");
        for group in ["cloud-backup", "device-transfer"] {
            rules.push_str(&format!("  E: {group}\n"));
            for domain in ["file", "sharedpref", "database", "root"] {
                rules.push_str(&format!(
                    "    E: exclude\n      A: domain=\"{domain}\"\n      A: path=\".\"\n"
                ));
            }
        }
        policy(manifest, &resources, &rules).unwrap();
        for invalid in [
            manifest.replace("E: uses-sdk", "E: uses-sdk\nE: uses-permission"),
            manifest.replace(
                "E: activity",
                "A: android:debuggable(0x0101000f)=(type 0x12)0xffffffff\nE: activity",
            ),
            manifest.replacen("0x0\n", "0xffffffff\n", 1),
            manifest.replace("fullBackupContent", "other"),
            manifest.replace("usesCleartextTraffic", "other"),
            manifest.replace("@0x7f090000", "@0x7f090001"),
        ] {
            assert!(policy(&invalid, &resources, &rules).is_err());
        }
        for invalid in [
            rules.replacen("sharedpref", "database", 1),
            rules.replace("device-transfer", "cloud-backup"),
            rules.replace("path=\".\"", "path=\"other\""),
            format!("{rules}    E: include\n"),
        ] {
            assert!(policy(manifest, &resources, &invalid).is_err());
        }
    }
}
