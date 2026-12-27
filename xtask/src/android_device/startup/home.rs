//! Recovery for a launcher ANR seen at first boot of a new, empty API 35 AVD.
//! Only the launcher's Wait action is eligible. Never close an app, accept
//! permissions, dismiss other dialogs, or recover after installing test APKs.
use super::*;

const STARTUP_SECONDS: u64 = 75;
const STABLE_FOR: Duration = Duration::from_secs(15);
const MAX_GAP: Duration = Duration::from_secs(3);

// A launcher can regain focus briefly after Wait, then block the workbench.
// Keep the identity in memory only. A stalled dumpsys is not proof of uptime.
struct HomeStreak {
    task: u32,
    focus: String,
    since: Instant,
    last: Instant,
}

impl HomeStreak {
    fn observe(
        previous: Option<Self>,
        home: &str,
        activities: &str,
        windows: &str,
        now: Instant,
    ) -> Option<Self> {
        let (task, focus) = launcher_focus(home, activities, windows)?;
        let since = previous
            .filter(|p| p.task == task && p.focus == focus && now.duration_since(p.last) <= MAX_GAP)
            .map_or(now, |p| p.since);
        Some(Self {
            task,
            focus: focus.to_owned(),
            since,
            last: now,
        })
    }

    fn stable_by(&self, deadline: Instant) -> bool {
        self.last <= deadline && self.last.duration_since(self.since) >= STABLE_FOR
    }
}

fn launcher_anr<'a>(home: &str, activities: &str, windows: &'a str) -> Option<&'a str> {
    if !matches!(
        home,
        "com.google.android.apps.nexuslauncher" | "com.android.launcher3"
    ) || resumed(activities).ok()?.0.split_once('/')?.0 != home
    {
        return None;
    }
    let focus = focus_window(windows)?;
    let (id, name) = focus.split_once(" u0 ")?;
    (!id.is_empty()
        && window_security(windows, focus) == "no"
        && id.bytes().all(|b| b.is_ascii_hexdigit())
        && name.strip_prefix("Application Not Responding: ") == Some(home))
    .then_some(focus)
}

fn wait_bounds(home: &str, xml: &str) -> Result<Rect> {
    let title_matches = |value: &str| match home {
        "com.google.android.apps.nexuslauncher" => matches!(
            value,
            "Pixel Launcher isn't responding"
                | "Process com.google.android.apps.nexuslauncher isn't responding"
        ),
        "com.android.launcher3" => matches!(
            value,
            "Launcher3 isn't responding"
                | "Quickstep isn't responding"
                | "Process com.android.launcher3 isn't responding"
        ),
        _ => false,
    };
    let mut found = None;
    let mut close = false;
    let mut report = false;
    let mut title = false;
    let mut others = Vec::new();
    for n in nodes(xml) {
        ensure!(attr(n, "package") == Some("android"), "foreign dialog");
        let id = attr(n, "resource-id").unwrap_or("");
        if id == "android:id/alertTitle" {
            ensure!(
                !title
                    && attr(n, "class") == Some("android.widget.TextView")
                    && attr(n, "text").is_some_and(title_matches),
                "ambiguous title"
            );
            title = true;
            continue;
        }
        if !id.starts_with("android:id/aerr_") && attr(n, "clickable") != Some("true") {
            continue;
        }
        ensure!(
            attr(n, "class") == Some("android.widget.Button") && attr(n, "enabled") == Some("true"),
            "unexpected launcher control"
        );
        clickable(n)?;
        let rect = bounds(n)?;
        match (id, attr(n, "text")) {
            ("android:id/aerr_wait", Some("Wait")) if found.is_none() => found = Some(rect),
            ("android:id/aerr_close", Some("Close app")) if !close => {
                close = true;
                others.push(rect);
            }
            ("android:id/aerr_report", Some("Send feedback")) if !report => {
                report = true;
                others.push(rect);
            }
            _ => bail!("unrecognized or duplicate launcher action"),
        }
    }
    let wait = found.context("launcher Wait unavailable")?;
    ensure!(
        title
            && close
            && others.iter().all(|b| b.end.0 <= wait.start.0
                || wait.end.0 <= b.start.0
                || b.end.1 <= wait.start.1
                || wait.end.1 <= b.start.1),
        "incomplete or overlapping ANR controls"
    );
    Ok(wait)
}

