//! Minimal C-boundary mocks for Miri tests.
//!
//! Miri cannot execute the native Zig/C `libghostty-vt` library, so tests that
//! exercise Rust-owned seams across `extern "C"` boundaries link against these
//! `#[unsafe(no_mangle)]` symbols instead.

mod terminal;
