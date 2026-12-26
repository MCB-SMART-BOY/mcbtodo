//! Keep the two desktop formats independent. Validate the complete document
//! before changing a field, and compare the original bytes at publication.
use super::*;
use anyhow::{Context, Result, ensure};
use mcbtodo_client::preferences::Preference;
use mcbtodo_platform::WorkspacePaths;
use serde::{Deserialize, Serialize};

const DEVICE: Preference = Preference::Device("desktop-preferences");
const FRESH: &str = "appearance=system\nctrl_enter=false\nexpand_tools=false\nshow_context=true\n";

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Vault {
    ctrl_enter: Option<bool>,
    expand_tools: Option<bool>,
    show_context: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    schedule_hours: Option<Hours>,
}

fn vault(desk: &Desk) -> Preference {
    let cursor = &desk.view.cursor;
    Preference::Vault {
        root: cursor.root,
        epoch: cursor.epoch,
        user: desk.user_id(),
    }
}

fn device(text: &str) -> Result<usize> {
    let mut lines = text.lines();
    ensure!(
        matches!(
            lines.next(),
            Some("appearance=system" | "appearance=dark" | "appearance=light")
        ),
        "外观设置格式异常"
    );
    for key in ["ctrl_enter=", "expand_tools=", "show_context="] {
        ensure!(
            matches!(
                lines.next().and_then(|s| s.strip_prefix(key)),
                Some("true" | "false")
            ),
            "桌面选项格式异常"
        );
    }
    let value = match lines.next() {
        None => 8, // Older versions omitted the field at this scale.
        Some("week_hours=standard") => 0,
        Some(other) => other
            .strip_prefix("week_hours=")
            .and_then(|s| s.parse::<u16>().ok())
            .filter(|h| *h > 0)
            .context("周历比例格式异常")?,
    };
    ensure!(lines.next().is_none(), "桌面选项格式已变");
    ZOOMS
        .iter()
        .position(|&v| v == value)
        .context("未知周历比例")
}

struct Document<T> {
    raw: Option<String>,
    value: T,
}

pub(super) struct Store {
    paths: WorkspacePaths,
    key: Preference,
    vault: Result<Document<Vault>>,
    device: Result<Document<usize>>,
}

impl Store {
    pub(super) fn open(desk: &Desk) -> Result<Self> {
        let paths = WorkspacePaths::discover()?;
        Ok(Self::read(paths, desk))
    }
    pub(super) fn read(paths: WorkspacePaths, desk: &Desk) -> Self {
        let key = vault(desk);
        let vault = key.read(&paths).and_then(|raw| {
            let value: Vault = raw
                .as_deref()
                .map(serde_json::from_str)
                .transpose()?
                .unwrap_or_default();
            ensure!(
                value.schedule_hours.is_none_or(Hours::valid),
                "偏好时段无效"
            );
            Ok(Document { value, raw })
        });
        let device = DEVICE.read(&paths).and_then(|raw| {
            let value = raw.as_deref().map(device).transpose()?.unwrap_or_default();
            Ok(Document { value, raw })
        });
        Self {
            paths,
            key,
            vault,
            device,
        }
    }
    pub(super) fn values(&self) -> Values {
        let hours = self
            .vault
            .as_ref()
            .ok()
            .and_then(|doc| doc.value.schedule_hours)
            .unwrap_or_default();
        let zoom = self.device.as_ref().map_or(0, |doc| doc.value);
        Values { hours, zoom }
    }
    pub(super) fn warning(&self) -> Option<String> {
        if self.vault.is_err() {
            return Some("工作区偏好读取失败，时段暂用默认值，原文件保留".into());
        }
        self.device
            .is_err()
            .then(|| "设备偏好读取失败，周历暂用标准，原文件保留".into())
    }
    fn hours(&mut self, hours: Hours) -> Result<()> {
        ensure!(hours.valid(), "结束时间应晚于开始时间");
        let doc = self
            .vault
            .as_mut()
            .ok()
            .context("工作区偏好格式异常，未覆盖")?;
        let updated = Vault {
            schedule_hours: (hours != Hours::default()).then_some(hours),
            ..doc.value
        };
        let raw = serde_json::to_string(&updated)?;
        self.key.save(&self.paths, doc.raw.as_deref(), &raw)?;
        *doc = Document {
            value: updated,
            raw: Some(raw),
        };
        Ok(())
    }
    fn zoom(&mut self, zoom: usize) -> Result<()> {
        let doc = self
            .device
            .as_mut()
            .ok()
            .context("设备偏好格式异常，未覆盖")?;
        let mut raw = doc
            .raw
            .as_deref()
            .unwrap_or(FRESH)
            .lines()
            .take(4)
            .map(|s| format!("{s}\n"))
            .collect::<String>();
        match ZOOMS[zoom] {
            0 => raw.push_str("week_hours=standard\n"),
            8 => {}
            n => raw.push_str(&format!("week_hours={n}\n")),
        }
        DEVICE.save(&self.paths, doc.raw.as_deref(), &raw)?;
        *doc = Document {
            value: zoom,
            raw: Some(raw),
        };
        Ok(())
    }
    pub(super) fn save(&mut self, desk: &Desk, values: Values) -> Result<()> {
        ensure!(self.key == vault(desk), "工作区或账号已变，请重新打开");
        let current = self.values();
        let edited = current.hours != values.hours;
        if !edited
            && current.zoom == values.zoom
            && let Some(warning) = self.warning()
        {
            anyhow::bail!(warning);
        }
        if edited {
            self.hours(values.hours).context("时段未保存，按 r 重读")?;
        }
        if current.zoom != values.zoom {
            self.zoom(values.zoom).context(if edited {
                "已保存时段，比例未保存，按 r 重读"
            } else {
                "比例未保存，按 r 重读"
            })?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
