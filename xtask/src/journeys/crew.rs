//! Native CLI only. The offline fixture issues credentials into separate
//! recipient homes. Once booted, peers coordinate through ordinary work,
//! grant and roster changes on A (shipping) and B (evidence).
pub(super) mod proof;
mod transfer;

use super::{
    shell::{bootstrap_grant, cli, denied},
    *,
};
use serde_json::json;

const ROLES: [&str; 11] = [
    "office", "planner", "reviewer", "lead", "builder", "qa", "backup", "auditor", "packager",
    "deputy", "campus",
];
const EVIDENCE: [(&str, usize); 6] = [
    ("Prepared", 5),
    ("Report", 4),
    ("Confirm", 4),
    ("Audit", 7),
    ("Accepted", 5),
    ("Retain", 6),
];
const A: &str = "shipping.session";
const B: &str = "evidence.session";
const MANAGEMENT: &str = "management.session";
const SEMINAR: &str = "seminar.session";
const BAD_CA: &str = "untrusted.session";
const PORT: &str = "0.0.0.0:4071";

fn issue(
    ws: &Workspace,
    scope: &str,
    user: &str,
    path: &Path,
    address: &str,
    ca: &Path,
    management: bool,
) -> Result<Value> {
    let mut args = vec![
        "--scope",
        scope,
        "session",
        "open",
        user,
        "--out",
        path.to_str().context("session file")?,
        "--connect",
        address,
        "--ca",
        ca.to_str().context("authority certificate")?,
    ];
    if management {
        args.push("--management");
    }
    let ticket = cli(ws, &args)?;
    ensure!(
        ticket["scope"] == scope
            && ticket["user"] == user
            && ticket["management"] == management
            && ticket.get("secret").is_none()
            && fs::metadata(path)?.permissions().mode() & 0o077 == 0
    );
    Ok(ticket["id"].clone())
}

fn grant(ws: &Workspace, scope: &str, user: &str, rights: &str) -> Result<Value> {
    Ok(cli(ws, &["--scope", scope, "grant", user, "--rights", rights])?["id"].take())
}

fn group(
    ws: &Workspace,
    scope: &str,
    name: &str,
    users: &Value,
    roster: &[usize],
    rights: &str,
) -> Result<Value> {
    let create = cli(ws, &["workspace", "scope", name])?;
    let team = text(&create["created"][0])?;
    for &n in roster {
        ws.cli(&["team", "add", team, text(&users[n])?])?;
    }
    cli(
        ws,
        &["--scope", scope, "team", "grant", team, "--rights", rights],
    )
}

