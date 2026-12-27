//! Real users of a disposable daemon. Agent inputs re-exec this Rust binary,
//! without a model, network service, developer credentials or a shell script.
use super::{
    session::{Lines, Session},
    *,
};
use serde_json::json;
use std::os::unix::{fs::DirBuilderExt, net::UnixDatagram};

const DATE: &str = "2026-12-19";
const ITEM: &str = "校对报告";
const REVISED: &str = "校对月报";
const SUBMIT: &str = "workspace_submit";

pub(crate) fn fixture(provider: &str) -> Result<()> {
    for key in ["HOME", "PATH", "XDG_CONFIG_HOME", "MCB_SESSION"] {
        ensure!(std::env::var_os(key).is_none(), "inherited {key}");
    }
    let input: Value = serde_json::from_reader(std::io::stdin().lock())?;
    let prompt = text(&input["prompt"])?;
    let response = match provider {
        "reader" => {
            ensure!(input == json!({"prompt":"read"}), "extra context");
            json!({"message":"/done"})
        }
        "disconnect" => {
            ensure!(input == json!({"prompt":"read"}), "extra context");
            return Ok(());
        }
        "writer" => {
            let zone = text(&input["timezone"])?;
            ensure!(
                input
                    == json!({"prompt":prompt,"date":DATE,"timezone":zone,
                    "focus":{"title":ITEM,"due":null,"block":null,"ready":true}}),
                "unexpected focus"
            );
            let mut edit = json!({"action":"edit","title":REVISED});
            if prompt == "redirect" {
                edit["id"] = json!("90000000-0000-4000-8000-000000000000");
            }
            json!({"message":"建议改名","edits":[edit]})
        }
        "pause" => {
            // Explicit rendezvous with the test. Revoke between dispatch and
            // response without relying on machine speed or a fixed sleep.
            ensure!(input == json!({"prompt":prompt}), "extra context");
            let ready = UnixDatagram::bind(std::env::current_dir()?.join("ready"))?;
            ready.set_read_timeout(Some(Duration::from_secs(8)))?;
            ready.send_to(b"?", prompt)?;
            ready.recv(&mut [0])?;
            json!({"message":"late reply"})
        }
        _ => bail!("unknown fixture"),
    };
    println!("{response}");
    Ok(())
}

fn configure(ws: &Workspace) -> Result<()> {
    let path = ws.paths.config_path().with_file_name("shell-agents.toml");
    let dir = path.parent().context("missing config directory")?;
    fs::create_dir_all(dir)?;
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    // A concurrent cargo build can replace target/debug/xtask, leaving
    // current_exe() with a deleted path. Pin this running fixture's inode.
    let program = dir.join("shell-fixture");
    fs::copy("/proc/self/exe", &program)?;
    fs::set_permissions(&program, fs::Permissions::from_mode(0o700))?;
    let mut profiles = json!({});
    for name in ["reader", "writer", "pause", "disconnect"] {
        profiles[name] =
            json!({"program":program,"args":["shell-fixture",name],"timeout_ms":10000});
    }
    fs::write(path, toml::to_string(&json!({"agents":profiles}))?)?;
    Ok(())
}

pub(super) fn cli(ws: &Workspace, args: &[&str]) -> Result<Value> {
    serde_json::from_str(&ws.cli(args)?).with_context(|| format!("mcbtodo {args:?} JSON"))
}

// These fixtures start with one personal grant at the root. Subscope
// management decisions must still cite that exact source in their receipts.
pub(super) fn bootstrap_grant(ws: &Workspace) -> Result<Value> {
    let grants = cli(ws, &["grants"])?;
    let user = cli(ws, &["whoami"])?;
    let mut roots = list(&grants)?.iter().filter(|g| {
        g["user"] == user["user"]["id"]
            && g["scope"] == user["cursor"]["root"]
            && g["rights"] == json!(["manage"])
            && g["revoked"] == false
    });
    let id = &roots.next().context("missing personal management grant")?["id"];
    ensure!(id.is_string() && roots.next().is_none());
    Ok(id.clone())
}

pub(super) fn denied(ws: &Workspace, args: &[&str], reason: &str) -> Result<()> {
    let output = ws.command("mcbtodo").args(args).output()?;
    let error = String::from_utf8_lossy(&output.stderr);
    ensure!(
        !output.status.success() && output.stdout.is_empty() && error.contains(reason),
        "expected {args:?} to fail with {reason}: {error}"
    );
    Ok(())
}

