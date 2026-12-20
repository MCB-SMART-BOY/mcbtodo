#![cfg(target_os = "linux")]

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const PROJECT_A: &str = "10000000-0000-4000-8000-000000000001";
const PROJECT_B: &str = "10000000-0000-4000-8000-000000000002";
const LEGACY: &str = "20000000-0000-4000-8000-000000000001";
const PARENT: &str = "30000000-0000-4000-8000-000000000001";
const CHILD: &str = "30000000-0000-4000-8000-000000000002";
const PREREQUISITE: &str = "30000000-0000-4000-8000-000000000003";
const LOCAL: &str = "30000000-0000-4000-8000-000000000004";

struct Fixture {
    home: PathBuf,
    root: PathBuf,
}

impl Fixture {
    fn new(tmp: &Path, name: &str) -> Self {
        let home = tmp.join(name);
        let root = home.join("vault");
        fs::create_dir_all(&root).unwrap();
        Self { home, root }
    }

    fn run(&self, args: &[&str], code: i32) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_mcbtodo"));
        command
            .env("HOME", &self.home)
            .env("USERPROFILE", &self.home)
            .args([
                "--vault",
                self.root.to_str().unwrap(),
                "--timezone",
                "Asia/Shanghai",
            ])
            .args(args);
        let output = command.output().unwrap();
        println!(
            "{command:?}\nexit={:?} stdout_bytes={} stdout_sha256={} stderr={}",
            output.status.code(),
            output.stdout.len(),
            digest(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(output.status.code(), Some(code), "{command:?}");
        output
    }

    fn file(&self, path: &str, contents: impl AsRef<[u8]>) {
        let path = self.root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
    }

    fn project(&self, path: &str, id: &str) {
        self.file(
            &format!("projects/{path}/project.md"),
            format!("---\nschema: mcbtodo.project/v1\nid: {id}\nstatus: active\n---\n\n# {path}\n"),
        );
    }

    fn item(&self, name: &str, id: &str, fields: &str) {
        self.file(
            &format!("work-items/{name}.md"),
            format!("---\nschema: mcbtodo.work-item/v2\nid: {id}\n{fields}---\n\n# {name}\n\nExact synthetic body.\n"),
        );
    }

    fn preview(&self, package: &Path, code: i32) -> Value {
        json_output(self.run(&["sync", "preview", package.to_str().unwrap()], code))
    }

    fn apply(&self, package: &Path, confirm: &str, code: i32) -> Output {
        self.run(
            &[
                "sync",
                "apply",
                package.to_str().unwrap(),
                "--confirm",
                confirm,
            ],
            code,
        )
    }

    fn item_json(&self, id: &str) -> Value {
        json_output(self.run(&["vault", "list-work-items", "--id", id], 0))
    }

    fn files(&self, label: &str) -> BTreeMap<PathBuf, Option<String>> {
        fn walk(root: &Path, path: &Path, files: &mut BTreeMap<PathBuf, Option<String>>) {
            for entry in fs::read_dir(path).unwrap() {
                let entry = entry.unwrap();
                let path = entry.path();
                let relative = path.strip_prefix(root).unwrap().to_owned();
                if entry.file_type().unwrap().is_dir() {
                    files.insert(relative, None);
                    walk(root, &path, files);
                } else {
                    files.insert(relative, Some(digest(&fs::read(path).unwrap())));
                }
            }
        }
        let mut files = BTreeMap::new();
        walk(&self.home, &self.home, &mut files);
        println!("{label} {files:?}");
        files
    }
}

fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn json_output(output: Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap()
}

fn confirmation(preview: &Value) -> &str {
    preview["confirmation"].as_str().unwrap()
}

fn stderr_contains(output: Output, text: &str) {
    assert!(String::from_utf8_lossy(&output.stderr).contains(text));
}

#[test]
fn two_vaults_exchange_and_reject_divergence_through_cli() {
    let tmp = tempfile::tempdir().unwrap();
    let a = Fixture::new(tmp.path(), "a");
    let b = Fixture::new(tmp.path(), "b");
    a.project("source-one", PROJECT_A);
    a.project("source-two", PROJECT_B);
    b.project("local-one", PROJECT_A);
    b.file(
        "projects/local-one/tasks/local.md",
        format!("---\nschema: mcbtodo.task/v1\nid: {LEGACY}\nproject_id: {PROJECT_A}\n---\n\n# Local legacy task\n"),
    );
    a.item(
        "source-parent",
        PARENT,
        &format!("project_id: {PROJECT_A}\n"),
    );
    a.item(
        "source-child",
        CHILD,
        &format!("parent_id: {PARENT}\ndepends_on: [{PREREQUISITE}]\n"),
    );
    a.item(
        "source-prerequisite",
        PREREQUISITE,
        &format!("project_id: {PROJECT_B}\n"),
    );
    a.item("excluded", LOCAL, "");
    a.file(".mcbtodo-events.sqlite3", "synthetic database canary");
    a.file("credentials", "synthetic local credential canary");
    a.file("index.sqlite", "synthetic index canary");
    b.file(
        "work-items/local-note.txt",
        "keep this non-document byte-for-byte",
    );
    b.file(
        "notes/local.md",
        "# Local Markdown outside the supported family",
    );
    let export = [
        "sync",
        "export",
        "--id",
        PARENT,
        "--id",
        CHILD,
        "--id",
        PREREQUISITE,
    ];
    a.run(&["sync", "export"], 2);
    stderr_contains(
        a.run(&["sync", "export", "--id", CHILD], 1),
        "requires explicitly selecting",
    );
    stderr_contains(
        b.run(&["sync", "export", "--id", LEGACY], 1),
        "unsupported logical sync object",
    );
    let bytes = a.run(&export, 0).stdout;
    assert_eq!(
        a.run(
            &[
                "sync",
                "export",
                "--id",
                PREREQUISITE,
                "--id",
                CHILD,
                "--id",
                PARENT
            ],
            0
        )
        .stdout,
        bytes,
    );
    let package = tmp.path().join("initial.json");
    fs::write(&package, &bytes).unwrap();
    let decoded: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(decoded["project_refs"], json!([PROJECT_A, PROJECT_B]));
    assert_eq!(decoded["work_items"].as_array().unwrap().len(), 3);
    let encoded = String::from_utf8(bytes).unwrap();
    for excluded in ["canary", LOCAL, "local-note", "source-one", "source-two"] {
        assert!(!encoded.contains(excluded));
    }
    let before = b.files("before_missing_project");
    let missing = b.preview(&package, 1);
    assert!(missing["confirmation"].is_null());
    assert!(missing["problems"][0].as_str().unwrap().contains(PROJECT_B));
    assert_eq!(b.files("after_missing_project"), before);
    b.project("local-two", PROJECT_B);

    let before = b.files("before_preview");
    let preview = b.preview(&package, 0);
    for row in preview["work_items"].as_array().unwrap() {
        assert_eq!(row["disposition"], "create");
    }
    assert_eq!(b.files("after_preview"), before);
    b.run(&["sync", "apply", package.to_str().unwrap()], 2);
    b.apply(&package, &"f".repeat(64), 1);
    assert_eq!(b.files("after_missing_or_wrong_confirmation"), before);

    let malformed = tmp.path().join("malformed.json");
    let mut unknown = decoded.clone();
    unknown["schema"] = json!("mcbtodo.logical-sync/v9000");
    unknown["future_shape"] = json!(true);
    fs::write(&malformed, serde_json::to_vec(&unknown).unwrap()).unwrap();
    stderr_contains(
        b.apply(&malformed, confirmation(&preview), 1),
        "unsupported logical sync schema",
    );
    fs::write(&malformed, b"{").unwrap();
    stderr_contains(
        b.apply(&malformed, confirmation(&preview), 1),
        "reading logical sync package version",
    );
    let mut corrupt = decoded.clone();
    corrupt["work_items"][0]["markdown"] = json!("modified without digest");
    fs::write(&malformed, serde_json::to_vec(&corrupt).unwrap()).unwrap();
    stderr_contains(
        b.apply(&malformed, confirmation(&preview), 1),
        "invalid revision",
    );
    let mut with_path = decoded.clone();
    with_path["work_items"][0]["path"] = json!("../elsewhere.md");
    fs::write(&malformed, serde_json::to_vec(&with_path).unwrap()).unwrap();
    stderr_contains(
        b.apply(&malformed, confirmation(&preview), 1),
        "unknown field `path`",
    );
    let mut missing_ref = decoded.clone();
    missing_ref["work_items"].as_array_mut().unwrap().remove(0);
    fs::write(&malformed, serde_json::to_vec(&missing_ref).unwrap()).unwrap();
    stderr_contains(
        b.apply(&malformed, confirmation(&preview), 1),
        "missing native reference",
    );
    let mut cycle = decoded.clone();
    let markdown = format!(
        "---\nschema: mcbtodo.work-item/v2\nid: {CHILD}\nparent_id: {PARENT}\ndepends_on: [{CHILD}]\n---\n\n# Self dependency\n"
    );
    cycle["work_items"][1]["revision"] = json!(digest(markdown.as_bytes()));
    cycle["work_items"][1]["markdown"] = json!(markdown);
    fs::write(&malformed, serde_json::to_vec(&cycle).unwrap()).unwrap();
    assert!(
        b.preview(&malformed, 1)["problems"][0]
            .as_str()
            .unwrap()
            .contains("invalid projected Vault")
    );
    b.apply(&malformed, confirmation(&preview), 1);
    assert_eq!(b.files("after_all_rejections"), before);

    let applied = json_output(b.apply(&package, confirmation(&preview), 0));
    assert_eq!(applied["published"], 3);
    let after = b.files("after_initial_apply");
    for (path, hash) in &before {
        assert_eq!(after.get(path), Some(hash));
    }
    assert_eq!(
        json_output(b.apply(&package, confirmation(&preview), 0))["unchanged"],
        3
    );
    assert_eq!(b.files("after_duplicate"), after);
    b.run(&["validate"], 0);
    let child = b.item_json(CHILD);
    eprintln!("restarted child {child}");
    assert_eq!(child["work_item"]["parent_id"], PARENT);
    assert_eq!(child["project_id"], PROJECT_A);
    assert_eq!(child["work_item"]["depends_on"], json!([PREREQUISITE]));
    assert_eq!(b.item_json(PREREQUISITE)["project_id"], PROJECT_B);
    assert_eq!(b.run(&export, 0).stdout, encoded.as_bytes());

    let base = package.to_str().unwrap();
    let change = |vault: &Fixture, id: &str, status: &str| {
        let row = vault.item_json(id);
        vault.run(
            &[
                "vault",
                "set-work-item-status",
                "--id",
                id,
                "--revision",
                row["revision"].as_str().unwrap(),
                "--status",
                status,
            ],
            0,
        );
    };
    let mut update_export = export.to_vec();
    update_export.extend(["--base", base]);
    change(&b, PREREQUISITE, "completed");
    let return_package = tmp.path().join("return.json");
    fs::write(&return_package, b.run(&update_export, 0).stdout).unwrap();
    let reviewed_return = a.preview(&return_package, 0);
    assert_eq!(
        a.apply(&return_package, confirmation(&reviewed_return), 0)
            .status
            .code(),
        Some(0)
    );
    assert_eq!(
        a.item_json(PREREQUISITE)["work_item"]["status"],
        "completed"
    );
    assert!(
        !a.root
            .join(format!("work-items/{PREREQUISITE}.md"))
            .exists()
    );
    assert_eq!(a.run(&export, 0).stdout, b.run(&export, 0).stdout);
    let journal = a.root.join(".mcbtodo-events.sqlite3");
    assert_eq!(fs::read(&journal).unwrap(), b"synthetic database canary");
    // The ordinary status command below uses its own completion journal.
    fs::remove_file(journal).unwrap();

    change(&a, PARENT, "in_progress");
    let update = tmp.path().join("a-update.json");
    fs::write(&update, a.run(&update_export, 0).stdout).unwrap();
    let reviewed = b.preview(&update, 0);
    assert_eq!(reviewed["work_items"][0]["disposition"], "update");
    change(&b, PARENT, "waiting_review");
    let before_conflict = b.files("diverged_b");
    let blocked = b.preview(&update, 1);
    assert_eq!(blocked["work_items"][0]["disposition"], "stale_revision");
    stderr_contains(
        b.apply(&update, confirmation(&reviewed), 1),
        "stale_revision",
    );
    assert_eq!(b.files("after_stale_a_package"), before_conflict);
    let reverse = tmp.path().join("b-update.json");
    fs::write(&reverse, b.run(&update_export, 0).stdout).unwrap();
    let before_conflict = a.files("diverged_a");
    assert_eq!(
        a.preview(&reverse, 1)["work_items"][0]["disposition"],
        "stale_revision"
    );
    assert_eq!(a.files("after_stale_b_package"), before_conflict);
}

#[test]
fn export_rejects_duplicate_ids_before_opening_the_base_package() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = Fixture::new(tmp.path(), "duplicate");
    let output = vault.run(
        &[
            "sync", "export", "--id", PARENT, "--id", PARENT, "--base", "absent",
        ],
        1,
    );
    assert!(String::from_utf8_lossy(&output.stderr).contains("duplicate WorkItem UUID"));
}
