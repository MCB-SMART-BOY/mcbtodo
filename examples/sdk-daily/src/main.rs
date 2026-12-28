//! Read only until the caller chooses one item and confirms the exact preview.
use mcbtodo_client::{
    Client, Credentials, DailyAction, Endpoint, Receipt, SubmitOutcome, TimeZone,
};
use std::io::{self, Write};

const USAGE: &str =
    "sdk-daily SOCKET ROOT [preview ITEM_ID | complete ITEM_ID | receipt REQUEST_ID]";

fn show(receipt: &Receipt) {
    match receipt.commit() {
        Some(id) => println!("saved request {} in commit {id}", receipt.id()),
        None => println!("request {} acknowledged without changes", receipt.id()),
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let socket = args.next().ok_or(USAGE)?;
    let root = args.next().ok_or(USAGE)?;
    let operation = args
        .next()
        .map(|s| s.into_string().map_err(|_| USAGE))
        .transpose()?;
    let selected = args
        .next()
        .map(|s| s.into_string().map_err(|_| USAGE))
        .transpose()?;
    if args.next().is_some() {
        return Err(USAGE.into());
    }
    let client = Client::connect(Endpoint::new(socket, root), Credentials::from_env()?)?;
    let session = client.session(None)?;
    let zone = TimeZone::UTC;
    let (complete, id) = match (operation.as_deref(), selected) {
        (None, None) => {
            let board = session.board(None, zone)?;
            println!(
                "{} visible items at sequence {}",
                board.rows().len(),
                board.cursor().sequence()
            );
            return Ok(());
        }
        (Some("receipt"), Some(id)) => {
            let receipt = session.receipt(id.parse()?).map_err(|error| {
                format!("request remains unverified ({error}). Do not repeat the write")
            })?;
            show(&receipt);
            return Ok(());
        }
        (Some(action @ ("preview" | "complete")), Some(id)) => (action == "complete", id.parse()?),
        _ => return Err(USAGE.into()),
    };

    let mut board = session.board(None, zone)?;
    let row = board.get(id).ok_or("select an item on this board")?;
    let prepared = session.prepare_daily(board.cursor(), zone, [DailyAction::Complete(id)])?;
    let review = session.preview(&prepared)?;
    println!(
        "complete {id} {:?} at sequence {}",
        row.title(),
        review.base().sequence()
    );
    for change in review.changes() {
        println!("change {change:?}");
    }
    for conflict in review.conflicts() {
        println!("advisory {conflict:?}");
    }
    if !complete {
        println!("preview only");
        return Ok(());
    }
    // The request ID survives a lost reply. A production host should also
    // save review.pending().to_string() privately before sending.
    println!("Type this request ID to confirm or press Enter to cancel");
    println!("{}", review.id());
    io::stdout().flush()?;
    let mut answer = String::new();
    io::stdin().read_line(&mut answer)?;
    if answer.trim() != review.id().to_string() {
        println!("cancelled before submission");
        return Ok(());
    }
    match session.confirm(&review) {
        SubmitOutcome::Acknowledged(receipt) => {
            show(&receipt);
            if session
                .refresh(&board, None)
                .and_then(|delta| board.apply(delta))
                .is_err()
            {
                eprintln!("saved. Refresh the view separately");
            }
        }
        SubmitOutcome::Review(_) => return Err("review changed. No further submission".into()),
        SubmitOutcome::NotSent(e) => return Err(format!("not sent ({e})").into()),
        SubmitOutcome::Rejected(e) => return Err(format!("rejected ({e})").into()),
        SubmitOutcome::OutcomeUnknown { pending, reason } => match session.reconcile(&pending) {
            Ok(receipt) => show(&receipt),
            Err(lookup) => {
                return Err(format!(
                    "request {} remains pending ({reason}). Receipt lookup failed ({lookup})",
                    pending.id()
                )
                .into());
            }
        },
        _ => return Err("preserve pending request for review".into()),
    }
    Ok(())
}
