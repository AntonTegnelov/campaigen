//! Campaigen server: the HTTP API, the host for the web app, and later the
//! background jobs. `main.rs` is the composition root that wires these
//! modules to real external systems.

pub mod accounts;
pub mod ads;
pub mod agents;
pub mod api;
pub mod app;
pub mod attention;
pub mod auth;
pub mod channels;
pub mod clips;
pub mod contacts;
pub mod contracts;
mod db;
pub mod discovery;
pub mod error;
pub mod money;
pub mod planning;
pub mod storage;
pub mod text;
pub mod verification;
pub mod video;
