//! Native CLI and attached desktop owner.
use crate::engineering::{digest, run};
use anyhow::{Context, Result, ensure};
use std::{
    env::consts::{ARCH, EXE_SUFFIX, OS},
    fs,
    path::Path,
    process::Command,
};

const CLIENT: &str = "mcbtodo";

pub(crate) fn tar() -> Result<Command> {
    // A runner may have Git's GNU tar first in PATH. We need the system
    // libarchive tar on Windows for ZIP and native drive-letter support.
    #[cfg(windows)]
    let exe =
        std::path::PathBuf::from(std::env::var_os("SystemRoot").context("missing SystemRoot")?)
            .join("System32/tar.exe");
    #[cfg(not(windows))]
    let exe = "/usr/bin/tar";
    let mut tar = Command::new(exe);
    tar.env("COPYFILE_DISABLE", "1");
    Ok(tar)
}

fn guide() -> String {
    let cli = if cfg!(windows) {
        r".\mcbtodo.exe"
    } else {
        "./mcbtodo"
    };
    format!(
        r#"# mcbtodo {} · {OS} {ARCH}

解压后在此目录打开终端。Windows 使用 PowerShell。
下面的命令只读随包附带的示例 Markdown 工作区，不需要后台服务或在线账号。

```text
{cli} --version
{cli} --build-info
{cli} --vault example --timezone Asia/Shanghai validate
{cli} --vault example --timezone Asia/Shanghai outline
{cli} --vault example --timezone Asia/Shanghai calendar --date 2026-11-20 --json
{cli} --vault example --timezone Asia/Shanghai doctor --json
```

要查看自己的 Markdown 工作区，请将 example 替换为工作区路径。用 `{cli} help all` 查看命令。
这里提供终端程序。图形界面、Daemon、Worker 和后台自动化不包含在内。

请保留原核心和原工作区。使用兼容桌面版时，先核对桌面和核心的 `--build-info` 中 `workspace_ipc` 均为 {}，`workspace_contract` 均为 `{}`，再确认工作区磁盘格式兼容。
核对后可将核心程序放在同架构的桌面程序或 .app 旁边。桌面按需启动私有子进程，同一进程中的窗口共用一个工作区写锁。常驻后台服务、原生 Agent 适配器仍限 Linux。Markdown 备份和私有提案仅适用于 Unix。

### 旧 SQLite 工作区与备份

退出桌面并停止全部写入后，保留原目录、日志和设备设置。以下示例使用相互独立的路径，请先换成实际位置。每次安装都使用不存在的新目录。Windows 工作区和副本须放在本地 NTFS 卷。

* 从旧库转换用 `{cli} upgrade old-workspace new-workspace`。
* 生成未加密的私有备份用 `{cli} --vault new-workspace backup snapshot`。
* 试恢复验证用 `{cli} backup --verify snapshot`，确认无误后可用 `{cli} restore snapshot restored-workspace` 恢复到新位置。

转换和恢复均保留根身份、开始新世代。核对历史和管理权限后再选择一个新目录接管，重新签发会话和普通授权。已有新增写入时切勿用旧库覆盖。Windows 上的 Markdown 工作区请另行保留。
"#,
        env!("CARGO_PKG_VERSION"),
        mcbtodo_client::WORKSPACE_IPC,
        mcbtodo_client::WORKSPACE_CONTRACT
    )
}

// Rosetta and Windows on Arm can run x86_64 binaries. Successful startup alone
// cannot prove that the archive label describes the executable inside it.
fn check_machine(exe: &Path) -> Result<()> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = fs::File::open(exe)?;
    let mut header = [0; 64];
    file.read_exact(&mut header)?;
    if cfg!(windows) {
        ensure!(&header[..2] == b"MZ", "expected a PE executable");
        let offset = u32::from_le_bytes(header[60..].try_into()?);
        file.seek(SeekFrom::Start(offset.into()))?;
        file.read_exact(&mut header[..6])?;
        ensure!(&header[..4] == b"PE\0\0", "invalid PE signature");
        let machine = u16::from_le_bytes(header[4..6].try_into()?);
        ensure!(
            matches!((ARCH, machine), ("x86_64", 0x8664) | ("aarch64", 0xaa64)),
            "wrong PE machine for {ARCH}: {machine:#x}"
        );
    } else {
        ensure!(
            &header[..4] == b"\xcf\xfa\xed\xfe",
            "expected a thin 64-bit Mach-O binary"
        );
        let cpu = u32::from_le_bytes(header[4..8].try_into()?);
        ensure!(
            matches!(
                (ARCH, cpu),
                ("x86_64", 0x0100_0007) | ("aarch64", 0x0100_000c)
            ),
            "wrong Mach-O CPU for {ARCH}: {cpu:#x}"
        );
    }
    Ok(())
}

