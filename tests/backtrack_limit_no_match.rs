//! The backtrack limit is process-wide and can be set once, so this file runs in its own
//! test binary with a limit low enough that every regex using the backtracking engine
//! (look-around, back-references) hits it. Hitting the limit must mean "this regex did not
//! match", like `preg_match` returning false in PHP, never an error for the whole user agent.

use rust_device_detector::device_detector::DeviceDetector;
use rust_device_detector::set_backtrack_limit;

const WIN64_CHROME: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36";

fn detector() -> DeviceDetector {
    set_backtrack_limit(1).expect("limit is set before the first parse");
    DeviceDetector::new()
}

#[test]
fn regex_hitting_backtrack_limit_is_no_match() {
    let detection = detector()
        .parse(WIN64_CHROME, None)
        .expect("hitting the limit is not an error");
    let known = detection.get_known_device().expect("not a bot");

    // The x64 platform regex (parsers/oss.rs) has a look-behind, so it runs on the
    // backtracking engine and hits the limit: no platform instead of an error. With the
    // default limit the fixtures expect "x64" for this kind of user agent.
    // The OS regex for Windows has no such features: it runs on the linear engine, which has
    // no backtrack limit, and still matches.
    let os = known.os.as_ref().expect("os");
    assert_eq!(os.name, "Windows");
    assert_eq!(os.platform, None);
}

#[test]
fn no_fixture_user_agent_errors_at_low_backtrack_limit() {
    let detector = detector();
    let mut parsed = 0;
    let mut errors = Vec::new();
    for entry in std::fs::read_dir("tests/data/fixtures").expect("fixtures dir") {
        let path = entry.expect("dir entry").path();
        if path.extension().and_then(|e| e.to_str()) != Some("yml") {
            continue;
        }
        let text = std::fs::read_to_string(&path).expect("fixture file");
        for line in text.lines() {
            let line = line.trim_start().trim_start_matches("- ");
            let Some(ua) = line.strip_prefix("user_agent: ") else {
                continue;
            };
            let ua = ua.trim_matches(|c| c == '"' || c == '\'');
            parsed += 1;
            if let Err(err) = detector.parse(ua, None) {
                errors.push(format!("{err}: {ua}"));
            }
        }
    }
    assert!(parsed > 30_000, "fixtures read: {parsed}");
    assert!(errors.is_empty(), "{} errors:\n{}", errors.len(), errors.join("\n"));
}
