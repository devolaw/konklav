//! Resident side of Patch Parliament: durable state, single-owner lock, observation service.
pub mod filestore;
pub mod clock;
pub mod config;
pub mod lock;
pub mod notify;
pub mod service;
pub mod uistate;
