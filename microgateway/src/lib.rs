//! Rust rewrite of Crystal's MicroGateway: an independent HTTP resource gateway
//! for the Crystal micro-client, including `.Lib` frame slicing, batch frame
//! delivery, package index generation and a desktop management shell.

pub mod config;
pub mod ini;
pub mod library;
pub mod logging;
pub mod package;
pub mod runtime;
pub mod server;

#[cfg(feature = "gui")]
pub mod gui;