pub(super) fn account(ws: &Workspace, scope: &str, name: &str) -> Result<(Workspace, Value)> {
    let user = cli(ws, &["user", "add", name])?;
    let path = ws.paths.home_dir().join(name);
    let opened = cli(
        ws,
        &[
            "--scope",
            scope,
            "session",
            "open",
            text(&user["id"])?,
            "--out",
            path.to_str().context("session path")?,
        ],
    )?;
    ensure!(
        fs::metadata(&path)?.permissions().mode() & 0o777 == 0o600
            && opened.get("secret").is_none()
            && opened.get("verifier").is_none(),
        "session disclosure"
    );
    let ws = ws.authenticated(path);
    let info = cli(&ws, &["whoami"])?;
    ensure!(
        info["user"] == user
            && user["owner"] == false
            && info["scope"] == scope
            && text(&info["session"])? == opened["id"]
            && list(&info["rights"])?.is_empty(),
        "opening a session must bind one user and scope without granting access"
    );
    Ok((ws, info))
}

// Open the same restricted account in both interactive clients. Inspect the
// decision from the owner process so UI status alone cannot pass the test.
pub(super) fn interactive(
    ws: &Workspace,
    drive: impl FnOnce(&Workspace) -> Result<()>,
) -> Result<()> {
    ws.cli(&["workspace", "init", "Shell"])?;
    let _daemon = ws.start()?;
    let root = cli(ws, &["whoami"])?;
    let scope = text(&root["scope"])?;
    ws.cli(&["add", ITEM])?;
    configure(ws)?;
    let (peer, identity) = account(ws, scope, "peer")?;
    let uid = text(&identity["user"]["id"])?;
    let grant = cli(ws, &["grant", uid, "--rights", "read,draft"])?;
    drive(&peer)?;
    let log = cli(ws, &["audit"])?;
    let last = list(&log)?.last().context("missing draft")?;
    ensure!(
        last["actor"]["user"] == uid
            && last["actor"]["session"] == identity["session"]
            && last["actor"]["grant"] == grant["id"]
            && last["actor"]["input"] == "agent:writer",
        "wrong User or input in UI draft"
    );
    let id = text(&last["effect"]["plan"]["id"])?;
    let p = ws.json(&["plan", "show", id])?;
    ensure!(
        p["status"] == "draft"
            && p["rows"][0]["after"] == REVISED
            && ws.json(&["show", ITEM])?["rows"][0]["item"]["title"] == ITEM
    );
    Ok(())
}

pub(super) struct Team {
    lead: Workspace,
    pub(super) peer: Workspace,
    parent: String,
    pub(super) grant: String,
    pub(super) scope: String,
    pub(super) item: String,
}

impl Team {
    pub(super) fn create(ws: &Workspace) -> Result<Self> {
        let created = cli(ws, &["workspace", "scope", "编辑"])?;
        let scope = text(&created["created"][0])?;
        let item = ws.cli(&["add", ITEM, "--to", scope, "--ids"])?;
        let (lead, first) = account(ws, scope, "lin")?;
        let (peer, second) = account(ws, scope, "mei")?;
        let direct = cli(
            ws,
            &[
                "--scope",
                scope,
                "grant",
                text(&first["user"]["id"])?,
                "--rights",
                "read,draft,write,delegate",
            ],
        )?;
        let parent = text(&direct["id"])?;
        let target = text(&second["user"]["id"])?;
        denied(
            &lead,
            &["grant", target, "--via", parent, "--rights", "read,decide"],
            "permission_denied",
        )?;
        let delegated = cli(
            &lead,
            &[
                "grant",
                target,
                "--via",
                parent,
                "--rights",
                "read,draft,write",
            ],
        )?;
        ensure!(
            delegated["parent"] == parent
                && delegated["issuer"] == first["user"]["id"]
                && delegated["user"] == target
                && delegated["scope"] == scope,
            "lost delegation lineage"
        );
        Ok(Self {
            lead,
            peer,
            scope: scope.into(),
            parent: parent.into(),
            grant: text(&delegated["id"])?.into(),
            item: item.trim().into(),
        })
    }

    fn edit(&self, n: usize, cursor: &Value) -> Value {
        json!({"request":{
            "request_id":format!("90000000-0000-4000-8000-{n:012}"),"base":cursor,
            "actions":[{"op":"edit","id":self.item,"title":format!("edition-{n}")}]
        }})
    }
}

fn shell(ws: &Workspace) -> Result<Lines> {
    let mut cmd = ws.command("mcbtodo");
    cmd.args(["shell", "--date", DATE]);
    Lines::spawn(cmd)
}

fn turn(session: &mut Lines, input: &str, ok: bool) -> Result<Value> {
    let reply = session.turn(input)?;
    ensure!(reply["ok"] == ok, "{input} unexpected reply: {reply}");
    Ok(reply)
}

