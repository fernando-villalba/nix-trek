//! The nix-trek query layer: reads the Nix store, its GC roots and its
//! generations, and answers what is there, why, and what removing it frees.
//!
//! Every number the TUI draws comes from here, and so does every JSON
//! document the CLI prints. Nothing in this crate writes to the store or
//! its database: a cleanup runs `nix` commands for that. Outside the store
//! it removes only links into it that the user ticked, and its own notes.

// Parallel arrays indexed by store-path id read more clearly as index loops.
#![allow(clippy::needless_range_loop)]

pub mod analysis;
pub mod build;
pub mod children;
pub mod cleanup;
pub mod commands;
pub mod compare;
pub mod config;
pub mod cost;
pub mod describe;
pub mod dirs;
pub mod explore;
pub mod fixture;
pub mod flake;
pub mod format;
pub mod fuzz;
pub mod graph;
pub mod history;
pub mod inputs;
pub mod insights;
pub mod installed;
pub mod load;
pub mod nixpkgs;
pub mod picture;
pub mod progress;
pub mod projects;
pub mod rebuild;
pub mod report;
pub mod roots;
pub mod routes;
pub mod sharing;
pub mod store;
pub mod syntax;
pub mod system;
pub mod update;
pub mod watch;
