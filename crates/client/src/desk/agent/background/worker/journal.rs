//! The private terminal RunUpdate has its own budget. All other state,
//! including the phase, dispatch marker and receipt ledger, keeps its limits.
use super::*;

// Worst case JSON escapes need six bytes per input byte. The remaining
// 16 KiB is more than enough for the two IDs, timestamp and fixed fields.
const MAX_RECORD: usize = 64 * 1024;

fn validate(update: &RunUpdate) -> Result<()> {
    let text = match update {
        RunUpdate::Finish { result, .. } => result,
        RunUpdate::Stop { reason, .. } => reason,
        _ => anyhow::bail!("只能暂存后台执行的结束记录"),
    };
    ensure!(
        !text.trim().is_empty() && !text.contains('\0') && text.len() <= MAX_RESULT,
        "后台执行结果无效或超过 {MAX_RESULT} 字节"
    );
    Ok(())
}

fn destination(paths: &WorkspacePaths, lock: &Path) -> Result<PathBuf> {
    ensure!(
        lock.parent() == Some(paths.state_dir().as_path()),
        "后台执行目录不符"
    );
    paths.prepare_state()?;
    Ok(lock.with_extension("result"))
}

pub(super) fn stage(paths: &WorkspacePaths, lock: &Path, update: &RunUpdate) -> Result<()> {
    validate(update)?;
    let file = destination(paths, lock)?;
    let bytes = serde_json::to_vec(update)?;
    ensure!(bytes.len() <= MAX_RECORD, "后台执行记录过大");
    let mut temp = tempfile::NamedTempFile::new_in(paths.state_dir())?;
    temp.write_all(&bytes)?;
    temp.as_file().sync_all()?;
    temp.persist_noclobber(file)
        .context("保存后台执行结果失败")?;
    File::open(paths.state_dir())?.sync_all()?;
    Ok(())
}

pub(super) fn load(paths: &WorkspacePaths, lock: &Path) -> Result<RunUpdate> {
    let file = read_private_file(&destination(paths, lock)?)?;
    let mut bytes = Vec::new();
    file.take(MAX_RECORD as u64 + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= MAX_RECORD, "后台执行记录过大");
    let update = serde_json::from_slice(&bytes).context("无法读取后台执行结果")?;
    validate(&update)?;
    Ok(update)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcbtodo_platform::private_file::check_private_file;

    fn finish(result: String) -> RunUpdate {
        RunUpdate::Finish {
            item: Id::from_u128(1),
            run: Id::from_u128(2),
            at: Utc::now(),
            success: true,
            result,
        }
    }

    #[test]
    fn complete_results_round_trip_including_worst_json_expansion() -> Result<()> {
        let home = tempfile::tempdir()?;
        let paths = WorkspacePaths::from_home(home.path().to_owned());
        paths.prepare_state()?;
        let lock = paths.state_dir().join("job.lock");
        let file = lock.with_extension("result");
        for body in [
            "字".repeat(1500),
            "a".repeat(8192),
            "汉字\"\n".repeat(1024),
            "\u{0001}".repeat(8192),
        ] {
            let update = finish(body);
            stage(&paths, &lock, &update)?;
            check_private_file(&file.metadata()?, &file)?;
            assert_eq!(load(&paths, &lock)?, update);
            assert!(paths.read_state_file(&file).is_err());
            assert!(paths.write_state_file(&lock, &[0; 4097]).is_err());
            fs::remove_file(&file)?;
        }
        Ok(())
    }

    #[test]
    fn a_second_writer_cannot_replace_a_previous_or_legacy_delivery() -> Result<()> {
        let home = tempfile::tempdir()?;
        let paths = WorkspacePaths::from_home(home.path().to_owned());
        let lock = paths.state_dir().join("job.lock");
        let old = finish("旧交付".into());
        let file = lock.with_extension("result");
        paths.write_state_file(&file, &serde_json::to_vec(&old)?)?;
        assert!(stage(&paths, &lock, &finish("新交付".into())).is_err());
        assert_eq!(load(&paths, &lock)?, old);
        Ok(())
    }

    #[test]
    fn invalid_or_oversized_files_are_never_accepted_as_results() -> Result<()> {
        let home = tempfile::tempdir()?;
        let paths = WorkspacePaths::from_home(home.path().to_owned());
        paths.prepare_state()?;
        let lock = paths.state_dir().join("job.lock");
        let file = lock.with_extension("result");
        let mut bytes = serde_json::to_vec(&finish("ok".into()))?;
        bytes.resize(65537, b' ');
        for bad in [
            bytes,
            b"{".to_vec(),
            serde_json::to_vec(&finish("a".repeat(8193)))?,
            serde_json::to_vec(&RunUpdate::Review {
                item: Id::from_u128(1),
                run: Id::from_u128(2),
                approve: true,
                feedback: String::new(),
            })?,
        ] {
            let mut staged = reserve(&file)?;
            staged.write_all(&bad)?;
            drop(staged);
            assert!(load(&paths, &lock).is_err());
            fs::remove_file(&file)?;
        }
        Ok(())
    }
}
