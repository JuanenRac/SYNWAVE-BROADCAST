// =============================================================================
// SYNWAVE - src/bin/synwave-broadcastd.rs
// Copyright (C) 2026 JuanenRac (Electro Hobby 3D) <electrohobby3d@gmail.com>
// GPL-3.0-or-later - see LICENSE
// =============================================================================
//! The supervision and switching service: `synwave-broadcastd --config FILE [--check]`. It runs until SIGINT or SIGTERM
//! and leaves its files complete. `--check` reads the configuration and stops. See `docs/RUNNING.md`.

use std::path::Path;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use synwave_broadcast::service::{Service, Settings};

static STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn request_stop(_: i32) {
    STOP.store(true, Ordering::SeqCst);
}

// The C library of every target has `signal`; 2 is SIGINT and 15 is SIGTERM.
fn catch_signals() {
    extern "C" {
        fn signal(number: i32, handler: extern "C" fn(i32)) -> usize;
    }
    // SAFETY: the handler only stores into an atomic, which is safe inside a signal handler.
    unsafe {
        signal(2, request_stop);
        signal(15, request_stop);
    }
}

fn run() -> Result<(), String> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let (file, check) = match arguments.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["--config", file] => (file.to_string(), false),
        ["--config", file, "--check"] => (file.to_string(), true),
        _ => return Err("usage: synwave-broadcastd --config FILE [--check]".to_string()),
    };
    let text = std::fs::read_to_string(&file).map_err(|e| format!("{file}: {e}"))?;
    let directory = Path::new(&file).parent().unwrap_or(Path::new("."));
    let settings = Settings::parse(&text, directory).map_err(|e| format!("{file}: {e}"))?;
    if check {
        println!("configuration ok");
        return Ok(());
    }
    let interval = Duration::from_millis(settings.status_interval_ms);
    let mut service = Service::open(settings)?;
    catch_signals();
    let start = Instant::now();
    let mut report = start;
    while !STOP.load(Ordering::SeqCst) {
        service.tick(start.elapsed().as_millis() as u64);
        if Instant::now() >= report {
            report = Instant::now() + interval;
            if let Err(e) = service.write_status() {
                eprintln!("synwave-broadcastd: cannot write the status file: {e}");
            }
        }
        std::thread::sleep(Duration::from_millis(4));
    }
    let _ = service.write_status();
    eprintln!("synwave-broadcastd: stopped");
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("synwave-broadcastd: {e}");
            ExitCode::FAILURE
        }
    }
}