fn root_shell(ws: &Workspace, scope: &str, root: &str) -> Result<()> {
    let mut console = shell(ws)?;
    let who = turn(&mut console, "/whoami", true)?;
    ensure!(who["scope"] == root && who["user"] == cli(ws, &["whoami"])?["user"]["id"]);
    turn(&mut console, "/agent reader", true)?;
    turn(&mut console, &format!("/scope {scope}"), true)?;
    turn(&mut console, "/ask read", false)?;
    turn(&mut console, &format!("/scope {root}"), true)?;
    let back = turn(&mut console, "/ask read", true)?;
    ensure!(back["scope"] == root && text(&back["message"])?.contains("/done"));
    ensure!(
        back["question_status"] == "received",
        "missing reply evidence"
    );
    turn(&mut console, "/agent disconnect", true)?;
    let lost = turn(&mut console, "/ask read", false)?;
    ensure!(
        lost["question_status"] == "unknown" && !lost.to_string().contains("/done"),
        "an interrupted turn reused another reply"
    );
    console.finish()
}

fn revoke_live(ws: &Workspace, console: &mut Lines, parent: &str) -> Result<()> {
    turn(console, "/agent pause", true)?;
    let path = ws.paths.home_dir().join("rendezvous");
    let socket = UnixDatagram::bind(&path)?;
    socket.set_read_timeout(Some(Duration::from_secs(8)))?;
    thread::scope(|s| -> Result<()> {
        let pending = s.spawn(|| turn(console, &format!("/ask {}", path.display()), false));
        let (_, sender) = socket.recv_from(&mut [0])?;
        let grant = cli(ws, &["revoke", parent])?;
        socket.send_to_addr(b"!", &sender)?;
        let reply = pending
            .join()
            .map_err(|_| anyhow::anyhow!("shell failed"))??;
        ensure!(grant["revoked"] == true && !reply.to_string().contains("late reply"));
        Ok(())
    })
}

