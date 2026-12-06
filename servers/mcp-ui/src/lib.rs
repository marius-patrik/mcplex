#![allow(unused_crate_dependencies)]

//! mcp-ui: generative UI surfaces over the MCP stdio transport.

pub mod server;
pub mod store;
pub mod surface;

pub use server::UiServer;
