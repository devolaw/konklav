//! Pure continuation core (no IO). Ported from the Patch Parliament plugin's controller/observer.
pub mod catchup;
pub mod digest;
pub mod directive;
pub mod done;
pub mod engine;
pub mod health;
pub mod model;
pub mod observer;
pub mod ports;
pub mod root;
pub mod runner;
pub mod store;
pub mod stuck;

#[cfg(test)]
pub(crate) mod testutil;

#[cfg(any(test, feature = "sim"))]
pub mod sim;

#[cfg(test)]
mod scenarios;
