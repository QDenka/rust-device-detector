use anyhow::Result;

use super::{Device, DeviceList};
use once_cell::sync::Lazy;

static DEVICE_LIST: Lazy<DeviceList> = Lazy::new(|| {
    let contents = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/regexes/device/mobiles.yml"
    ));
    DeviceList::from_file(contents).expect("loading mobiles.yml")
});

pub fn lookup(ua: &str) -> Result<Option<Device>> {
    DEVICE_LIST.lookup(ua, "mobile")
}

#[cfg(test)]
mod tests {
    /// The prefilter only pays off if it knows the literals of the list; a pattern that loses
    /// its source on the way (it is then always a candidate) would silently switch it off.
    #[test]
    fn prefilter_covers_most_of_the_list() {
        let (len, always) = super::DEVICE_LIST.prefilter.coverage();
        assert!(len > 15_000, "entries: {len}");
        assert!(always * 10 < len, "always candidates: {always} of {len}");
    }
}
