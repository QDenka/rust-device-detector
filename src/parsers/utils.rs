use anyhow::Result;

use fancy_regex::{Captures, Error, Expander, Regex, RegexBuilder, Replacer};
use once_cell::sync::Lazy;

use once_cell::sync::OnceCell;

/// Backtrack limit fancy-regex uses unless told otherwise. It is also the default
/// `pcre.backtrack_limit` of PHP, which the original library runs under.
pub const DEFAULT_BACKTRACK_LIMIT: usize = 1_000_000;

static BACKTRACK_LIMIT: OnceCell<usize> = OnceCell::new();

/// Returned by [`set_backtrack_limit`] when the limit is already fixed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BacktrackLimitAlreadySet {
    /// The limit every regex is (or will be) compiled with.
    pub current: usize,
}

impl std::fmt::Display for BacktrackLimitAlreadySet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "regex backtrack limit is already set to {}",
            self.current
        )
    }
}

impl std::error::Error for BacktrackLimitAlreadySet {}

/// Sets the backtrack limit for every regex the detector compiles (all of them are built by
/// [`build_regex`]). Regexes are global and compiled lazily, so the limit can only be set once,
/// before the first parse. Setting the same value again is not an error. A match that hits the
/// limit counts as no match for that regex, like `preg_match` returning false in PHP; a
/// replacement that hits it leaves the text unchanged.
pub fn set_backtrack_limit(limit: usize) -> std::result::Result<(), BacktrackLimitAlreadySet> {
    let current = *BACKTRACK_LIMIT.get_or_init(|| limit);
    if current == limit {
        Ok(())
    } else {
        Err(BacktrackLimitAlreadySet { current })
    }
}

/// The backtrack limit regexes are compiled with. Once read, it can no longer be changed.
pub fn backtrack_limit() -> usize {
    *BACKTRACK_LIMIT.get_or_init(|| DEFAULT_BACKTRACK_LIMIT)
}

/// The only way the crate compiles a regex: with the configured backtrack limit, wrapped in
/// [`SafeRegex`] so that hitting the limit is "no match" rather than an error.
///
/// The lazy DFA is off: the lists hold ~20.9k patterns, each compiled on first use and kept for
/// the life of the process, and with the lazy DFA one costs ~53 KB (reverse NFA and cache) against
/// ~20 KB without it. On 40k real user agents the heap reached 1139 MiB with it and 425 MiB without;
/// parsing a new user agent took 0.38 ms instead of 0.22 ms. Results do not depend on the engine.
pub(crate) fn build_regex(pattern: &str) -> std::result::Result<SafeRegex, Error> {
    let regex = RegexBuilder::new(pattern)
        .backtrack_limit(backtrack_limit())
        .delegate_lazy_dfa(false)
        .build()?;
    Ok(SafeRegex { regex })
}

#[derive(Debug)]
pub(crate) struct LazyRegex {
    pub(crate) pattern: String,
    /// The pattern from the YAML files before wrapping, for the prefilter; `None` for patterns
    /// built otherwise.
    source: Option<Box<str>>,
    regex: OnceCell<SafeRegex>,
}
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::RwLock;

use std::borrow::Cow;

/// This is a regex that won't crash due to run time errors on match.
/// This can still crash if passed an invalid regex in the first place.
#[derive(Debug)]
pub(crate) struct SafeRegex {
    regex: Regex,
}

impl SafeRegex {
    fn squash_runtime_error<T>(err: Result<T, Error>, ret: T) -> Result<T, Error> {
        // this is either a stack overflow or a backtrack limit reached.
        // in either case, we don't want to crash, just deny a match and move on.
        match err {
            Err(Error::RuntimeError(_)) => Ok(ret),
            err => err,
        }
    }

    pub fn new(pattern: &str) -> Result<Self> {
        Ok(build_regex(pattern)?)
    }

    pub fn is_match(&self, text: &str) -> Result<bool> {
        let res = Self::squash_runtime_error(self.regex.is_match(text), false)?;
        Ok(res)
    }

    pub fn captures<'t>(&self, text: &'t str) -> Result<Option<Captures<'t>>> {
        let res = Self::squash_runtime_error(self.regex.captures(text), None)?;
        Ok(res)
    }

    /// Like `Regex::replace_all`, which panics on a runtime error. Here a runtime error
    /// leaves the text unchanged.
    pub fn replace_all<'t, R: Replacer>(&self, text: &'t str, rep: R) -> Cow<'t, str> {
        self.regex
            .try_replacen(text, 0, rep)
            .unwrap_or(Cow::Borrowed(text))
    }

    /// All matches, like `preg_match_all`: a runtime error on any of them means no matches.
    pub fn captures_all<'t>(&self, text: &'t str) -> Result<Vec<Captures<'t>>> {
        let all: std::result::Result<Vec<_>, Error> = self.regex.captures_iter(text).collect();
        Ok(Self::squash_runtime_error(all, Vec::new())?)
    }
}

