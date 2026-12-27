use std::fs::File;
use std::path::PathBuf;
use std::sync::Arc;

use clap::Parser;
use yankit_store::Store;
use yankitd::{config::Config, daemon::Daemon, server, wayland};

/// yankit clipboard daemon: records clipboard history and serves it over a Unix socket.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// Config file [default: $XDG_CONFIG_HOME/yankit/config.toml]
    #[arg(long)]
    config: Option<PathBuf>,
    /// Data directory [default: $XDG_DATA_HOME/yankit]
    #[arg(long)]
    data_dir: Option<PathBuf>,
    /// Socket path [default: $XDG_RUNTIME_DIR/yankit.sock, or $YANKIT_SOCKET]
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
    let config_path = args.config.or_else(Config::default_path);
    let cfg = match &config_path {
        Some(path) => Config::load(path)?,
        None => Config::default(),
    };
    yankitd::actions::build(&cfg.actions)?; // reject a bad regex at startup
    yankitd::rules::Rules::new(&cfg.privacy.ignore_text)?;
    yankitd::ocr::check(&cfg.ocr)?;
    let data_dir = args
        .data_dir
        .or_else(|| dirs::data_dir().map(|d| d.join("yankit")))
        .ok_or("cannot determine the data directory; pass --data-dir")?;
    let socket = args.socket.unwrap_or_else(yankit_proto::socket_path);

    // Single instance per socket.
    let lock_path = socket.with_extension("lock");
    let lock = File::create(&lock_path).map_err(|e| format!("{}: {e}", lock_path.display()))?;
    if lock.try_lock().is_err() {
        return Err(format!("yankitd is already running (lock {} is held)", lock_path.display()));
    }

    let store = match Store::open_active(&data_dir, None) {
        Ok(s) => Some(s),
        Err(yankit_store::Error::Locked) => None, // see Daemon::run_unlock
        Err(e) => return Err(format!("{}: {e}", data_dir.display())),
    };

    let (wl, wl_rx) = if args.no_wayland {
        (None, None)
    } else {
        let opts = cfg.read_options();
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
        tokio::spawn(Arc::clone(&daemon).run_script_requests());
        daemon.set_data_dir(data_dir.clone());
        tokio::spawn(Arc::clone(&daemon).run_unlock());
        tokio::spawn(Arc::clone(&daemon).run_ocr());
        tokio::spawn(Arc::clone(&daemon).run_undo());
        tokio::spawn(Arc::clone(&daemon).run_qr());
        tokio::spawn(Arc::clone(&daemon).run_keys());
        tokio::spawn(Arc::clone(&daemon).run_locks());
        tokio::spawn(Arc::clone(&daemon).run_screen_lock());
        daemon.set_pause_file(data_dir.join("paused.json"));
        daemon.set_files_dir(socket.with_extension("files"));
        tokio::spawn(Arc::clone(&daemon).run_pause_timer());
        daemon.set_script_data(data_dir.join("scripts"));
        daemon.set_config_path(config_path);
        tokio::spawn(yankitd::watch::scripts(Arc::clone(&daemon)));
        let listener = server::bind(&socket).map_err(|e| format!("{}: {e}", socket.display()))?;
        tracing::info!(socket = %socket.display(), data = %data_dir.display(), "yankitd ready");
        tokio::spawn(server::serve(listener, Arc::clone(&daemon)));
        tokio::spawn(yankitd::tray::run(Arc::clone(&daemon)));

        let ingest = async {
            match wl_rx {
                Some(rx) => Err(format!("clipboard watcher stopped: {}", Arc::clone(&daemon).run_ingest(rx).await)),
                None => std::future::pending().await,
            }
        };
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .map_err(|e| e.to_string())?;
        // SIGHUP re-reads config.toml (e.g. after editing it by hand).
        let mut hup = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::hangup()).map_err(|e| e.to_string())?;
        let reloader = Arc::clone(&daemon);
        tokio::spawn(async move {
            while hup.recv().await.is_some() {
                if let Err(e) = reloader.reload_config() {
                    tracing::error!("cannot reload settings: {e}");
                }
            }
        });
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
