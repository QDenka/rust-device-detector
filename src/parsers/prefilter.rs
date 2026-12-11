//! Prefilter for the regex lists: skips entries whose regex cannot match a user agent.
//!
//! Every list (bots, clients, browsers, operating systems, devices) is matched in file order
//! and the first match wins, so most user agents run thousands of regexes. For each pattern we
//! extract a finite set of literals such that every match of the pattern contains one of
//! them. One Aho-Corasick pass over the user agent then tells which entries can match at all;
//! the others are skipped. The order of the remaining entries is unchanged, so the first
//! match, and therefore the answer, is the same as without the prefilter.
//!
//! Soundness rests on three rules:
//! - literals come from `regex-syntax` prefix or suffix extraction, which guarantees that every
//!   match starts or ends with one of them, applied to the whole pattern, to every branch of
//!   an alternation (the union of the branch sets) or to one part of a concatenation; a part
//!   anchored with `^` or `$` gets its literals with an anchor byte on that side, and the
//!   user agent is searched with that byte at both ends. Patterns `regex-syntax` cannot parse
//!   are first relaxed into a pattern that matches a superset of texts (look-arounds dropped,
//!   back-references replaced by `.*`); a pattern without a usable finite set is always a
//!   candidate;
//! - literals are extracted from the pattern as written and looked up ignoring ASCII case; on
//!   ASCII text a case-insensitive match differs from a match of the pattern as written only
//!   in the case of letters, so it still contains one of the literals;
//! - extraction uses ASCII classes, while the patterns run with Unicode
//!   semantics. They agree on ASCII text only, so a user agent with any non-ASCII byte gets
//!   every entry as a candidate, like before.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

use aho_corasick::AhoCorasick;
use regex_syntax::hir::literal::{ExtractKind, Extractor};
use regex_syntax::hir::{Hir, HirKind, Look};

use crate::parsers::utils::LazyRegex;

/// Shorter literals filter almost nothing and make the automaton report a match at nearly
/// every position.
const MIN_LITERAL_LEN: usize = 2;

static ENABLED: AtomicBool = AtomicBool::new(true);

/// Turns the prefilter on or off for the whole process. Meant for tests and debugging, which
/// compare answers with and without it; the answers must be the same.
#[doc(hidden)]
pub fn set_prefilter_enabled(enabled: bool) {
    ENABLED.store(enabled, Ordering::Relaxed);
}

fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

/// Lowercase ASCII literals such that every match of `pattern` (a pattern from the YAML
/// files, before `lazy_user_agent_match` wraps it, matched case-insensitively) contains one
/// of them. `None` means the pattern must always be tried.
pub(crate) fn required_literals(pattern: &str) -> Option<Vec<String>> {
    if !pattern.is_ascii() {
        return None;
    }
    // The same escaping `lazy_user_agent_match` applies before compiling.
    let pattern = pattern.replace('/', r"\/");
    let hir = parse(&pattern).or_else(|| parse(&relax(&pattern)))?;
    required(&hir)
}

/// Literals one of which every match of `hir` contains, or `None` if there is no usable set.
/// Besides the prefix and suffix sets of the whole expression: a match of an alternation is a
/// match of one branch, so the branch sets together will do (a branch may start with a class,
/// `\d{2}OV`, and have no prefix); a match of a concatenation contains a match of every part,
/// so any part's set will do (`\w*_?MAXVI?_\w+`). Of all these the one chosen by `better`.
fn required(hir: &Hir) -> Option<Vec<String>> {
    let mut best = prefix_or_suffix(hir);
    let mut consider = |candidate: Option<Vec<String>>| {
        best = better(best.take(), candidate);
    };
    match hir.kind() {
        HirKind::Capture(capture) => consider(required(&capture.sub)),
        HirKind::Repetition(repetition) if repetition.min >= 1 => {
            consider(required(&repetition.sub))
        }
        HirKind::Alternation(branches) => consider(
            branches
                .iter()
                .map(required)
                .collect::<Option<Vec<_>>>()
                .map(|sets| minimal(sets.into_iter().flatten().collect())),
        ),
        HirKind::Concat(parts) => {
            for part in parts {
                consider(required(part));
            }
            consider(anchored(parts));
        }
        _ => {}
    }
    best
}

/// The haystack is the user agent between two `ANCHOR`s, so a part anchored at the start of
/// the text (`^(?:chrome|firefox)$`) can require its prefix right after the first one instead
/// of anywhere: `chrome` alone is in most user agents. A user agent that contains `ANCHOR`
/// itself only gets more candidates.
const ANCHOR: char = '\0';