pub(crate) fn run(bin: &Path) -> Result<()> {
    let scratch = private_dir(&std::env::temp_dir())?;
    let ws = Workspace::new(bin, scratch.path())?;
    let init = cli(&ws, &["workspace", "init", "日报"])?;
    let root = text(&init["root"])?;
    let mut daemon = ws.start()?;
    configure(&ws)?;
    let outside = ws.cli(&["add", "保留", "--ids"])?;
    let t = Team::create(&ws)?;
    root_shell(&ws, &t.scope, root)?;
    let peer = cli(&t.peer, &["whoami"])?;
    let actor = |input| {
        json!({"user":peer["user"]["id"],"session":peer["session"],
        "scope":t.scope,"grant":t.grant,"input":input})
    };
    let mut console = shell(&t.peer)?;
    let mut mcp = Session::scoped(&t.peer, &t.scope, true)?;
    let target = json!({"target":t.item});
    let board = mcp.call("daily_workbench", json!({"date":DATE}))?;
    ensure!(
        list(&board["view"]["rows"])?.len() == 1
            && board["view"]["rows"][0]["item"]["id"] == t.item
    );
    mcp.rejected(
        "daily_show",
        json!({"target":outside.trim()}),
        "invalid_request",
    )?;
    denied(&t.peer, &["audit"], "permission_denied")?;
    denied(&t.peer, &["--scope", root, "next", "--ids"], "scope")?;
    turn(&mut console, &format!("/scope {root}"), false)?;
    turn(&mut console, "/agent reader", true)?;
    let answer = turn(&mut console, "/ask read", true)?;
    ensure!(
        text(&answer["message"])?.contains("/done") && answer["cursor"] == board["view"]["cursor"]
    );
    turn(&mut console, "/agent writer", true)?;
    turn(&mut console, &format!("/focus {}", t.item), true)?;
    t.lead.cli(&["edit", &t.item, "修订中"])?;
    let stale = turn(&mut console, "/ask --focus rewrite", false)?;
    ensure!(
        stale["question_status"] == "not_sent",
        "silently retargeted an older prompt"
    );
    t.lead.cli(&["edit", &t.item, ITEM])?;
    turn(&mut console, &format!("/focus {ITEM}"), true)?;
    turn(&mut console, "/ask --focus redirect", false)?;
    let draft = turn(&mut console, "/ask --focus rewrite", true)?;
    ensure!(draft["user"] == peer["user"]["id"] && draft["scope"] == t.scope);
    let id = text(&draft["plan"])?;
    let review = turn(&mut console, "/review", true)?;
    let diff = text(&review["message"])?;
    ensure!(
        diff.contains(ITEM)
            && diff.contains(REVISED)
            && diff.contains("只读预览")
            && !diff.contains("/confirm"),
        "review omitted the change"
    );
    let denied_confirm = turn(&mut console, "/confirm", false)?;
    ensure!(text(&denied_confirm["error"])?.contains("decide"));
    let plan = mcp.call("daily_plan_show", json!({"id":id}))?;
    ensure!(
        plan["source"] == "agent:writer"
            && plan["rows"][0]["before"] == ITEM
            && plan["rows"][0]["after"] == REVISED
            && plan["status"] == "draft"
    );
    let apply = ["plan", "apply", id, "--proof", text(&plan["proof"])?];
    denied(&t.peer, &apply, "permission_denied")?;
    let mut planner = Session::planner(&t.peer)?;
    ensure!(planner.call("daily_whoami", json!({}))? == cli(&t.peer, &["whoami"])?);
    planner.rejected(
        "daily_plan_apply",
        json!({"id":id,"proof":plan["proof"]}),
        "permission_denied",
    )?;
    planner.finish()?;
    let accepted = ws.json(&[&["--scope", &t.scope][..], &apply].concat())?;
    let view = mcp.call("daily_show", target.clone())?;
    ensure!(accepted["status"] == "applied" && view["rows"][0]["item"]["title"] == REVISED);
    let request = t.edit(1, &view["cursor"]);
    let receipt = mcp.call(SUBMIT, request.clone())?;
    ensure!(receipt["actor"] == actor("mcp") && mcp.call(SUBMIT, request.clone())? == receipt);
    let mut other = Session::scoped(&t.lead, &t.scope, true)?;
    other.rejected(SUBMIT, request.clone(), "permission_denied")?;
    other.finish()?;
    // A live named connection may retry its own commit across a restart.
    // The same retry must fail immediately once the parent grant is revoked.
    daemon = restart(&ws, daemon, &t.peer)?;
    ensure!(mcp.call(SUBMIT, request.clone())? == receipt);
    revoke_live(&ws, &mut console, &t.parent)?;
    turn(&mut console, "/ask read", false)?;
    console.finish()?;
    mcp.rejected(SUBMIT, request.clone(), "permission_denied")?;
    mcp.rejected("daily_show", target.clone(), "permission_denied")?;

    let mut replacement = restart(&ws, daemon, &t.peer)?;
    mcp.rejected(SUBMIT, request, "permission_denied")?;
    let revoked = cli(&t.peer, &["whoami"])?;
    ensure!(
        list(&revoked["rights"])?.is_empty() && mcp.call("daily_whoami", json!({}))? == revoked
    );
    let audit = cli(&ws, &["audit"])?;
    let commits = list(&audit)?;
    let owner = cli(&ws, &["whoami"])?;
    let approval = json!({"user":owner["user"]["id"],"scope":t.scope,"session":null,
        "grant":bootstrap_grant(&ws)?,"input":"cli"});
    ensure!(
        commits.iter().filter(|r| **r == receipt).count() == 1,
        "duplicate or missing receipt"
    );
    for (cursor, expected) in [
        (&draft["cursor"], actor("agent:writer")),
        (&view["cursor"], approval),
    ] {
        ensure!(
            commits
                .iter()
                .any(|r| r["actor"] == expected && r["cursor"] == *cursor),
            "lost audit attribution for {expected}"
        );
    }
    let uid = text(&peer["user"]["id"])?;
    cli(
        &ws,
        &["--scope", &t.scope, "grant", uid, "--rights", "read"],
    )?;
    let after = mcp.call("daily_show", target.clone())?;
    ensure!(after["rows"][0]["item"]["title"] == "edition-1");
    mcp.rejected(SUBMIT, t.edit(2, &after["cursor"]), "permission_denied")?;
    // Reverse the roles. The same independent User now decides a plan
    // from the owner through MCP, without obtaining direct write access.
    let key = ws.cli(&[
        "--scope", &t.scope, "plan", "draft", "--due", &t.item, DATE, "--ids",
    ])?;
    let key = key.trim();
    let decision = cli(
        &ws,
        &["--scope", &t.scope, "grant", uid, "--rights", "read,decide"],
    )?;
    let mut picker = Session::planner(&t.peer)?;
    let preview = picker.call("daily_plan_show", json!({"id":key}))?;
    let decision_args = json!({"id":key,"proof":preview["proof"]});
    let applied = picker.call("daily_plan_apply", decision_args)?;
    ensure!(applied["status"] == "applied");
    let undo = json!({"id":key,"proof":applied["proof"]});
    cli(&ws, &["revoke", text(&decision["id"])?])?;
    picker.rejected("daily_plan_undo", undo, "permission_denied")?;
    ensure!(picker.call("daily_plan_show", json!({"id":key}))?["status"] == "applied");
    let last = cli(&ws, &["audit"])?;
    ensure!(list(&last)?.iter().any(|r| r["effect"]["plan"]["id"] == key
        && r["actor"]["input"] == "mcp"
        && r["actor"]["user"] == uid
        && r["actor"]["grant"] == decision["id"]));
    picker.finish()?;
    cli(&ws, &["session", "close", text(&peer["session"])?])?;
    let sessions = cli(&ws, &["session", "list"])?;
    ensure!(
        list(&sessions)?.iter().any(|s| s["id"] == peer["session"]
            && s["closed"] == true
            && s.get("verifier").is_none())
    );
    mcp.rejected("daily_show", target, "authentication")?;
    mcp.finish()?;
    project_plan(&ws)?;
    denied(&ws, &["backup", "snapshot"], "workspace owner")?;
    ensure!(!ws.paths.home_dir().join("snapshot").try_exists()?);
    replacement.stop()?;
    change_device(&ws, &t, uid, key, text(&applied["proof"])?)?;
    println!(
        "Scope Shell passed: scoped inputs, delegated review, live revocation, session close, offline restore and reauthorization"
    );
    Ok(())
}

