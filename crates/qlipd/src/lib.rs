//! qlipd: the qlip clipboard daemon (DESIGN.md §3).

pub mod actions;
pub mod config;
pub mod daemon;
mod encryption;
pub mod host;
mod html;
pub mod import;
mod locks;
pub mod ingest;
mod keyring;
pub mod ocr;
pub mod pause;
pub mod qr;
pub mod rules;
pub mod server;
pub mod settings;
pub mod shortcut;
mod template;
mod transfer;
pub mod tray;
pub mod watch;
mod compare;
mod convert;
mod when;
pub mod wayland;
