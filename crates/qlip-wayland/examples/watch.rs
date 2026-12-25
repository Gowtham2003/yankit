//! M0 spike: log every clipboard / primary-selection change.
//!
//!     cargo run -p qlip-wayland --example watch -- [--keep] [--no-primary] [--set TEXT]
//!
//! --keep        prevent empty clipboard: re-offer the last capture when the
//!               selection is cleared (e.g. the source app quits)
//! --no-primary  ignore primary-selection changes
//! --set TEXT    take the clipboard with TEXT at startup and keep serving it
//!
//! Set RUST_LOG=debug for protocol-level detail.

use std::collections::HashMap;
use std::time::Instant;

use qlip_wayland::{Capture, Clipboard, Event, ReadOptions, Representation, Selection, is_text_mime};

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .with_writer(std::io::stderr)
        .init();

    let mut keep = false;
    let mut opts = ReadOptions::default();
    let mut set_text = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--keep" => keep = true,
            "--no-primary" => opts.primary = false,
            "--set" => set_text = Some(args.next().expect("--set needs a value")),
            "-h" | "--help" => {
                println!("usage: watch [--keep] [--no-primary] [--set TEXT]");
                return;
            }
            other => {
                eprintln!("unknown argument: {other}");
                std::process::exit(2);
            }
        }
    }

    let mut cb = match Clipboard::connect() {
        Ok(cb) => cb,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
    };
    println!(
        "connected: protocol={:?} primary={} keep={keep} own-marker={}",
        cb.protocol(),
        cb.supports_primary(),
        cb.own_mime()
    );

    if let Some(text) = set_text {
        cb.set(Selection::Clipboard, text_reps(&text)).expect("set clipboard");
        println!("now owning the clipboard with {:?}", text);
    }

    let started = Instant::now();
    let mut last: HashMap<Selection, Vec<Representation>> = HashMap::new();

    loop {
        let events = match cb.wait(&opts) {
            Ok(ev) => ev,
            Err(e) => {
                eprintln!("error: {e}");
                std::process::exit(1);
            }
        };
        for event in events {
            let t = started.elapsed().as_secs_f32();
            match event {
                Event::Captured(c) => {
                    print_capture(t, &c);
                    last.insert(c.selection, c.reps);
                }
                Event::Cleared(sel) => {
                    println!("[{t:8.2}] {sel:?}: cleared");
                    if keep
                        && let Some(reps) = last.get(&sel) {
                            match cb.set(sel, reps.clone()) {
                                Ok(()) => println!("           re-offered last {sel:?} entry"),
                                Err(e) => println!("           re-offer failed: {e}"),
                            }
                        }
                }
                Event::Read { after } => println!("[{t:8.2}] read after {after:?}"),
                Event::Ignored { selection, reason, offered } => {
                    println!("[{t:8.2}] {selection:?}: ignored ({reason:?}); offered {offered:?}");
                }
            }
        }
    }
}

fn text_reps(text: &str) -> Vec<Representation> {
    ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING", "STRING", "TEXT"]
        .iter()
        .map(|m| Representation {
            mime: (*m).to_owned(),
            data: text.as_bytes().to_vec(),
        })
        .collect()
}

fn print_capture(t: f32, c: &Capture) {
    println!(
        "[{t:8.2}] {:?}: captured {} rep(s) in {:.1?}; offered {} type(s): {:?}",
        c.selection,
        c.reps.len(),
        c.read_time,
        c.offered.len(),
        c.offered
    );
    for rep in &c.reps {
        let preview = if is_text_mime(&rep.mime) {
            let s = String::from_utf8_lossy(&rep.data);
            let mut p: String = s.chars().take(80).collect();
            if s.chars().count() > 80 {
                p.push('…');
            }
            format!("{p:?}")
        } else {
            String::from("<binary>")
        };
        println!("           {:<28} {:>9} B  {preview}", rep.mime, rep.data.len());
    }
    for (mime, why) in &c.skipped {
        println!("           {mime:<28} skipped: {why}");
    }
}