// A draft-only account starts from an empty project. The owner reviews in
// another client. No model, SQL fixture or shared client state is involved.
fn project_plan(ws: &Workspace) -> Result<()> {
    let created = cli(
        ws,
        &[
            "workspace",
            "scope",
            "Rust OS",
            "--project",
            "--from",
            "2026-11-20",
            "--through",
            "2027-03-01",
            "--due",
            "2027-03-01",
        ],
    )?;
    let scope = text(&created["created"][0])?;
    let projects = cli(ws, &["workspace", "scopes", "--on", "2026-11-20"])?;
    ensure!(projects[0]["id"] == scope && projects[0]["project"]["due"] == "2027-03-01");
    ensure!(
        list(&ws.json(&["--scope", scope, "today", "--date", "2026-11-20"])?["rows"])?.is_empty()
    );
    let note = "# Rust OS\n\n页表管理\n";
    let resource: Value = serde_json::from_str(&ws.input(
        &["workspace", "resource", "put", "--home", scope],
        Some(note),
    )?)?;
    let doc = text(&resource["created"][0])?;
    ws.cli(&["workspace", "link", scope, doc])?;
    let (writer, info) = account(ws, scope, "planner")?;
    let user = text(&info["user"]["id"])?;
    cli(
        ws,
        &["--scope", scope, "grant", user, "--rights", "read,draft"],
    )?;
    let mut agent = Session::project_planner(&writer)?;
    agent.rejected("scope_notes", json!({}), "permission_denied")?;
    let notes = cli(
        ws,
        &["--scope", scope, "grant", user, "--rights", "read,notes"],
    )?;
    let mut plain = Session::reader(&writer)?;
    plain.denied("scope_notes", json!({}))?;
    plain.finish()?;
    let context = agent.call("scope_notes", json!({}))?;
    ensure!(
        list(&context["notes"])?.len() == 1
            && context["notes"][0]["text"] == note
            && context["notes"][0]["resource"] == doc
            && context["omitted"] == 0
            && context == cli(&writer, &["notes"])?
    );
    let mut reading = shell(&writer)?;
    ensure!(text(&turn(&mut reading, "/notes", true)?["message"])?.contains("页表管理"));
    cli(ws, &["revoke", text(&notes["id"])?])?;
    agent.rejected("scope_notes", json!({}), "permission_denied")?;
    turn(&mut reading, "/notes", false)?;
    reading.finish()?;
    let edits = json!({"edits":[
        {"action":"create","key":"test","title":"运行测试","requires":["@map","@translate"]},
        {"action":"create","key":"map","title":"映射","requires":["@read"]},
        {"action":"create","key":"translate","title":"地址转换","requires":["@read"]},
        {"action":"create","key":"read","title":"阅读 Sv39","requires":[]}
    ]});
    // A failed reread or another tool call must not erase an earlier read.
    agent.rejected("daily_plan_draft", edits.clone(), "permission_denied")?;
    cli(
        ws,
        &["--scope", scope, "grant", user, "--rights", "read,notes"],
    )?;
    agent.call("daily_whoami", json!({}))?;
    let draft = agent.call("daily_plan_draft", edits.clone())?;
    ensure!(
        draft["basis"]["notes"][0]["revision"] == context["notes"][0]["revision"]
            && draft["basis"]["notes"][0]["included"] == true
            && draft["basis"]["omitted"] == 0
            && !draft.to_string().contains("页表管理")
    );
    let id = text(&draft["id"])?;
    let review = ws.json(&["--scope", scope, "plan", "show", id])?;
    ensure!(draft["rows"] == review["rows"] && draft["proof"] == review["proof"]);
    ensure!(
        ws.cli(&["--scope", scope, "next", "--ids"])?
            .trim()
            .is_empty()
    );
    agent.rejected(
        "daily_plan_apply",
        json!({"id":id,"proof":draft["proof"]}),
        "permission_denied",
    )?;
    let partial = ws.json(&[
        "--scope",
        scope,
        "plan",
        "revise",
        id,
        "--only",
        "2,4",
        "--proof",
        text(&draft["proof"])?,
    ])?;
    ensure!(partial["basis"] == draft["basis"]);
    let applied = ws.json(&[
        "--scope",
        scope,
        "plan",
        "apply",
        id,
        "--proof",
        text(&partial["proof"])?,
    ])?;
    ensure!(list(&agent.call("daily_workbench", json!({}))?["view"]["rows"])?.len() == 2);
    ws.json(&[
        "--scope",
        scope,
        "plan",
        "undo",
        id,
        "--proof",
        text(&applied["proof"])?,
    ])?;
    ensure!(list(&agent.call("daily_workbench", json!({}))?["view"]["rows"])?.is_empty());
    let full = agent.call("daily_plan_draft", edits)?;
    let id = text(&full["id"])?;
    let result = ws.json(&[
        "--scope",
        scope,
        "plan",
        "apply",
        id,
        "--proof",
        text(&full["proof"])?,
    ])?;
    let item = |i: usize| text(&result["rows"][i]["id"]);
    ensure!(ws.cli(&["workspace", "resource", "read", doc])? == note);
    ensure!(ws.cli(&["--scope", scope, "next", "--ids"])?.trim() == item(3)?);
    ws.cli(&[
        "--scope",
        scope,
        "schedule",
        item(1)?,
        "2026-11-20T09:00",
        "11:00",
    ])?;
    let today = agent.call("daily_today", json!({"date":"2026-11-20"}))?;
    ensure!(today["rows"][0]["item"]["id"] == item(1)? && today["rows"][0]["ready"] == false);
    let selection = format!("{}\n{}\n{}\n", item(1)?, item(2)?, item(3)?);
    let check: Value = serde_json::from_str(&ws.input(
        &["--scope", scope, "done", "--stdin", "--json", "--preview"],
        Some(&selection),
    )?)?;
    let receipt: Value = serde_json::from_str(&ws.input(
        &[
            "--scope",
            scope,
            "done",
            "--stdin",
            "--json",
            "--confirm",
            text(&check["proof"])?,
        ],
        Some(&selection),
    )?)?;
    ensure!(
        receipt["unlocked"] == json!([item(0)?]),
        "wrong project unlock: {receipt}"
    );
    let latest = agent.call("daily_plan_show", json!({"id":id}))?;
    ensure!(
        !list(&latest["issues"])?.is_empty(),
        "cannot remove completed work"
    );
    // A script can pass the exact response of a previous notes call. Other
    // work changed the global cursor in the meantime, but not these notes.
    let file = ws.paths.home_dir().join("read-notes.json");
    fs::write(&file, serde_json::to_vec(&context)?)?;
    let args = [
        "--scope",
        scope,
        "plan",
        "draft",
        "--notes-basis",
        file.to_str().context("temporary notes")?,
        "--due",
        item(0)?,
        "2026-11-21",
    ];
    let scripted = ws.json(&args)?;
    ensure!(scripted["basis"] == draft["basis"]);
    let draft_id = text(&scripted["id"])?;
    let revision = text(&context["notes"][0]["revision"])?;
    ws.input(
        &[
            "workspace",
            "resource",
            "put",
            "--id",
            doc,
            "--revision",
            revision,
        ],
        Some("# 新说明"),
    )?;
    denied(ws, &args, "invalid_request")?;
    let changed = agent.call("daily_plan_show", json!({"id":draft_id}))?;
    ensure!(changed["proof"] != scripted["proof"] && !list(&changed["issues"])?.is_empty());
    denied(
        ws,
        &[
            "--scope",
            scope,
            "plan",
            "apply",
            draft_id,
            "--proof",
            text(&changed["proof"])?,
        ],
        "plan_blocked",
    )?;
    fs::remove_file(file)?;
    agent.finish()
}

