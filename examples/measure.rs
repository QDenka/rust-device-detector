//! Speed and memory of parsing a file of user agents (one per line).
//!
//! `cargo run --release --example measure -- FILE [PASSES]`; `PREFILTER=0` turns the prefilter
//! off for comparison, `THREADS=N` (default 1) has N threads parse the whole file at the same
//! time, as concurrent parses in a server would. The first pass sees every user agent for the
//! first time, later passes show the steady state. RSS comes from `ps`, so this runs on Linux
//! and macOS.

use std::time::Instant;

use rust_device_detector::device_detector::DeviceDetector;
use rust_device_detector::set_prefilter_enabled;

fn rss_mib() -> u64 {
    let out = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .expect("ps");
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse::<u64>()
        .expect("rss in KiB")
        / 1024
}

fn main() {
    let mut args = std::env::args().skip(1);
    let file = args.next().expect("FILE with one user agent per line");
    let passes: usize = args.next().map_or(2, |p| p.parse().expect("PASSES"));
    set_prefilter_enabled(std::env::var("PREFILTER").as_deref() != Ok("0"));
    let threads: usize = std::env::var("THREADS").map_or(1, |t| t.parse().expect("THREADS"));

    let uas: Vec<String> = std::fs::read_to_string(file)
        .expect("read FILE")
        .lines()
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect();

    let start = Instant::now();
    let detector = DeviceDetector::new();
    // The lists load lazily; the first parse builds them.
    let _ = detector.parse("Mozilla/5.0", None);
    eprintln!(
        "lists loaded in {:.2} s, RSS {} MiB",
        start.elapsed().as_secs_f64(),
        rss_mib()
    );

    for pass in 1..=passes {
        let start = Instant::now();
        std::thread::scope(|scope| {
            for thread in 0..threads {
                let (detector, uas) = (&detector, &uas);
                // Each thread starts at a different place, so they do not parse the same user
                // agent at the same moment.
                scope.spawn(move || {
                    let offset = thread * uas.len() / threads;
                    for ua in uas[offset..].iter().chain(&uas[..offset]) {
                        let _ = detector.parse(ua, None);
                    }
                });
            }
        });
        // Wall time per user agent of one thread.
        let per_ua = start.elapsed().as_micros() as f64 / uas.len() as f64;
        eprintln!(
            "pass {pass}: {} user agents x {threads} threads, {per_ua:.0} µs each, RSS {} MiB",
            uas.len(),
            rss_mib()
        );
    }
}
