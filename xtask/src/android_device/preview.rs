//! Separate, opt-in signed preview 3 → 4 → 5 transfer. No package is removed.
use super::*;

pub(super) const ID: &str = "io.github.mcbsmartboy.mcbtodo.preview";
pub(super) const SIGNER: &str = "ce2b86b61dcaa95eea11d369afe7a9743b05d63940125f0ca3465b94fee1c159";
pub(super) const PATH: &str = "/sdcard/Download/mcbtodo-preview.tar";
const FILENAME: &str = "mcbtodo-preview.tar";
const FIRST: &str = "From-Preview-3";
const SECOND: &str = "Selected-Preview-4";
const V3: Apk<'static> = Apk {
    code: 3,
    version: "0.2.1",
    sha: "72bd70fe2a68e0ad29c81b8fcc9533c6b61dad9b9db6db79ba0b1c147fb480cb",
};
const V4: Apk<'static> = Apk {
    code: 4,
    version: "0.3.0-rc.1",
    sha: "b37689bbd3a2e57e6e7739f525c49d5815e52733ccd2fee56729abe18ed7fcbf",
};

fn validate_assets(ids: [&str; 4], exporter_sha: &str, candidate_sha: &str) -> Result<()> {
    ensure!(
        ids.iter()
            .enumerate()
            .all(|(i, id)| decimal(id) && !ids[..i].contains(id)),
        "expected four distinct numeric release asset IDs"
    );
    ensure!(
        exporter_sha.len() == 64
            && exporter_sha.bytes().all(|n| n.is_ascii_hexdigit())
            && [candidate_sha, V3.sha, V4.sha]
                .iter()
                .all(|sha| !exporter_sha.eq_ignore_ascii_case(sha)),
        "unexpected preview export APK digest"
    );
    Ok(())
}

pub(super) fn run(job: &Job, args: &Args, production: &Apk<'_>, candidate: &Path) -> Result<()> {
    let ids = [
        env::var("PREVIEW_3_ID")?,
        env::var("PREVIEW_4_ID")?,
        env::var("PREVIEW_5_ID")?,
    ];
    let sha = env::var("PREVIEW_5_SHA")?;
    validate_assets(
        [&ids[0], &ids[1], &ids[2], &args.asset_id],
        &sha,
        production.sha,
    )?;
    let export = Apk {
        version: "0.3.0-migration.1",
        code: 5,
        sha: &sha,
    };
    let paths = [3, 4, 5].map(|v| job.stage.join(format!("preview-{v}.apk")));
    for ((apk, path), id) in [&V3, &V4, &export].into_iter().zip(&paths).zip(ids) {
        job.verify_for(App::Preview, apk, path)?;
        job.record(&format!("Preview code {} asset {id}", apk.code))?;
    }

    let mut phone = job.start()?;
    phone.configure()?;
    phone.install_for(App::Preview, &V3, &paths[0], false)?;
    phone.cold_launch_for(App::Preview, MAIN_ACTIVITY)?;
    phone.add_preview_item(FIRST, &[FIRST], "preview-3-created")?;
    phone.install_for(App::Preview, &V4, &paths[1], true)?;
    phone.cold_launch_for(App::Preview, MAIN_ACTIVITY)?;
    let selected = phone.select_preview_copy()?;
    phone.add_preview_item(SECOND, &[FIRST, SECOND], "preview-4-selected")?;
    phone.install_for(App::Preview, &export, &paths[2], true)?;
    phone.cold_launch_for(App::Preview, MAIN_ACTIVITY)?;
    let digest = phone.export_preview()?;

    // The production package is installed alongside the retained preview, never over it.
    phone.install(production, candidate, false)?;
    phone.cold_launch(GPUI)?;
    let import = retry(40, || {
        phone.foreground(GPUI)?;
        let (point, text) = dialog(
            &phone.hierarchy()?,
            "开始使用 mcbtodo",
            "android:id/button2",
            "导入工作区",
        )?;
        ensure!(
            text.contains("本机尚未建立工作区")
                && text.contains("预览版")
                && text.contains("不能被导入覆盖"),
            "production must start with an empty workspace"
        );
        Ok(point)
    })?;
    phone.document_digest(PATH, &digest)?;
    phone.tap(import)?;
    phone.pick_document(false, FILENAME)?;
    phone.confirm(Source::Preview {
        workspace: &selected,
        sha: &digest,
    })?;
    phone.preview_list("preview-imported", false)?;
    phone.add_offline()?;
    for label in ["preview-cold-1", "preview-cold-2"] {
        phone.cold_launch(GPUI)?;
        phone.preview_list(label, true)?;
        phone.document_digest(PATH, &digest)?;
    }
    phone.offline()?;
    let installed = phone.shell(&["pm", "list", "packages", PACKAGE])?;
    for package in [ID, PACKAGE] {
        ensure!(
            installed.lines().any(|s| s == format!("package:{package}")),
            "expected both separate packages to remain installed"
        );
    }
    job.record("PASS: preview 3 → 4 → 5, same selected copy imported through SAF, both packages and original document retained, three rows after two cold launches")
}