fn exercise(dir: &Path) -> Result<()> {
    let home = tempfile::tempdir()?;
    let exe = dir.join(format!("{CLIENT}{EXE_SUFFIX}"));
    check_machine(&exe)?;
    crate::release::check_core_contract(&exe, env!("CARGO_PKG_VERSION"))?;
    let invoke = |args: &[&str]| -> Result<Vec<u8>> {
        let output = Command::new(&exe)
            .current_dir(dir)
            .env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .env_remove("MCB_SESSION")
            .env_remove("MCB_VAULT")
            .args(args)
            .output()
            .with_context(|| format!("starting extracted {CLIENT}"))?;
        ensure!(
            output.status.success(),
            "{CLIENT} {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(output.stdout)
    };
    let version = String::from_utf8(invoke(&["--version"])?)?;
    ensure!(
        version.trim() == format!("{CLIENT} {}", env!("CARGO_PKG_VERSION")),
        "unexpected executable version {version}"
    );
    let example = ["--vault", "example", "--timezone", "Asia/Shanghai"];
    invoke(&[&example[..], &["validate"]].concat())?;
    let outline = invoke(&[&example[..], &["outline"]].concat())?;
    ensure!(!outline.trim_ascii().is_empty(), "empty example outline");
    let calendar = invoke(
        &[
            &example[..],
            &["calendar", "--date", "2026-11-20", "--json"],
        ]
        .concat(),
    )?;
    let calendar: Vec<serde_json::Value> = serde_json::from_slice(&calendar)?;
    ensure!(
        calendar
            .iter()
            .any(|e| e["kind"] == "time_block" && e["busy"] == true),
        "calendar missed the scheduled example"
    );
    let doctor = invoke(&[&example[..], &["doctor", "--json"]].concat())?;
    let report: serde_json::Value = serde_json::from_slice(&doctor)?;
    ensure!(
        report["ok"] == true && report["timezone"] == "Asia/Shanghai",
        "unexpected doctor report for the portable example"
    );
    Ok(())
}

pub(crate) fn build(root: &Path, bin: &Path, out: &Path) -> Result<()> {
    ensure!(
        matches!(ARCH, "aarch64" | "x86_64"),
        "unsupported architecture {ARCH}"
    );
    let stem = format!("mcbtodo-cli-{OS}-{ARCH}");
    let suffix = if cfg!(windows) { "zip" } else { "tar.gz" };
    let name = format!("{stem}.{suffix}");
    fs::create_dir_all(out)?;
    let staging = tempfile::tempdir_in(out)?;
    let stage = staging.path();
    let bundle = stage.join(&stem);
    fs::create_dir(&bundle)?;
    let exe = format!("{CLIENT}{EXE_SUFFIX}");
    fs::copy(bin.join(&exe), bundle.join(&exe))?;
    fs::copy(root.join("LICENSE"), bundle.join("LICENSE"))?;
    fs::copy(
        root.join("docs/third-party-notices.md"),
        bundle.join("third-party-notices.md"),
    )?;
    fs::write(bundle.join("README.md"), guide())?;
    // Only ship committed fixture files. Never copy state, user edits or ignored paths.
    let fixture = stage.join("fixture.tar");
    run(Command::new("git")
        .current_dir(root)
        .args(["archive", "--format=tar", "--prefix=example/", "-o"])
        .arg(&fixture)
        .arg("HEAD:tests/fixtures/vault"))?;
    run(tar()?.current_dir(&bundle).arg("-xf").arg(fixture))?;

    let archive = stage.join(&name);
    run(tar()?.current_dir(stage).args(["-a", "-cf", &name, &stem]))?;
    let unpacked = stage.join("unpacked");
    fs::create_dir(&unpacked)?;
    run(tar()?
        .current_dir(stage)
        .args(["-xf", &name, "-C", "unpacked"]))?;
    let extracted = unpacked.join(&stem);
    for file in fs::read_dir(&bundle)? {
        let file = file?;
        if file.file_type()?.is_file() {
            ensure!(
                digest(&file.path())? == digest(&extracted.join(file.file_name()))?,
                "archive changed {:?}",
                file.file_name()
            );
        }
    }
    exercise(&extracted)?;
    crate::upgrade::previous::if_requested(root, &extracted)?;
    crate::engineering::desktop_host(root, &extracted)?;
    let sum = digest(&archive)?;
    let check = format!("{name}.sha256");
    fs::write(stage.join(&check), format!("{sum}  {name}\n"))?;
    fs::rename(archive, out.join(&name))?;
    fs::rename(stage.join(&check), out.join(check))?;
    eprintln!("verified extracted {name} and example calendar, sha256 {sum}");
    Ok(())
}
