use super::*;
use std::fmt::Write;

pub(in crate::ship) fn notes(p: &Product, pair: &Pair, files: Option<&checks::Table>) -> String {
    let core = p.repo == CORE;
    let tag = p.tag();
    let name = p.repo.split_once('/').unwrap().1;
    let link = format!("https://github.com/{}/releases/download/{tag}", p.repo);
    let desk = format!("https://github.com/{}", super::super::DESKTOP);
    let cli = format!(
        "https://github.com/{CORE}/releases/download/{}",
        pair.core.tag()
    );
    let core_version = &pair.core.version;
    let version = &p.version;
    let mut body = if core {
        format!(
            "**mcbtodo 命令行工具**　需要图形界面或 Android 应用，请前往 [mcbtodo Desktop {}]({desk}/releases/tag/{})。",
            pair.desktop.version,
            pair.desktop.tag()
        )
    } else {
        format!(
            "**mcbtodo Desktop**　Windows 和 Android 自带核心。Linux 请同时安装下表中同一架构的核心 {core_version} 和桌面包。"
        )
    };
    if let Some(hashes) = files {
        let variant = if core { "cli" } else { "desktop" };
        write!(
            body,
            "\n\n**[Windows 安装包 · x64 / ARM64]({link}/mcbtodo-{variant}-windows.msixbundle)**"
        )
        .unwrap();
        if !core {
            write!(
                body,
                "　·　**[Android APK]({link}/mcbtodo-android-{version}.apk)**"
            )
            .unwrap();
        }
        write!(body,"\n\nWindows 使用自签名 MSIX。首次安装前，请按[安装说明]({desk}/blob/main/distro/windows/README.md)核对[公钥证书]({link}/mcbtodo-windows-msix.cer)，仅在确认来源可信后导入“受信任人”。").unwrap();
        if !core {
            write!(body,"Android 请[直接覆盖安装]({desk}/blob/{tag}/android/README.md#保留旧工作区)，卸载会删除本机工作区。").unwrap();
        }
        debug_assert!(hashes.contains_key("mcbtodo-windows-msix.cer"));
    } else {
        body.push_str("\n\nWindows 和 Android 安装包正在准备中。");
    }
    body.push_str("\n\n| Linux | x86_64 | ARM64 |\n| --- | --- | --- |");
    for (os, fmt) in [
        ("Ubuntu / Debian", "DEB"),
        ("Fedora / RHEL", "RPM"),
        ("其他 Linux", "tar.gz"),
    ] {
        write!(body, "\n| {os} |").unwrap();
        for arch in ARCHES {
            let filename = |app: &str, ver: &str| match fmt {
                "DEB" => format!(
                    "{app}_{ver}-1_{}.deb",
                    if arch == "x86_64" { "amd64" } else { "arm64" }
                ),
                "RPM" => format!("{app}-{ver}-1.{arch}.rpm"),
                _ => format!("{app}-linux-{arch}.tar.gz"),
            };
            let path = filename(name, version);
            if core {
                write!(body, " [下载 {fmt}]({link}/{path}) |").unwrap();
            } else {
                let required = filename("mcbtodo", core_version);
                write!(body, " [核心]({cli}/{required}) · [桌面]({link}/{path}) |").unwrap();
            }
        }
    }
    if core {
        write!(body,"\n\nArch Linux 可安装 `mcbtodo-bin`。开发者可使用 [Rust SDK {}](https://crates.io/crates/mcbtodo-client/{})。",pair.sdk,pair.sdk).unwrap();
    } else {
        write!(body,"\n\nArch Linux 可安装 `mcbtodo-desktop-bin`。升级前先备份工作区，退出旧程序。[安装和升级]({desk}/blob/main/docs/install.md)").unwrap();
    }
    if let Some(hashes) = files {
        write!(body,"\n\n<details>\n<summary>SHA-256 校验清单</summary>\n\n[下载清单和构建来源 · JSON]({link}/{NAME})\n\n```text\n").unwrap();
        for (name, h) in hashes {
            writeln!(body, "{h}  {name}").unwrap();
        }
        body.push_str("```\n\n</details>");
    }
    body
}

pub(in crate::ship) fn matches_notes(p: &Product, pair: &Pair, r: &Value) -> Result<bool> {
    let all = assets::index(r)?;
    let layout = Layout::new(p, &pair.sdk, all.keys().any(|n| n.ends_with(".msi")));
    layout.check_names(&all.keys().cloned().collect())?;
    let mut table = checks::Table::new();
    for n in layout.downloads {
        let hash = field(all[&n], "digest")?
            .strip_prefix("sha256:")
            .context("invalid asset hash")?;
        table.insert(n, hash.to_owned());
    }
    Ok(r["body"] == notes(p, pair, Some(&table)))
}