// The old preview APKs use the production resource namespace despite their distinct
// application ID. The export-only APK uses its own preview resource namespace.
fn control<'a>(xml: &'a str, namespace: &str, id: &str, class: &str) -> Result<&'a str> {
    matching(xml, &format!("{namespace}:id/{id}"), class, ID, None)
}

// Only the two verified legacy APKs use this path. The resource table uses
// PACKAGE, while an accessibility service can qualify an ID with the app ID.
// Do not accept a suffix-only match or combine two namespaces on one screen.
fn board_namespace(xml: &str) -> Result<&'static str> {
    let mut namespace = None;
    for node in nodes(xml) {
        let Some((package, name)) = attr(node, "resource-id").and_then(|s| s.split_once(":id/"))
        else {
            continue;
        };
        ensure!(
            package != "android"
                || !matches!(
                    name,
                    "alertTitle" | "message" | "button1" | "button2" | "button3"
                ),
            "dialog obscures preview board"
        );
        if !matches!(name, "board" | "title" | "submit" | "data" | "item_title") {
            continue;
        }
        let key = match package {
            PACKAGE => PACKAGE,
            ID => ID,
            _ => bail!("unexpected preview board resource owner"),
        };
        ensure!(
            attr(node, "package") == Some(ID) && namespace.is_none_or(|n| n == key),
            "mixed preview board identities"
        );
        namespace = Some(key);
    }
    namespace.context("no preview board identifiers")
}

fn board_control<'a>(xml: &'a str, id: &str, class: &str) -> Result<&'a str> {
    let namespace = board_namespace(xml)?;
    let key = format!("{namespace}:id/{id}");
    ensure!(
        nodes(xml)
            .filter(|s| attr(s, "resource-id") == Some(&key))
            .count()
            == 1,
        "missing or ambiguous preview {id}"
    );
    control(xml, namespace, id, class)
}

// Counts and fixed labels only. Never persist UI text, attributes, the XML,
// a screenshot of a review dialog, or raw window/activity dumps.
fn owner(package: &str) -> &'static str {
    match package {
        ID => "preview",
        "com.android.documentsui" | "com.google.android.documentsui" => "picker",
        "com.android.permissioncontroller" | "com.google.android.permissioncontroller" => {
            "permission"
        }
        "android" | "com.android.systemui" => "system",
        "" => "unknown",
        _ => "other",
    }
}

