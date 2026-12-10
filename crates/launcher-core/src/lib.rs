//! RAFFALE Launcher core: all business logic, independent of Tauri (constitution, Principle I).

pub mod access;
pub mod accounts;
pub mod catalog;
pub mod data_dir;
pub mod error;
mod fsutil;
pub mod install;
pub mod ipc_types;
pub mod launch;
pub mod logging;
pub mod memory;
pub mod modpacks;
pub mod navigation;
pub mod paths;
pub mod settings;
pub mod social_links;
mod timefmt;
