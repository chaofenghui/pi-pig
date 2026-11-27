//! The pig animation state machine now lives in the shared `pi-pig-core`
//! crate so the Android app runs the exact same brain. This module re-exports
//! it and keeps the desktop-side alias.
pub use pi_pig_core::*;

use std::sync::{Arc, Mutex};
pub type SharedPig = Arc<Mutex<Pig>>;
