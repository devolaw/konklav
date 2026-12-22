//! Resident side of Konklav: durable state, single-owner lock, observation service.
pub mod clock;
pub mod config;
pub mod filestore;
pub mod lock;
pub mod notify;
pub mod service;
pub mod uistate;
