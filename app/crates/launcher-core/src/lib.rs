const USER_AGENT: &str = concat!("Nalongur/NaCL/", env!("CARGO_PKG_VERSION"));

pub mod auth;
pub mod content;
pub mod data;
pub mod downloader;
pub mod installer;
pub mod instance;
pub mod java;
pub mod language;
pub mod game_directory;
pub mod launch;
pub mod loaders;
pub mod logs;
pub mod maintenance;
mod platform;
pub mod system;
pub mod versions;
pub mod updates;
