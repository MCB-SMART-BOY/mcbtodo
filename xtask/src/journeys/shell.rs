//! Real users of a disposable daemon. Agent inputs re-exec this Rust binary,
//! without a model, network service, developer credentials or a shell script.
use super::{
    session::{Lines, Session},
    *,
};
use serde_json::json;
use std::os::unix::net::UnixDatagram;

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
    let program = std::env::current_exe()?;
    let mut profiles = json!({});
    for name in ["reader", "writer", "pause"] {
        profiles[name] =
            json!({"program":program,"args":["shell-fixture",name],"timeout_ms":10000});
    }
    fs::write(path, toml::to_string(&json!({"agents":profiles}))?)?;
    Ok(())
}

fn cli(ws: &Workspace, args: &[&str]) -> Result<Value> {
    serde_json::from_str(&ws.cli(args)?).with_context(|| format!("mcb {args:?} JSON"))
}

fn denied(ws: &Workspace, args: &[&str], reason: &str) -> Result<()> {
    let output = ws.command("mcb").args(args).output()?;
    let error = String::from_utf8_lossy(&output.stderr);
    ensure!(
        !output.status.success() && output.stdout.is_empty() && error.contains(reason),
        "expected {args:?} to fail with {reason}: {error}"
    );
    Ok(())
}

fn account(ws: &Workspace, scope: &str, name: &str) -> Result<(Workspace, Value)> {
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

struct Team {
    lead: Workspace,
    peer: Workspace,
    parent: String,
    grant: String,
    scope: String,
    item: String,
}

impl Team {
    fn create(ws: &Workspace) -> Result<Self> {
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
            "parent grant",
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
    let mut cmd = ws.command("mcb");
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
    mcp.rejected("daily_show", json!({"target":outside.trim()}), "scope")?;
    denied(&t.peer, &["audit"], "owner")?;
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
        text(&stale["error"])?.contains("/focus"),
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
    denied(&t.peer, &apply, "permission denied")?;
    let mut planner = Session::planner(&t.peer)?;
    ensure!(planner.call("daily_whoami", json!({}))? == cli(&t.peer, &["whoami"])?);
    planner.rejected(
        "daily_plan_apply",
        json!({"id":id,"proof":plan["proof"]}),
        "permission denied",
    )?;
    planner.finish()?;
    let accepted = ws.json(&[&["--scope", &t.scope][..], &apply].concat())?;
    let view = mcp.call("daily_show", target.clone())?;
    ensure!(accepted["status"] == "applied" && view["rows"][0]["item"]["title"] == REVISED);
    let request = t.edit(1, &view["cursor"]);
    let receipt = mcp.call(SUBMIT, request.clone())?;
    ensure!(receipt["actor"] == actor("mcp") && mcp.call(SUBMIT, request.clone())? == receipt);
    let mut other = Session::scoped(&t.lead, &t.scope, true)?;
    other.rejected(SUBMIT, request.clone(), "different user")?;
    other.finish()?;
    // A live named connection may retry its own commit across a restart.
    // The same retry must fail immediately once the parent grant is revoked.
    daemon = restart(&ws, daemon, &t.peer)?;
    ensure!(mcp.call(SUBMIT, request.clone())? == receipt);
    revoke_live(&ws, &mut console, &t.parent)?;
    turn(&mut console, "/ask read", false)?;
    console.finish()?;
    mcp.rejected(SUBMIT, request.clone(), "permission denied")?;
    mcp.rejected("daily_show", target.clone(), "permission denied")?;

    let _replacement = restart(&ws, daemon, &t.peer)?;
    mcp.rejected(SUBMIT, request, "permission denied")?;
    let revoked = cli(&t.peer, &["whoami"])?;
    ensure!(
        list(&revoked["rights"])?.is_empty() && mcp.call("daily_whoami", json!({}))? == revoked
    );
    let audit = cli(&ws, &["audit"])?;
    let commits = list(&audit)?;
    let owner = cli(&ws, &["whoami"])?;
    let approval = json!({"user":owner["user"]["id"],"scope":t.scope,"session":null,
        "grant":null,"input":"cli"});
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
    mcp.rejected(SUBMIT, t.edit(2, &after["cursor"]), "permission denied")?;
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
    picker.rejected("daily_plan_undo", undo, "permission denied")?;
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
    mcp.rejected("daily_show", target, "closed session")?;
    mcp.finish()?;
    println!(
        "Scope Shell passed: scoped inputs, delegated review, live revocation, recovery, session close"
    );
    Ok(())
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
            ("owner", &ws, Value::Null),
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
                mcp.rejected("daily_show", args, "permission denied")?;
                report[label]["denied_ns"] = json!(start.elapsed().as_nanos());
            }
            mcp.finish()?;
        }
        println!("{report}");
    }
    Ok(())
}
