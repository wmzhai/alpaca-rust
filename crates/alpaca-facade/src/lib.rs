#![forbid(unsafe_code)]

//! alpaca-facade
//!
//! High-level convenience facades built on top of the lower-level Alpaca
//! crates.

pub mod data;
pub mod options;
pub mod stocks;

pub use data::*;
pub use options::*;
pub use stocks::*;

pub type FacadeResult<T> = Result<T, anyhow::Error>;
