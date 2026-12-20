use anyhow::{Result, ensure};
use clap::Subcommand;
use mcbtodo_client::markdown_local::work_query::{self, Preset};
use mcbtodo_client::saved_views::{Catalog, Layout};
use mcbtodo_platform::WorkspacePaths;

#[derive(Subcommand)]
pub(super) enum Command {
    /// List built-in and custom view IDs.
    List,
    /// Create a named list view from a query or copy a built-in query.
    #[command(group(clap::ArgGroup::new("query_input").required(true).args(["preset", "query_json"])))]
    Create {
        id: String,
        #[arg(long)]
        name: String,
        #[arg(long)]
        preset: Option<String>,
        #[arg(long)]
        query_json: Option<String>,
    },
    /// Change the name, query, or both while retaining the ID.
    Update {
        id: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        query_json: Option<String>,
    },
    /// Remove a custom view by ID.
    Remove { id: String },
}

pub(super) fn run(paths: &WorkspacePaths, command: Command) -> Result<()> {
    let catalog = Catalog::read(paths)?;
    match command {
        Command::List => {
            for id in Preset::NAMES {
                println!("{id}\tbuilt-in\tlist");
            }
            for (id, definition) in catalog.definitions() {
                let Layout::List = definition.layout();
                println!("{id}\tcustom\tlist\t{}", definition.name());
            }
        }
        Command::Create {
            id,
            name,
            preset,
            query_json,
        } => {
            let json = match query_json {
                Some(json) => json,
                None => work_query::parse(preset.as_deref(), None)?.to_json()?,
            };
            catalog.create(paths, &id, &name, &json)?;
            println!("Saved view {id}");
        }
        Command::Update {
            id,
            name,
            query_json,
        } => {
            ensure!(
                name.is_some() || query_json.is_some(),
                "Provide --name or --query-json"
            );
            catalog.update(paths, &id, name.as_deref(), query_json.as_deref())?;
            println!("Updated saved view {id}");
        }
        Command::Remove { id } => {
            catalog.remove(paths, &id)?;
            println!("Removed saved view {id}");
        }
    }
    Ok(())
}