pub(crate) fn provision(bin: &Path, homes: &[PathBuf], ca_a: &Path, ca_b: &Path) -> Result<()> {
    let a = Workspace::new(bin, &homes[0])?;
    let b = Workspace::new(bin, &homes[5])?;
    let root = cli(&a, &["workspace", "init", "Shipping office"])?;
    let b_root = cli(&b, &["workspace", "init", "Quality office"])?;
    let project = cli(&a, &["workspace", "scope", "Shipping"])?;
    let evidence = cli(&b, &["workspace", "scope", "Evidence"])?;
    let ship = text(&project["created"][0])?;
    let lab = text(&evidence["created"][0])?;
    a.cli(&["add", "Private", "--ids"])?;
    let founder = cli(&a, &["whoami"])?["user"]["id"].take();
    let initial = bootstrap_grant(&a)?;
    let mut users = json!([founder]);
    let mut sessions = json!([]);
    for n in 0..=10 {
        if n != 0 {
            let user = cli(&a, &["user", "add", ROLES[n]])?;
            users.as_array_mut().unwrap().push(user["id"].clone());
        }
        let id = text(&users[n])?;
        let ip = if matches!(n, 0 | 10) {
            "127.0.0.1:4071".into()
        } else {
            format!("10.77.{n}.1:4071")
        };
        let session = issue(&a, ship, id, &homes[n].join(A), &ip, ca_a, false)?;
        if n == 10 {
            issue(&a, ship, id, &homes[n].join(BAD_CA), &ip, ca_b, false)?;
        }
        sessions.as_array_mut().unwrap().push(session);
    }
    group(
        &a,
        ship,
        "Crew",
        &users,
        &(1..=10).collect::<Vec<_>>(),
        "read",
    )?;
    let roster = group(&a, ship, "Leads", &users, &[3, 6], "read,write,delegate")?;
    let home = text(&root["root"])?;
    let managers = group(&a, home, "Deputies", &users, &[9], "manage,delegate")?;
    // The auditor verifies her own credential before either administrator
    // gives up a path. Later only the deputy's delegation will cover her.
    let interim = grant(&a, home, text(&users[7])?, "manage")?;
    let successor = issue(
        &a,
        home,
        text(&users[7])?,
        &homes[7].join(MANAGEMENT),
        "10.77.7.1:4071",
        ca_a,
        true,
    )?;
    let management = issue(
        &a,
        home,
        text(&users[9])?,
        &homes[9].join(MANAGEMENT),
        "10.77.9.1:4071",
        ca_a,
        true,
    )?;
    grant(&a, ship, text(&users[2])?, "read,decide")?;
    for n in [5, 7, 10] {
        grant(&a, ship, text(&users[n])?, "read,write")?;
    }
    let seminar = cli(&a, &["workspace", "scope", "Seminar"])?;
    let class = text(&seminar["created"][0])?;
    a.cli(&["add", "Thesis", "--to", class])?;
    let student = text(&users[10])?;
    issue(
        &a,
        class,
        student,
        &homes[10].join(SEMINAR),
        "127.0.0.1:4071",
        ca_a,
        false,
    )?;
    let seminar_grant = grant(&a, class, student, "read")?;
    // The same duty roster grants writes on two independent scopes. A
    // separate drafting right lets the retiring deputy request follow-up.
    grant(&a, ship, text(&users[9])?, "read,draft")?;
    let duty = group(&a, ship, "Duty", &users, &[9], "read,write")?;
    let course = cli(
        &a,
        &[
            "--scope",
            class,
            "team",
            "grant",
            text(&duty["team"])?,
            "--rights",
            "read,write",
        ],
    )?;
    let mut class_sessions = json!({});
    for n in [2, 9] {
        class_sessions[n.to_string()] = issue(
            &a,
            class,
            text(&users[n])?,
            &homes[n].join(SEMINAR),
            &format!("10.77.{n}.1:4071"),
            ca_a,
            false,
        )?;
    }
    let mut report_grant = Value::Null;
    let office = cli(&b, &["whoami"])?;
    let mut evidence_actors = json!({"5": {"user":office["user"]["id"],"session":null}});
    for n in [4, 6, 7, 8] {
        let user = cli(&b, &["user", "add", ROLES[n]])?;
        let id = text(&user["id"])?;
        let session = issue(
            &b,
            lab,
            id,
            &homes[n].join(B),
            &format!("10.77.{}.1:4071", 10 + n),
            ca_b,
            false,
        )?;
        let rights = if n == 8 { "read" } else { "read,write" };
        let grant = grant(&b, lab, id, rights)?;
        evidence_actors[n.to_string()] = json!({"user":id,"session":session,"grant":grant});
        if n == 4 {
            report_grant = grant;
        }
    }
    // Separate evidence chain lets QA acknowledge that it has prepared
    // its operation without moving A's cursor.
    let mut prev = String::new();
    for (task, _) in EVIDENCE {
        let mut args = vec!["add", task, "--ids", "--to", lab];
        if !prev.is_empty() {
            args.extend(["--after", prev.trim()]);
        }
        prev = b.cli(&args)?;
    }
    let inventory = cli(&b, &["workspace", "show"])?;
    let items = list(&inventory["items"])?;
    ensure!(items.len() == EVIDENCE.len() && items.iter().all(|t| t["home"] == lab));
    // Public fixture identifiers only. No transport endpoint, grant secret,
    // credential, or server-side command channel is shared among guests.
    let meta = json!({"a":home,"b":b_root["root"],"scope":ship,"evidence":lab,
        "users":users,"sessions":sessions,"leads":roster["team"],"parent":roster["id"],
        "seminar_grant":seminar_grant,"evidence_actors":evidence_actors,
        "managers":managers["team"],"management":management,"report_grant":report_grant,
        "initial":initial,"interim":interim,"successor":successor,"root_grant":managers["id"],
        "duty":duty["team"],"ship_write":duty["id"],"course_write":course["id"],
        "class":class,"class_sessions":class_sessions});
    for dir in homes {
        fs::write(dir.join("team.json"), meta.to_string())?;
    }
    Ok(())
}

