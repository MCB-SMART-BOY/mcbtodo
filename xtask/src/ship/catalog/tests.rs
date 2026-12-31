use super::super::DESKTOP;
use super::*;

fn product(root: &Path, repo: &'static str) -> Result<Product> {
    let dir = root.join(repo.split_once('/').unwrap().1);
    fs::create_dir_all(&dir)?;
    Ok(Product {
        repo,
        version: "2.0.0".into(),
        sha: "b".repeat(40),
        root: root.to_path_buf(),
        dist: dir,
    })
}
fn sample() -> Result<Pair> {
    let tmp = tempfile::tempdir()?;
    Ok(Pair {
        core: product(tmp.path(), CORE)?,
        desktop: product(tmp.path(), DESKTOP)?,
        sdk: "3.0.0".into(),
        tmp,
        report: None,
    })
}

#[test]
fn release_table_keeps_installers_and_excludes_zip_files_and_loose_records() -> Result<()> {
    let pair = sample()?;
    for p in [&pair.core, &pair.desktop] {
        for legacy in [true, false] {
            let layout = Layout::new(p, &pair.sdk, legacy);
            assert_eq!(layout.downloads.len(), if legacy { 14 } else { 12 });
            assert!(layout.obsolete.is_disjoint(&layout.downloads));
            assert!(!layout.downloads.iter().any(|n| n.ends_with(".zip")
                || n.ends_with(".sha256")
                || n.starts_with("provenance")));
            assert_eq!(
                layout
                    .downloads
                    .iter()
                    .filter(|n| n.ends_with(".msi"))
                    .count(),
                if legacy { 2 } else { 0 }
            );
            let mut names = layout.downloads.clone();
            names.insert(NAME.into());
            layout.check_names(&names)?;
            names.insert("unrelated.txt".into());
            assert!(layout.check_names(&names).is_err());
            names.remove("unrelated.txt");
            names.remove("mcbtodo-windows-msix.cer");
            assert!(layout.check_names(&names).is_err());
            let hashes = layout
                .downloads
                .iter()
                .map(|n| (n.clone(), "a".repeat(64)))
                .collect();
            let body = notes(p, &pair, Some(&hashes));
            assert!(!body.contains(".zip"));
            assert!(body.ends_with("</details>") && body.contains("SHA256SUMS.json"));
            for n in &layout.downloads {
                assert_eq!(body.matches(&format!("  {n}\n")).count(), 1);
            }
        }
    }
    Ok(())
}

#[test]
fn raw_build_records_round_trip_including_powershell_and_winget() -> Result<()> {
    let pair = sample()?;
    for p in [&pair.core, &pair.desktop] {
        let layout = Layout::new(p, &pair.sdk, true);
        let copy = tempfile::tempdir()?;
        for name in &layout.downloads {
            fs::write(p.dist.join(name), name)?;
            fs::write(copy.path().join(name), name)?;
        }
        for name in &layout.records {
            let data = if name.ends_with(".yaml") {
                "ManifestType: installer\r\n"
            } else if name.contains("msix") {
                "{\r\n  \"name\": \"a\"\r\n}\r\n"
            } else {
                "{\"k\":1}\n"
            };
            fs::write(p.dist.join(name), data)?;
        }
        let index = Catalog::build(p, &layout, &p.dist)?;
        let text = serde_json::to_vec_pretty(&index)?;
        let mut readback: Catalog = serde_json::from_slice(&text)?;
        readback.verify(p, &layout, copy.path())?;
        assert_eq!(
            checks::hashes(&p.dist, &layout.records)?,
            checks::hashes(copy.path(), &layout.records)?
        );
        let manifest = copy.path().join(NAME);
        fs::write(&manifest, &text)?;
        restore(p, &pair.sdk, copy.path())?;
        fs::write(copy.path().join("provenance-windows-msix.json"), "replaced")?;
        assert!(restore(p, &pair.sdk, copy.path()).is_err());
        let record = readback
            .records
            .remove("provenance-windows-msix.json")
            .unwrap();
        readback.records.insert("../unexpected".into(), record);
        assert!(readback.verify(p, &layout, &p.dist).is_err());
        fs::write(p.dist.join("mcbtodo-windows-msix.cer"), "edited")?;
        assert!(index.verify(p, &layout, &p.dist).is_err());
    }
    Ok(())
}

