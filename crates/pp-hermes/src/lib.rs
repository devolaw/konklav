//! Thin Hermes client: spawn/own a `hermes serve`, speak JSON-RPC over `/api/ws`.
pub mod groups;
pub mod kanban;
pub mod locate;
pub mod room;
pub mod rpc;
pub mod server;

pub use rpc::{RpcClient, RpcError};
pub use server::{HermesServer, ServerError};