/// Literals for a concatenation that starts with `^` or ends with `$`, with `ANCHOR` on that
/// side.
fn anchored(parts: &[Hir]) -> Option<Vec<String>> {
    let is = |part: Option<&Hir>, look: Look| {
        part.is_some_and(|part| *part.kind() == HirKind::Look(look))
    };
    let mut at_start: Option<Vec<String>> = None;
    let mut at_end: Option<Vec<String>> = None;
    if is(parts.first(), Look::Start) {
        let rest = Hir::concat(parts[1..].to_vec());
        at_start = edge_literals(&rest, ExtractKind::Prefix, |l| format!("{ANCHOR}{l}"));
    }
    if is(parts.last(), Look::End) {
        let rest = Hir::concat(parts[..parts.len() - 1].to_vec());
        at_end = edge_literals(&rest, ExtractKind::Suffix, |l| format!("{l}{ANCHOR}"));
    }
    better(at_start, at_end)
}

/// User agents of the most common browsers. Every literal set above is correct; of two, the
/// one that occurs in fewer of these makes the regex run on fewer real user agents, and with
/// a tie the one with the longer shortest literal is likely rarer.
const COMMON_USER_AGENTS: [&str; 7] = [
    "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36",
    "Mozilla/5.0 (Linux; Android 13; SM-A515F Build/TP1A.220624.014; wv) AppleWebKit/537.36 (KHTML, like Gecko) Version/4.0 Chrome/120.0.6099.230 Mobile Safari/537.36",
    "Mozilla/5.0 (iPhone; CPU iPhone OS 17_5 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.5 Mobile/15E148 Safari/604.1",
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 Edg/131.0.0.0",
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:128.0) Gecko/20100101 Firefox/128.0",
    "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.5 Safari/605.1.15",
    "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36",
];

fn better(a: Option<Vec<String>>, b: Option<Vec<String>>) -> Option<Vec<String>> {
    match (a, b) {
        (Some(a), Some(b)) => Some(if cost(&b) < cost(&a) { b } else { a }),
        (a, b) => a.or(b),
    }
}

fn cost(set: &[String]) -> (usize, std::cmp::Reverse<usize>) {
    let hits = COMMON_USER_AGENTS
        .iter()
        .filter(|ua| {
            let haystack = format!("{ANCHOR}{}{ANCHOR}", ua.to_ascii_lowercase());
            set.iter()
                .any(|literal| haystack.contains(literal.as_str()))
        })
        .count();
    let shortest = set.iter().map(String::len).min().unwrap_or(0);
    (hits, std::cmp::Reverse(shortest))
}

/// Every match starts with a prefix literal and ends with a suffix literal, so either set is
/// enough.
fn prefix_or_suffix(hir: &Hir) -> Option<Vec<String>> {
    better(
        literals_of(hir, ExtractKind::Prefix),
        literals_of(hir, ExtractKind::Suffix),
    )
}

fn parse(pattern: &str) -> Option<Hir> {
    // Parsed as written, not case-insensitively: case folding would multiply every letter of a
    // prefix into two literals and overflow the limits. The automaton ignores ASCII case, so
    // the literals still cover every match of the case-insensitive pattern on ASCII text.
    regex_syntax::ParserBuilder::new()
        .unicode(false)
        .utf8(false)
        .build()
        .parse(pattern)
        .ok()
}

fn literals_of(hir: &Hir, kind: ExtractKind) -> Option<Vec<String>> {
    edge_literals(hir, kind, |literal| literal)
}

/// `literals_of` with each literal passed through `wrap` before the set is reduced: with an
/// anchor added, a longer literal no longer contains the shorter one (`whatsapp/2\0` and
/// `whatsapp\0`), so reducing first would drop a needed literal.
fn edge_literals(
    hir: &Hir,
    kind: ExtractKind,
    wrap: impl Fn(String) -> String,
) -> Option<Vec<String>> {
    let mut extractor = Extractor::new();
    extractor
        .kind(kind)
        .limit_class(10)
        .limit_repeat(8)
        .limit_literal_len(32)
        .limit_total(512);
    let seq = extractor.extract(hir);
    let mut out: Vec<String> = Vec::new();
    for literal in seq.literals()? {
        let bytes = literal.as_bytes();
        if bytes.len() < MIN_LITERAL_LEN || !bytes.is_ascii() {
            return None;
        }
        out.push(wrap(String::from_utf8(bytes.to_ascii_lowercase()).ok()?));
    }
    let out = minimal(out);
    (!out.is_empty()).then_some(out)
}

