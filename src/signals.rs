// =============================================================================
// SYNWAVE - src/signals.rs
// Copyright (C) 2026 JuanenRac (Electro Hobby 3D) <electrohobby3d@gmail.com>
// GPL-3.0-or-later - see LICENSE
// =============================================================================
//! SIGINT and SIGTERM ask the services to stop.

use std::sync::atomic::{AtomicBool, Ordering};

static STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn request_stop(_: i32) {
    STOP.store(true, Ordering::SeqCst);
}

// The C library of every target has `signal`; 2 is SIGINT and 15 is SIGTERM.
pub fn catch() {
    extern "C" {
        fn signal(number: i32, handler: extern "C" fn(i32)) -> usize;
    }
    // SAFETY: the handler only stores into an atomic, which is safe inside a signal handler.
    unsafe {
        signal(2, request_stop);
        signal(15, request_stop);
    }
}

/// True once a stop was asked for.
pub fn stopping() -> bool {
    STOP.load(Ordering::SeqCst)
}
