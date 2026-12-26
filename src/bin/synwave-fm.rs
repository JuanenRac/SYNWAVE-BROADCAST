// =============================================================================
// SYNWAVE - src/bin/synwave-fm.rs
// Copyright (C) 2026 JuanenRac (Electro Hobby 3D) <electrohobby3d@gmail.com>
// GPL-3.0-or-later - see LICENSE
// =============================================================================
//! The FM measurements and the UECP input: `synwave-fm --config FILE [--check | --cost SECONDS]`. It runs until
//! SIGINT or SIGTERM. `--check` reads the configuration and stops; `--cost` works that many seconds of signal as fast
//! as it can, says how much processor time they took and stops. See `docs/FM.md`.

use std::path::Path;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use synwave_broadcast::fm::{Service, Settings};
use synwave_broadcast::signals;

fn run() -> Result<(), String> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let usage = || "usage: synwave-fm --config FILE [--check | --cost SECONDS]".to_string();
    let (file, check, cost) = match arguments.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["--config", file] => (file.to_string(), false, None),
        ["--config", file, "--check"] => (file.to_string(), true, None),
        ["--config", file, "--cost", seconds] => {
            let seconds: u64 = seconds
                .parse()
                .ok()
                .filter(|s| (1..=3600).contains(s))
                .ok_or_else(usage)?;
            (file.to_string(), false, Some(seconds))
        }
        _ => return Err(usage()),
    };
    let text = std::fs::read_to_string(&file).map_err(|e| format!("{file}: {e}"))?;
    let directory = Path::new(&file).parent().unwrap_or(Path::new("."));
    let settings = Settings::parse(&text, directory).map_err(|e| format!("{file}: {e}"))?;
    if check {
        println!("configuration ok");
        return Ok(());
    }
    if let Some(seconds) = cost {
        if settings.mpx.is_none() {
            return Err("--cost needs mpx_measure = on".to_string());
        }
        let mut service = Service::open(settings)?;
        for step in 0..=seconds * 10 {
            service.tick(step * 100);
        }
        let cost = service.cost();
        let share = |time: Duration| 100.0 * time.as_secs_f64() / cost.signal.as_secs_f64();
        println!(
            "signal_s={:.1} generate_percent={:.2} measure_percent={:.2}",
            cost.signal.as_secs_f64(),
            share(cost.generate),
            share(cost.measure)
        );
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