pub(crate) struct LimitedUserMatchRegex {
    limit: usize,
    hm: Arc<RwLock<HashMap<String, Arc<SafeRegex>>>>,
}

impl LazyRegex {
    pub(crate) fn new(pattern: String) -> Self {
        Self {
            pattern,
            source: None,
            regex: OnceCell::new(),
        }
    }

    /// The pattern before `lazy_user_agent_match` wrapped it.
    pub(crate) fn source(&self) -> Option<&str> {
        self.source.as_deref()
    }

    pub(crate) fn is_match(&self, text: &str) -> Result<bool> {
        let regex = self.regex.get_or_try_init(|| {
            // println!("is_match compilation: {}", &self.pattern);
            SafeRegex::new(&self.pattern)
        })?;
        regex.is_match(text)
    }

    pub(crate) fn captures<'t>(&self, text: &'t str) -> Result<Option<Captures<'t>>> {
        let regex = self.regex.get_or_try_init(|| {
            // println!("captures compilation: {}", &self.pattern);
            SafeRegex::new(&self.pattern)
        })?;
        regex.captures(text)
    }
}

impl LimitedUserMatchRegex {
    /// Creates a new LimitedUserMatchRegex with the given limit. It will go beyond
    /// that limit, but will warn on every new entry. At double this limit, it will
    /// panic because it can't continue that way forever, the memory use would be
    /// unbounded.
    pub fn new(limit: usize) -> Self {
        Self {
            limit,
            hm: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    /// Either returns a cached regex, or compiles a new one and caches it.
    pub fn regex(&self, key: &str) -> Arc<SafeRegex> {
        let hm = self.hm.clone();
        {
            let hm = hm.read().unwrap();
            hm.get(key).cloned()
        }
        .unwrap_or_else(|| {
            let mut reg = "(?i:".to_owned();
            reg.push_str(key);
            reg.push_str(r#"\s*[/_]?\s*((?=\d+\.\d)\d+[.\d]*|\d{1,7}(?=(?:\D|$)))"#);
            reg.push(')');

            // println!("LimitedUserMatchRegex compilation: {}", reg);
            let mut hm = hm.write().unwrap();

            if hm.len() >= self.limit {
                eprintln!("LimitedUserMatchRegex limit of {} reached by key '{}', which is incredibly bad and should be investigated", key, self.limit);
            }

            if hm.len() >= self.limit * 2 {
                panic!("LimitedUserMatchRegex limit of {} doubled reached by key '{}', and it can't be allowed to continue, exiting", key, self.limit);
            }

            let value = Arc::new(SafeRegex::new(&reg).expect("compilable pattern"));
            hm.insert(key.to_owned(), value.clone());
            value
        })
    }
}

macro_rules! static_user_agent_match {
    ($re:literal $(,)?) => {{
        Lazy::new(|| {
            let reg =
                const_format::concatcp!(r"(?i:^|[^A-Z0-9_-]|[^A-Z0-9-]_|sprd-|MZ-)(?i:", $re, r")");
            // println!("static_user_agent_match compilation: {}", reg);
            $crate::parsers::utils::build_regex(reg).expect("static user agent match regex")
        })
    }};
}
pub(crate) use static_user_agent_match;

/// Mirrors `DeviceDetector::matchUserAgent`, whose prefix is `(?:^|[^A-Z_-])` (digits allowed before the
/// match), unlike `AbstractParser::matchUserAgent` used by `static_user_agent_match!`.
macro_rules! static_device_detector_match {
    ($re:literal $(,)?) => {{
        Lazy::new(|| {
            let reg = const_format::concatcp!(r"(?i:^|[^A-Z_-])(?i:", $re, r")");
            $crate::parsers::utils::build_regex(reg).expect("static device detector match regex")
        })
    }};
}
pub(crate) use static_device_detector_match;

pub(crate) fn lazy_user_agent_match(pattern: &str) -> LazyRegex {
    let mut reg = r"(?i:^|[^A-Z0-9_-]|[^A-Z0-9-]_|sprd-|MZ-)(?i:".to_owned();
    reg.push_str(pattern.replace('/', r"\/").as_str());
    reg.push(')');

    // println!("lazy_user_agent_match compilation: {}", reg);
    let mut regex = LazyRegex::new(reg);
    regex.source = Some(pattern.into());
    regex
}

pub(crate) fn expand(template: &str, dst: &mut String, captures: &Captures<'_>) {
    // If Expander's internals were public, we could just change allow_undelimited_name to false
    // and we wouldn't need this utility at all.
    // https://docs.rs/fancy-regex/latest/fancy_regex/struct.Expander.html
    //
    // would just use `caps.expand(&template, &mut dst);`
    static RE: Lazy<SafeRegex> = Lazy::new(|| build_regex(r"\$([1-9])").unwrap());

    //dbg!(template);
    let template = RE.replace_all(template, |caps: &Captures<'_>| format!("${{{}}}", &caps[1]));

    //dbg!(&dst, &*template, &captures);
    Expander::default().append_expansion(dst, &template, captures);
}