fn wait<T>(label: &str, mut probe: impl FnMut() -> Result<Option<T>>) -> Result<T> {
    let until = Instant::now() + Duration::from_secs(160);
    let mut reported = false;
    println!("waiting for {label}");
    loop {
        match probe() {
            Ok(Some(value)) => return Ok(value),
            Ok(None) => ensure!(Instant::now() < until, "timed out waiting for {label}"),
            Err(error) => {
                // Tolerate readiness races and the deliberate A restart only.
                let message = format!("{error:#}");
                if Instant::now() >= until
                    || !message.contains("IPC I/O error")
                    || message.contains("certificate")
                {
                    return Err(error).with_context(|| format!("observing {label}"));
                }
                if !reported {
                    println!("waiting for service while observing {label}");
                    reported = true;
                }
            }
        }
        // Only retry observations. Mutations are always submitted explicitly.
        thread::sleep(Duration::from_millis(350));
    }
}

fn ready(ws: &Workspace, title: &str) -> Result<String> {
    wait(title, || {
        let board = ws.json(&["next"])?;
        let rows = list(&board["rows"])?;
        if ws.session.is_some() {
            ensure!(!rows.iter().any(|r| r["item"]["title"] == "Private"));
        }
        Ok(rows
            .iter()
            .find(|r| r["item"]["title"] == title)
            .and_then(|r| r["item"]["id"].as_str())
            .map(str::to_owned))
    })
}

fn complete(ws: &Workspace, title: &str) -> Result<Value> {
    let id = ready(ws, title)?;
    let r = ws.json(&["done", &id])?;
    ensure!(r["completed"] == json!([id]));
    println!("completed {title}");
    Ok(r)
}

fn rights(ws: &Workspace, expected: Value) -> Result<()> {
    wait("effective rights", || {
        let v = cli(ws, &["whoami"])?;
        Ok((v["rights"] == expected).then_some(()))
    })
}

fn delegate(ws: &Workspace, user: &Value, via: &Value, rights: &str) -> Result<Value> {
    let row = cli(
        ws,
        &[
            "grant",
            text(user)?,
            "--via",
            text(via)?,
            "--rights",
            rights,
        ],
    )?;
    ensure!(row["parent"] == *via && row["user"] == *user);
    Ok(row["id"].clone())
}

fn target(ws: &Workspace, name: &str) -> Workspace {
    ws.authenticated(ws.paths.home_dir().join(name))
}

fn serve(ws: &Workspace, probe: &Workspace) -> Result<Daemon> {
    probe.start_service(ws.command("mcbtodo").args([
        "serve",
        "--listen",
        PORT,
        "--tls-cert",
        "tls.crt",
        "--tls-key",
        "tls.key",
    ]))
}

// After handover the server OS account may start the process, but
// readiness has to be checked by a principal with actual read access.
fn restart(ws: &Workspace, probe: &Workspace, service: &mut Daemon) -> Result<()> {
    let head = cli(probe, &["workspace", "head"])?;
    service.stop()?;
    if ws.paths.socket_path().try_exists()? {
        fs::remove_file(ws.paths.socket_path())?;
    }
    *service = serve(ws, probe)?;
    ensure!(cli(probe, &["workspace", "head"])? == head);
    Ok(())
}

fn edits() -> Value {
    let mut rows = vec![
        json!({"action":"create","key":"build","title":"Build","requires":[]}),
        json!({"action":"create","key":"check","title":"Check","requires":[]}),
    ];
    let mut needs = json!(["@build", "@check"]);
    for title in [
        "Verify", "Pack", "Release", "Review", "Archive", "Publish", "Inspect", "Signoff",
        "Cutover", "Finish",
    ] {
        let key = title.to_lowercase();
        rows.push(json!({"action":"create","key":key,"title":title,"requires":needs}));
        needs = json!([format!("@{key}")]);
    }
    Value::Array(rows)
}

fn planner(a: &Workspace) -> Result<()> {
    rights(a, json!(["read", "draft"]))?;
    let draft: Value = serde_json::from_str(&a.input(
        &["plan", "draft", "--stdin", "--json"],
        Some(&edits().to_string()),
    )?)?;
    ensure!(draft["status"] == "draft" && draft["issues"] == json!([]));
    denied(
        a,
        &[
            "plan",
            "apply",
            text(&draft["id"])?,
            "--proof",
            text(&draft["proof"])?,
            "--json",
        ],
        "permission_denied",
    )
}

