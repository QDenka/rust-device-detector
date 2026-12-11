//! The prefilter only skips regexes that cannot match, so every answer must be the same with
//! and without it. The switch is process-wide, so this file is its own test binary with a
//! single test.
//!
//! Extra user agents, one per line, can be checked with `PREFILTER_UA_FILE=path`.

use rust_device_detector::device_detector::DeviceDetector;
use rust_device_detector::set_prefilter_enabled;

fn fixture_user_agents() -> Vec<String> {
    let mut out = Vec::new();
    let mut dirs = vec![std::path::PathBuf::from("tests/data")];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).expect("test data dir") {
            let path = entry.expect("dir entry").path();
            if path.is_dir() {
                dirs.push(path);
                continue;
            }
            if path.extension().and_then(|e| e.to_str()) != Some("yml") {
                continue;
            }
            let text = std::fs::read_to_string(&path).expect("fixture file");
            for line in text.lines() {
                let line = line.trim_start().trim_start_matches("- ");
                let Some(ua) = line.strip_prefix("user_agent: ") else {
                    continue;
                };
                out.push(ua.trim_matches(|c| c == '"' || c == '\'').to_owned());
            }
        }
    }
    out
}

/// Non-ASCII look-alikes that Unicode case folding matches against ASCII letters in the
/// patterns: KELVIN SIGN for `k` and LONG S for `s`. Such user agents bypass the prefilter.
fn non_ascii_variants(uas: &[String]) -> Vec<String> {
    uas.iter()
        .filter(|ua| ua.contains("Mobile") || ua.contains("KHTML"))
        .take(2_000)
        .flat_map(|ua| {
            [
                ua.replacen('K', "\u{212A}", 1),
                ua.replacen('s', "\u{17F}", 1),
                format!("{ua} \u{e9}"),
            ]
        })
        .collect()
}

#[test]
fn answers_are_the_same_with_and_without_prefilter() {
    let mut uas = fixture_user_agents();
    assert!(uas.len() > 30_000, "fixtures read: {}", uas.len());
    uas.extend(non_ascii_variants(&uas));
    if let Ok(path) = std::env::var("PREFILTER_UA_FILE") {
        let text = std::fs::read_to_string(&path).expect("PREFILTER_UA_FILE");
        uas.extend(text.lines().filter(|l| !l.is_empty()).map(str::to_owned));
    }

    let detector = DeviceDetector::new();
    let answer = |ua: &str| format!("{:?}", detector.parse(ua, None).map_err(|e| e.to_string()));

    set_prefilter_enabled(true);
    let with: Vec<String> = uas.iter().map(|ua| answer(ua)).collect();
    set_prefilter_enabled(false);
    let without: Vec<String> = uas.iter().map(|ua| answer(ua)).collect();
    set_prefilter_enabled(true);

    let diffs: Vec<String> = uas
        .iter()
        .zip(with.iter().zip(&without))
        .filter(|(_, (a, b))| a != b)
        .take(20)
        .map(|(ua, (a, b))| format!("{ua}\n  with:    {a}\n  without: {b}"))
        .collect();
    assert!(
        diffs.is_empty(),
        "{} differences (first 20):\n{}",
        diffs.len(),
        diffs.join("\n")
    );
    eprintln!("user agents compared: {}", uas.len());
}
