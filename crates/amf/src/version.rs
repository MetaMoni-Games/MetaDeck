use crate::constants::{
    AMF_VERSION_BUILD_NUM, AMF_VERSION_MAJOR, AMF_VERSION_MINOR, AMF_VERSION_RELEASE,
};

const FIELD_MASK: u64 = 0xFFFF;

pub const fn make_full_version(major: i64, minor: i64, release: i64, build: i64) -> u64 {
    ((major as u64) << 48) | ((minor as u64) << 32) | ((release as u64) << 16) | (build as u64)
}

pub const fn amf_full_version() -> u64 {
    make_full_version(
        AMF_VERSION_MAJOR,
        AMF_VERSION_MINOR,
        AMF_VERSION_RELEASE,
        AMF_VERSION_BUILD_NUM,
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VersionParts {
    pub major: u64,
    pub minor: u64,
    pub subminor: u64,
    pub build: u64,
}

impl VersionParts {
    pub const fn from_full(version: u64) -> Self {
        Self {
            major: (version >> 48) & FIELD_MASK,
            minor: (version >> 32) & FIELD_MASK,
            subminor: (version >> 16) & FIELD_MASK,
            build: version & FIELD_MASK,
        }
    }
}

impl std::fmt::Display for VersionParts {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "{}.{}.{}.{}",
            self.major, self.minor, self.subminor, self.build
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_version_round_trips() {
        let version = make_full_version(1, 4, 32, 7);
        assert_eq!(version, 0x0001_0004_0020_0007);
        let parts = VersionParts::from_full(version);
        assert_eq!(
            parts,
            VersionParts {
                major: 1,
                minor: 4,
                subminor: 32,
                build: 7
            }
        );
        assert_eq!(parts.to_string(), "1.4.32.7");
    }

    #[test]
    fn header_version_is_the_build_deps_amf_release() {
        assert_eq!(
            VersionParts::from_full(amf_full_version()).to_string(),
            "1.5.3.0"
        );
    }
}
