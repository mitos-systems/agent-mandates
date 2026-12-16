#![deny(clippy::arithmetic_side_effects)]
//! Representative and mandate mechanisms.
//!
//! The host authenticates callers and serializes authority, state persistence,
//! and dispatch. This library performs deterministic checks with explicit time.
//! Serialized identity fields are references, never credentials.

pub mod authority;
pub mod capacity;
pub mod cases;
pub mod dependency;
pub mod effects;
pub mod information;
pub mod investigations;
pub mod lifecycle;
pub mod protocol;

pub use authority::*;
pub use capacity::*;
pub use cases::*;
pub use dependency::*;
pub use effects::*;
pub use information::*;
pub use investigations::*;
pub use lifecycle::*;
pub use mandates_contract::*;
pub use protocol::*;

fn checked_count(values: impl IntoIterator<Item = usize>) -> Result<usize, Error> {
    values
        .into_iter()
        .try_fold(0usize, |n, x| n.checked_add(x).ok_or(Error::Limit))
}
