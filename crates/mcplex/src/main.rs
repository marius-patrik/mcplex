use std::collections::HashMap;
use std::sync::Arc;

use anyhow::{Result, anyhow};
use clap::{Args, Parser, Subcommand};
use serde_json::{Value, json};

#[cfg(feature = "embedded-db")]
use mcplex::config::Config;
use mcplex::kernel::pool::McpPool;
use mcplex::store::memory::MemStore;
use mcplex::store::postgres::PgStore;
use mcplex::store::revisions::RevisionLog;
use mcplex::store::{Activation, Protocol, ServerRow, Store, Transport};

#[derive(Parser)]
#[command(
    name = "mcplex",
    version,
    about = "Universal agent-native workspace OS"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Headless CLI: server registry, tools, time travel
    Cli(CliOpts),
    /// Run as a stdio MCP server
    Mcp,
}

#[derive(Args)]
struct CliOpts {
    #[arg(long, global = true, env = "MCPLEX_DATABASE_URL")]
    database_url: Option<String>,
    #[arg(long, global = true)]
    ephemeral: bool,
    #[command(subcommand)]
    command: CliCommand,
}

#[derive(Subcommand)]
enum CliCommand {
    Server {
        #[command(subcommand)]
        cmd: ServerCmd,
    },
    Tool {
        #[command(subcommand)]
        cmd: ToolCmd,
    },
    Kv {
        #[command(subcommand)]
        cmd: KvCmd,
    },
    Undo {
        #[arg(default_value_t = 1)]
        steps: u32,
    },
    Redo {
        #[arg(default_value_t = 1)]
        steps: u32,
    },
}

#[derive(Subcommand)]
enum ServerCmd {
    Add {
        #[arg(long)]
        id: String,
        #[arg(long)]
        name: String,
        #[arg(long, default_value = "stdio")]
        transport: String,
        #[arg(long)]
        cmd: Option<String>,
        #[arg(long, num_args = 0..)]
        args: Vec<String>,
    },
    List,
    Remove {
        id: String,
    },
}

#[derive(Subcommand)]
enum ToolCmd {
    List {
        server: String,
    },
    Call {
        server: String,
        tool: String,
        #[arg(default_value = "{}")]
        args: String,
    },
}

#[derive(Subcommand)]
enum KvCmd {
    Set { key: String, value: String },
    Get { key: String },
}

enum Guard {
    None,
    #[cfg(feature = "embedded-db")]
    #[allow(dead_code)]
    Embedded(Box<mcplex::store::postgres::EmbeddedPostgres>),
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_writer(std::io::stderr)
        .init();

    // `mcplex` with no subcommand, or with Rune's headless flags, runs the
    // shell. `mcplex cli ...` and `mcplex mcp` keep their clap surfaces.
    #[cfg(feature = "gui")]
    if !matches!(std::env::args().nth(1).as_deref(), Some("cli" | "mcp")) {
        return mcplex::ui::run();
    }

    match Cli::parse().command {
        Command::Mcp => mcplex::kernel::self_mcp::run_stdio().await?,
        Command::Cli(opts) => run_cli(opts).await?,
    }
    Ok(())
}

async fn run_cli(opts: CliOpts) -> Result<()> {
    let (store, _guard) = open_store(&opts).await?;
    let log = RevisionLog::new(store.clone());

    match opts.command {
        CliCommand::Server { cmd } => run_server(store, cmd).await,
        CliCommand::Tool { cmd } => run_tool(store, cmd).await,
        CliCommand::Kv { cmd } => run_kv(store, &log, cmd).await,
        CliCommand::Undo { steps } => {
            println!("{}", log.undo(steps).await?);
            Ok(())
        }
        CliCommand::Redo { steps } => {
            println!("{}", log.redo(steps).await?);
            Ok(())
        }
    }
}