fn change_device(
    source: &Workspace,
    team: &Team,
    user: &str,
    plan: &str,
    old_proof: &str,
) -> Result<()> {
    let snapshot = cli(source, &["backup", "snapshot"])?;
    let home = private_dir(&std::env::temp_dir())?;
    let target = Workspace::new(&source.bin, home.path())?;
    let bundle = source.paths.home_dir().join("snapshot");
    let archive = bundle.to_str().context("backup path")?;
    ensure!(cli(&target, &["backup", "--verify", archive])? == snapshot);
    fs::DirBuilder::new()
        .mode(0o700)
        .create(target.paths.data_dir())?;
    let result = cli(&target, &["restore", archive, ".mcbtodo/vault"])?;
    ensure!(result["snapshot"] == snapshot && !target.paths.state_dir().try_exists()?);
    let daemon = target.start()?;
    let head = cli(&target, &["workspace", "head"])?;
    ensure!(
        head == result["head"]
            && head["root"] == snapshot["cursor"]["root"]
            && head["epoch"] != snapshot["cursor"]["epoch"]
    );

    // The original ticket was still open at capture. Even substituting the
    // new public epoch cannot revive its secret or any of its ordinary grants.
    let old = team.lead.session.as_ref().context("lead ticket")?;
    denied(
        &target.authenticated(old.clone()),
        &["whoami"],
        "authentication",
    )?;
    let mut stale: Value = serde_json::from_slice(&fs::read(old)?)?;
    stale["epoch"] = head["epoch"].clone();
    let mut copy = tempfile::NamedTempFile::new_in(home.path())?;
    copy.write_all(&serde_json::to_vec(&stale)?)?;
    denied(
        &target.authenticated(copy.path().to_owned()),
        &["whoami"],
        "authentication",
    )?;

    let scope = &team.scope;
    denied(
        &target,
        &["--scope", scope, "plan", "undo", plan, "--proof", old_proof],
        "stale_plan_proof",
    )?;
    ensure!(cli(&target, &["workspace", "head"])? == head);
    let preview = target.json(&["--scope", scope, "plan", "show", plan])?;
    ensure!(preview["status"] == "applied" && preview["proof"] != old_proof);
    cli(
        &target,
        &["--scope", scope, "session", "open", user, "--out", "new"],
    )?;
    let peer = target.authenticated(home.path().join("new"));
    let identity = cli(&peer, &["whoami"])?;
    ensure!(identity["user"]["id"] == user && list(&identity["rights"])?.is_empty());
    denied(&peer, &["show", &team.item], "permission_denied")?;
    let read = cli(
        &target,
        &["--scope", scope, "grant", user, "--rights", "read"],
    )?;
    let _restarted = restart(&target, daemon, &peer)?;
    ensure!(peer.json(&["show", &team.item])?["rows"][0]["item"]["title"] == "edition-1");
    daily_questions(&target, &peer, team, user, text(&read["id"])?)
}