/// Without duplicates and without literals that contain another one: wherever such a literal
/// occurs, so does the shorter one.
fn minimal(mut literals: Vec<String>) -> Vec<String> {
    literals.sort();
    literals.dedup();
    literals
        .iter()
        .filter(|l| !literals.iter().any(|o| o != *l && l.contains(o.as_str())))
        .cloned()
        .collect()
}

/// A pattern that matches every text `pattern` matches (and maybe more), written in the syntax
/// `regex-syntax` understands: look-arounds are dropped, back-references become `(?s:.*)`,
/// atomic groups become plain groups and possessive quantifiers become greedy ones.
pub(crate) fn relax(pattern: &str) -> String {
    let chars: Vec<char> = pattern.chars().collect();
    let mut out = String::with_capacity(pattern.len());
    let mut i = 0;
    // Nesting depth of character classes: `[[:alpha:]x]` and `[a[b]]` close at the last `]`.
    let mut class_depth = 0usize;
    let mut after_quantifier = false;
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' {
            let next = chars.get(i + 1).copied();
            if class_depth == 0 && matches!(next, Some('1'..='9')) {
                // The whole group number: `\10` is group 10, not group 1 and a `0`.
                out.push_str("(?s:.*)");
                i += 1;
                while i < chars.len() && chars[i].is_ascii_digit() {
                    i += 1;
                }
            } else {
                out.push(c);
                if let Some(n) = next {
                    out.push(n);
                }
                i += 2;
            }
            after_quantifier = false;
            continue;
        }
        if c == '[' {
            class_depth += 1;
            i = push_class_start(&chars, i, &mut out);
            after_quantifier = false;
            continue;
        }
        if class_depth > 0 {
            out.push(c);
            if c == ']' {
                class_depth -= 1;
            }
            i += 1;
            continue;
        }
        match c {
            '(' => {
                let rest: String = chars[i + 1..chars.len().min(i + 4)].iter().collect();
                if rest.starts_with("?=")
                    || rest.starts_with("?!")
                    || rest.starts_with("?<=")
                    || rest.starts_with("?<!")
                {
                    i = skip_group(&chars, i);
                    // A quantifier on a look-around (meaningless, but legal) would now apply to
                    // whatever precedes it; drop it too.
                    while i < chars.len() && matches!(chars[i], '*' | '+' | '?') {
                        i += 1;
                    }
                } else if rest.starts_with("?>") {
                    out.push_str("(?:");
                    i += 3;
                } else {
                    out.push(c);
                    i += 1;
                }
                after_quantifier = false;
            }
            '+' if after_quantifier => {
                // Possessive quantifier: drop the `+`.
                i += 1;
                after_quantifier = false;
            }
            // `}` is not counted: a possessive `{n}+` is rare, and a literal `}` followed by `+`
            // must keep its quantifier.
            '*' | '+' | '?' => {
                out.push(c);
                i += 1;
                after_quantifier = true;
            }
            _ => {
                out.push(c);
                i += 1;
                after_quantifier = false;
            }
        }
    }
    out
}

/// Copies the `[` at `start` to `out`, with a following `^` and a `]` that is a literal (right
/// after `[` or `[^` it does not close the class); returns the index after them.
fn push_class_start(chars: &[char], start: usize, out: &mut String) -> usize {
    let mut i = start;
    out.push('[');
    if chars.get(i + 1) == Some(&'^') {
        out.push('^');
        i += 1;
    }
    if chars.get(i + 1) == Some(&']') {
        out.push(']');
        i += 1;
    }
    i + 1
}

/// Index just past the `)` closing the group that opens at `start`.
fn skip_group(chars: &[char], start: usize) -> usize {
    let mut depth = 0usize;
    let mut i = start;
    let mut class_depth = 0usize;
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' {
            i += 2;
            continue;
        }
        if c == '[' {
            class_depth += 1;
            i = push_class_start(chars, i, &mut String::new());
            continue;
        }
        if class_depth > 0 {
            if c == ']' {
                class_depth -= 1;
            }
            i += 1;
            continue;
        }
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return i + 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    chars.len()
}

/// Which entries of one list can match a user agent. The default has no entries: every
/// index is a candidate.
#[derive(Default)]
pub(crate) struct Prefilter {
    len: usize,
    /// `None` when no entry has literals: every entry is always a candidate.
    automaton: Option<AhoCorasick>,
    /// Entries per literal, by the automaton's pattern id.
    entries_by_literal: Vec<Vec<u32>>,
    /// Entries without literals: always candidates.
    always: Vec<u32>,
}

impl std::fmt::Debug for Prefilter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Prefilter")
            .field("len", &self.len)
            .field("literals", &self.entries_by_literal.len())
            .field("always", &self.always.len())
            .finish()
    }
}

