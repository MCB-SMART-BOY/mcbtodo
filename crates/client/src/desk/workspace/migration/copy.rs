//! Copy a stopped workspace without opening the original database. The
//! caller holds its owner lock and the raw copy stays private and temporary
//! until the core has verified it as the input of a full offline upgrade.
use super::*;
use mcbtodo_platform::private_file::owned_private;
use rustix::fs::{self as sys, AtFlags, Dir, FileType, Mode, OFlags};
use std::{
    ffi::OsStr,
    fs::{DirBuilder, Metadata, OpenOptions},
    os::unix::{
        ffi::OsStrExt,
        fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    },
};

const READ: OFlags = OFlags::RDONLY
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC)
    .union(OFlags::NONBLOCK);

pub(super) fn workspace(from: &Path, to: &Path) -> Result<()> {
    let root = File::from(sys::open(from, READ | OFlags::DIRECTORY, Mode::empty())?);
    copy(root, to, false, 0).context("无法创建旧库冷备份，请检查空间、权限和文件类型")
}

fn stamp(m: &Metadata) -> (u64, u64, u64, [i64; 4]) {
    (
        m.dev(),
        m.ino(),
        m.len(),
        [m.mtime(), m.mtime_nsec(), m.ctime(), m.ctime_nsec()],
    )
}

fn copy(mut source: File, to: &Path, private: bool, depth: usize) -> Result<()> {
    ensure!(depth <= 128, "工作区目录嵌套过深");
    let before = source.metadata()?;
    ensure!(!private || owned_private(&before), "旧库控制文件权限不安全");
    if before.is_dir() {
        DirBuilder::new().mode(0o700).create(to)?;
        for entry in Dir::read_from(&source)? {
            let entry = entry?;
            let name = OsStr::from_bytes(entry.file_name().to_bytes());
            if name == "." || name == ".." {
                continue;
            }
            let stat = sys::statat(&source, name, AtFlags::SYMLINK_NOFOLLOW)?;
            let kind = FileType::from_raw_mode(stat.st_mode);
            ensure!(
                kind.is_file() || kind.is_dir(),
                "请移出链接和特殊文件后重试"
            );
            let input = File::from(sys::openat(&source, name, READ, Mode::empty())?);
            let meta = input.metadata()?;
            ensure!(
                meta.dev() == before.dev() && meta.ino() == stat.st_ino,
                "不能跨挂载点或复制已变化的目录"
            );
            copy(
                input,
                &to.join(name),
                private || (depth == 0 && name == ".mcb"),
                depth + 1,
            )?;
        }
        File::open(to)?.sync_all()?;
    } else {
        ensure!(
            before.is_file() && before.nlink() == 1,
            "请移出硬链接和特殊文件后重试"
        );
        let mut output = OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(to)?;
        let copied = io::copy(&mut (&mut source).take(before.len()), &mut output)?;
        ensure!(copied == before.len(), "文件复制不完整");
        output.sync_all()?;
    }
    ensure!(
        stamp(&before) == stamp(&source.metadata()?),
        "备份期间文件发生变化，请停止所有写入后重试"
    );
    Ok(())
}
