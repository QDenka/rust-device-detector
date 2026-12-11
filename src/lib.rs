pub mod client_hints;
pub mod device_detector;
#[cfg(feature = "build-binary")]
pub mod http;
pub mod known_browsers;
pub mod known_oss;
pub mod parsers;

#[doc(hidden)]
pub use parsers::prefilter::set_prefilter_enabled;
pub use parsers::utils::{
    backtrack_limit, set_backtrack_limit, BacktrackLimitAlreadySet, DEFAULT_BACKTRACK_LIMIT,
};

#[cfg(feature = "ffi")]
pub mod ffi;
