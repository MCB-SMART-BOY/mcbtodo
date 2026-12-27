//! Read-only by default. Pass a stable item ID to request one completion.
use mcbtodo_client::{Client, Credentials, DailyAction, Endpoint, SubmitOutcome, TimeZone};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let socket = args
        .next()
        .ok_or("usage: sdk-daily SOCKET ROOT [ITEM_ID]")?;
    let root = args.next().ok_or("missing workspace root")?;
    let selected = args.next();
    if args.next().is_some() {
        return Err("unexpected argument".into());
    }
    let client = Client::connect(Endpoint::new(socket, root), Credentials::from_env()?)?;
    let session = client.session(None)?;
    let zone = TimeZone::UTC;
    let mut board = session.board(None, zone)?;
    let Some(item) = selected else {
        println!(
            "{} visible items at sequence {}",
            board.rows().len(),
            board.cursor().sequence()
        );
        return Ok(());
    };
    let id = item.to_str().ok_or("expected a UUID")?.parse()?;
    if board.get(id).is_none() {
        return Err("select an item on this board".into());
    }
    let prepared = session.prepare_daily(board.cursor(), zone, [DailyAction::Complete(id)])?;
    // A production host can persist prepared.pending() privately before I/O.
    match session.submit(&prepared) {
        SubmitOutcome::Acknowledged(receipt) => {
            println!(
                "saved request {}, unlocked {}",
                receipt.id(),
                receipt.unlocked().len()
            );
            if session
                .refresh(&board, None)
                .and_then(|delta| board.apply(delta))
                .is_err()
            {
                eprintln!("saved; view needs refresh");
            }
        }
        SubmitOutcome::Review(_) => return Err("review required, no automatic confirmation".into()),
        SubmitOutcome::NotSent(e) => return Err(format!("not sent: {e}").into()),
        SubmitOutcome::Rejected(e) => return Err(format!("rejected: {e}").into()),
        SubmitOutcome::OutcomeUnknown { pending, reason } => match session.reconcile(&pending) {
            Ok(receipt) => println!("verified saved request {}", receipt.id()),
            Err(lookup) => {
                return Err(format!(
                    "request {} remains pending ({reason}), receipt lookup failed ({lookup})",
                    pending.id()
                )
                .into());
            }
        },
        _ => return Err("preserve pending request for review".into()),
    }
    Ok(())
}
