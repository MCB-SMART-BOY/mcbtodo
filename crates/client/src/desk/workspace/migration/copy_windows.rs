//! Cold copy of a stopped NTFS workspace. OwnerLock pins the private
//! control directory. Drafts outside it may have ordinary user ACLs.
use super::*;
use mcbtodo_platform::private_file::{
    create_private_dir, directory_id, file_id, handle_id, private_directory, read_regular_file,
};
use std::{fs::OpenOptions, os::windows::fs::OpenOptionsExt};

pub(super) fn workspace(from: &Path, to: &Path) -> Result<()> {
    let volume = directory_id(from)?.0;
    copy_dir(from, to, volume, false, 0)
        .context("无法创建旧库冷备份，请检查本地 NTFS 目录、空间、权限和文件类型")
}

fn pin_directory(path: &Path, private: bool) -> Result<File> {
    if private {
        return private_directory(path);
    }
    // Pin ordinary directories without granting delete sharing. The
    // platform's directory_id checks disk type and rejects reparse points.
    const LIST_DIRECTORY: u32 = 1;
    const SHARE_READ_WRITE: u32 = 3;
    const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const BACKUP_SEMANTICS: u32 = 0x0200_0000;
    let handle = OpenOptions::new()
        .access_mode(LIST_DIRECTORY)
        .share_mode(SHARE_READ_WRITE)
        .custom_flags(OPEN_REPARSE_POINT | BACKUP_SEMANTICS)
        .open(path)?;
    ensure!(handle.metadata()?.is_dir(), "目录已变化");
    Ok(handle)
}

fn copy_dir(from: &Path, to: &Path, volume: u64, private: bool, depth: usize) -> Result<()> {
    ensure!(depth <= 128, "工作区目录嵌套过深");
    let source = pin_directory(from, private)?;
    let id = directory_id(from)?;
    ensure!(id.0 == volume, "不能跨卷复制工作区");
    let stamp = source.metadata()?.modified()?;
    create_private_dir(to)?;
    let _dest = private_directory(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let name = entry.file_name();
        let text = name.to_str().context("工作区文件名无效")?;
        ensure!(
            !text.contains(':') && !text.ends_with(['.', ' ']),
            "工作区文件名不明确"
        );
        let input = entry.path();
        let output = to.join(&name);
        let kind = entry.file_type()?;
        if kind.is_dir() {
            let control = private || (depth == 0 && text.eq_ignore_ascii_case(".mcb"));
            copy_dir(&input, &output, volume, control, depth + 1)?;
        } else {
            ensure!(kind.is_file(), "请移出链接和特殊文件后重试");
            let mut file = if private {
                read_private_file(&input)?
            } else {
                read_regular_file(&input)?
            };
            let original = handle_id(&file)?;
            ensure!(original.0 == volume, "不能跨卷复制工作区");
            let before = file.metadata()?;
            // The active owner's byte-range lock belongs to this process.
            // The core acquires a fresh lock on the copy.
            if private && depth == 1 && text.eq_ignore_ascii_case("owner.lock") {
                ensure!(before.len() == 0, "工作区锁文件无效");
                continue;
            }
            let mut out = File::create_new(&output)?;
            let copied = io::copy(&mut (&mut file).take(before.len()), &mut out)?;
            out.sync_all()?;
            let after = file.metadata()?;
            ensure!(
                copied == before.len()
                    && before.len() == after.len()
                    && before.modified()? == after.modified()?
                    && file_id(&input)? == original
                    && handle_id(&out)? == handle_id(&read_private_file(&output)?)?,
                "备份期间文件发生变化，请停止所有写入后重试"
            );
        }
    }
    ensure!(
        id == directory_id(from)? && stamp == source.metadata()?.modified()?,
        "备份期间目录发生变化，请停止所有写入后重试"
    );
    Ok(())
}
