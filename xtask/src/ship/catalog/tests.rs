use super::super::DESKTOP;
use super::*;

fn product(root: &Path, repo: &'static str) -> Result<Product> {
    let dir = root.join(repo.split_once('/').unwrap().1);
    fs::create_dir_all(&dir)?;
    Ok(Product {
        repo,
        version: "2.0.0".into(),
        coordinator: None,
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
fn release_index_keeps_installers_and_excludes_zip_files_and_loose_records() -> Result<()> {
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
            for n in &layout.downloads {
                fs::write(p.dist.join(n), n)?;
            }
            for n in &layout.records {
                fs::write(p.dist.join(n), "{}")?;
            }
            let index = Catalog::build(p, &layout, &p.dist)?;
            assert_eq!(index.sha256, checks::hashes(&p.dist, &layout.downloads)?);
            assert_eq!(index.sha256.len(), layout.downloads.len());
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

fn assert_single_table(body: &str, rows: usize) {
    for forbidden in ["<details", "<summary", "```", ".zip", "/blob/main/"] {
        assert!(!body.contains(forbidden), "{forbidden}");
    }
    let table = body
        .split("\n\n")
        .filter(|part| part.starts_with('|'))
        .collect::<Vec<_>>();
    assert_eq!(table.len(), 1);
    assert!(table[0].starts_with("| 平台 | 下载 |\n| --- | --- |\n"));
    assert_eq!(table[0].lines().count(), rows + 2);
    for row in table[0].lines() {
        assert!(row.ends_with('|') && row.matches('|').count() == 3, "{row}");
    }
}

#[test]
fn linux_pairs_share_the_architecture_and_format_on_each_row() -> Result<()> {
    let pair = sample()?;
    let body = assets::notes(&pair.desktop, &pair);
    for (cpu, deb, rpm) in [("x64", "amd64", "x86_64"), ("ARM64", "arm64", "aarch64")] {
        for (label, suffix) in [
            ("DEB", format!("_{deb}.deb)")),
            ("RPM", format!(".{rpm}.rpm)")),
            ("tar.gz", format!("-{rpm}.tar.gz)")),
        ] {
            let prefix = format!("| Linux {cpu} · {label} | [核心](");
            let row = body
                .lines()
                .find(|row| row.starts_with(&prefix))
                .context("Linux row missing")?;
            assert_eq!(row.matches(&suffix).count(), 2);
            let (cli, desk) = row
                .split_once(" · [桌面](")
                .context("missing Desktop link")?;
            assert!(cli.contains(&format!("/{CORE}/releases/download/")));
            assert!(desk.contains(&format!("/{DESKTOP}/releases/download/")));
        }
    }
    Ok(())
}

#[test]
fn release_links_match_their_repository_stage_and_target() -> Result<()> {
    let pair = sample()?;
    let core = Layout::new(&pair.core, &pair.sdk, false);
    let desktop = Layout::new(&pair.desktop, &pair.sdk, false);
    for p in [&pair.core, &pair.desktop] {
        let body = notes(p, &pair, true);
        assert_single_table(&body, if p.repo == CORE { 6 } else { 9 });
        assert_eq!(
            body.contains(&format!("IPC {}", mcbtodo_client::WORKSPACE_IPC)),
            p.repo == CORE
        );
        assert_eq!(body.matches(NAME).count(), 1);
        assert!(body.ends_with(&format!("/{NAME})")));
        assert!(body.contains("自签名证书") && body.contains(".cer)"));
        assert!(body.contains(".msixbundle)"));
        assert_eq!(body.contains(".apk)"), p.repo != CORE);
        assert_eq!(body.contains("卸载会删除本机工作区"), p.repo != CORE);
        let pending = assets::notes(p, &pair);
        assert_single_table(&pending, if p.repo == CORE { 3 } else { 6 });
        for unavailable in [".apk)", ".msixbundle)", ".cer)", NAME, "aur.archlinux.org"] {
            assert!(!pending.contains(unavailable), "{unavailable}");
        }
        let linux_count = if p.repo == CORE { 2 } else { 4 };
        for fmt in [".tar.gz)", ".deb)", ".rpm)"] {
            assert_eq!(body.matches(fmt).count(), linux_count);
            assert_eq!(pending.matches(fmt).count(), linux_count);
        }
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
    }
    Ok(())
}

#[test]
fn resume_compares_the_manifest_with_the_published_files() -> Result<()> {
    let pair = sample()?;
    for p in [&pair.core, &pair.desktop] {
        let layout = Layout::new(p, &pair.sdk, false);
        for n in &layout.downloads {
            fs::write(p.dist.join(n), n)?;
        }
        for n in &layout.records {
            fs::write(p.dist.join(n), "{}")?;
        }
        let index = Catalog::build(p, &layout, &p.dist)?;
        let file = p.dist.join(NAME);
        fs::write(&file, serde_json::to_vec_pretty(&index)?)?;
        let body = notes(p, &pair, true);
        let mut assets = Vec::new();
        for (i, (n, hash)) in index.sha256.iter().enumerate() {
            assert!(!body.contains(hash));
            assets.push(json!({
                "id": i + 1, "name": n, "state": "uploaded", "size": n.len(),
                "digest": format!("sha256:{hash}"),
            }));
        }
        let mut release = json!({"body":body,"assets":assets});
        assert!(!assets::owned(p, &pair, &release)?);
        assets.push(json!({
            "id": 99, "name": NAME, "state": "uploaded", "size": file.metadata()?.len(),
            "digest": format!("sha256:{}",digest(&file)?),
        }));
        release["assets"] = json!(assets);
        assert!(assets::owned(p, &pair, &release)?);
        release["assets"][0]["digest"] = json!(format!("sha256:{}", "2".repeat(64)));
        assert!(!assets::owned(p, &pair, &release)?);
        release["assets"] = json!(assets);
        fs::write(&file, b"{}")?;
        assert!(assets::owned(p, &pair, &release).is_err());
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
