use crate::config::ChromaSampling;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PixelFormat {
    Nv12,
    P010,
    Ayuv,
    Yuv444p16,
}

impl PixelFormat {
    pub fn from_stream(bit_depth: u32, chroma_sampling: ChromaSampling) -> Self {
        match (chroma_sampling, bit_depth == 10) {
            (ChromaSampling::Yuv444, true) => Self::Yuv444p16,
            (ChromaSampling::Yuv444, false) => Self::Ayuv,
            (ChromaSampling::Yuv420, true) => Self::P010,
            (ChromaSampling::Yuv420, false) => Self::Nv12,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_format_selects_pixel_format() {
        assert_eq!(
            PixelFormat::from_stream(8, ChromaSampling::Yuv420),
            PixelFormat::Nv12
        );
        assert_eq!(
            PixelFormat::from_stream(10, ChromaSampling::Yuv420),
            PixelFormat::P010
        );
        assert_eq!(
            PixelFormat::from_stream(8, ChromaSampling::Yuv444),
            PixelFormat::Ayuv
        );
        assert_eq!(
            PixelFormat::from_stream(10, ChromaSampling::Yuv444),
            PixelFormat::Yuv444p16
        );
    }
}