fn ui_summary(xml: &str) -> String {
    let (mut total, mut app, mut editors, mut dialog, mut picker, mut foreign) = (0, 0, 0, 0, 0, 0);
    let (mut base, mut preview, mut title, mut blocked, mut rows) = (0, 0, 0, 0, 0);
    for n in nodes(xml) {
        total += 1;
        match owner(attr(n, "package").unwrap_or("")) {
            "preview" => app += 1,
            "picker" => picker += 1,
            _ => foreign += 1,
        }
        let id = attr(n, "resource-id").unwrap_or("");
        if matches!(
            id,
            "android:id/alertTitle"
                | "android:id/message"
                | "android:id/button1"
                | "android:id/button2"
                | "android:id/button3"
        ) {
            dialog += 1;
        }
        if attr(n, "package") != Some(ID) {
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
        "nodes={total} app={app} edits={editors} base_ids={base} preview_ids={preview} titles={title} blocked={blocked} rows={rows} dialog_nodes={dialog} picker={picker} other={foreign}"
    )
}

// The resumed Activity alone does not identify a focused permission prompt
// or a secure dialog. Match flags to this exact window, never to a neighbor.
fn window_summary(dump: &str) -> String {
    let Some(focus) = dump
        .lines()
        .find_map(|line| line.trim().strip_prefix("mCurrentFocus=Window{"))
        .and_then(|v| v.split_once('}'))
        .map(|p| p.0)
    else {
        return "focus=unknown secure=unknown".into();
    };
    let package = focus
        .split_once(" u0 ")
        .and_then(|(_, s)| s.split(['/', ' ']).next())
        .unwrap_or("");
    let kind = owner(package);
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
    format!("focus={kind} secure={secure}")
}

fn check_board(xml: &str, expected: &[&str]) -> Result<()> {
    let title = format!("{}:id/item_title", board_namespace(xml)?);
    let rows: Vec<_> = nodes(xml)
        .filter(|row| attr(row, "resource-id") == Some(&title))
        .collect();
    ensure!(
        rows.len() == expected.len()
            && expected.iter().all(|text| rows
                .iter()
                .filter(|row| {
                    attr(row, "package") == Some(ID)
                        && attr(row, "class") == Some("android.widget.TextView")
                        && attr(row, "enabled") == Some("true")
                        && attr(row, "text") == Some(text)
                })
                .count()
                == 1),
        "preview board did not retain the expected unique items"
    );
    Ok(())
}

fn select_copy(xml: &str) -> Result<(Point, Workspace)> {
    let (button, text) = dialog_for(
        App::Preview,
        xml,
        "核对数据",
        "android:id/button1",
        "确认切换",
    )?;
    let lines: Vec<_> = text.lines().filter(|s| !s.is_empty()).collect();
    let [
        "当前工作区",
        before,
        original,
        "准备使用",
        after,
        selected,
        "共 1 项工作。请先确认来源。启用副本将切换本机工作区并保留原库，不会同步或合并。",
    ] = lines.as_slice()
    else {
        bail!("unexpected preview copy review");
    };
    let old = original
        .strip_prefix("世代 ")
        .and_then(|s| s.strip_suffix(" · 版本 1"))
        .context("missing source generation")?;
    let new = selected
        .strip_prefix("世代 ")
        .and_then(|s| s.strip_suffix(" · 版本 2"))
        .context("missing selected generation")?;
    ensure!(
        uuid(before) && before == after && uuid(old) && uuid(new) && !old.eq_ignore_ascii_case(new),
        "unexpected preview workspace change"
    );
    Ok((
        button,
        Workspace {
            root: before.to_string(),
            epoch: new.to_owned(),
        },
    ))
}

fn export_button(xml: &str) -> Result<Point> {
    let title = control(xml, ID, "handoff_title", "android.widget.TextView")?;
    let button = control(xml, ID, "handoff_export", "android.widget.Button")?;
    ensure!(
        attr(title, "text") == Some("迁出到正式版")
            && attr(button, "text") == Some("选择位置并迁出")
            && nodes(xml).any(|s| attr(s, "package") == Some(ID)
                && attr(s, "text").is_some_and(|v| v.contains("迁出文件未加密"))),
        "missing export-only launcher or safety notice"
    );
    clickable(button)
}

fn readback(xml: &str) -> Result<String> {
    let status = control(xml, ID, "handoff_status", "android.widget.TextView")?;
    let verified = attr(status, "text")
        .context("missing export status")?
        .replace("&#10;", "\n");
    let mut lines = verified.lines().filter(|s| !s.is_empty());
    ensure!(
        lines.next() == Some("迁出成功，已读回并验证 2 项工作。")
            && lines.next() == Some("SHA-256"),
        "preview export was not verified with two items"
    );
    let sha = lines.next().context("no preview digest")?;
    ensure!(
        sha.len() == 64
            && sha.bytes().all(|b| b.is_ascii_hexdigit())
            && lines.next().is_some_and(|s| s.contains("导入工作区"))
            && lines.next().is_none(),
        "invalid export summary"
    );
    Ok(sha.to_owned())
}

fn imported_rows(tsv: &str, with_new: bool) -> Result<()> {
    let mut seen = Vec::new();
    for title in [FIRST, SECOND, NEW_ITEM] {
        let rows = title_rows(tsv, title, 170..275, 165..480);
        if title == NEW_ITEM && !with_new {
            ensure!(rows.is_empty(), "unexpected work before offline addition");
        } else {
            ensure!(
                rows.len() == 1 && seen.iter().all(|y| rows[0].abs_diff(*y) >= 40),
                "expected one separate GPUI row for {title}"
            );
            seen.push(rows[0]);
        }
    }
    Ok(())
}

impl Phone<'_> {
    fn preview_ui<T>(
        &mut self,
        stage: &'static str,
        check: impl Fn(&str) -> Result<T>,
    ) -> Result<T> {
        let mut last = None;
        let mut state = "no-attempt";
        let result = retry(40, || {
            state = "not-resumed";
            self.foreground_for(App::Preview, MAIN_ACTIVITY)?;
            state = "dump-unavailable";
            let xml = self.hierarchy()?;
            state = "check-failed";
            last = Some(ui_summary(&xml));
            check(&xml)
        });
        if result.is_err() {
            let mut report = format!(
                "Preview {stage} failed: {state}; last_xml={}",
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

    fn add_preview_item(
        &mut self,
        text: &str,
        expected: &[&str],
        name: &'static str,
    ) -> Result<()> {
        self.offline()?;
        let point = self.preview_ui(name, |xml| {
            clickable(board_control(xml, "title", "android.widget.EditText")?)
        })?;
        self.tap(point)?;
        self.shell(&["input", "text", text])?;
        self.shell(&["input", "keyevent", "KEYCODE_ENTER"])?;
        self.preview_ui("verify-added", |xml| check_board(xml, expected))?;
        self.capture_for(App::Preview, MAIN_ACTIVITY, name, Display::Portrait)?;
        self.job.record(&format!(
            "{name}.png verified {} preview board rows",
            expected.len()
        ))
    }

    fn select_preview_copy(&mut self) -> Result<Workspace> {
        let data = self.preview_ui("data", |xml| {
            let data = board_control(xml, "data", "android.widget.Button")?;
            ensure!(
                attr(data, "text") == Some("本机数据"),
                "unexpected local workspace menu"
            );
            clickable(data)
        })?;
        self.tap(data)?;
        let prepare = self.preview_ui("prepare", |xml| {
            let (point, text) = dialog_for(
                App::Preview,
                xml,
                "本机数据",
                "android:id/button1",
                "检查旧库并创建升级副本",
            )?;
            ensure!(
                text.contains("原库保留") && text.contains("不会合并"),
                "missing copy retention notice"
            );
            Ok(point)
        })?;
        self.tap(prepare)?;
        let (confirm, selected) = self.preview_ui("review", select_copy)?;
        self.offline()?;
        self.foreground_for(App::Preview, MAIN_ACTIVITY)?;
        self.tap(confirm)?;
        self.preview_ui("selected", |xml| check_board(xml, &[FIRST]))?;
        self.job.record(&format!(
            "Preview selected root {} generation {} and retained the code 3 item",
            selected.root, selected.epoch
        ))?;
        Ok(selected)
    }

    fn export_preview(&mut self) -> Result<String> {
        self.offline()?;
        self.shell(&["test", "!", "-e", PATH])?;
        let button = self.preview_ui("export", export_button)?;
        self.tap(button)?;
        self.pick_document(true, FILENAME)?;
        let sha = self.preview_ui("readback", readback)?;
        self.document_digest(PATH, &sha)?;
        self.capture_for(
            App::Preview,
            MAIN_ACTIVITY,
            "preview-5-exported",
            Display::Portrait,
        )?;
        self.job.record(&format!(
            "Preview read-back and local download agree for two items, sha256={sha}"
        ))?;
        Ok(sha)
    }

    fn preview_list(&mut self, name: &str, with_new: bool) -> Result<()> {
        self.select_work_list()?;
        self.read_screen(name, |tsv| imported_rows(tsv, with_new))?;
        self.job.record(&format!(
            "{name}.png verified both imported preview rows, offline addition={with_new}"
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn four_assets_must_be_distinct_and_the_two_code_fives_cannot_be_swapped() -> Result<()> {
        let sha = "a2".repeat(32);
        let other = "fb".repeat(32);
        let ids = ["101", "102", "103", "104"];
        validate_assets(ids, &sha, &other)?;
        for bad in [
            ["101", "102", "103", "101"],
            ["123/456", "102", "103", "104"],
            ["1", "2", "3", "0"],
        ] {
            assert!(validate_assets(bad, &sha, &other).is_err());
        }
        for bad in ["not-a-digest", V3.sha, V4.sha, &other] {
            assert!(validate_assets(ids, bad, &other).is_err());
        }
        let apk = Apk {
            version: "0.3.0-migration.1",
            code: 5,
            sha: &sha,
        };
        let info = format!(
            "package: name='{ID}' versionCode='5' versionName='0.3.0-migration.1'\nlaunchable-activity: name='{MAIN_ACTIVITY}'\nnative-code: 'arm64-v8a' 'x86_64'"
        );
        let cert = format!(
            "Verified using v2 scheme (APK Signature Scheme v2): true\nNumber of signers: 1\nV3.0 Signer: certificate SHA-256 digest: {SIGNER}"
        );
        check_identity(App::Preview, &apk, &info, &cert)?;
        assert!(check_identity(App::Production, &apk, &info, &cert).is_err());
        assert!(
            check_identity(
                App::Preview,
                &apk,
                &info,
                &cert.replace(SIGNER, super::super::SIGNER)
            )
            .is_err()
        );
        assert!(
            check_identity(
                App::Preview,
                &apk,
                &info.replace(MAIN_ACTIVITY, GPUI),
                &cert
            )
            .is_err()
        );
        assert!(check_identity(App::Preview, &apk, &info.replace(" 'x86_64'", ""), &cert).is_err());
        Ok(())
    }

    fn modal(title: &str, body: &str, button: &str, package: &str) -> String {
        format!(
            r#"<hierarchy>
<node index="0" resource-id="android:id/alertTitle" class="android.widget.TextView" package="{package}" text="{title}" enabled="true"/>
<node index="1" resource-id="android:id/message" class="android.widget.TextView" package="{package}" text="{body}" enabled="true"/>
<node index="2" resource-id="android:id/button1" class="android.widget.Button" package="{package}" text="{button}" enabled="true" clickable="true" bounds="[465,923][655,1021]"/>
</hierarchy>"#
        )
    }

    #[test]
    fn imports_only_the_selected_preview_copy_with_the_verified_digest() -> Result<()> {
        let root = "11111111-1111-4111-8111-111111111111";
        let old = "22222222-2222-4222-8222-222222222222";
        let current = "33333333-3333-4333-8333-333333333333";
        let next = "44444444-4444-4444-8444-444444444444";
        let copy = modal(
            "核对数据",
            &format!(
                "当前工作区&#10;{root}&#10;世代 {old} · 版本 1&#10;准备使用&#10;{root}&#10;世代 {current} · 版本 2&#10;共 1 项工作。请先确认来源。启用副本将切换本机工作区并保留原库，不会同步或合并。"
            ),
            "确认切换",
            ID,
        );
        let (_, workspace) = select_copy(&copy)?;
        assert_eq!(workspace.epoch, current);
        for bad in [
            copy.replace(ID, PACKAGE),
            copy.replacen(root, next, 1),
            copy.replace(current, old),
            copy.replace("版本 2", "版本 3"),
            copy.replace("确认切换", "取消"),
        ] {
            assert!(select_copy(&bad).is_err());
        }
        let sha = "bc".repeat(32);
        let export = format!(
            r#"<node index="0" resource-id="{ID}:id/handoff_status" class="android.widget.TextView" package="{ID}" text="迁出成功，已读回并验证 2 项工作。&#10;&#10;SHA-256&#10;{sha}&#10;&#10;请在正式版首次启动时选择“导入工作区”，选取刚保存的文件，核对上述摘要和任务数量。" enabled="true"/>"#
        );
        assert_eq!(readback(&export)?, sha);
        assert!(readback(&export.replace("2 项工作", "1 项工作")).is_err());
        assert!(readback(&export.replace(&sha, "short")).is_err());
        let import = modal(
            "核对导入副本",
            &format!(
                "原生测试版 .preview&#10;工作区 {root}&#10;原世代 {current} · 版本 3&#10;新世代 {next}&#10;共 2 项工作。&#10;没有待核对请求。&#10;请与导出时的 SHA-256 核对&#10;{sha}&#10;请核对以上内容。确认后启用副本，原库保留。"
            ),
            "确认使用副本",
            PACKAGE,
        );
        let source = Source::Preview {
            workspace: &workspace,
            sha: &sha,
        };
        let result = review(&import, source)?;
        assert_eq!(result.workspace.root, root);
        assert_eq!(result.workspace.epoch, next);
        for bad in [
            import.replace("原生测试版 .preview", "正式版备份"),
            import.replace(root, old),
            import.replace(current, old),
            import.replace(next, current),
            import.replace("版本 3", "版本 2"),
            import.replace("2 项", "1 项"),
            import.replace(&sha, &"a1".repeat(32)),
        ] {
            assert!(review(&bad, source).is_err());
        }
        assert!(
            review(
                &import,
                Source::Backup {
                    workspace: &workspace,
                    sha: &sha
                }
            )
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn board_and_final_list_keep_each_title_exactly_once() -> Result<()> {
        let row = |title: &str| {
            format!(
                r#"<node index="0" resource-id="{PACKAGE}:id/item_title" class="android.widget.TextView" package="{ID}" enabled="true" text="{title}"/>"#
            )
        };
        let board = format!("{}{}", row(FIRST), row(SECOND));
        check_board(&board, &[FIRST, SECOND])?;
        assert!(check_board(&board.replace(SECOND, FIRST), &[FIRST, SECOND]).is_err());
        assert!(check_board(&board.replace(ID, PACKAGE), &[FIRST, SECOND]).is_err());
        let ocr =
            |title: &str, y: usize| format!("5\t1\t1\t1\t1\t1\t223\t{y}\t160\t19\t72.1\t{title}\n");
        let initial = format!("{}{}", ocr(FIRST, 235), ocr(SECOND, 311));
        let final_list = format!("{initial}{}", ocr(NEW_ITEM, 387));
        imported_rows(&initial, false)?;
        imported_rows(&final_list, true)?;
        assert!(imported_rows(&initial, true).is_err());
        assert!(imported_rows(&final_list, false).is_err());
        assert!(imported_rows(&final_list.replace("387", "235"), true).is_err());
        assert!(imported_rows(&format!("{final_list}{}", ocr(FIRST, 462)), true).is_err());
        Ok(())
    }

    #[test]
    fn legacy_namespace_stays_unique_and_bound_to_the_preview() -> Result<()> {
        let title = |ns: &str| {
            format!(
                r#"<node index="1" resource-id="{ns}:id/title" package="{ID}" class="android.widget.EditText" enabled="true" clickable="true" bounds="[40,1145][571,1232]" />"#
            )
        };
        let edit = |xml: &str| clickable(board_control(xml, "title", "android.widget.EditText")?);
        let field = title(PACKAGE);
        for ns in [ID, PACKAGE] {
            assert_eq!(edit(&title(ns))?, (305, 1188));
            let row = format!(
                r#"<node index="2" resource-id="{ns}:id/item_title" package="{ID}" class="android.widget.TextView" enabled="true" text="{FIRST}" />"#
            );
            check_board(&row, &[FIRST])?;
            let alt = if ns == PACKAGE { ID } else { PACKAGE };
            assert!(check_board(&format!("{}{row}", title(alt)), &[FIRST]).is_err());
        }
        for bad in [
            title("another.app"),
            field.replace(ID, PACKAGE),
            field.replace("EditText", "TextView"),
            field.replace("enabled=\"true\"", "enabled=\"false\""),
            field.replace("clickable=\"true\"", "clickable=\"false\""),
            format!("{field}{field}"),
            format!("{field}{}", title(ID)),
            format!("{field}<node index=\"4\" resource-id=\"android:id/alertTitle\" />"),
        ] {
            assert!(edit(&bad).is_err());
        }
        Ok(())
    }

    #[test]
    fn failed_preview_has_no_text_or_raw_windows_in_its_summary() {
        let dialog = format!(
            r#"<node index="0" resource-id="android:id/message" package="{ID}" text="NEVER-LOG"/>"#
        );
        let summary = ui_summary(&dialog);
        assert!(summary.contains("dialog_nodes=1"));
        assert!(!summary.contains("NEVER-LOG"));
        assert!(ui_summary("").contains("nodes=0"));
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
