use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_MODE_ROTATION, DXGI_MODE_ROTATION_IDENTITY, DXGI_MODE_ROTATION_ROTATE90,
    DXGI_MODE_ROTATION_ROTATE180, DXGI_MODE_ROTATION_ROTATE270, DXGI_MODE_ROTATION_UNSPECIFIED,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Rotation {
    #[default]
    Unspecified,
    Identity,
    Rotate90,
    Rotate180,
    Rotate270,
}

impl Rotation {
    pub fn from_dxgi(rotation: DXGI_MODE_ROTATION) -> Rotation {
        match rotation {
            DXGI_MODE_ROTATION_IDENTITY => Rotation::Identity,
            DXGI_MODE_ROTATION_ROTATE90 => Rotation::Rotate90,
            DXGI_MODE_ROTATION_ROTATE180 => Rotation::Rotate180,
            DXGI_MODE_ROTATION_ROTATE270 => Rotation::Rotate270,
            _ => Rotation::Unspecified,
        }
    }

    pub fn to_dxgi(self) -> DXGI_MODE_ROTATION {
        match self {
            Rotation::Unspecified => DXGI_MODE_ROTATION_UNSPECIFIED,
            Rotation::Identity => DXGI_MODE_ROTATION_IDENTITY,
            Rotation::Rotate90 => DXGI_MODE_ROTATION_ROTATE90,
            Rotation::Rotate180 => DXGI_MODE_ROTATION_ROTATE180,
            Rotation::Rotate270 => DXGI_MODE_ROTATION_ROTATE270,
        }
    }

    pub fn is_quarter_turn(self) -> bool {
        matches!(self, Rotation::Rotate90 | Rotation::Rotate270)
    }

    pub fn texture_steps(self) -> i32 {
        match self {
            Rotation::Unspecified => 0,
            other => other.to_dxgi().0 - 1,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texture_steps_follow_the_dxgi_enum_minus_one() {
        assert_eq!(Rotation::Unspecified.texture_steps(), 0);
        assert_eq!(Rotation::Identity.texture_steps(), 0);
        assert_eq!(Rotation::Rotate90.texture_steps(), 1);
        assert_eq!(Rotation::Rotate180.texture_steps(), 2);
        assert_eq!(Rotation::Rotate270.texture_steps(), 3);
    }

    #[test]
    fn dxgi_round_trips() {
        for rotation in [
            Rotation::Unspecified,
            Rotation::Identity,
            Rotation::Rotate90,
            Rotation::Rotate180,
            Rotation::Rotate270,
        ] {
            assert_eq!(Rotation::from_dxgi(rotation.to_dxgi()), rotation);
        }
    }

    #[test]
    fn only_90_and_270_swap_the_dimensions() {
        assert!(Rotation::Rotate90.is_quarter_turn());
        assert!(Rotation::Rotate270.is_quarter_turn());
        assert!(!Rotation::Identity.is_quarter_turn());
        assert!(!Rotation::Rotate180.is_quarter_turn());
        assert!(!Rotation::Unspecified.is_quarter_turn());
    }
}
