//! Shared startup checks for the two historical Android identities.
//! Resolve focus on the disposable device without dismissing foreign dialogs.
use super::*;
use preview::ID;

// Counts and fixed labels only. Never persist UI text, attributes, the XML,
// a screenshot of a review dialog, or raw window/activity dumps.
fn owner(package: &str) -> &'static str {
    match package {
        ID => "preview",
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

fn ui_summary(xml: &str, target: App) -> String {
    let (mut total, mut app, mut editors, mut dialog, mut picker, mut foreign) = (0, 0, 0, 0, 0, 0);
    let (mut base, mut preview, mut title, mut blocked, mut rows) = (0, 0, 0, 0, 0);
    let (mut source, mut alert, mut aerr) = ("none", "none", "none");
    for n in nodes(xml) {
        total += 1;
        let package = attr(n, "package").unwrap_or("");
        let who = owner(package);
        source = if source == "none" || source == who {
            who
        } else {
            "mixed"
        };
        match who {
            _ if package == target.package() => app += 1,
            "picker" => picker += 1,
            _ => foreign += 1,
        }
        let id = attr(n, "resource-id").unwrap_or("");
        let marker = match id {
            "android:id/alertTitle" => Some("title"),
            "android:id/message" => Some("message"),
            "android:id/button1" | "android:id/button2" | "android:id/button3" => Some("button"),
            _ => None,
        };
        if let Some(label) = marker {
            dialog += 1;
            alert = if dialog == 1 { label } else { "multiple" };
        }
        // Framework close/report actions occur in both layouts. Only use
        // layout-specific actions to distinguish an ANR from an app error.
        if package == "android" {
            let layout = match id {
                "android:id/aerr_wait" => "anr",
                "android:id/aerr_restart" | "android:id/aerr_mute" | "android:id/aerr_app_info" => {
                    "crash"
                }
                "android:id/aerr_close" | "android:id/aerr_report" => "shared",
                _ => continue,
            };
            aerr = match (aerr, layout) {
                ("none" | "shared", _) => layout,
                (_, "shared") => aerr,
                (a, b) if a == b => a,
                _ => "mixed",
            };
        }
        if package != target.package() {
            continue;
        }
        if attr(n, "class") == Some("android.widget.EditText") {
            editors += 1;
        }
        if let Some((prefix, suffix)) = id.split_once(":id/") {
            match prefix {
                PACKAGE => base += 1,
                ID => preview += 1,
                _ => continue,
            }
            if suffix == "title" {
                title += 1;
                if attr(n, "enabled") != Some("true") || attr(n, "clickable") != Some("true") {
                    blocked += 1;
                }
            }
            if suffix == "item_title" {
                rows += 1;
            }
        }
    }
    format!(
        "nodes={total} app={app} edits={editors} base_ids={base} preview_ids={preview} titles={title} blocked={blocked} rows={rows} dialog_nodes={dialog} picker={picker} other={foreign} ui={source} alert={alert} aerr={aerr}"
    )
}

// The resumed Activity alone does not identify a focused permission prompt
// or a secure dialog. Match flags to this exact window, never to a neighbor.
fn focus_window(dump: &str) -> Option<&str> {
    dump.lines()
        .find_map(|line| line.trim().strip_prefix("mCurrentFocus=Window{"))
        .and_then(|v| v.split_once('}'))
        .map(|p| p.0)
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
    let header = format!("Window{{{focus}}}:");
    let mut lines = dump.lines().map(str::trim);
    let flags = if lines.any(|l| l.starts_with("Window #") && l.ends_with(&header)) {
        lines
            .take_while(|l| !l.starts_with("Window #"))
            .find_map(|line| line.strip_prefix("fl="))
    } else {
        None
    };
    let secure = match flags {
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
    };
    if kind == "none" {
        format!("focus={subject} secure={secure}")
    } else {
        format!("focus={kind} subject={subject} secure={secure}")
    }
}

fn launcher_ready(home: &str, activities: &str, windows: &str) -> bool {
    let ours = |component: &str| {
        component
            .split_once('/')
            .is_some_and(|(pkg, activity)| pkg == home && !activity.is_empty())
    };
    resumed(activities).is_ok_and(|(component, _)| ours(component))
        && focus_window(windows)
            .and_then(|id| id.split_once(" u0 "))
            .is_some_and(|(_, name)| ours(name))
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

    // sys.boot_completed can precede the first interactive home screen.
    // Do not start a historical application under an unrelated startup dialog.
    pub(super) fn wait_for_launcher(&self) -> Result<()> {
        let home = retry(20, || self.launcher())?;
        let mut previous = false;
        retry(75, || {
            let was_ready = std::mem::take(&mut previous);
            let activities = self.shell(&["dumpsys", "activity", "activities"])?;
            let windows = self.shell(&["dumpsys", "window"])?;
            previous = launcher_ready(&home, &activities, &windows);
            ensure!(
                previous && was_ready,
                "launcher not ready: {}",
                window_summary(&windows)
            );
            Ok(())
        })?;
        self.offline()?;
        self.job
            .record("Launcher resumed and focused on two consecutive observations")
    }
    pub(super) fn board_ui<T>(
        &mut self,
        app: App,
        stage: &'static str,
        check: impl Fn(&str) -> Result<T>,
    ) -> Result<T> {
        let mut last = None;
        let mut state = "no-attempt";
        let (label, activity) = match app {
            App::Preview => ("Preview", MAIN_ACTIVITY),
            App::Production => ("Production", ".MainActivity"),
        };
        let result = retry(40, || {
            state = "not-resumed";
            self.foreground_for(app, activity)?;
            state = "dump-unavailable";
            let xml = self.hierarchy()?;
            state = "check-failed";
            last = Some(ui_summary(&xml, app));
            check(&xml)
        });
        if result.is_err() {
            let mut report = format!(
                "{label} {stage} failed: {state}; last_xml={}",
                last.as_deref().unwrap_or("none")
            );
            if self.guard().is_ok() {
                let focus = self
                    .shell(&["dumpsys", "window"])
                    .ok()
                    .map(|s| window_summary(&s));
                report.push(' ');
                report.push_str(focus.as_deref().unwrap_or("focus=unknown secure=unknown"));
            }
            self.job.record(&report)?;
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn summary(xml: &str) -> String {
        ui_summary(xml, App::Preview)
    }

    #[test]
    fn only_the_resolved_home_can_finish_initialization() {
        let active = "topResumedActivity=ActivityRecord{123 u0 home/.Main t7}";
        let window = "mCurrentFocus=Window{123 u0 home/.Main}";
        assert!(launcher_ready("home", active, window));
        for other in [
            "home.other/.Main",
            "Application Error: home",
            "other/.Main",
            "home/",
        ] {
            let foreign = window.replace("home/.Main", other);
            assert!(!launcher_ready("home", active, &foreign));
        }
        assert!(!launcher_ready(
            "home",
            &active.replace("home/", "other/"),
            window
        ));
        assert!(!launcher_ready("home", active, "mCurrentFocus=null"));
        let xml = format!(
            r#"<node index="0" package="{PACKAGE}" resource-id="{PACKAGE}:id/title" text="NEVER-LOG"/>"#
        );
        let report = ui_summary(&xml, App::Production);
        assert!(
            report.contains("app=1")
                && report.contains("titles=1")
                && !report.contains("NEVER-LOG")
        );
        assert!(summary(&xml).contains("app=0"));
    }

    #[test]
    fn framework_dialog_hints_do_not_leak_window_titles_or_ui_text() {
        let entry = |pkg: &str, id: &str| {
            format!(
                r#"<node index="0" package="{pkg}" resource-id="android:id/{id}" text="NEVER-LOG"/>"#
            )
        };
        let mut xml = entry("android", "alertTitle") + &entry("android", "aerr_close");
        assert!(summary(&xml).contains("ui=system alert=title aerr=shared"));
        xml += &entry("android", "aerr_wait");
        xml += &entry("android", "aerr_report");
        assert!(summary(&xml).contains("aerr=anr"));
        assert!(summary(&entry("android", "aerr_app_info")).contains("aerr=crash"));
        assert!(
            summary(&entry("NEVER-LOG", "aerr_wait")).contains("ui=other alert=none aerr=none")
        );
        xml += &entry("android", "aerr_restart");
        xml += &entry(ID, "NEVER-LOG");
        let result = summary(&xml);
        assert!(result.contains("ui=mixed alert=title aerr=mixed"));
        assert!(!result.contains("NEVER-LOG"));
        for (title, expected) in [
            (
                format!("Application Error: {ID}:NEVER-LOG"),
                "crash subject=preview",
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
    fn failed_preview_has_no_text_or_raw_windows_in_its_summary() {
        let dialog = format!(
            r#"<node index="0" resource-id="android:id/message" package="{ID}" text="NEVER-LOG"/>"#
        );
        let report = summary(&dialog);
        assert!(report.contains("dialog_nodes=1"));
        assert!(!report.contains("NEVER-LOG"));
        assert!(summary("").contains("nodes=0"));
        let window = |pkg: &str, flags: &str| {
            format!(
                "Window #0 Window{{123 u0 {pkg}/NEVER-LOG}}:\n fl={flags}\nWindow #1 Window{{456 u0 unrelated}}:\n fl=SECURE\nmCurrentFocus=Window{{123 u0 {pkg}/NEVER-LOG}}\n"
            )
        };
        assert_eq!(
            window_summary(&window(ID, "SECURE DIM_BEHIND")),
            "focus=preview secure=yes"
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
