use super::*;
use std::fmt::Write;

fn downloads(p: &Product) -> String {
    format!(
        "https://github.com/{}/releases/download/{}",
        p.repo,
        p.tag()
    )
}

fn linux_rows(body: &mut String, pair: &Pair, core: bool) {
    let cli = downloads(&pair.core);
    let desk = downloads(&pair.desktop);
    for arch in ARCHES {
        let cpu = if arch == "x86_64" { "x64" } else { "ARM64" };
        let packages = checks::linux_packages(&pair.core, arch);
        if core {
            let links = packages.map(|(fmt, name)| format!("[{fmt}]({cli}/{name})"));
            writeln!(body, "| Linux {cpu} | {} |", links.join(" · ")).unwrap();
        } else {
            for ((fmt, first), (_, second)) in packages
                .into_iter()
                .zip(checks::linux_packages(&pair.desktop, arch))
            {
                writeln!(
                    body,
                    "| Linux {cpu} · {fmt} | [核心]({cli}/{first}) · [桌面]({desk}/{second}) |"
                )
                .unwrap();
            }
        }
    }
}

pub(in crate::ship) fn notes(p: &Product, pair: &Pair, complete: bool) -> String {
    let core = p.repo == CORE;
    let name = p.repo.split_once('/').unwrap().1;
    let link = downloads(p);
    let desk = format!("https://github.com/{}", pair.desktop.repo);
    let tag = pair.desktop.tag();
    let docs = format!("{desk}/blob/{tag}");
    let mut body = if core {
        format!(
            "mcbtodo 命令行版，配套 Desktop {} 和 Rust SDK {}。",
            pair.desktop.version, pair.sdk
        )
    } else {
        format!(
            "Windows 和 Android 已内置核心 {}。Linux 请安装同一行的两个包。",
            pair.core.version
        )
    };
    body.push_str("\n\n| 平台 | 下载 |\n| --- | --- |\n");
    if complete {
        let (label, variant) = if core {
            writeln!(
                body,
                "| 图形界面 | [桌面和 Android]({desk}/releases/tag/{tag}) |"
            )
            .unwrap();
            ("Windows CLI", "cli")
        } else {
            writeln!(
                body,
                "| Android 8.0+ | [APK]({link}/mcbtodo-android-{}.apk) |",
                p.version
            )
            .unwrap();
            ("Windows x64 / ARM64", "desktop")
        };
        writeln!(body, "| {label} | [MSIX]({link}/mcbtodo-{variant}-windows.msixbundle) · [证书]({link}/mcbtodo-windows-msix.cer) |").unwrap();
        writeln!(
            body,
            "| Arch Linux | [AUR](https://aur.archlinux.org/packages/{name}-bin) |"
        )
        .unwrap();
    }
    linux_rows(&mut body, pair, core);
    if core {
        writeln!(
            body,
            "| Rust SDK | [{0}](https://crates.io/crates/mcbtodo-client/{0}) · IPC {1} |",
            pair.sdk,
            mcbtodo_client::WORKSPACE_IPC
        )
        .unwrap();
    }
    if !complete {
        body.push_str("\n其余平台的安装包正在准备中。");
        return body;
    }

    let guide = if core {
        body.push_str("\nWindows 桌面版已含核心。单装命令行版，请先");
        format!(
            "[备份与升级](https://github.com/{CORE}/blob/{}/docs/release-{}.md#升级和回退)",
            p.tag(),
            p.version
        )
    } else {
        write!(
            body,
            "\nAndroid 请[覆盖升级]({docs}/android/README.md#保留旧工作区)，卸载会删除本机工作区。Windows 请先"
        )
        .unwrap();
        format!("[安装与升级]({docs}/docs/install.md)")
    };
    write!(body, "[核对自签名证书]({docs}/distro/windows/README.md#先核对签名)，确认可信后再导入。\n\n{guide} · [SHA-256 校验清单]({link}/{NAME})").unwrap();
    body
}

// The table links to the manifest. On resume compare the actual published
// digests with that manifest even before re-downloading the larger packages.
pub(in crate::ship) fn matches_notes(p: &Product, pair: &Pair, r: &Value) -> Result<bool> {
    if r["body"] != notes(p, pair, true) {
        return Ok(false);
    }
    let all = assets::index(r)?;
    let Some(index) = all.get(NAME) else {
        return Ok(false);
    };
    let layout = Layout::new(p, &pair.sdk, all.keys().any(|n| n.ends_with(".msi")));
    layout.check_names(&all.keys().cloned().collect())?;
    let expected = field(index, "digest")?
        .strip_prefix("sha256:")
        .context("missing SHA-256")?;
    let size = index["size"].as_u64().context("missing manifest size")?;
    ensure!(size <= MAX_INDEX_BYTES, "oversized release index");
    let mut path = p.dist.join(NAME);
    let temp;
    if !path.try_exists()? {
        temp = tempfile::tempdir_in(pair.tmp.path())?;
        path = temp.path().join(NAME);
        download_api(
            &format!("repos/{}/releases/assets/{}", p.repo, id(index)?),
            &path,
            expected,
        )?;
    }
    ensure!(
        path.symlink_metadata()?.is_file()
            && path.metadata()?.len() == size
            && digest(&path)? == expected,
        "release index changed"
    );
    let catalog: Catalog = serde_json::from_slice(&fs::read(path)?)?;
    Ok(catalog.repository == p.repo
        && catalog.tag == p.tag()
        && catalog.commit == p.sha
        && catalog.records.keys().eq(layout.records.iter())
        && catalog.sha256.keys().eq(layout.downloads.iter())
        && catalog
            .sha256
            .iter()
            .all(|(n, h)| all[n]["digest"] == format!("sha256:{h}")))
}
