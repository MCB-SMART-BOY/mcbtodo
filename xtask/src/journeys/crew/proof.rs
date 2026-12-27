//! Compare the same synthetic ticket and decision over UDS and loopback TLS.
use super::*;

pub(in crate::journeys) fn parity(bin: &Path) -> Result<()> {
    let home = private_dir(&std::env::temp_dir())?;
    let ws = Workspace::new(bin, home.path())?;
    let ca = crate::cluster::certificates(home.path(), 0, home.path())?;
    let address = std::net::TcpListener::bind(("127.0.0.1", 0))?
        .local_addr()?
        .to_string();
    ws.cli(&["workspace", "init", "Private fixture"])?;
    let _service = ws.start_service(ws.command("mcbtodo").args([
        "serve",
        "--listen",
        &address,
        "--tls-cert",
        "tls.crt",
        "--tls-key",
        "tls.key",
    ]))?;
    let owner = cli(&ws, &["whoami"])?;
    let reviewer = cli(&ws, &["user", "add", "Reviewer"])?;
    grant(
        &ws,
        text(&owner["scope"])?,
        text(&reviewer["id"])?,
        "read,decide",
    )?;
    let file = home.path().join("tls.session");
    let session = issue(
        &ws,
        text(&owner["scope"])?,
        text(&reviewer["id"])?,
        &file,
        &address,
        &ca,
        false,
    )?;
    // Routing metadata belongs to the client. Keep all identity fields intact.
    let config: Value = serde_json::from_slice(&fs::read(&file)?)?;
    let mut local = tempfile::NamedTempFile::new_in(home.path())?;
    serde_json::to_writer(&mut local, &config["ticket"])?;
    let socket = ws.authenticated(local.path().to_owned());
    let tls = ws.authenticated(file);
    for client in [&socket, &tls] {
        ensure!(cli(client, &["whoami"])?["session"] == session);
    }
    let title = "private-plan-sentinel";
    let item = ws.cli(&["add", title, "--ids"])?;
    let draft = ws.json(&["plan", "draft", "--due", item.trim(), "2026-12-20"])?;
    let id = text(&draft["id"])?;
    let proof = text(&draft["proof"])?;
    let apply = ["plan", "apply", id, "--proof", proof, "--json"];
    let head = || cli(&ws, &["workspace", "head"]);
    let reject = |exit, reason: &str| -> Result<()> {
        let before = head()?;
        let mut errors = Vec::new();
        for client in [&socket, &tls] {
            let output = client.command("mcbtodo").args(apply).output()?;
            let stderr = String::from_utf8(output.stderr)?;
            ensure!(
                output.status.code() == Some(exit)
                    && output.stdout.is_empty()
                    && stderr.starts_with(&format!("mcbtodo: {reason}:"))
                    && (exit != 4 || stderr.contains(&format!("plan show {id}")))
                    && !stderr.contains(proof)
                    && !stderr.contains(title)
                    && !stderr.contains(text(&config["ticket"]["secret"])?)
                    && !stderr.contains(home.path().to_str().context("private home")?),
                "wrong {reason} outcome or disclosed private data"
            );
            errors.push(stderr);
            ensure!(
                head()? == before,
                "a rejected decision changed the workspace"
            );
        }
        ensure!(errors[0] == errors[1], "transport changed the decision");
        Ok(())
    };
    ws.cli(&["due", item.trim(), "2026-12-19"])?;
    reject(4, "stale_plan_proof")?;
    let new = tls.json(&["plan", "show", id])?;
    ensure!(new["status"] == "draft" && new["proof"] != proof && new["issues"] == json!([]));
    let fresh = ["plan", "apply", id, "--proof", text(&new["proof"])?];
    ensure!(tls.json(&fresh)?["status"] == "applied");
    let committed = head()?;
    ensure!(socket.json(&fresh)?["status"] == "applied" && head()? == committed);
    reject(1, "plan_decided")?;
    println!(
        "Local and TLS decisions agree on stale proof, confirmed apply, idempotence and decided plan"
    );
    Ok(())
}
