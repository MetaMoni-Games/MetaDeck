use crate::bindings::{NVENCAPI_MAJOR_VERSION, NVENCAPI_MINOR_VERSION};

pub const BUNDLED_SDK_VERSION: u32 = NVENCAPI_MAJOR_VERSION * 100 + NVENCAPI_MINOR_VERSION;

pub const MINIMUM_DRIVER_VERSION: &str = "456.71";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SdkVersion {
    Unsupported = 0,
    Sdk11_0 = 1100,
    Sdk12_0 = 1200,
    Sdk13_0 = 1300,
    Sdk13_1 = 1301,
}

impl SdkVersion {
    pub fn number(self) -> u32 {
        self as u32
    }
}

pub const fn decode_driver_version(version: u32) -> u32 {
    (version >> 4) * 100 + (version & 0x0F)
}

pub const fn select_sdk_version(max_version: u32) -> SdkVersion {
    if max_version >= SdkVersion::Sdk13_1 as u32 {
        SdkVersion::Sdk13_1
    } else if max_version >= SdkVersion::Sdk13_0 as u32 {
        SdkVersion::Sdk13_0
    } else if max_version >= SdkVersion::Sdk12_0 as u32 {
        SdkVersion::Sdk12_0
    } else if max_version >= SdkVersion::Sdk11_0 as u32 {
        SdkVersion::Sdk11_0
    } else {
        SdkVersion::Unsupported
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_packed_driver_version() {
        assert_eq!(decode_driver_version(0xD1), 1301);
        assert_eq!(decode_driver_version(0xD0), 1300);
        assert_eq!(decode_driver_version(0xC0), 1200);
        assert_eq!(decode_driver_version(0xB0), 1100);
        assert_eq!(decode_driver_version(0xA1), 1001);
    }

    #[test]
    fn selects_newest_supported_sdk() {
        assert_eq!(select_sdk_version(1301), SdkVersion::Sdk13_1);
        assert_eq!(select_sdk_version(1400), SdkVersion::Sdk13_1);
        assert_eq!(select_sdk_version(1300), SdkVersion::Sdk13_0);
        assert_eq!(select_sdk_version(1250), SdkVersion::Sdk12_0);
        assert_eq!(select_sdk_version(1200), SdkVersion::Sdk12_0);
        assert_eq!(select_sdk_version(1199), SdkVersion::Sdk11_0);
        assert_eq!(select_sdk_version(1100), SdkVersion::Sdk11_0);
        assert_eq!(select_sdk_version(1099), SdkVersion::Unsupported);
    }

    #[test]
    fn bundled_sdk_is_13_1() {
        assert_eq!(BUNDLED_SDK_VERSION, SdkVersion::Sdk13_1.number());
    }
}
