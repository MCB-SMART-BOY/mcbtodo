//! A per-turn, read-only view of the trusted root. Never bind the live Vault:
//! hiding .mcb with an overmount would still expose aliases and later renames.
use anyhow::{Context, Result, ensure};
use rustix::fs::{Dir, Mode, OFlags, ResolveFlags, openat2};
use std::{
    ffi::OsStr,
    fs::{self, File},
    io::{Read, Write},
    os::{
        fd::AsRawFd,
        unix::{
            ffi::OsStrExt,
            fs::{MetadataExt, OpenOptionsExt},
        },
    },
    path::Path,
};
use tempfile::TempDir;

pub(super) fn snapshot(base: &Path, root: &File) -> Result<TempDir> {
    let dir = tempfile::Builder::new().prefix(".work-").tempdir_in(base)?;
    Budget {
        entries: 4096,
        bytes: 64 * 1024 * 1024,
    }
    .copy(root, dir.path(), Path::new(""), 0)
    .context("无法准备只读 Vault 根目录，本轮未启动 Agent")?;
    Ok(dir)
}

// OpenCode discovers config and plugins in the project. Only the shared
// .agents/skills tree may cross the hidden-file boundary.
fn visible(parent: &Path, name: &OsStr) -> bool {
    if parent == Path::new(".agents") {
        return name == "skills";
    }
    if name.as_bytes().starts_with(b".") {
        return parent.as_os_str().is_empty() && name == ".agents";
    }
    !matches!(
        name.to_str(),
        Some("opencode.json" | "opencode.jsonc" | "node_modules")
    )
}

struct Budget {
    entries: usize,
    bytes: u64,
}

impl Budget {
    fn copy(&mut self, source: &File, output: &Path, parent: &Path, depth: usize) -> Result<()> {
        ensure!(depth <= 32, "Vault 普通目录超过 32 层");
        for entry in Dir::read_from(source)? {
            let entry = entry?;
            let name = OsStr::from_bytes(entry.file_name().to_bytes());
            if !visible(parent, name) {
                continue;
            }
            ensure!(self.entries > 0, "Vault 普通文件与目录超过 4096 项");
            self.entries -= 1;

            // Pin before opening for I/O, so even a replacement device or
            // FIFO cannot be opened. The source fd was checked at opt-in.
            let pin = File::from(
                openat2(
                    source,
                    name,
                    OFlags::PATH | OFlags::CLOEXEC,
                    Mode::empty(),
                    ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_XDEV,
                )
                .context("无法读取 Vault 项目，请检查符号链接和挂载点")?,
            );
            let meta = pin.metadata()?;
            ensure!(
                meta.is_dir() || meta.is_file() && meta.nlink() == 1,
                "Vault 含硬链接或特殊文件"
            );
            let child = File::open(format!("/proc/self/fd/{}", pin.as_raw_fd()))?;
            let path = output.join(name);
            if meta.is_dir() {
                fs::create_dir(&path)?;
                self.copy(&child, &path, &parent.join(name), depth + 1)?;
            } else {
                self.bytes = self
                    .bytes
                    .checked_sub(meta.len())
                    .context("Vault 普通文件合计超过 64 MiB")?;
                let mut data = Vec::new();
                child.take(meta.len() + 1).read_to_end(&mut data)?;
                ensure!(data.len() as u64 == meta.len(), "Vault 文件已变化，请重试");
                ensure!(!ticket(&data), "请将会话票据移到 Vault 以外");
                File::options()
                    .create_new(true)
                    .write(true)
                    .mode(0o600)
                    .open(path)?
                    .write_all(&data)?;
            }
            let now = pin.metadata()?;
            ensure!(
                (meta.ctime(), meta.ctime_nsec()) == (now.ctime(), now.ctime_nsec()),
                "Vault 内容已变化，请重试"
            );
        }
        Ok(())
    }
}

// A workspace session ticket has no fixed name. Use the same bounded shape
// check as the portable backup, before copying it into agent storage.
fn ticket(data: &[u8]) -> bool {
    data.len() <= 4096
        && serde_json::from_slice::<serde_json::Value>(data).is_ok_and(|value| {
            value["secret"].is_string()
                && ["id", "root", "epoch", "scope"]
                    .iter()
                    .all(|key| value[*key].is_string())
        })
}
