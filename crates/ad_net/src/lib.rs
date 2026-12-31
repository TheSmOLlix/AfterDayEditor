//! Playing together: a session between up to a handful of computers.
//!
//! One computer is the host and simulates the level. Every player moves on their own computer
//! without delay and tells the host, which passes everything on to the others.

#[cfg(windows)]
pub mod eos;
#[cfg(not(windows))]
#[path = "eos_stub.rs"]
pub mod eos;
pub mod local;
pub mod memory;
pub mod protocol;
pub mod session;
pub mod transport;

pub use session::{End, Session, Status};