#[test]
fn original_release_notes_only_link_to_installer_names_in_the_right_repository() -> Result<()> {
    let pair = sample()?;
    let core = Layout::new(&pair.core, &pair.sdk, false);
    let desktop = Layout::new(&pair.desktop, &pair.sdk, false);
    for (p, layout) in [(&pair.core, &core), (&pair.desktop, &desktop)] {
        let rows: checks::Table = layout
            .downloads
            .iter()
            .map(|n| (n.clone(), "1".repeat(64)))
            .collect();
        let body = notes(p, &pair, Some(&rows));
        let (front, appendix) = body.split_once("<details>").unwrap();
        assert!(!front.contains("SHA256") && !front.contains(&"1".repeat(64)));
        assert_eq!(appendix.matches(NAME).count(), 1);
        assert!(front.contains(".msixbundle") && front.contains(".cer"));
        assert_eq!(front.contains(".apk"), p.repo != CORE);
        assert_eq!(
            front.matches(".tar.gz)").count(),
            if p.repo == CORE { 2 } else { 4 }
        );
        let rendered = appendix
            .split_once("```text\n")
            .unwrap()
            .1
            .split_once("```")
            .unwrap()
            .0;
        assert_eq!(checks::parse(rendered)?, rows);
        let mut links = BTreeSet::new();
        for part in body.split("](").skip(1) {
            let (url, _) = part.split_once(')').unwrap();
            let Some((prefix, download)) = url.split_once("/releases/download/") else {
                continue;
            };
            let (tag, file) = download.split_once('/').unwrap();
            let (product, files) = if prefix == format!("https://github.com/{CORE}") {
                (&pair.core, &core)
            } else {
                assert_eq!(prefix, format!("https://github.com/{DESKTOP}"));
                (&pair.desktop, &desktop)
            };
            assert_eq!(tag, product.tag());
            assert!(files.downloads.contains(file) || (file == NAME && product.repo == p.repo));
            assert!(links.insert(url));
        }
        let assets = layout
            .downloads
            .iter()
            .chain(std::iter::once(&NAME.to_string()))
            .enumerate()
            .map(|(i, n)| {
                json!({
                    "id": i + 1, "name":n, "state":"uploaded", "size":1,
                    "digest":format!("sha256:{}", "1".repeat(64))
                })
            })
            .collect::<Vec<_>>();
        let mut release = json!({"body":body,"assets":assets});
        assert!(assets::owned(p, &pair, &release)?);
        release["body"] = json!("manually updated notes");
        assert!(!assets::owned(p, &pair, &release)?);
    }
    Ok(())
}

#[test]
fn partial_cleanup_restores_missing_evidence_and_rejects_conflicting_checksums() -> Result<()> {
    let pair = sample()?;
    for p in [&pair.core, &pair.desktop] {
        let layout = Layout::new(p, &pair.sdk, false);
        for item in &layout.downloads {
            fs::write(p.dist.join(item), item)?;
        }
        for item in &layout.records {
            fs::write(p.dist.join(item), "{}\n")?;
        }
        let file = p.dist.join(NAME);
        let catalog = Catalog::build(p, &layout, &p.dist)?;
        fs::write(&file, serde_json::to_vec_pretty(&catalog)?)?;
        let removed = p.dist.join("provenance-windows-msix.json");
        fs::remove_file(&removed)?;
        restore(p, &pair.sdk, &p.dist)?;
        assert_eq!(fs::read_to_string(&removed)?, "{}\n");
        restore(p, &pair.sdk, &p.dist)?;
        let sums = if p.repo == CORE {
            "SHA256SUMS-windows-msix"
        } else {
            "SHA256SUMS-android"
        };
        fs::write(p.dist.join(sums), "replaced\n")?;
        assert!(restore(p, &pair.sdk, &p.dist).is_err());
        assert_eq!(fs::read_to_string(p.dist.join(sums))?, "replaced\n");
    }
    Ok(())
}
