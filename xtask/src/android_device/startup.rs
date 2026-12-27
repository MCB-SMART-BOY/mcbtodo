//! Confirm launcher stability on the empty AVD before installing GPUI.
//! Resolve focus on the disposable device without dismissing foreign dialogs.
mod home;

use super::*;

// Counts and fixed labels only. Never persist UI text, attributes, the XML,
// a screenshot of a review dialog, or raw window/activity dumps.
fn owner(package: &str) -> &'static str {
    match package {
        PACKAGE => "production",
        "com.google.android.gms"
        | "com.google.android.gms.persistent"
        | "com.google.android.gms.unstable" => "play-services",
        "com.android.vending" => "play-store",
        "com.google.android.setupwizard" | "com.android.provision" => "setup",
        "com.android.launcher3" | "com.google.android.apps.nexuslauncher" => "launcher",
        "com.android.inputmethod.latin" | "com.google.android.inputmethod.latin" => "ime",
        "com.android.documentsui" | "com.google.android.documentsui" => "picker",
        "com.android.permissioncontroller" | "com.google.android.permissioncontroller" => {
            "permission"
        }
        "android" | "com.android.systemui" => "system",
        "" => "unknown",
        _ => "other",
    }
}

// The resumed Activity alone does not identify a focused permission prompt
// or a secure dialog. Match flags to this exact window, never to a neighbor.
fn focus_window(dump: &str) -> Option<&str> {
    let mut records = dump
        .lines()
        .filter_map(|line| line.trim().strip_prefix("mCurrentFocus="));
    let focus = records.next()?.strip_prefix("Window{")?.strip_suffix('}')?;
    records.next().is_none().then_some(focus)
}

fn window_summary(dump: &str) -> String {
    let Some(focus) = focus_window(dump) else {
        return "focus=unknown secure=unknown".into();
    };
    let label = focus.split_once(" u0 ").map_or("", |(_, s)| s);
    let (name, kind) = match label.split_once(": ") {
        Some(("Application Error", name)) => (name, "crash"),
        Some(("Application Not Responding", name)) => (name, "anr"),
        _ => (label, "none"),
    };
    let subject = match (kind, name) {
        ("none", "DeprecatedAbiDialog") => "abi-warning",
        ("none", "DeprecatedTargetSdkVersionDialog") => "target-warning",
        ("none", "UnsupportedCompileSdkDialog") => "compile-warning",
        ("none", "UnsupportedDisplaySizeDialog") => "display-warning",
        ("anr" | "crash", "system" | "system_server") => "system",
        _ => owner(name.split(['/', ':', ' ']).next().unwrap_or("")),
    };
    let secure = window_security(dump, focus);
    if kind == "none" {
        format!("focus={subject} secure={secure}")
    } else {
        format!("focus={kind} subject={subject} secure={secure}")
    }
}

fn window_security(dump: &str, focus: &str) -> &'static str {
    let header = format!("Window{{{focus}}}:");
    let mut lines = dump.lines().map(str::trim);
    let flags = if lines.any(|l| l.starts_with("Window #") && l.ends_with(&header)) {
        lines
            .take_while(|l| !l.starts_with("Window #"))
            .find_map(|line| line.strip_prefix("fl="))
    } else {
        None
    };
    match flags {
        Some(line)
            if line
                .split_whitespace()
                .any(|f| matches!(f, "SECURE" | "FLAG_SECURE")) =>
        {
            "yes"
        }
        Some(line) if line.starts_with("0x") => "unknown",
        Some(_) => "no",
        None => "unknown",
    }
}

fn launcher_focus<'a>(home: &str, activities: &str, windows: &'a str) -> Option<(u32, &'a str)> {
    let ours = |component: &str| {
        component
            .split_once('/')
            .is_some_and(|(pkg, activity)| pkg == home && !activity.is_empty())
    };
    let (component, task) = resumed(activities).ok()?;
    let focus = focus_window(windows)?;
    let (_, name) = focus.split_once(" u0 ")?;
    (ours(component) && ours(name)).then_some((task, focus))
}

impl Phone<'_> {
    pub(super) fn launcher(&self) -> Result<String> {
        let home = self.shell(&[
            "cmd",
            "package",
            "resolve-activity",
            "--brief",
            "-a",
            "android.intent.action.MAIN",
            "-c",
            "android.intent.category.HOME",
        ])?;
        let launcher = home
            .lines()
            .last()
            .and_then(|s| s.split_once('/'))
            .map(|s| s.0)
            .filter(|p| !p.is_empty() && *p != PACKAGE)
            .context("no Android launcher")?;
        Ok(launcher.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_the_resolved_home_can_finish_initialization() {
        let active = "topResumedActivity=ActivityRecord{123 u0 home/.Main t7}";
        let window = "mCurrentFocus=Window{123 u0 home/.Main}";
        assert_eq!(
            launcher_focus("home", active, window),
            Some((7, "123 u0 home/.Main"))
        );
        for other in [
            "home.other/.Main",
            "Application Error: home",
            "other/.Main",
            "home/",
        ] {
            let foreign = window.replace("home/.Main", other);
            assert!(launcher_focus("home", active, &foreign).is_none());
        }
        assert!(launcher_focus("home", &active.replace("home/", "other/"), window).is_none());
        assert!(launcher_focus("home", active, "mCurrentFocus=null").is_none());
    }

    #[test]
    fn window_diagnostics_do_not_expose_titles() {
        for (title, expected) in [
            (
                format!("Application Error: {PACKAGE}:NEVER-LOG"),
                "crash subject=production",
            ),
            (
                "Application Not Responding: com.google.android.gms.persistent".into(),
                "anr subject=play-services",
            ),
            ("Application Error: NEVER-LOG".into(), "crash subject=other"),
            (
                "Application Not Responding: system".into(),
                "anr subject=system",
            ),
            ("DeprecatedAbiDialog".into(), "abi-warning"),
            ("DeprecatedTargetSdkVersionDialog".into(), "target-warning"),
            ("UnsupportedCompileSdkDialog".into(), "compile-warning"),
            ("UnsupportedDisplaySizeDialog".into(), "display-warning"),
            ("DeprecatedAbiDialog NEVER-LOG".into(), "other"),
            ("NEVER-LOG".into(), "other"),
        ] {
            let dump = format!("mCurrentFocus=Window{{abc u0 {title}}}");
            assert_eq!(
                window_summary(&dump),
                format!("focus={expected} secure=unknown")
            );
        }
    }

    #[test]
    fn only_the_focused_window_determines_security() {
        let window = |pkg: &str, flags: &str| {
            format!(
                "Window #0 Window{{123 u0 {pkg}/NEVER-LOG}}:\n fl={flags}\nWindow #1 Window{{456 u0 unrelated}}:\n fl=SECURE\nmCurrentFocus=Window{{123 u0 {pkg}/NEVER-LOG}}\n"
            )
        };
        assert_eq!(
            window_summary(&window(PACKAGE, "SECURE DIM_BEHIND")),
            "focus=production secure=yes"
        );
        assert_eq!(
            window_summary(&window("android", "DIM_BEHIND")),
            "focus=system secure=no"
        );
        assert_eq!(
            window_summary(&window("com.google.android.documentsui", "DIM_BEHIND")),
            "focus=picker secure=no"
        );
        assert_eq!(
            window_summary(&window("com.android.permissioncontroller", "SECURE")),
            "focus=permission secure=yes"
        );
        assert_eq!(
            window_summary("mCurrentFocus=null"),
            "focus=unknown secure=unknown"
        );
    }
}
