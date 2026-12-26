//! Share Desktop's device-local profile and startup preference. Photos are
//! preserved on text edits. Only explicit imports decode image content.
use super::*;
use mcbtodo_platform::WorkspacePaths;
use serde::{Deserialize, Serialize};
#[derive(Default, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Profile {
    display: String,
    role: String,
    bio: String,
    color: Option<usize>,
    photo: Vec<u8>,
}
#[derive(Debug, PartialEq, Eq, Default)]
pub(super) struct Prefs {
    profile: Profile,
    previous: Option<String>,
    invalid: bool,
    startup: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Edit {
    index: usize,
    value: String,
    previous: Option<String>,
}
fn path(desk: &Desk, startup: bool) -> Result<(WorkspacePaths, PathBuf)> {
    let paths = WorkspacePaths::discover()?;
    let cursor = &desk.view.cursor;
    let name = if startup {
        format!("desktop-account-start-{}.json", cursor.root)
    } else {
        format!(
            "desktop-profile-{}-{}-{}.json",
            cursor.root,
            cursor.epoch,
            desk.user_id()
        )
    };
    let file = paths.state_dir().join(name);
    Ok((paths, file))
}
fn read_file(desk: &Desk, startup: bool) -> Result<Option<String>> {
    let (paths, file) = path(desk, startup)?;
    if file.try_exists()? {
        Ok(Some(paths.read_state_file(&file)?))
    } else {
        Ok(None)
    }
}
pub(in crate::tui::desk) fn startup(ui: &mut Ui) -> Option<Action> {
    if !local_owner(&ui.desk) {
        return None;
    }
    let start = read_file(&ui.desk, true);
    if start
        .as_ref()
        .is_ok_and(|v| v.as_deref().is_none_or(|s| s == "false"))
    {
        return None;
    }
    let action = open(ui, 3);
    ui.accounts.starting = true;
    Some(action)
}
pub(super) fn read(desk: &Desk) -> Prefs {
    let startup = local_owner(desk)
        .then(|| read_file(desk, true).unwrap_or_else(|_| Some("invalid".into())))
        .flatten();
    let Ok(previous) = read_file(desk, false) else {
        return Prefs {
            invalid: true,
            startup,
            ..Default::default()
        };
    };
    let parsed = previous
        .as_ref()
        .map(|s| serde_json::from_str::<Profile>(s))
        .transpose();
    let invalid = parsed.is_err()
        || parsed.as_ref().is_ok_and(|v| {
            v.as_ref()
                .is_some_and(|p| p.photo.len() > 256 * 1024 || p.color.is_some_and(|n| n >= 8))
        });
    Prefs {
        previous,
        profile: parsed.ok().flatten().unwrap_or_default(),
        invalid,
        startup,
    }
}
impl Prefs {
    pub(super) fn display(&self) -> &str {
        &self.profile.display
    }
    pub(super) fn field(&self, n: usize) -> String {
        match n {
            0 => self.profile.display.clone(),
            1 => self.profile.role.clone(),
            2 => self.profile.bio.clone(),
            5 => {
                if self.profile.photo.is_empty() {
                    "未设置".into()
                } else {
                    format!("已载入 {} KiB", self.profile.photo.len().div_ceil(1024))
                }
            }
            3 if !self.profile.photo.is_empty() => "照片 · 保留原图".into(),
            3 => self
                .profile
                .color
                .map_or("自动".into(), |n| n.saturating_add(1).to_string()),
            _ => match self.startup.as_deref() {
                Some("true") => "开",
                None | Some("false") => "关",
                _ => "无法读取",
            }
            .into(),
        }
    }
    pub(super) fn edit(&self, index: usize, value: String) -> Result<Edit> {
        ensure!(!self.invalid || index == 4, "原资料无法读取，未覆盖");
        ensure!(
            index != 4
                || self
                    .startup
                    .as_deref()
                    .is_none_or(|s| matches!(s, "true" | "false")),
            "请先检查启动设置"
        );
        Ok(Edit {
            index,
            value,
            previous: if index == 4 {
                self.startup.clone()
            } else {
                self.previous.clone()
            },
        })
    }
}
pub(super) fn apply(desk: &Desk, edit: &Edit) -> Result<()> {
    let start = edit.index == 4;
    let (paths, file) = path(desk, start)?;
    let value = edit.value.trim();
    let bytes = if start {
        ensure!(local_owner(desk), "仅本机库主可调整");
        (edit.previous.as_deref() != Some("true"))
            .to_string()
            .into_bytes()
    } else {
        let mut profile: Profile = edit
            .previous
            .as_deref()
            .map(serde_json::from_str)
            .transpose()?
            .unwrap_or_default();
        ensure!(
            (edit.index == 5
                || (edit.index < 4 && value.chars().count() <= [32, 48, 120, 1][edit.index]))
                && !value.chars().any(char::is_control),
            "资料过长或含控制字符"
        );
        match edit.index {
            0 => profile.display = value.into(),
            1 => profile.role = value.into(),
            2 => profile.bio = value.into(),
            5 => {
                profile.photo = photo(std::path::Path::new(value))?;
                profile.color = None;
            }
            _ => {
                let tone = value.parse::<usize>().context("请输入 1 到 8")?;
                ensure!((1..=8).contains(&tone), "请输入 1 到 8");
                profile.color = Some(tone - 1);
                profile.photo.clear();
            }
        }
        serde_json::to_vec(&profile)?
    };
    paths.compare_write_state(&file, edit.previous.as_deref(), &bytes)?;
    Ok(())
}

fn photo(file: &std::path::Path) -> Result<Vec<u8>> {
    use std::io::{Cursor, Read};
    const LIMIT: u64 = 8 * 1024 * 1024;
    let meta = file.symlink_metadata()?;
    ensure!(
        meta.is_file() && meta.len() <= LIMIT,
        "请选择不超过 8 MB 的普通图片文件"
    );
    let mut input = Vec::new();
    std::fs::File::open(file)?
        .take(LIMIT + 1)
        .read_to_end(&mut input)?;
    ensure!(input.len() as u64 <= LIMIT, "图片太大");
    let mut reader = image::ImageReader::new(Cursor::new(input)).with_guessed_format()?;
    ensure!(
        matches!(
            reader.format(),
            Some(image::ImageFormat::Png | image::ImageFormat::Jpeg)
        ),
        "仅支持 PNG 或 JPEG 图片"
    );
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(6000);
    limits.max_image_height = Some(6000);
    limits.max_alloc = Some(96 * 1024 * 1024);
    reader.limits(limits);
    let resized = reader
        .decode()?
        .resize_to_fill(144, 144, image::imageops::FilterType::Triangle);
    let mut png = Cursor::new(Vec::new());
    resized
        .to_rgba8()
        .write_to(&mut png, image::ImageFormat::Png)?;
    Ok(png.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn avatar_import_checks_content_and_matches_desktop_size() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let f = dir.path().join("avatar.png");
        std::fs::write(&f, b"invalid")?;
        assert!(photo(&f).is_err());
        image::RgbImage::new(32, 78).save(&f)?;
        let data = photo(&f)?;
        assert!(data.len() <= 256 * 1024);
        let image = image::load_from_memory_with_format(&data, image::ImageFormat::Png)?;
        assert_eq!((image.width(), image.height()), (144, 144));
        Ok(())
    }
}
