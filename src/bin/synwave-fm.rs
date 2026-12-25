// =============================================================================
// SYNWAVE - src/bin/synwave-fm.rs
// Copyright (C) 2026 JuanenRac (Electro Hobby 3D) <electrohobby3d@gmail.com>
// GPL-3.0-or-later - see LICENSE
// =============================================================================
//! The FM measurements and the UECP input: `synwave-fm --config FILE [--check]`. It runs until SIGINT or SIGTERM.
//! `--check` reads the configuration and stops. See `docs/FM.md`.

use std::path::Path;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use synwave_broadcast::fm::{Service, Settings};
use synwave_broadcast::signals;

fn run() -> Result<(), String> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let (file, check) = match arguments.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["--config", file] => (file.to_string(), false),
        ["--config", file, "--check"] => (file.to_string(), true),
        _ => return Err("usage: synwave-fm --config FILE [--check]".to_string()),
    };
    let text = std::fs::read_to_string(&file).map_err(|e| format!("{file}: {e}"))?;
    let directory = Path::new(&file).parent().unwrap_or(Path::new("."));
    let settings = Settings::parse(&text, directory).map_err(|e| format!("{file}: {e}"))?;
    if check {
        println!("configuration ok");
        return Ok(());
    }
    if settings.mpx.is_none() && settings.uecp.is_none() {
        eprintln!("synwave-fm: the measurements and the UECP input are both off");
    }
    let interval = Duration::from_millis(settings.status_interval_ms);
    let mut service = Service::open(settings)?;
    signals::catch();
    let start = Instant::now();
    let mut report = start + interval;
    while !signals::stopping() {
        service.tick(start.elapsed().as_millis() as u64);
        if Instant::now() >= report {
            report = Instant::now() + interval;
            if let Err(e) = service.write_status() {
                eprintln!("synwave-fm: cannot write the status file: {e}");
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = service.write_status();
    eprintln!("synwave-fm: stopped");
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("synwave-fm: {e}");
            ExitCode::FAILURE
        }
    }
}
