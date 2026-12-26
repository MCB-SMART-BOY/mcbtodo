//! Six independent workspaces. Private test links carry only the fixed steps
//! below. Each authority keeps its own scoped sessions inside its guest.
use super::{
    shell::{account, cli, denied},
    *,
};
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{BufRead, BufReader, Read},
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream},
};

const ROLES: [&str; 6] = ["office", "planner", "reviewer", "lead", "builder", "qa"];
const PORT: u16 = 4071;
const WAIT: Duration = Duration::from_secs(100);

struct Link(BufReader<TcpStream>);

impl Link {
    fn new(stream: TcpStream) -> Result<Self> {
        stream.set_read_timeout(Some(WAIT))?;
        stream.set_write_timeout(Some(WAIT))?;
        Ok(Self(BufReader::new(stream)))
    }

    fn connect(node: u8) -> Result<Self> {
        let addr = ([10, 77, node, 1], PORT).into();
        let until = Instant::now() + WAIT;
        loop {
            match TcpStream::connect_timeout(&addr, Duration::from_secs(1)) {
                Ok(stream) => return Self::new(stream),
                Err(_) if Instant::now() < until => thread::sleep(Duration::from_millis(100)),
                Err(e) => return Err(e.into()),
            }
        }
    }

    fn send(&mut self, msg: &Value) -> Result<()> {
        writeln!(self.0.get_mut(), "{msg}")?;
        Ok(())
    }

    fn recv(&mut self) -> Result<Value> {
        let mut line = String::new();
        self.0.by_ref().take(65536).read_line(&mut line)?;
        ensure!(line.ends_with('\n'), "short or oversized team message");
        Ok(serde_json::from_str(&line)?)
    }
}