fn reviewer(a: &Workspace) -> Result<()> {
    let plan = wait("plan", || {
        let id = a.cli(&["plan", "list", "--ids"])?;
        Ok((!id.trim().is_empty()).then(|| id.trim().to_owned()))
    })?;
    let review = a.json(&["plan", "show", &plan])?;
    let rows = list(&review["rows"])?;
    let selected: Vec<_> = rows
        .iter()
        .filter(|r| r["selected"] == true)
        .map(|r| &r["edit"])
        .collect();
    ensure!(
        review["status"] == "draft" && review["issues"] == json!([]) && json!(selected) == edits()
    );
    let applied = a.json(&["plan", "apply", &plan, "--proof", text(&review["proof"])?])?;
    ensure!(applied["status"] == "applied");
    denied(
        a,
        &["done", text(&rows[0]["id"])?, "--json"],
        "permission_denied",
    )
}

fn apply(ws: &Workspace, request: &str) -> Result<Value> {
    Ok(serde_json::from_str(
        &ws.input(&["workspace", "apply"], Some(request))?,
    )?)
}

fn quality(local: &Workspace, a: &Workspace, meta: &Value) -> Result<()> {
    let id = ready(a, "Check")?;
    let old = a.cli(&["done", &id, "--prepare"])?;
    complete(local, "Prepared")?;
    wait("build committed", || {
        let next = a.json(&["next"])?;
        let rows = list(&next["rows"])?;
        Ok((rows.len() == 1 && rows[0]["item"]["id"] == id).then_some(()))
    })?;
    let stale = apply(a, &old)
        .err()
        .context("accepted stale QA submission")?;
    ensure!(
        stale.to_string().contains("workspace facts changed"),
        "wrong conflict: {stale}"
    );
    let new = a.cli(&["done", &id, "--prepare"])?;
    let old: Value = serde_json::from_str(&old)?;
    let refreshed: Value = serde_json::from_str(&new)?;
    ensure!(old["request_id"] != refreshed["request_id"] && old["base"] != refreshed["base"]);
    let receipt = apply(a, &new)?;
    ensure!(receipt["completed"] == json!([id]));
    println!("stale QA rejected, reevaluated and committed");
    ready(local, "Accepted")?;
    local.cli(&["revoke", text(&meta["report_grant"])?])?;
    complete(local, "Accepted")?;
    wait("evidence retention", || {
        Ok(local.cli(&["next", "--ids"])?.is_empty().then_some(()))
    })?;
    let state = cli(local, &["workspace", "show"])?;
    let events = list(&state["events"])?;
    ensure!(events.len() == EVIDENCE.len());
    let items = list(&state["items"])?;
    let log = cli(local, &["audit"])?;
    for (event, (title, n)) in events.iter().zip(EVIDENCE) {
        ensure!(
            items.iter().any(|item| item["id"] == event["item"]
                && item["title"] == title
                && item["home"] == meta["evidence"]
                && item["status"] == "completed"),
            "wrong evidence event for {title}"
        );
        let record = list(&log)?
            .iter()
            .find(|r| r["completed"] == json!([event["item"]]))
            .context("missing evidence receipt")?;
        let actor = &record["actor"];
        let expected = &meta["evidence_actors"][n.to_string()];
        ensure!(
            actor["user"] == expected["user"]
                && actor["session"] == expected["session"]
                && actor["input"] == "cli",
            "wrong evidence actor for {title}"
        );
        if n != 5 {
            ensure!(
                actor["grant"] == expected["grant"] && actor["scope"] == meta["evidence"],
                "wrong evidence grant for {title}"
            );
        }
    }
    println!("B verified six evidence completions and their originating sessions");
    Ok(())
}

fn lead(a: &Workspace, m: &Value) -> Result<()> {
    let original = delegate(a, &m["users"][4], &m["parent"], "read,write,delegate")?;
    ready(a, "Release")?;
    rights(a, json!(["read", "write", "delegate"]))?;
    complete(a, "Release")?;
    ready(a, "Archive")?;
    let fresh = delegate(a, &m["users"][4], &m["parent"], "read,write")?;
    ensure!(fresh != original);
    println!("reissued a distinct grant after rejoining");
    Ok(())
}