fn daily_questions(
    owner: &Workspace,
    peer: &Workspace,
    team: &Team,
    user: &str,
    read: &str,
) -> Result<()> {
    let scoped = |args: &[&str]| owner.cli(&[&["--scope", &team.scope][..], args].concat());
    owner.cli(&["due", "保留", DATE])?;
    scoped(&["add", "等待复核", "--after", &team.item])?;
    scoped(&["due", "等待复核", DATE])?;
    scoped(&[
        "--timezone",
        "UTC",
        "schedule",
        "等待复核",
        "2026-12-19T16:15",
        "17:00",
    ])?;
    scoped(&["add", "整理附件"])?;
    scoped(&["add", "预订会议室"])?;
    scoped(&["due", "预订会议室", "2026-12-21"])?;
    scoped(&["schedule", "预订会议室", "2026-12-21T12:00", "13:00"])?;
    let mut cmd = peer.command("mcbtodo");
    cmd.args(["--timezone", "Asia/Shanghai", "shell", "--date", DATE]);
    let mut console = Lines::spawn(cmd)?;
    let message = |console: &mut Lines, input| -> Result<String> {
        let reply = turn(console, input, true)?;
        ensure!(reply["scope"] == team.scope);
        Ok(text(&reply["message"])?.into())
    };
    let today = message(&mut console, "今天")?;
    ensure!(
        today == message(&mut console, "/today")?
            && today.contains("等待复核 · 2026-12-19 截止 · 受阻")
            && today.contains("edition-1")
            && !today.contains("00:15")
            && !today.contains("整理附件")
            && !today.contains("预订会议室")
            && !today.contains("保留"),
        "wrong day or scope: {today}"
    );
    let next = message(&mut console, "下一步")?;
    let same = message(&mut console, "/next")?;
    let expected = peer.json(&["next"])?;
    let actual: Vec<_> = next
        .lines()
        .skip(1)
        .map(|s| s.split(" · ").next().unwrap())
        .collect();
    let titles = list(&expected["rows"])?
        .iter()
        .map(|r| text(&r["item"]["title"]))
        .collect::<Result<Vec<_>>>()?;
    ensure!(
        actual == titles && actual.len() == 3 && next == same && next.contains("缺少 write"),
        "wrong readiness or rights: {next}"
    );
    turn(&mut console, "/day 2026-12-20", true)?;
    let tomorrow = message(&mut console, "今天做什么？")?;
    ensure!(
        tomorrow.contains("等待复核 · 00:15–01:00 · 受阻") && !tomorrow.contains("edition-1"),
        "wrong timezone or day: {tomorrow}"
    );
    turn(&mut console, "/focus edition-1", true)?;
    let denied = turn(&mut console, "/done", false)?;
    ensure!(denied["code"] == "permission_denied" && denied["write_status"] == "ready");
    let write = cli(
        owner,
        &[
            "--scope",
            &team.scope,
            "grant",
            user,
            "--rights",
            "read,write",
        ],
    )?;
    ensure!(!message(&mut console, "/next")?.contains("缺少 write"));
    cli(owner, &["revoke", text(&write["id"])?])?;
    ensure!(message(&mut console, "/next")?.contains("缺少 write"));
    cli(owner, &["revoke", read])?;
    turn(&mut console, "今天", false)?;
    turn(&mut console, "/next", false)?;
    console.finish()
}

