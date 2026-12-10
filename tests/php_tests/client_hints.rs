use anyhow::Result;

use rust_device_detector::client_hints::ClientHint;
use rust_device_detector::device_detector::DeviceDetector;

#[test]
fn test_form_factors_parsing() -> Result<()> {
    // Test FormFactors header parsing like in PHP tests
    let headers = vec![
        ("sec-ch-ua-form-factors".to_string(), r#""Desktop""#.to_string()),
    ];

    let client_hint = ClientHint::from_headers(headers)?;
    assert_eq!(client_hint.form_factors, vec!["desktop"]);

    // Test multiple form factors
    let headers = vec![
        ("sec-ch-ua-form-factors".to_string(), r#""Mobile", "Touch""#.to_string()),
    ];

    let client_hint = ClientHint::from_headers(headers)?;
    assert_eq!(client_hint.form_factors, vec!["mobile", "touch"]);

    Ok(())
}

#[test]
fn test_form_factors_device_detection() -> Result<()> {
    // Test that FormFactors correctly detects device type
    let detector = DeviceDetector::new();
    
    let headers = vec![
        ("sec-ch-ua-form-factors".to_string(), r#""Desktop""#.to_string()),
    ];
    
    let result = detector.parse("", Some(headers))?;
    
    let device_type: Option<&str> = result
        .get_known_device()
        .and_then(|dev| dev.device.as_ref())
        .and_then(|dev| dev.device_type.as_ref())
        .map(|t| t.as_str());
    
    // Should detect desktop device type from FormFactors
    assert_eq!(device_type, Some("desktop"));

    Ok(())
}
#[test]
fn test_model_hint_on_windows_ua_matches_php_6_5_2() -> Result<()> {
    // Tests/DeviceDetectorTest.php (6.5.2): a Windows UA with a model from client hints is a Samsung smartphone.
    let detector = DeviceDetector::new();
    let headers = vec![
        ("sec-ch-ua-model".to_string(), r#""Galaxy 4""#.to_string()),
        ("sec-ch-ua-platform".to_string(), r#""Android""#.to_string()),
        ("sec-ch-ua-platform-version".to_string(), r#""8.0.5""#.to_string()),
        (
            "sec-ch-ua".to_string(),
            r#"" Not A;Brand";v="103.0.0.0", "Chromium";v="103.0.0.0", "Chrome";v="103.0.0.0""#.to_string(),
        ),
        ("sec-ch-ua-mobile".to_string(), "?1".to_string()),
    ];
    let result = detector.parse(
        "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/103.0.0.0 Safari/537.36 Edg/103.0.1264.44",
        Some(headers),
    )?;
    let device = result
        .get_known_device()
        .and_then(|dev| dev.device.as_ref())
        .expect("device");
    assert_eq!(
        device.device_type.as_ref().map(|t| t.as_str()),
        Some("smartphone")
    );
    assert_eq!(device.model.as_deref(), Some("Galaxy 4"));
    assert_eq!(device.brand.as_deref(), Some("Samsung"));
    Ok(())
}