fn builder(a: &Workspace, b: &Workspace, m: &Value) -> Result<()> {
    rights(a, json!(["read", "write", "delegate"]))?;
    let grants = cli(a, &["grants"])?;
    let parent = list(&grants)?
        .iter()
        .find(|g| g["parent"] == m["parent"] && g["issuer"] == m["users"][3])
        .context("lead delegation")?;
    delegate(a, &m["users"][8], &parent["id"], "read,write")?;
    let build = ready(a, "Build")?;
    let request = a.cli(&["done", &build, "--prepare"])?;
    let body: Value = serde_json::from_str(&request)?;
    ready(b, "Report")?;
    // The invoking job discards its first result. Recover via the very same
    // ticket and request after the daemon has restarted and another commit won.
    drop(apply(a, &request)?);
    rights(a, json!(["read", "notes", "write", "delegate"]))?;
    let before = cli(a, &["workspace", "head"])?;
    let replay = apply(a, &request)?;
    ensure!(
        replay == cli(a, &["workspace", "receipt", text(&body["request_id"])?])?
            && replay["actor"]["grant"] == parent["id"]
            && replay["completed"] == json!([build])
            && replay["cursor"]["seq"].as_u64().context("result seq")?
                == body["base"]["seq"].as_u64().context("base seq")? + 1
            && before == cli(a, &["workspace", "head"])?
    );
    complete(a, "Verify")?;
    rights(a, json!(["read", "notes"]))?;
    let pack = ready(a, "Pack")?;
    denied(a, &["done", &pack, "--json"], "permission_denied")?;
    let before = cli(a, &["workspace", "head"])?;
    complete(b, "Report")?;
    // Pack can now legitimately advance A. No other mutation should.
    let after = cli(a, &["workspace", "head"])?;
    ensure!(before["root"] == after["root"] && before["epoch"] == after["epoch"]);
    let review = ready(a, "Review")?;
    denied(a, &["done", &review, "--json"], "permission_denied")?;
    complete(b, "Confirm")?;
    rights(b, json!([]))?;
    denied(b, &["next", "--ids"], "permission_denied")?;
    rights(a, json!(["read", "notes", "write"]))?;
    let result = complete(a, "Archive")?;
    ensure!(result["actor"]["grant"] != parent["id"]);
    println!("same request recovered after restart; independent revocations on A and B");
    Ok(())
}

fn backup(a: &Workspace, b: &Workspace, m: &Value) -> Result<()> {
    delegate(a, &m["users"][8], &m["parent"], "read,write")?;
    ready(b, "Retain")?;
    complete(a, "Review")?;
    wait("archived", || {
        let next = a.json(&["next"])?;
        Ok(list(&next["rows"])?
            .iter()
            .any(|r| {
                matches!(
                    r["item"]["title"].as_str(),
                    Some("Publish" | "Inspect" | "Signoff" | "Cutover" | "Finish")
                )
            })
            .then_some(()))
    })?;
    complete(b, "Retain")?;
    rights(a, json!(["read"]))?;
    Ok(())
}

fn packager(a: &Workspace, b: &Workspace, m: &Value) -> Result<()> {
    ready(b, "Confirm")?;
    let grants = cli(a, &["grants"])?;
    let active: Vec<_> = list(&grants)?
        .iter()
        .filter(|g| g["user"] == m["users"][8])
        .collect();
    ensure!(active.len() == 1 && active[0]["issuer"] == m["users"][6]);
    let receipt = complete(a, "Pack")?;
    ensure!(receipt["actor"]["grant"] == active[0]["id"]);
    ready(a, "Publish")?;
    rights(a, json!(["read", "write", "delegate"]))?;
    let publish = complete(a, "Publish")?;
    ensure!(publish["actor"]["grant"] == m["parent"]);
    println!("surviving backup path used; published via roster replacement");
    Ok(())
}