fn accept(listener: &TcpListener) -> Result<(u8, Link)> {
    let until = Instant::now() + WAIT;
    loop {
        match listener.accept() {
            Ok((stream, SocketAddr::V4(peer))) => {
                let [10, 77, node @ 1..=6, 2] = peer.ip().octets() else {
                    bail!("wrong team link")
                };
                ensure!(stream.local_addr()?.ip() == Ipv4Addr::new(10, 77, node, 1));
                return Ok((node, Link::new(stream)?));
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < until => {
                thread::sleep(Duration::from_millis(50))
            }
            _ => bail!("missing team connection"),
        }
    }
}

fn edits() -> Value {
    json!([
        {"action":"create","key":"build","title":"Build","requires":[]},
        {"action":"create","key":"check","title":"Check","requires":[]},
        {"action":"create","key":"release","title":"Release","requires":["@build","@check"]},
        {"action":"create","key":"archive","title":"Archive","requires":["@release"]}
    ])
}

fn allow_builder(link: &mut Link) -> Result<()> {
    let source = link.recv()?;
    ensure!(source["rights"] == json!(["read", "write", "delegate"]));
    link.send(&json!({"user":source["builder"],"via":source["grant"],"rights":"read,write"}))
}

// Each worker chooses its item from its own scoped query. Prepare against
// exactly that cursor, keeping the original envelope for uncertain outcomes.
fn prepare(link: &mut Link, title: &str, ready: &[&str]) -> Result<Value> {
    let board = link.recv()?;
    let tasks = list(&board["rows"])?;
    let mut titles = tasks
        .iter()
        .map(|r| text(&r["item"]["title"]))
        .collect::<Result<Vec<_>>>()?;
    titles.sort_unstable();
    ensure!(titles == ready, "unexpected ready set {titles:?}");
    let item = tasks
        .iter()
        .find(|r| r["item"]["title"] == title)
        .context("assigned task missing")?;
    let id = fs::read_to_string("/proc/sys/kernel/random/uuid")?;
    let request = json!({"request_id":id.trim(),"base":board["cursor"],
        "actions":[{"op":"done","items":[item["item"]["id"]]}]});
    link.send(&request)?;
    Ok(request)
}

fn outcome(link: &mut Link, request: &Value) -> Result<()> {
    let receipt = link.recv()?;
    ensure!(
        receipt["request_id"] == request["request_id"]
            && receipt["completed"] == request["actions"][0]["items"]
    );
    text(&receipt["commit"])?;
    Ok(())
}

// QA is also a server. Its own Builder account and Scope are independent
// of the release roster. The office never forwards the evidence submission.
fn evidence_server(ws: &Workspace, office: &mut Link) -> Result<()> {
    let listener = TcpListener::bind((Ipv4Addr::new(10, 77, 6, 1), PORT))?;
    listener.set_nonblocking(true)?;
    let project = cli(ws, &["workspace", "scope", "Evidence"])?;
    let scope = text(&project["created"][0])?;
    let (peer, identity) = account(ws, scope, "builder")?;
    let grant = cli(
        ws,
        &[
            "--scope",
            scope,
            "grant",
            text(&identity["user"]["id"])?,
            "--rights",
            "read,write",
        ],
    )?;
    let evidence = ws.cli(&["add", "Build report", "--to", scope, "--ids"])?;
    office.send(&json!("evidence ready"))?;
    let (wire, link) = accept(&listener)?;
    ensure!(wire == 6);
    let mut builder = Member {
        ws: peer,
        identity,
        link,
    };
    builder.finish(&json!(evidence.trim()), &grant["id"], json!([]))?;
    ws.cli(&["revoke", text(&grant["id"])?])?;
    denied(&builder.ws, &["next", "--ids"], "permission denied: read")?;
    builder.link.send(&json!("revoked"))?;
    println!("QA accepted the build report, then revoked its own independent grant");
    Ok(())
}

fn worker(node: u8, ws: &Workspace, hello: &Value) -> Result<()> {
    let assignment = [
        "",
        "Draft shipment plan",
        "Review dependencies",
        "Coordinate release",
        "Build and archive",
        "Check and collect evidence",
    ][usize::from(node)];
    let local = ws.cli(&["add", assignment, "--ids"])?;
    let mut link = Link::connect(node)?;
    link.send(hello)?;
    ensure!(link.recv()? == "start");
    match node {
        1 => {
            link.send(&edits())?;
            let ack = link.recv()?;
            ensure!(ack["status"] == "draft" && ack["count"] == 4);
            text(&ack["id"])?;
        }
        2 => {
            let plan = link.recv()?;
            ensure!(plan["status"] == "draft" && plan["issues"] == json!([]));
            let reviewed: Vec<_> = list(&plan["rows"])?
                .iter()
                .filter(|r| r["selected"] == true)
                .map(|r| &r["edit"])
                .collect();
            ensure!(json!(reviewed) == edits(), "review changed dependencies");
            link.send(&json!({"approve":plan["id"],"proof":text(&plan["proof"])?}))?;
            ensure!(link.recv()? == json!({"id":plan["id"],"status":"applied","count":4}));
        }
        3 => {
            allow_builder(&mut link)?;
            let req = prepare(&mut link, "Release", &["Release"])?;
            outcome(&mut link, &req)?;
            allow_builder(&mut link)?;
        }
        4 => {
            let req = prepare(&mut link, "Build", &["Build", "Check"])?;
            ensure!(link.0.fill_buf()?.is_empty(), "expected a lost build reply");
            link = Link::connect(node)?;
            link.send(&req)?;
            outcome(&mut link, &req)?;
            for stage in ["removed", "rejoined"] {
                ensure!(link.recv()? == json!({"stage":stage,"rights":["read"]}));
                link.send(&json!("archive"))?;
                ensure!(link.recv()? == "denied");
                if stage == "removed" {
                    let mut qa = Link::connect(6)?;
                    let report = prepare(&mut qa, "Build report", &["Build report"])?;
                    ensure!(report["base"]["root"] != req["base"]["root"]);
                    outcome(&mut qa, &report)?;
                    ensure!(qa.recv()? == "revoked");
                    link.send(&json!("evidence filed"))?;
                }
            }
            let req = prepare(&mut link, "Archive", &["Archive"])?;
            outcome(&mut link, &req)?;
        }
        5 => {
            let old = prepare(&mut link, "Check", &["Build", "Check"])?;
            ensure!(link.recv()? == "stale");
            let fresh = prepare(&mut link, "Check", &["Check"])?;
            ensure!(fresh["base"] != old["base"] && fresh["request_id"] != old["request_id"]);
            outcome(&mut link, &fresh)?;
            evidence_server(ws, &mut link)?;
        }
        _ => bail!("unknown worker"),
    }
    ensure!(link.recv()? == "finished");
    let receipt = ws.json(&["done", local.trim()])?;
    ensure!(
        receipt["cursor"]["root"] == hello["root"]
            && receipt["completed"] == json!([local.trim()])
            && ws.cli(&["next", "--ids"])?.is_empty()
    );
    ws.cli(&[
        "calendar",
        "--date",
        "2026-12-26",
        "--through",
        "2026-12-26",
        "--daemon",
    ])?;
    link.send(&json!("closed"))?;
    println!(
        "{}: {assignment} (private checklist complete)",
        ROLES[usize::from(node)]
    );
    Ok(())
}

struct Member {
    ws: Workspace,
    identity: Value,
    link: Link,
}

impl Member {
    fn user(&self) -> &str {
        self.identity["user"]["id"]
            .as_str()
            .expect("account checked user")
    }

    fn verify(&self, receipt: &Value, grant: &Value) -> Result<()> {
        let actor = &receipt["actor"];
        ensure!(
            actor["input"] == "cli"
                && actor["user"] == self.user()
                && actor["session"] == self.identity["session"]
                && actor["scope"] == self.identity["scope"]
                && actor["grant"] == *grant
                && grant.is_string(),
            "wrong scoped actor or grant"
        );
        Ok(())
    }

    fn board(&mut self) -> Result<Value> {
        let board = self.ws.json(&["next"])?;
        self.link.send(&board)?;
        Ok(board["cursor"].clone())
    }

    fn submission(&mut self, base: &Value, item: &Value) -> Result<Value> {
        let request = self.link.recv().context("waiting for task submission")?;
        let id = text(&request["request_id"])?;
        ensure!(
            request
                == json!({"request_id":id,"base":base,"actions":[{"op":"done","items":[item]}]}),
            "submission did not match the assigned task and cursor"
        );
        Ok(request)
    }

    fn apply(&self, request: &Value, grant: &Value, unlocked: Value) -> Result<Value> {
        let receipt: Value = serde_json::from_str(
            &self
                .ws
                .input(&["workspace", "apply"], Some(&request.to_string()))?,
        )?;
        self.verify(&receipt, grant)?;
        ensure!(
            receipt["request_id"] == request["request_id"]
                && receipt["completed"] == request["actions"][0]["items"]
                && receipt["unlocked"] == unlocked
                && receipt["cursor"]["seq"].as_u64()
                    == Some(request["base"]["seq"].as_u64().context("base seq")? + 1)
        );
        Ok(receipt)
    }

    fn finish(&mut self, item: &Value, grant: &Value, unlocked: Value) -> Result<()> {
        let base = self.board()?;
        let request = self.submission(&base, item)?;
        let receipt = self.apply(&request, grant, unlocked)?;
        self.link.send(&receipt)
    }

    fn delegate(&mut self, via: &Value, user: &str) -> Result<Value> {
        let rights = cli(&self.ws, &["whoami"])?["rights"].take();
        self.link
            .send(&json!({"builder":user,"grant":via,"rights":rights}))?;
        let req = self.link.recv()?;
        ensure!(req == json!({"user":user,"via":via,"rights":"read,write"}));
        let grant = cli(
            &self.ws,
            &[
                "grant",
                user,
                "--via",
                text(via)?,
                "--rights",
                text(&req["rights"])?,
            ],
        )?;
        Ok(grant["id"].clone())
    }
}

fn gather(
    listener: &TcpListener,
    hello: &Value,
    ws: &Workspace,
    scope: &str,
) -> Result<[Member; 5]> {
    let mut links = BTreeMap::new();
    let mut boots = BTreeSet::from([text(&hello["boot"])?.to_owned()]);
    let mut roots = BTreeSet::from([text(&hello["root"])?.to_owned()]);
    for _ in 1..=5 {
        let (node, mut link) = accept(listener)?;
        let hello = link.recv()?;
        ensure!(
            boots.insert(text(&hello["boot"])?.to_owned())
                && roots.insert(text(&hello["root"])?.to_owned())
                && links.insert(node, link).is_none(),
            "reused kernel, workspace, or team link"
        );
    }
    println!("6 distinct Linux boots, 6 workspaces, 5 simultaneous private team links");
    let mut team = Vec::new();
    for (node, link) in links {
        ensure!(node <= 5);
        let (ws, identity) = account(ws, scope, ROLES[usize::from(node)])?;
        team.push(Member { ws, identity, link });
    }
    for m in &mut team {
        m.link.send(&json!("start"))?;
    }
    team.try_into()
        .map_err(|_| anyhow::anyhow!("incomplete team"))
}

fn head(ws: &Workspace) -> Result<Value> {
    cli(ws, &["workspace", "head"])
}

fn approve(
    ws: &Workspace,
    planner: &mut Member,
    reviewer: &mut Member,
) -> Result<(String, [Value; 4])> {
    let proposal = planner.link.recv()?;
    ensure!(proposal == edits());
    let draft: Value = serde_json::from_str(&planner.ws.input(
        &["plan", "draft", "--stdin", "--json"],
        Some(&proposal.to_string()),
    )?)?;
    let id = text(&draft["id"])?;
    planner
        .link
        .send(&json!({"id":id,"status":draft["status"],"count":list(&draft["rows"])?.len()}))?;
    let review = reviewer.ws.json(&["plan", "show", id])?;
    reviewer.link.send(&review)?;
    let decision = reviewer.link.recv()?;
    ensure!(decision == json!({"approve":id,"proof":draft["proof"]}));
    let args = [
        "plan",
        "apply",
        id,
        "--proof",
        text(&decision["proof"])?,
        "--json",
    ];
    let before = head(ws)?;
    denied(&planner.ws, &args, "permission denied: decide")?;
    ensure!(before == head(ws)?);
    let applied = cli(&reviewer.ws, &args)?;
    ensure!(applied["status"] == "applied");
    reviewer.link.send(&json!({"id":applied["id"],"status":applied["status"],"count":list(&applied["rows"])?.len()}))?;
    let item = |key: &str| -> Result<Value> {
        let row = list(&applied["rows"])?
            .iter()
            .find(|r| r["edit"]["key"] == key)
            .context("missing plan row")?;
        Ok(json!(text(&row["id"])?))
    };
    let build = item("build")?;
    let before = head(ws)?;
    denied(
        &reviewer.ws,
        &["done", text(&build)?, "--json"],
        "permission denied: write",
    )?;
    ensure!(before == head(ws)?);
    println!("plan approved after review; planner decision and reviewer write denied");
    Ok((
        id.to_owned(),
        [build, item("check")?, item("release")?, item("archive")?],
    ))
}

fn restart(ws: &Workspace, daemon: &mut Daemon) -> Result<()> {
    daemon.stop()?;
    if ws.paths.socket_path().try_exists()? {
        fs::remove_file(ws.paths.socket_path())?;
    }
    *daemon = ws.start()?;
    Ok(())
}

fn office(ws: &Workspace, daemon: &mut Daemon, hello: &Value) -> Result<()> {
    let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, PORT))?;
    listener.set_nonblocking(true)?;
    let project = cli(ws, &["workspace", "scope", "Shipping"])?;
    let scope = text(&project["created"][0])?;
    let roster = cli(ws, &["workspace", "scope", "Roster"])?;
    let group = text(&roster["created"][0])?;
    let private = ws.cli(&["add", "Private", "--ids"])?;
    let original_private = cli(ws, &["workspace", "show"])?["items"][0].take();
    ensure!(original_private["id"] == private.trim());
    let mut members = gather(&listener, hello, ws, scope)?;
    let crew = cli(ws, &["workspace", "scope", "Crew"])?;
    let everyone = text(&crew["created"][0])?;
    for m in &members {
        ws.cli(&["team", "add", everyone, m.user()])?;
    }
    ws.cli(&[
        "--scope", scope, "team", "grant", everyone, "--rights", "read",
    ])?;
    let [planner, reviewer, lead, builder, qa] = &mut members;
    let grant = |m: &Member, rights: &str| -> Result<Value> {
        Ok(cli(
            ws,
            &["--scope", scope, "grant", m.user(), "--rights", rights],
        )?["id"]
            .take())
    };
    let drafting = grant(planner, "read,draft")?;
    let deciding = grant(reviewer, "read,decide")?;
    let checking = grant(qa, "read,write")?;
    ws.cli(&["team", "add", group, lead.user()])?;
    let team = cli(
        ws,
        &[
            "--scope",
            scope,
            "team",
            "grant",
            group,
            "--rights",
            "read,write,delegate",
        ],
    )?["id"]
        .take();
    let original = lead.delegate(&team, builder.user())?;
    let (plan, [build, check, release, archive]) =
        approve(ws, planner, reviewer).context("draft and approve release")?;
    // Both workers send before either commits. Fix the winner so the stale
    // request and the lost answer always belong to different sessions.
    let base = builder.board()?;
    ensure!(base == qa.board()? && base == head(ws)?);
    let first = builder.submission(&base, &build)?;
    let stale = qa.submission(&base, &check)?;
    ensure!(first["request_id"] != stale["request_id"]);
    let committed = builder.apply(&first, &original, json!([]))?;
    builder
        .link
        .0
        .get_ref()
        .shutdown(std::net::Shutdown::Both)?;
    let rejected = qa
        .ws
        .input(&["workspace", "apply"], Some(&stale.to_string()))
        .err()
        .context("accepted stale QA request")?;
    ensure!(
        rejected.to_string().contains("stale workspace cursor") && head(ws)? == committed["cursor"]
    );
    qa.link.send(&json!("stale"))?;
    qa.finish(&check, &checking, json!([release]))?;
    ensure!(qa.link.recv()? == "evidence ready");
    let before = head(ws)?;
    restart(ws, daemon)?;
    let (node, mut link) = accept(&listener)?;
    ensure!(
        node == 4 && link.recv()? == first,
        "builder did not retry the original envelope"
    );
    builder.link = link;
    let replay = builder.apply(&first, &original, json!([]))?;
    ensure!(
        replay == committed
            && head(ws)? == before
            && cli(
                &builder.ws,
                &["workspace", "receipt", text(&first["request_id"])?]
            )? == committed
    );
    builder.link.send(&replay)?;
    println!(
        "same-base conflict, QA refresh, dropped TCP reply, daemon restart and exact replay passed"
    );
    lead.finish(&release, &team, json!([archive]))?;
    for (change, stage) in [("remove", "removed"), ("add", "rejoined")] {
        ws.cli(&["team", change, group, lead.user()])?;
        let before = head(ws)?;
        let rights = cli(&builder.ws, &["whoami"])?["rights"].take();
        ensure!(
            rights == json!(["read"])
                && builder.ws.cli(&["next", "--ids"])?.trim() == text(&archive)?
                && qa.ws.cli(&["next", "--ids"])?.trim() == text(&archive)?
        );
        builder.link.send(&json!({"stage":stage,"rights":rights}))?;
        ensure!(builder.link.recv()? == "archive");
        denied(
            &builder.ws,
            &["done", text(&archive)?, "--json"],
            "permission denied: write",
        )?;
        ensure!(head(ws)? == before);
        builder.link.send(&json!("denied"))?;
        if change == "remove" {
            ensure!(builder.link.recv()? == "evidence filed" && head(ws)? == before);
            println!(
                "builder read-only on release server, writable on QA server; release cursor unchanged"
            );
        }
    }
    let before = head(ws)?;
    restart(ws, daemon)?;
    denied(
        &builder.ws,
        &["done", text(&archive)?, "--json"],
        "permission denied: write",
    )?;
    ensure!(head(ws)? == before && cli(&builder.ws, &["whoami"])?["rights"] == json!(["read"]));
    let fresh = lead.delegate(&team, builder.user())?;
    ensure!(fresh != original);
    builder.finish(&archive, &fresh, json!([]))?;
    let state = cli(ws, &["workspace", "show"])?;
    let items = list(&state["items"])?;
    ensure!(items.len() == 5 && list(&state["events"])?.len() == 4);
    ensure!(items.contains(&original_private));
    for (event, id) in list(&state["events"])?
        .iter()
        .zip([&build, &check, &release, &archive])
    {
        ensure!(event["item"] == *id);
        ensure!(
            items
                .iter()
                .any(|i| i["id"] == *id && i["home"] == scope && i["status"] == "completed")
        );
    }
    ensure!(ws.cli(&["next", "--ids"])?.trim() == private.trim());
    let log = cli(ws, &["audit"])?;
    let mut decisions = list(&log)?
        .iter()
        .filter(|e| e["effect"]["plan"]["id"] == plan);
    for (m, basis, status) in [
        (planner, &drafting, "draft"),
        (reviewer, &deciding, "applied"),
    ] {
        let entry = decisions.next().context("missing plan audit")?;
        ensure!(entry["effect"]["plan"]["status"] == status);
        m.verify(entry, basis)?;
    }
    ensure!(decisions.next().is_none());
    println!("exit, rejoin and restart denied old delegation, fresh grant accepted");
    println!("two plan records, four ordered completion events, private item unchanged");
    for m in &mut members {
        ensure!(m.ws.cli(&["next", "--ids"])?.is_empty());
        m.link.send(&json!("finished"))?;
    }
    for m in &mut members {
        ensure!(m.link.recv()? == "closed");
    }
    Ok(())
}

pub(crate) fn run(node: u8) -> Result<()> {
    let ws = Workspace::new(Path::new("/bin"), &std::env::current_dir()?)?;
    ws.cli(&["workspace", "init", ROLES[usize::from(node)]])?;
    let mut daemon = ws.start()?;
    let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id")?;
    let hello = json!({"boot":boot.trim(),"root":head(&ws)?["root"]});
    if node == 0 {
        office(&ws, &mut daemon, &hello).context("release office")
    } else {
        worker(node, &ws, &hello).context(ROLES[usize::from(node)])
    }
}
