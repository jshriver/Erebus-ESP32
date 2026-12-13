//! Erebus engine core.
//!
//! With the default `std` feature this is the normal desktop engine (threads, Syzygy,
//! datagen, ...). Without it the crate is `no_std` + `alloc` and runs on bare metal:
//! the host firmware supplies a clock, a console and a heap (see [`sys`]) and drives
//! [`uci_bare`].
#![cfg_attr(not(feature = "std"), no_std)]

extern crate alloc;

#[macro_use]
mod macros;

/// `alloc` types that `std` would otherwise bring into scope.
pub(crate) mod prelude {
    pub use alloc::boxed::Box;
    pub use alloc::string::{String, ToString};
    pub use alloc::vec::Vec;
    pub use alloc::{format, vec};
}

pub mod sys;
pub mod sync;

pub mod bench;
pub mod bitboard;
pub mod board;
pub mod eval;
pub mod movegen;
pub mod moves;
pub mod nnue;
pub mod rng;
pub mod search;
pub mod see;
pub mod syzygy;
pub mod tt;
pub mod uci;
pub mod zobrist;

#[cfg(not(feature = "std"))]
pub mod uci_bare;

#[cfg(feature = "std")]
pub mod datagen;
#[cfg(feature = "std")]
pub mod genfens;
#[cfg(feature = "std")]
pub mod probe;
