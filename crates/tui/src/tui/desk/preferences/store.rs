//! The storage contract is shared with Desktop's appearance/preferences.
//! Validate both formats before editing. The SDK compares the complete
//! observed file, including the calendar fields, at publication.
use super::{Desk, Level};
use anyhow::{Context, Result, ensure};
use mcbtodo_client::preferences::Preference;
use mcbtodo_domain::{Id, workspace::Scope};
use mcbtodo_platform::WorkspacePaths;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};

const DEVICE: Preference = Preference::Device("desktop-preferences");
const FIELDS: [&str; 3] = ["ctrl_enter", "expand_tools", "show_context"];
const FRESH: &str = "appearance=system\nctrl_enter=false\nexpand_tools=false\nshow_context=true\nweek_hours=standard\n";
pub(super) const DEFAULT: [bool; 3] = [false, false, true];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Identity {
    pub root: Id,
    pub epoch: Id,
    pub user: Id,
    pub scope: Id,
    pub chat: Id,
    pub session: Option<Id>,
    pub owner: bool,
}

impl Identity {
    pub(super) fn of(desk: &Desk) -> Self {
        Self {
            root: desk.view.cursor.root,
            epoch: desk.view.cursor.epoch,
            user: desk.user_id(),
            scope: desk.scope,
            chat: desk.conversation_id(),
            session: desk.session_id(),
            owner: desk.is_owner(),
        }
    }
}

// Only the containment tree contributes inherited settings. The set of
// visible ancestors may end before the workspace root for a member.
fn ancestry(scopes: &[Scope], scope: Id) -> Result<Vec<&Scope>> {
    let tree: HashMap<_, _> = scopes.iter().map(|s| (s.id, s)).collect();
    let mut path = vec![];
    let mut seen = HashSet::new();
    let mut at = Some(scope);
    while let Some(s) = at.and_then(|id| tree.get(&id).copied()) {
        ensure!(seen.insert(s.id), "范围归属存在循环");
        if s.id != scope {
            path.push(s);
        }
        at = s.home;
    }
    path.reverse();
    Ok(path)
}

struct Device {
    raw: Option<String>,
    light: Option<bool>,
    values: [bool; 3],
}

impl Device {
    fn parse(raw: Option<String>) -> Result<Self> {
        let mut lines = raw.as_deref().unwrap_or(FRESH).lines();
        let light = match lines.next() {
            Some("appearance=dark") => Some(false),
            Some("appearance=light") => Some(true),
            Some("appearance=system") => None,
            _ => anyhow::bail!("外观格式异常"),
        };
        let mut values = DEFAULT;
        for (field, value) in FIELDS.into_iter().zip(&mut values) {
            let (key, text) = lines
                .next()
                .and_then(|line| line.split_once('='))
                .context("设备偏好缺少字段")?;
            ensure!(key == field, "设备偏好字段已变化");
            *value = text.parse()?;
        }
        // Older desktops omit week_hours for the eight-hour scale.
        if let Some(scale) = lines.next() {
            let value = scale.strip_prefix("week_hours=").context("未知设备偏好")?;
            ensure!(
                value == "standard" || matches!(value.parse::<u8>(), Ok(6 | 7 | 8 | 10 | 12)),
                "周历比例格式异常"
            );
        }
        ensure!(lines.next().is_none(), "未知设备偏好");
        Ok(Self { raw, light, values })
    }

