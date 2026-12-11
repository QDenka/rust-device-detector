//! Prefilter for the regex lists: skips entries whose regex cannot match a user agent.
//!
//! Every list (bots, clients, browsers, operating systems, devices) is matched in file order
//! and the first match wins, so most user agents run thousands of regexes. For each pattern we
//! extract a finite set of literals such that every match of the pattern starts with one of
//! them. One Aho-Corasick pass over the user agent then tells which entries can match at all;
//! the others are skipped. The order of the remaining entries is unchanged, so the first
//! match, and therefore the answer, is the same as without the prefilter.
//!
//! Soundness rests on two rules:
//! - literals come from `regex-syntax` prefix extraction, which guarantees that every match
//!   starts with one of them; patterns it cannot parse are first relaxed into a pattern that
//!   matches a superset of texts (look-arounds dropped, back-references replaced by `.*`);
//!   a pattern without a usable finite set is always a candidate;
//! - extraction uses ASCII case folding and ASCII classes, while the patterns run with Unicode
//!   semantics. They agree on ASCII text only, so a user agent with any non-ASCII byte gets
//!   every entry as a candidate, like before.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

use aho_corasick::AhoCorasick;
use regex_syntax::hir::literal::{ExtractKind, Extractor};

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
/// files, before `lazy_user_agent_match` wraps it, matched case-insensitively) starts with one
/// of them. `None` means the pattern must always be tried.
pub(crate) fn required_prefixes(pattern: &str) -> Option<Vec<String>> {
    if !pattern.is_ascii() {
        return None;
    }
    // The same escaping `lazy_user_agent_match` applies before compiling.
    let pattern = pattern.replace('/', r"\/");
    prefixes_of(&pattern).or_else(|| prefixes_of(&relax(&pattern)))
}

fn prefixes_of(pattern: &str) -> Option<Vec<String>> {
    let hir = regex_syntax::ParserBuilder::new()
        .case_insensitive(true)
        .unicode(false)
        .utf8(false)
        .build()
        .parse(pattern)
        .ok()?;
    let mut extractor = Extractor::new();
    extractor
        .kind(ExtractKind::Prefix)
        .limit_class(4)
        .limit_repeat(8)
        .limit_literal_len(32)
        .limit_total(512);
    let seq = extractor.extract(&hir);
    let mut out: Vec<String> = Vec::new();
    for literal in seq.literals()? {
        let bytes = literal.as_bytes();
        if bytes.len() < MIN_LITERAL_LEN || !bytes.is_ascii() {
            return None;
        }
        let lower = String::from_utf8(bytes.to_ascii_lowercase()).ok()?;
        if !out.contains(&lower) {
            out.push(lower);
        }
    }
    // A literal that contains another one adds nothing: wherever it occurs, so does the
    // shorter one.
    let minimal: Vec<String> = out
        .iter()
        .filter(|l| !out.iter().any(|o| o != *l && l.contains(o.as_str())))
        .cloned()
        .collect();
    if minimal.is_empty() {
        None
    } else {
        Some(minimal)
    }
}

/// A pattern that matches every text `pattern` matches (and maybe more), written in the syntax
/// `regex-syntax` understands: look-arounds are dropped, back-references become `(?s:.*)`,
/// atomic groups become plain groups and possessive quantifiers become greedy ones.
pub(crate) fn relax(pattern: &str) -> String {
    let chars: Vec<char> = pattern.chars().collect();
    let mut out = String::with_capacity(pattern.len());
    let mut i = 0;
    let mut in_class = false;
    let mut after_quantifier = false;
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' {
            let next = chars.get(i + 1).copied();
            if !in_class && matches!(next, Some('1'..='9')) {
                out.push_str("(?s:.*)");
            } else {
                out.push(c);
                if let Some(n) = next {
                    out.push(n);
                }
            }
            i += 2;
            after_quantifier = false;
            continue;
        }
        if in_class {
            out.push(c);
            if c == ']' {
                in_class = false;
            }
            i += 1;
            continue;
        }
        match c {
            '[' => {
                in_class = true;
                out.push(c);
                // A `]` right after `[` or `[^` is a literal, not the end of the class.
                if chars.get(i + 1) == Some(&'^') {
                    out.push('^');
                    i += 1;
                }
                if chars.get(i + 1) == Some(&']') {
                    out.push(']');
                    i += 1;
                }
                i += 1;
                after_quantifier = false;
            }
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

/// Index just past the `)` closing the group that opens at `start`.
fn skip_group(chars: &[char], start: usize) -> usize {
    let mut depth = 0usize;
    let mut i = start;
    let mut in_class = false;
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' {
            i += 2;
            continue;
        }
        if in_class {
            if c == ']' {
                in_class = false;
            }
            i += 1;
            continue;
        }
        match c {
            '[' => {
                in_class = true;
                if chars.get(i + 1) == Some(&'^') {
                    i += 1;
                }
                if chars.get(i + 1) == Some(&']') {
                    i += 1;
                }
            }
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

/// Which entries of one list can match a user agent.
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
            match source.and_then(required_prefixes) {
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
        for found in automaton.find_overlapping_iter(ua) {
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
        assert_eq!(required_prefixes(r"SM-[A-Z]\d+"), Some(vec!["sm-".to_owned()]));
    }

    #[test]
    fn alternation_gives_all_branches() {
        assert_eq!(
            sorted(required_prefixes(r"(?:Redmi|POCO) ?(\w+)")),
            Some(vec!["poco".to_owned(), "redmi".to_owned()])
        );
    }

    #[test]
    fn pattern_matching_short_or_empty_text_is_always_tried() {
        assert_eq!(required_prefixes(r"(?:foo)?x?"), None);
        assert_eq!(required_prefixes(r"(?:foo)?bar?"), Some(vec!["ba".to_owned()]));
        assert_eq!(required_prefixes(r".*Foo"), None);
        assert_eq!(required_prefixes(r"\d+"), None);
    }

    #[test]
    fn non_ascii_pattern_is_always_tried() {
        assert_eq!(required_prefixes("S\u{e4}msung"), None);
    }

    #[test]
    fn look_around_is_dropped() {
        assert_eq!(
            required_prefixes(r"(?!Android)Linux"),
            Some(vec!["linux".to_owned()])
        );
        assert_eq!(
            required_prefixes(r"(?<![a-z])Linux(?=; )"),
            Some(vec!["linux".to_owned()])
        );
    }

    #[test]
    fn back_reference_becomes_wildcard() {
        assert_eq!(relax(r"(a)\1b"), r"(a)(?s:.*)b");
        let prefixes = required_prefixes(r"(ab)\1c").expect("literals");
        assert!(prefixes.iter().all(|p| "ababc".starts_with(p.as_str())), "{prefixes:?}");
    }

    #[test]
    fn atomic_groups_and_possessive_quantifiers_are_relaxed() {
        assert_eq!(relax(r"(?>ab)c++d*+e}+"), r"(?:ab)c+d*e}+");
        assert_eq!(relax(r"[+(?=)]a"), r"[+(?=)]a");
        assert_eq!(relax(r"\(?=x"), r"\(?=x");
    }

    #[test]
    fn slash_is_escaped_like_the_compiled_pattern() {
        assert_eq!(
            required_prefixes(r"Opera/(\d+)"),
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
