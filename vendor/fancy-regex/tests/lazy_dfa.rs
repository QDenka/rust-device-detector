//! `delegate_lazy_dfa(false)` меняет только движок поиска, не результат.

use fancy_regex::{Regex, RegexBuilder};

const CASES: &[(&str, &[&str])] = &[
    (
        r"(?i:^|[^A-Z0-9_-]|[^A-Z0-9-]_|sprd-|MZ-)(?i:Chrome/(\d+[\.\d]+))",
        &[
            "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 Chrome/159.0.0.0 Mobile Safari/537.36",
            "chrome/1.2",
            "XChrome/1.2",
            "",
        ],
    ),
    (
        r"(?i)Android (?:1[0-7][.\d]*; (?:K(?:\s+Build/|[;)])|[A-Za-z0-9]{10}; U;.+)|1[0-7]\))\s*AppleWebKit",
        &[
            "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36",
            "Mozilla/5.0 (Linux; Android 15) AppleWebKit/537.36",
            "Android 9; K) AppleWebKit",
        ],
    ),
    // Обратная ссылка и просмотр назад: эти части исполняет VM fancy-regex, остальное — делегаты.
    (
        r"(?<![\w_-])(?:64-?bit|WOW64|(?:Intel)?x64)\b|(\w+)-\1",
        &["Windows NT 10.0; WOW64", "abc-abc", "abc-abd", "x64bit"],
    ),
];

fn builder(pattern: &str, lazy_dfa: bool) -> Regex {
    RegexBuilder::new(pattern)
        .delegate_lazy_dfa(lazy_dfa)
        .build()
        .unwrap()
}

#[test]
fn results_match_with_and_without_lazy_dfa() {
    for (pattern, texts) in CASES {
        let with = builder(pattern, true);
        let without = builder(pattern, false);
        for text in *texts {
            assert_eq!(
                with.is_match(text).unwrap(),
                without.is_match(text).unwrap(),
                "is_match {pattern} on {text}"
            );
            let spans = |re: &Regex| -> Option<Vec<Option<(usize, usize)>>> {
                re.captures(text).unwrap().map(|caps| {
                    caps.iter()
                        .map(|m| m.map(|m| (m.start(), m.end())))
                        .collect()
                })
            };
            assert_eq!(spans(&with), spans(&without), "captures {pattern} on {text}");
        }
    }
}

#[test]
fn default_keeps_lazy_dfa_on() {
    // Значение по умолчанию как в исходном fancy-regex: сборка без настройки и с `true` ведут себя одинаково.
    let re = Regex::new("a+b").unwrap();
    assert!(re.is_match("xaab").unwrap());
    assert!(builder("a+b", true).is_match("xaab").unwrap());
}
