//! Cold copy of a stopped NTFS workspace. OwnerLock pins the private
//! control directory. Drafts outside it may have ordinary user ACLs.
use super::*;
use mcbtodo_platform::private_file::{
    create_private_dir, directory_handle_id, directory_id, file_id, handle_id, pin_local_directory,
    private_directory, read_regular_file,
};

pub(super) fn workspace(from: &Path, to: &Path) -> Result<()> {
    let volume = directory_id(from)?.0;
    copy_dir(from, to, volume, false, 0)
        .context("无法创建旧库冷备份，请检查本地 NTFS 目录、空间、权限和文件类型")
}

fn copy_dir(from: &Path, to: &Path, volume: u64, private: bool, depth: usize) -> Result<()> {
    ensure!(depth <= 128, "工作区目录嵌套过深");
    let source = pin_local_directory(from, private)?;
    let id = directory_handle_id(&source)?;
    ensure!(
        id.0 == volume && id == directory_id(from)?,
        "工作区目录已变化或跨卷"
    );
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
            let mut out = File::create_new(&output)?;
            // The core only opens existing locks on upgrade sources.
            // Give the cold copy an independent empty file without reading
            // the original owner's locked byte range.
            let copied = if private && depth == 1 && text.eq_ignore_ascii_case("owner.lock") {
                ensure!(before.len() == 0, "工作区锁文件无效");
                0
            } else {
                io::copy(&mut (&mut file).take(before.len()), &mut out)?
            };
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
