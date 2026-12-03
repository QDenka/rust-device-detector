// Separate test binary: the backtrack limit is process-wide and can be set only once.

use rust_device_detector::device_detector::DeviceDetector;
use rust_device_detector::{backtrack_limit, set_backtrack_limit, BacktrackLimitAlreadySet};

#[test]
fn backtrack_limit_is_set_once_before_first_parse() {
    assert_eq!(set_backtrack_limit(50_000), Ok(()));
    assert_eq!(set_backtrack_limit(50_000), Ok(()));
    assert_eq!(
        set_backtrack_limit(10),
        Err(BacktrackLimitAlreadySet { current: 50_000 })
    );
    assert_eq!(backtrack_limit(), 50_000);

    let ua = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36";
    let detection = DeviceDetector::new().parse(ua, None).expect("parse");
    let client = detection
        .get_known_device()
        .and_then(|known| known.client.as_ref())
        .expect("client");
    assert_eq!(client.name, "Chrome");
}