fn office(ws: &Workspace, service: &mut Daemon, m: &Value) -> Result<()> {
    let ship = text(&m["scope"])?;
    let initial = cli(ws, &["workspace", "show"])?;
    let original = list(&initial["items"])?;
    ensure!(original.len() == 2 && original.iter().any(|i| i["title"] == "Private"));
    wait("two independent delegations", || {
        let grants = cli(ws, &["grants"])?;
        let mut issuers: Vec<_> = list(&grants)?
            .iter()
            .filter(|g| g["user"] == m["users"][8] && g["revoked"] == false)
            .map(|g| text(&g["issuer"]))
            .collect::<Result<_>>()?;
        issuers.sort_unstable();
        let mut wanted = [text(&m["users"][4])?, text(&m["users"][6])?];
        wanted.sort_unstable();
        Ok((issuers == wanted).then_some(()))
    })?;
    grant(ws, ship, text(&m["users"][1])?, "read,draft")?;
    ready(ws, "Verify")?;
    restart(ws, ws, service)?;
    grant(ws, ship, text(&m["users"][4])?, "read,notes")?;
    println!("restarted A with identical committed cursor");
    ready(ws, "Signoff")?;
    ws.cli(&["revoke", text(&m["seminar_grant"])?])?;
    // Overlap with the successor's snapshot from Inspect. Neither
    // account needs to export private records to the other.
    let handover = cli(ws, &["workspace", "show"])?;
    let at_handover = list(&handover["items"])?;
    ensure!(original.iter().all(|item| at_handover.contains(item)));
    transfer::retire_founder(ws, service, m)
}

fn member(node: usize, local: &Workspace, m: &Value) -> Result<()> {
    let a = target(local, A);
    let b = target(local, B);
    let info = wait("A online", || Ok(Some(cli(&a, &["whoami"])?)))?;
    ensure!(
        info["cursor"]["root"] == m["a"]
            && info["scope"] == m["scope"]
            && info["user"]["id"] == m["users"][node]
            && info["session"] == m["sessions"][node]
    );
    if matches!(node, 4 | 6 | 7 | 8) {
        let other = wait("B online", || Ok(Some(cli(&b, &["whoami"])?)))?;
        ensure!(
            other["cursor"]["root"] == m["b"]
                && other["scope"] == m["evidence"]
                && other["user"]["id"] != info["user"]["id"]
        );
    }
    match node {
        1 => planner(&a)?,
        2 => transfer::take_duty(local, &a, m)?,
        3 => lead(&a, m)?,
        4 => builder(&a, &b, m)?,
        5 => quality(local, &a, m)?,
        6 => backup(&a, &b, m)?,
        7 => transfer::successor(local, &a, &b, m)?,
        8 => packager(&a, &b, m)?,
        9 => transfer::deputy(local, &a, m)?,
        10 => {
            let class = target(local, SEMINAR);
            let seminar = class.json(&["next"])?;
            ensure!(
                list(&seminar["rows"])?.len() == 1
                    && seminar["rows"][0]["item"]["title"] == "Thesis"
            );
            let wrong = target(local, BAD_CA)
                .command("mcbtodo")
                .arg("whoami")
                .output()?;
            ensure!(
                !wrong.status.success()
                    && wrong.stdout.is_empty()
                    && String::from_utf8_lossy(&wrong.stderr).contains("certificate"),
                "expected untrusted TLS certificate: {}",
                String::from_utf8_lossy(&wrong.stderr)
            );
            ready(&a, "Signoff")?;
            rights(&class, json!([]))?;
            denied(&class, &["next", "--ids"], "permission_denied")?;
            complete(&a, "Signoff")?;
            println!("UID 2000 signed off over loopback; wrong CA refused; seminar read revoked");
        }
        _ => bail!("unexpected role"),
    }
    Ok(())
}

pub(crate) fn run(node: u8) -> Result<()> {
    let n = usize::from(node);
    let local = Workspace::new(Path::new("/bin"), &std::env::current_dir()?)?;
    let m: Value = serde_json::from_slice(&fs::read("team.json")?)?;
    let server = matches!(n, 0 | 5);
    if !server {
        local.cli(&["workspace", "init", ROLES[n]])?;
    }
    let mut service = if server {
        serve(&local, &local)?
    } else {
        local.start()?
    };
    let root = cli(&local, &["workspace", "head"])?["root"].take();
    println!("WORKSPACE {n} {}", text(&root)?);
    if n == 0 {
        return office(&local, &mut service, &m);
    }
    let private = if !server {
        Some(local.cli(&["add", ROLES[n], "--ids"])?)
    } else {
        None
    };
    member(n, &local, &m).context(ROLES[n])?;
    if let Some(id) = private {
        let r = local.json(&["done", id.trim()])?;
        ensure!(
            r["cursor"]["root"] == root
                && r["completed"] == json!([id.trim()])
                && local.cli(&["next", "--ids"])?.is_empty()
        );
    }
    ensure!(service.0.try_wait()?.is_none());
    println!("{} finished", ROLES[n]);
    Ok(())
}