impl Prefilter {
    /// One source per entry, in list order: the entry's pattern before wrapping, or `None` for
    /// an entry without a regex (always a candidate).
    pub(crate) fn new<'a>(sources: impl IntoIterator<Item = Option<&'a str>>) -> Self {
        let mut literal_ids: HashMap<String, usize> = HashMap::new();
        let mut literals: Vec<String> = Vec::new();
        let mut entries_by_literal: Vec<Vec<u32>> = Vec::new();
        let mut always = Vec::new();
        let mut len = 0usize;
        for (index, source) in sources.into_iter().enumerate() {
            len = index + 1;
            let index = u32::try_from(index).expect("list fits in u32");
            match source.and_then(required_literals) {
                None => always.push(index),
                Some(prefixes) => {
                    for prefix in prefixes {
                        let id = *literal_ids.entry(prefix.clone()).or_insert_with(|| {
                            literals.push(prefix);
                            entries_by_literal.push(Vec::new());
                            literals.len() - 1
                        });
                        entries_by_literal[id].push(index);
                    }
                }
            }
        }
        let automaton = (!literals.is_empty()).then(|| {
            AhoCorasick::builder()
                .ascii_case_insensitive(true)
                .build(&literals)
                .expect("literal automaton")
        });
        Self {
            len,
            automaton,
            entries_by_literal,
            always,
        }
    }

    /// A prefilter over the given regexes, in list order.
    pub(crate) fn for_regexes<'a>(regexes: impl IntoIterator<Item = &'a LazyRegex>) -> Self {
        Self::new(regexes.into_iter().map(LazyRegex::source))
    }

    /// Entries in the list and entries that are always candidates.
    #[cfg(test)]
    pub(crate) fn coverage(&self) -> (usize, usize) {
        (self.len, self.always.len())
    }

    pub(crate) fn candidates(&self, ua: &str) -> Candidates {
        let automaton = match &self.automaton {
            Some(automaton) if enabled() && ua.is_ascii() => automaton,
            _ => return Candidates::All,
        };
        let mut bits = vec![0u64; self.len.div_ceil(64)];
        let mut set = |index: u32| bits[index as usize / 64] |= 1 << (index % 64);
        for &index in &self.always {
            set(index);
        }
        let mut seen = vec![false; self.entries_by_literal.len()];
        let haystack = format!("{ANCHOR}{ua}{ANCHOR}");
        for found in automaton.find_overlapping_iter(&haystack) {
            let id = found.pattern().as_usize();
            if std::mem::replace(&mut seen[id], true) {
                continue;
            }
            for &index in &self.entries_by_literal[id] {
                set(index);
            }
        }
        Candidates::Some(bits)
    }
}

/// Entries of a list that may match a user agent, by position in the list.
pub(crate) enum Candidates {
    All,
    Some(Vec<u64>),
}