    fn change(&mut self, paths: &WorkspacePaths, row: usize, forward: bool) -> Result<()> {
        let line = if row == 0 {
            let mode = match (self.light, forward) {
                (None, true) | (Some(true), false) => "dark",
                (Some(false), true) | (None, false) => "light",
                _ => "system",
            };
            format!("appearance={mode}")
        } else {
            format!("{}={}", FIELDS[row - 1], !self.values[row - 1])
        };
        let mut raw = String::new();
        for (index, original) in self
            .raw
            .as_deref()
            .unwrap_or(FRESH)
            .split_inclusive('\n')
            .enumerate()
        {
            if index == row {
                raw.push_str(&line);
                raw.push_str(&original[original.trim_end_matches(['\r', '\n']).len()..]);
            } else {
                raw.push_str(original);
            }
        }
        let next = Device::parse(Some(raw))?;
        DEVICE.save(paths, self.raw.as_deref(), next.raw.as_deref().unwrap())?;
        *self = next;
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Hours {
    start: u32,
    end: u32,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Patch {
    ctrl_enter: Option<bool>,
    expand_tools: Option<bool>,
    show_context: Option<bool>,
    schedule_hours: Option<Hours>,
}

struct Layer {
    level: Level,
    key: Preference,
    name: String,
    raw: Option<String>,
    values: [Option<bool>; 3],
}

impl Layer {
    fn read(paths: &WorkspacePaths, level: Level, key: Preference, name: String) -> Result<Self> {
        let raw = key.read(paths)?;
        let patch: Patch = raw
            .as_deref()
            .map(serde_json::from_str)
            .transpose()?
            .unwrap_or_default();
        ensure!(
            patch
                .schedule_hours
                .is_none_or(|h| h.start < h.end && h.end <= 1440),
            "排期时段无效"
        );
        Ok(Self {
            level,
            key,
            name,
            raw,
            values: [patch.ctrl_enter, patch.expand_tools, patch.show_context],
        })
    }

    fn save(&mut self, paths: &WorkspacePaths, index: usize, value: Option<bool>) -> Result<()> {
        if self.values[index] == value {
            return Ok(());
        }
        // Preserve the independent schedule_hours object, including its
        // absence. Never write a reconstructed or default schedule.
        let mut doc: serde_json::Map<String, serde_json::Value> = self
            .raw
            .as_deref()
            .map(serde_json::from_str)
            .transpose()?
            .unwrap_or_default();
        doc.insert(FIELDS[index].into(), serde_json::to_value(value)?);
        let raw = serde_json::to_string(&doc)?;
        self.key.save(paths, self.raw.as_deref(), &raw)?;
        self.raw = Some(raw);
        self.values[index] = value;
        Ok(())
    }
}

fn layers(paths: &WorkspacePaths, id: Identity, scopes: &[Scope]) -> Result<Vec<Layer>> {
    if id.user.is_nil() {
        return Ok(vec![]);
    }
    let Identity {
        root,
        epoch,
        user,
        scope,
        chat,
        ..
    } = id;
    let mut chain = vec![];
    let mut add = |level: Level, key, name: Option<String>| -> Result<()> {
        chain.push(Layer::read(
            paths,
            level,
            key,
            name.unwrap_or_else(|| level.name().into()),
        )?);
        Ok(())
    };
    add(Level::User, Preference::User { root, user }, None)?;
    add(Level::Vault, Preference::Vault { root, epoch, user }, None)?;
    for parent in ancestry(scopes, scope)? {
        add(
            Level::Scope,
            Preference::Scope {
                root,
                epoch,
                user,
                scope: parent.id,
            },
            Some(format!(
                "上级范围 · {}",
                crate::tui::daily::escaped(&parent.name)
            )),
        )?;
    }
    add(
        Level::Scope,
        Preference::Scope {
            root,
            epoch,
            user,
            scope,
        },
        None,
    )?;
    add(
        Level::Chat,
        Preference::Chat {
            root,
            epoch,
            user,
            scope,
            chat,
        },
        None,
    )?;
    Ok(chain)
}

pub(super) struct Store {
    paths: WorkspacePaths,
    id: Identity,
    device: Result<Device>,
    chain: Result<Vec<Layer>>,
}

impl Store {
    pub(super) fn load(desk: &Desk) -> Result<Self> {
        let paths = WorkspacePaths::discover()?;
        Ok(Self::read(paths, Identity::of(desk), &desk.scopes))
    }

    pub(super) fn read(paths: WorkspacePaths, id: Identity, scopes: &[Scope]) -> Self {
        let device = if id.user.is_nil() {
            Device::parse(None)
        } else {
            DEVICE.read(&paths).and_then(Device::parse)
        };
        let chain = layers(&paths, id, scopes);
        Self {
            paths,
            id,
            device,
            chain,
        }
    }

    pub(super) fn warning(&self) -> Option<&'static str> {
        match (self.device.is_err(), self.chain.is_err()) {
            (true, true) => Some("无法读取本机设置，暂用默认值，原文件保留"),
            (true, false) => Some("设备偏好异常，暂用默认设备值，原文件保留"),
            (false, true) => Some("分层偏好异常，暂用设备设置，原文件保留"),
            _ => None,
        }
    }

    pub(super) fn device_loaded(&self) -> bool {
        self.device.is_ok()
    }

    pub(super) fn light(&self) -> Option<bool> {
        self.device.as_ref().ok()?.light
    }

    pub(super) fn resolve(&self, level: Level) -> ([bool; 3], [&str; 3]) {
        let mut values = self.device.as_ref().map_or(DEFAULT, |device| device.values);
        let mut sources = ["设备"; 3];
        if let Ok(chain) = &self.chain {
            for layer in chain.iter().take_while(|p| p.level <= level) {
                for (index, value) in layer.values.iter().enumerate() {
                    if let Some(v) = value {
                        values[index] = *v;
                        sources[index] = &layer.name;
                    }
                }
            }
        }
        (values, sources)
    }

    pub(super) fn edit(
        &mut self,
        id: Identity,
        scopes: &[Scope],
        level: Level,
        row: usize,
        forward: bool,
        clear: bool,
    ) -> Result<()> {
        ensure!(
            id == self.id && !id.user.is_nil(),
            "账号、范围或会话已变化，请重读"
        );
        ensure!(row <= FIELDS.len(), "请选择有效偏好");
        if level == Level::Device {
            ensure!(id.owner, "仅库主可修改设备默认值，请选个人层级");
            ensure!(!clear, "设备为默认层，请直接选择值");
            return self
                .device
                .as_mut()
                .ok()
                .context("设备设置无法读取")?
                .change(&self.paths, row, forward);
        }
        ensure!((1..=3).contains(&row), "外观只能在设备层修改");
        let index = row - 1;
        let next = (!clear).then(|| !self.resolve(level).0[index]);
        let layers = self.chain.as_mut().ok().context("分层设置无法读取")?;
        let expected = ancestry(scopes, id.scope)?;
        let stored = layers.iter().filter_map(|layer| match layer.key {
            Preference::Scope { scope, .. } if scope != id.scope => Some(scope),
            _ => None,
        });
        ensure!(
            stored.eq(expected.iter().map(|s| s.id)),
            "范围归属已变化，请重读"
        );
        layers
            .iter_mut()
            .rev()
            .find(|p| p.level == level)
            .context("当前层级不可用")?
            .save(&self.paths, index, next)
    }
}
