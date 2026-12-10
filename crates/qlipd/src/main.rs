use std::fs::File;
use std::path::PathBuf;
use std::sync::Arc;

use clap::Parser;
use qlip_store::Store;
use qlipd::{config::Config, daemon::Daemon, server, wayland};

/// qlip clipboard daemon: records clipboard history and serves it over a Unix socket.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// Config file [default: $XDG_CONFIG_HOME/qlip/config.toml]
    #[arg(long)]
    config: Option<PathBuf>,
    /// Data directory [default: $XDG_DATA_HOME/qlip]
    #[arg(long)]
    data_dir: Option<PathBuf>,
    /// Socket path [default: $XDG_RUNTIME_DIR/qlip.sock, or $QLIP_SOCKET]
    #[arg(long)]
    socket: Option<PathBuf>,
    /// Serve the stored history without watching the clipboard (debugging).
    #[arg(long)]
    no_wayland: bool,
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .with_writer(std::io::stderr)
        .init();
    if let Err(e) = run(Args::parse()) {
        tracing::error!("{e}");
        std::process::exit(1);
    }
}

fn run(args: Args) -> Result<(), String> {
    let cfg = match args.config.or_else(Config::default_path) {
        Some(path) => Config::load(&path)?,
        None => Config::default(),
    };
    qlipd::actions::build(&cfg.actions)?; // reject a bad regex at startup
    let data_dir = args
        .data_dir
        .or_else(|| dirs::data_dir().map(|d| d.join("qlip")))
        .ok_or("cannot determine the data directory; pass --data-dir")?;
    let socket = args.socket.unwrap_or_else(qlip_proto::socket_path);

    // Single instance per socket.
    let lock_path = socket.with_extension("lock");
    let lock = File::create(&lock_path).map_err(|e| format!("{}: {e}", lock_path.display()))?;
    if lock.try_lock().is_err() {
        return Err(format!("qlipd is already running (lock {} is held)", lock_path.display()));
    }

    let store = Store::open(&data_dir).map_err(|e| format!("{}: {e}", data_dir.display()))?;

    let (wl, wl_rx) = if args.no_wayland {
        (None, None)
    } else {
        let opts = qlip_wayland::ReadOptions {
            max_bytes: cfg.history.max_text_size.max(cfg.history.max_image_size) as usize,
            // `sync = "both"` follows the selection even when it is not recorded.
            primary: !cfg.history.ignore_primary || cfg.history.sync == qlipd::config::Sync::Both,
            ..Default::default()
        };
        let (h, rx) = wayland::spawn(opts).map_err(|e| e.to_string())?;
        tracing::info!(protocol = %h.protocol, primary = h.supports_primary, "watching the clipboard");
        (Some(h), Some(rx))
    };

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let result = rt.block_on(async move {
        let daemon = Daemon::new(store, cfg, wl);
        let listener = server::bind(&socket).map_err(|e| format!("{}: {e}", socket.display()))?;
        tracing::info!(socket = %socket.display(), data = %data_dir.display(), "qlipd ready");
        tokio::spawn(server::serve(listener, Arc::clone(&daemon)));

        let ingest = async {
            match wl_rx {
                Some(rx) => Err(format!("clipboard watcher stopped: {}", Arc::clone(&daemon).run_ingest(rx).await)),
                None => std::future::pending().await,
            }
        };
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .map_err(|e| e.to_string())?;
        let outcome = tokio::select! {
            r = ingest => r,
            _ = tokio::signal::ctrl_c() => Ok(()),
            _ = term.recv() => Ok(()),
        };
        let _ = std::fs::remove_file(&socket);
        outcome
    });
    drop(lock);
    result
}