impl Phone<'_> {
    fn check_empty_home(&self, home: &str, focus: &str) -> Result<()> {
        self.offline()?;
        ensure!(
            self.shell(&["pm", "list", "packages", PACKAGE])?.is_empty()
                && self.launcher()? == home,
            "expected an empty AVD with the original launcher"
        );
        let activities = self.shell(&["dumpsys", "activity", "activities"])?;
        let windows = self.shell(&["dumpsys", "window"])?;
        ensure!(
            launcher_anr(home, &activities, &windows) == Some(focus),
            "launcher focus changed"
        );
        Ok(())
    }

    pub(in crate::android_device) fn await_home(&mut self) -> Result<()> {
        let home = retry(20, || self.launcher())?;
        let deadline = Instant::now() + Duration::from_secs(STARTUP_SECONDS);
        let mut streak = None;
        let mut waited = false;
        let mut state = String::new();
        let result = retry(STARTUP_SECONDS, || {
            ensure!(Instant::now() < deadline, "launcher check timed out");
            // Any failed read or intervention breaks continuity, even on retry.
            let previous = streak.take();
            let activities = self.shell(&["dumpsys", "activity", "activities"])?;
            let windows = self.shell(&["dumpsys", "window"])?;
            state = window_summary(&windows);
            if !waited
                && Instant::now() < deadline
                && let Some(focus) = launcher_anr(&home, &activities, &windows)
            {
                self.check_empty_home(&home, focus)?;
                let xml = self.hierarchy()?;
                let wait = wait_bounds(&home, &xml)?;
                thread::sleep(Duration::from_secs(1));
                ensure!(self.hierarchy()? == xml, "launcher dialog changed");
                self.check_empty_home(&home, focus)?;
                ensure!(Instant::now() < deadline, "launcher check timed out");
                waited = true;
                self.tap(wait.center())?;
                self.job.record(
                    "Empty AVD: requested Wait once on the confirmed system launcher ANR",
                )?;
            } else {
                streak =
                    HomeStreak::observe(previous, &home, &activities, &windows, Instant::now());
            }
            ensure!(
                streak.as_ref().is_some_and(|s| s.stable_by(deadline)),
                "launcher not stable: {state}"
            );
            Ok(())
        });
        if result.is_err() {
            self.job
                .record(&format!("Launcher startup failed: {state} waited={waited}"))?;
        }
        result?;
        self.offline()?;
        self.job.record(&format!(
            "Launcher resumed and focused continuously for {}s waited={waited}",
            STABLE_FOR.as_secs()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brief_home_after_wait_and_a_returning_anr_do_not_allow_installation() {
        let home = "com.google.android.apps.nexuslauncher";
        let active = format!("topResumedActivity=ActivityRecord{{abc u0 {home}/.Home t7}}");
        let window = format!("mCurrentFocus=Window{{123 u0 {home}/.Home}}");
        let anr = format!("mCurrentFocus=Window{{456 u0 Application Not Responding: {home}}}");
        let start = Instant::now();
        let until = start + Duration::from_secs(75);
        let mut streak = None;
        let mut sample = |ms, focus: &str, task: &str| {
            let now = start + Duration::from_millis(ms);
            streak = HomeStreak::observe(streak.take(), home, task, focus, now);
            streak.as_ref().is_some_and(|s| s.stable_by(until))
        };
        assert!(!sample(0, &anr, &active));
        assert!(!sample(750, &window, &active));
        assert!(!sample(1500, &window, &active));
        assert!(!sample(2250, &anr, &active));
        for ms in (3000..18000).step_by(750) {
            assert!(!sample(ms, &window, &active));
        }
        assert!(!sample(17999, &window, &active));
        assert!(sample(18000, &window, &active));
        assert!(!sample(19000, &window.replace("123", "789"), &active));
        assert!(!sample(20000, &window, &active));
        for ms in (23000..35000).step_by(3000) {
            assert!(!sample(ms, &window, &active));
        }
        assert!(!sample(35000, &window, &active.replace("t7", "t8")));
        assert!(!sample(36000, "mCurrentFocus=null", &active));
    }

    #[test]
    fn slow_observations_cannot_count_as_continuous_home_or_extend_the_deadline() {
        let active = "topResumedActivity=ActivityRecord{abc u0 home/.Main t7}";
        let window = "mCurrentFocus=Window{123 u0 home/.Main}";
        let start = Instant::now();
        let mut streak = None;
        for ms in [
            0, 3000, 6000, 9000, 12000, 15001, 18001, 21001, 24001, 27001, 30001,
        ] {
            let now = start + Duration::from_millis(ms);
            streak = HomeStreak::observe(streak.take(), "home", active, window, now);
            assert_eq!(streak.as_ref().unwrap().stable_by(now), ms == 30001);
        }
        assert!(!streak.unwrap().stable_by(start + Duration::from_secs(30)));
    }

    #[test]
    fn only_the_exact_resumed_home_can_be_waited_on() {
        let home = "com.google.android.apps.nexuslauncher";
        let main = format!("topResumedActivity=ActivityRecord{{abc u0 {home}/.Home t7}}");
        let focus = format!("a12b u0 Application Not Responding: {home}");
        let win = format!(
            "Window #0 Window{{{focus}}}:\n fl=DIM_BEHIND\nmCurrentFocus=Window{{{focus}}}"
        );
        assert_eq!(launcher_anr(home, &main, &win), Some(focus.as_str()));
        for changed in [
            win.replace("u0", "u10"),
            win.replace("DIM_BEHIND", "SECURE"),
            win.replace("fl=", "unknown="),
            format!("{win}\n{win}"),
            win.replace(home, PACKAGE),
            win.replace(home, &format!("{home}:child")),
            win.replace("Not Responding", "Error"),
            win.replace(home, "com.android.launcher3"),
        ] {
            assert!(launcher_anr(home, &main, &changed).is_none());
        }
        assert!(launcher_anr(home, &main.replace(home, PACKAGE), &win).is_none());
        assert!(
            launcher_anr(
                PACKAGE,
                &main.replace(home, PACKAGE),
                &win.replace(home, PACKAGE)
            )
            .is_none()
        );
    }

    #[test]
    fn wait_needs_a_unique_enabled_framework_action() -> Result<()> {
        let home = "com.google.android.apps.nexuslauncher";
        let action = |id: &str, text: &str, y: usize| {
            format!(
                r#"<node index="0" package="android" resource-id="android:id/aerr_{id}" class="android.widget.Button" text="{text}" enabled="true" clickable="true" bounds="[90,{y}][630,{}]"/>"#,
                y + 80
            )
        };
        let wait = action("wait", "Wait", 710);
        let xml = format!(
            r#"<node index="0" package="android" resource-id="android:id/alertTitle" class="android.widget.TextView" text="Pixel Launcher isn't responding"/>{}{wait}"#,
            action("close", "Close app", 620)
        );
        assert_eq!(wait_bounds(home, &xml)?.center(), (360, 750));
        let report = action("report", "Send feedback", 800);
        assert!(wait_bounds(home, &format!("{xml}{report}")).is_ok());
        for other in [
            format!("{xml}{wait}"),
            xml.replace("710", "680"),
            xml.replace("Wait", "Allow"),
            xml.replace("Pixel Launcher", "Some App"),
            xml.replace("android:id/aerr_close", "android:id/button1"),
            xml.replace("package=\"android\"", "package=\"test\""),
            xml.replace("enabled=\"true\"", "enabled=\"false\""),
            xml.replace("clickable=\"true\"", "clickable=\"false\""),
            xml.replace("790", "1700"),
            xml.replace("alertTitle", "message"),
            xml.replace(&wait, ""),
        ] {
            assert!(wait_bounds(home, &other).is_err());
        }
        Ok(())
    }
}