fn restart(ws: &Workspace, mut daemon: Daemon, peer: &Workspace) -> Result<Daemon> {
    daemon.stop()?;
    denied(peer, &["next", "--ids"], "daemon")?;
    if ws.paths.socket_path().try_exists()? {
        fs::remove_file(ws.paths.socket_path())?;
    }
    ws.start()
}

// A warm Shell, with a device-local Rust process per /ask. The process
// fixture is this exact xtask executable, which may be a debug build.
fn shell_cost(team: &Team, report: &mut Value) -> Result<()> {
    let mut console = shell(&team.peer)?;
    let initial = turn(&mut console, "/next", true)?;
    let mut measure = |key: &str, line: &str| -> Result<Value> {
        let start = Instant::now();
        let reply = console.turn(line)?;
        let ns = start.elapsed().as_nanos();
        ensure!(
            reply["ok"] == true && reply["cursor"] == initial["cursor"],
            "unexpected {line} result"
        );
        report[key] = json!({"ns":ns,"reply_bytes":serde_json::to_vec(&reply)?.len()});
        Ok(reply)
    };
    ensure!(text(&measure("local", "/next")?["message"])?.contains(ITEM));
    ensure!(measure("switch", "/agent reader")?["agent"] == "reader");
    ensure!(text(&measure("process", "/ask read")?["message"])?.contains("/done"));
    console.finish()
}

// One fresh workspace per sample. Rotate identical clients on the same item.
// Warm each stream before timing. Reads and edits include MCP framing, IPC
// and decoding. CLI revocation also includes process startup and shutdown.
pub(crate) fn bench(bin: &Path, samples: usize) -> Result<()> {
    for sample in 0..samples {
        let scratch = private_dir(&std::env::temp_dir())?;
        let ws = Workspace::new(bin, scratch.path())?;
        ws.cli(&["workspace", "init", "Review"])?;
        let _daemon = ws.start()?;
        let team = Team::create(&ws)?;
        configure(&ws)?;
        let mut report =
            json!({"sample":sample+1,"fixture_debug_assertions":cfg!(debug_assertions)});
        shell_cost(&team, &mut report["shell"])?;
        let mut clients = [
            ("owner", &ws, bootstrap_grant(&ws)?),
            ("direct", &team.lead, json!(team.parent)),
            ("delegated", &team.peer, json!(team.grant)),
        ];
        clients.rotate_left(sample % 3);
        let read = || json!({"target":team.item});
        let mut streams = Vec::new();
        for (label, client, grant) in clients {
            let mut mcp = Session::scoped(client, &team.scope, true)?;
            ensure!(mcp.call("daily_show", read())?["rows"][0]["item"]["title"] == ITEM);
            streams.push((label, mcp, grant));
        }
        let mut expected = ITEM.to_owned();
        for (index, (label, mcp, grant)) in streams.iter_mut().enumerate() {
            let args = read();
            let start = Instant::now();
            let view = mcp.call("daily_show", args)?;
            let read_ns = start.elapsed().as_nanos();
            ensure!(view["rows"][0]["item"]["title"] == expected);
            let request = team.edit(index + 1, &view["cursor"]);
            let start = Instant::now();
            let receipt = mcp.call(SUBMIT, request)?;
            let edit_ns = start.elapsed().as_nanos();
            ensure!(
                receipt["actor"]["grant"] == *grant
                    && receipt["actor"]["input"] == "mcp"
                    && receipt["commit"].is_string()
            );
            expected = format!("edition-{}", index + 1);
            report[*label] = json!({"read_ns":read_ns,"edit_ns":edit_ns});
        }
        let start = Instant::now();
        let revoked = cli(&ws, &["revoke", &team.parent])?;
        report["revoke_cli_ns"] = json!(start.elapsed().as_nanos());
        ensure!(revoked["revoked"] == true);
        for (label, mut mcp, _) in streams {
            let args = read();
            if label == "owner" {
                ensure!(mcp.call("daily_show", args)?["rows"][0]["item"]["title"] == expected);
            } else {
                let start = Instant::now();
                mcp.rejected("daily_show", args, "permission_denied")?;
                report[label]["denied_ns"] = json!(start.elapsed().as_nanos());
            }
            mcp.finish()?;
        }
        println!("{report}");
    }
    Ok(())
}