impl Candidates {
    pub(crate) fn contains(&self, index: usize) -> bool {
        match self {
            Candidates::All => true,
            Candidates::Some(bits) => bits
                .get(index / 64)
                .is_some_and(|word| word & (1 << (index % 64)) != 0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sorted(v: Option<Vec<String>>) -> Option<Vec<String>> {
        v.map(|mut v| {
            v.sort();
            v
        })
    }

    #[test]
    fn plain_literal_prefix() {
        assert_eq!(
            required_literals(r"SM-[A-Z]\d+"),
            Some(vec!["sm-".to_owned()])
        );
    }

    #[test]
    fn alternation_gives_all_branches() {
        assert_eq!(
            sorted(required_literals(r"(?:Redmi|POCO) ?(\w+)")),
            Some(vec!["poco".to_owned(), "redmi".to_owned()])
        );
    }

    #[test]
    fn pattern_matching_short_or_empty_text_is_always_tried() {
        assert_eq!(required_literals(r"(?:foo)?x?"), None);
        assert_eq!(
            required_literals(r"(?:foo)?bar?"),
            Some(vec!["ba".to_owned()])
        );
        assert_eq!(required_literals(r"\d+"), None);
        assert_eq!(required_literals(r"\w*(?:ab)?\d"), None);
    }

    #[test]
    fn anchored_branch_requires_its_literal_at_the_edge() {
        assert_eq!(
            required_literals(r"^(?:chrome|Node\.js)$|SPARK COMMIT"),
            Some(vec![
                "\0chrome".to_owned(),
                "\0node.js".to_owned(),
                "spark commit".to_owned()
            ])
        );
        let filter = Prefilter::new([Some(r"^(?:chrome|firefox)$"), Some(r"Chrome$")]);
        let ua = "Mozilla/5.0 Chrome/120.0 Safari/537.36";
        let candidates = filter.candidates(ua);
        assert!(!candidates.contains(0) && !candidates.contains(1));
        let candidates = filter.candidates("Chrome");
        assert!(candidates.contains(0) && candidates.contains(1));
        assert!(filter.candidates("Foo Chrome").contains(1));
    }

    #[test]
    fn anchored_literals_are_reduced_after_the_anchor_is_added() {
        // "whatsapp/2\0" does not contain "whatsapp\0": both stay.
        assert_eq!(
            required_literals(r"WhatsApp(?:/2)?$"),
            Some(vec!["whatsapp\0".to_owned(), "whatsapp/2\0".to_owned()])
        );
        let filter = Prefilter::new([Some(r"Soul(?:Browser)?$|Soul/")]);
        assert!(filter
            .candidates("Mozilla/5.0 Chrome/96.0 SoulBrowser")
            .contains(0));
        assert!(!filter
            .candidates("Mozilla/5.0 SoulBrowser Chrome/96.0")
            .contains(0));
    }

    #[test]
    fn suffix_or_inner_part_when_prefix_is_unknown() {
        assert_eq!(required_literals(r".*Foo"), Some(vec!["foo".to_owned()]));
        assert_eq!(
            required_literals(r"\w*_?MAXVI?_\w+"),
            Some(vec!["maxv".to_owned()])
        );
        // Each branch uses its own set; an optional part is never required.
        assert_eq!(
            required_literals(r"IRBIS|\w{2}OV|(?:Zz)?Q\w+Tab"),
            Some(vec!["irbis".to_owned(), "ov".to_owned(), "tab".to_owned()])
        );
    }

    #[test]
    fn non_ascii_pattern_is_always_tried() {
        assert_eq!(required_literals("S\u{e4}msung"), None);
    }

    #[test]
    fn look_around_is_dropped() {
        assert_eq!(
            required_literals(r"(?!Android)Linux"),
            Some(vec!["linux".to_owned()])
        );
        assert_eq!(
            required_literals(r"(?<![a-z])Linux(?=; )"),
            Some(vec!["linux".to_owned()])
        );
    }

    #[test]
    fn back_reference_becomes_wildcard() {
        assert_eq!(relax(r"(a)\1b"), r"(a)(?s:.*)b");
        let prefixes = required_literals(r"(ab)\1c").expect("literals");
        assert!(
            prefixes.iter().all(|p| "ababc".starts_with(p.as_str())),
            "{prefixes:?}"
        );
    }

    #[test]
    fn atomic_groups_and_possessive_quantifiers_are_relaxed() {
        assert_eq!(relax(r"(?>ab)c++d*+e}+"), r"(?:ab)c+d*e}+");
        assert_eq!(relax(r"[+(?=)]a"), r"[+(?=)]a");
        assert_eq!(relax(r"\(?=x"), r"\(?=x");
    }

    #[test]
    fn relax_replaces_the_whole_backreference_number() {
        assert_eq!(relax(r"(a)\10XYZ"), r"(a)(?s:.*)XYZ");
        assert_eq!(relax(r"[\10]x"), r"[\10]x");
    }

    #[test]
    fn relax_keeps_nested_classes_whole() {
        // The first `]` closes `[:alpha:]`, not the outer class: `?+` and `(?=` stay literal.
        assert_eq!(relax(r"[[:alpha:]?+]"), r"[[:alpha:]?+]");
        assert_eq!(relax(r"[[:alpha:](?=]x"), r"[[:alpha:](?=]x");
        assert_eq!(relax(r"(?=[[:alpha:])])x"), r"x");
    }

    #[test]
    fn slash_is_escaped_like_the_compiled_pattern() {
        assert_eq!(
            required_literals(r"Opera/(\w+)"),
            Some(vec!["opera/".to_owned()])
        );
    }

    #[test]
    fn candidates_follow_literals_and_case() {
        let filter = Prefilter::new([Some("Foo"), None, Some("Bar(?:Baz)?"), Some(".*")]);
        let c = filter.candidates("xx fOO yy");
        assert!(c.contains(0));
        assert!(c.contains(1));
        assert!(!c.contains(2));
        assert!(c.contains(3));
        let c = filter.candidates("barbaz");
        assert!(!c.contains(0));
        assert!(c.contains(2));
    }

    #[test]
    fn non_ascii_user_agent_gets_every_entry() {
        let filter = Prefilter::new([Some("Foo"), Some("Bar")]);
        let c = filter.candidates("\u{212A}");
        assert!(c.contains(0) && c.contains(1));
    }
}