async fn open_store(opts: &CliOpts) -> Result<(Arc<dyn Store>, Guard)> {
    if opts.ephemeral {
        let store = Arc::new(MemStore::new());
        store.migrate().await?;
        return Ok((store, Guard::None));
    }

    if let Some(url) = &opts.database_url {
        let store = PgStore::connect(url).await?;
        store.migrate().await?;
        return Ok((Arc::new(store), Guard::None));
    }

    #[cfg(feature = "embedded-db")]
    {
        let config = Config::from_env();
        let data_dir = config.data_dir.join("pgdata");
        std::fs::create_dir_all(&data_dir)?;
        let (store, guard) = mcplex::store::postgres::boot_embedded(Some(data_dir)).await?;
        Ok((Arc::new(store), Guard::Embedded(Box::new(guard))))
    }

    #[cfg(not(feature = "embedded-db"))]
    {
        Err(anyhow!(
            "no database configured: pass --database-url or --ephemeral, or enable the embedded-db feature"
        ))
    }
}

async fn run_server(store: Arc<dyn Store>, cmd: ServerCmd) -> Result<()> {
    match cmd {
        ServerCmd::Add {
            id,
            name,
            transport,
            cmd,
            args,
        } => {
            let transport = match transport.as_str() {
                "stdio" => {
                    let cmd =
                        cmd.ok_or_else(|| anyhow!("--cmd is required for stdio transport"))?;
                    Transport::Stdio {
                        cmd,
                        args,
                        env: HashMap::new(),
                    }
                }
                other => {
                    return Err(anyhow!(
                        "unsupported transport {other}; P1 supports stdio only"
                    ));
                }
            };
            let row = ServerRow {
                id: id.clone(),
                name,
                protocol: Protocol::Mcp,
                transport,
                env_vault_refs: Value::Null,
                activation: Activation::OnDemand,
                idle_ttl_secs: 300,
                enabled: true,
            };
            store.upsert_server(&row).await?;
            println!("{}", json!({"ok": true, "id": id}));
            Ok(())
        }
        ServerCmd::List => {
            let servers = store.list_servers().await?;
            println!("{}", serde_json::to_string_pretty(&servers)?);
            Ok(())
        }
        ServerCmd::Remove { id } => {
            let removed = store.remove_server(&id).await?;
            println!("{}", json!({"ok": removed, "id": id}));
            Ok(())
        }
    }
}

async fn run_tool(store: Arc<dyn Store>, cmd: ToolCmd) -> Result<()> {
    let pool = McpPool::new();
    match cmd {
        ToolCmd::List { server } => {
            connect(&store, &pool, &server).await?;
            let tools = pool.list_tools(&server).await?;
            println!("{}", serde_json::to_string_pretty(&tools)?);
            Ok(())
        }
        ToolCmd::Call { server, tool, args } => {
            let args: Value =
                serde_json::from_str(&args).map_err(|e| anyhow!("invalid --args JSON: {e}"))?;
            connect(&store, &pool, &server).await?;
            let result = pool.call_tool(&server, &tool, args).await?;
            println!("{}", serde_json::to_string_pretty(&result)?);
            Ok(())
        }
    }
}

async fn connect(store: &Arc<dyn Store>, pool: &McpPool, id: &str) -> Result<()> {
    let row = store
        .get_server(id)
        .await?
        .ok_or_else(|| anyhow!("unknown server: {id}"))?;
    match &row.transport {
        Transport::Stdio { cmd, args, env } => pool
            .connect_stdio(id, cmd, args, env)
            .await
            .map_err(Into::into),
        Transport::Http { url } => Err(anyhow!("http transport not wired in P1: {url}")),
    }
}

async fn run_kv(store: Arc<dyn Store>, log: &RevisionLog, cmd: KvCmd) -> Result<()> {
    match cmd {
        KvCmd::Set { key, value } => {
            let value: Value =
                serde_json::from_str(&value).map_err(|e| anyhow!("invalid JSON value: {e}"))?;
            let before = store.get_kv(&key).await?;
            store.set_kv(&key, &value).await?;
            let uri = format!("mcplex://kv/{key}");
            log.record("user", "kv.set", &uri, before.as_ref(), Some(&value))
                .await?;
            println!("{}", json!({"ok": true, "key": key}));
            Ok(())
        }
        KvCmd::Get { key } => {
            let value = store.get_kv(&key).await?;
            println!("{}", serde_json::to_string_pretty(&value)?);
            Ok(())
        }
    }
}
