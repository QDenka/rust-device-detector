// Правила типа устройства, сверенные с DeviceDetector.php (matomo 6.5.1).
use rust_device_detector::device_detector::DeviceDetector;

// Тип устройства в виде Debug-строки: сам DeviceType наружу крейта не экспортируется.
fn device_type(ua: &str) -> String {
    let detection = DeviceDetector::new().parse(ua, None).expect("parse");
    let known = detection.get_known_device().expect("not a bot").clone();
    format!("{:?}", known.device.and_then(|d| d.device_type))
}

// PHP: Chrome на Android без «Mobile» — планшет, наличие «Safari» не проверяется.
#[test]
fn android_chrome_without_mobile_and_safari_is_tablet() {
    let ua = "Mozilla/5.0 (Linux; Android 4.1; de-DE) Iron/58.2.1 Chrome/81.2.3";
    assert_eq!(device_type(ua), "Some(Tablet)");
}

#[test]
fn android_chrome_with_mobile_and_without_safari_is_smartphone() {
    let ua = "Mozilla/5.0 (Linux; Android 4.1; de-DE) Iron/58.2.1 Chrome/81.2.3 Mobile";
    assert_eq!(device_type(ua), "Some(SmartPhone)");
}

// UBrowser (UB) — не мобильный браузер, в отличие от «U Browser» (U0); на Windows — десктоп.
#[test]
fn ubrowser_on_windows_is_desktop() {
    let ua = "Mozilla/5.0 (Windows NT 6.1; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/52.0.2743.82 UBrowser/6.1.2107.204 Safari/537.36";
    assert_eq!(device_type(ua), "Some(Desktop)");
}
