use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_AYUV, DXGI_FORMAT_NV12, DXGI_FORMAT_P010, DXGI_FORMAT_R16_UINT,
    DXGI_FORMAT_UNKNOWN,
};

use meta_deck_codec::PixelFormat;

use crate::bindings::NV_ENC_BUFFER_FORMAT;

pub(crate) fn nvenc_format(pixel_format: PixelFormat) -> NV_ENC_BUFFER_FORMAT {
    match pixel_format {
        PixelFormat::Nv12 => NV_ENC_BUFFER_FORMAT::NV_ENC_BUFFER_FORMAT_NV12,
        PixelFormat::P010 => NV_ENC_BUFFER_FORMAT::NV_ENC_BUFFER_FORMAT_YUV420_10BIT,
        PixelFormat::Ayuv => NV_ENC_BUFFER_FORMAT::NV_ENC_BUFFER_FORMAT_AYUV,
        PixelFormat::Yuv444p16 => NV_ENC_BUFFER_FORMAT::NV_ENC_BUFFER_FORMAT_YUV444_10BIT,
    }
}

pub(crate) fn buffer_is_10bit(format: NV_ENC_BUFFER_FORMAT) -> bool {
    format == NV_ENC_BUFFER_FORMAT::NV_ENC_BUFFER_FORMAT_YUV420_10BIT
        || format == NV_ENC_BUFFER_FORMAT::NV_ENC_BUFFER_FORMAT_YUV444_10BIT
}

pub(crate) fn buffer_is_yuv444(format: NV_ENC_BUFFER_FORMAT) -> bool {
    format == NV_ENC_BUFFER_FORMAT::NV_ENC_BUFFER_FORMAT_AYUV
        || format == NV_ENC_BUFFER_FORMAT::NV_ENC_BUFFER_FORMAT_YUV444
        || format == NV_ENC_BUFFER_FORMAT::NV_ENC_BUFFER_FORMAT_YUV444_10BIT
}

pub(crate) fn dxgi_format_from_nvenc_format(format: NV_ENC_BUFFER_FORMAT) -> DXGI_FORMAT {
    match format {
        NV_ENC_BUFFER_FORMAT::NV_ENC_BUFFER_FORMAT_YUV420_10BIT => DXGI_FORMAT_P010,
        NV_ENC_BUFFER_FORMAT::NV_ENC_BUFFER_FORMAT_NV12 => DXGI_FORMAT_NV12,
        NV_ENC_BUFFER_FORMAT::NV_ENC_BUFFER_FORMAT_AYUV => DXGI_FORMAT_AYUV,
        NV_ENC_BUFFER_FORMAT::NV_ENC_BUFFER_FORMAT_YUV444_10BIT => DXGI_FORMAT_R16_UINT,
        _ => DXGI_FORMAT_UNKNOWN,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nvenc_format_mapping() {
        assert_eq!(
            nvenc_format(PixelFormat::Nv12),
            NV_ENC_BUFFER_FORMAT::NV_ENC_BUFFER_FORMAT_NV12
        );
        assert_eq!(
            nvenc_format(PixelFormat::P010),
            NV_ENC_BUFFER_FORMAT::NV_ENC_BUFFER_FORMAT_YUV420_10BIT
        );
        assert_eq!(
            nvenc_format(PixelFormat::Ayuv),
            NV_ENC_BUFFER_FORMAT::NV_ENC_BUFFER_FORMAT_AYUV
        );
        assert_eq!(
            nvenc_format(PixelFormat::Yuv444p16),
            NV_ENC_BUFFER_FORMAT::NV_ENC_BUFFER_FORMAT_YUV444_10BIT
        );
    }

    #[test]
    fn buffer_format_classification() {
        assert!(buffer_is_10bit(nvenc_format(PixelFormat::P010)));
        assert!(buffer_is_10bit(nvenc_format(PixelFormat::Yuv444p16)));
        assert!(!buffer_is_10bit(nvenc_format(PixelFormat::Nv12)));
        assert!(!buffer_is_10bit(nvenc_format(PixelFormat::Ayuv)));
        assert!(buffer_is_yuv444(nvenc_format(PixelFormat::Ayuv)));
        assert!(buffer_is_yuv444(nvenc_format(PixelFormat::Yuv444p16)));
        assert!(!buffer_is_yuv444(nvenc_format(PixelFormat::Nv12)));
        assert!(!buffer_is_yuv444(nvenc_format(PixelFormat::P010)));
    }

    #[test]
    fn dxgi_format_mapping() {
        assert_eq!(
            dxgi_format_from_nvenc_format(nvenc_format(PixelFormat::Nv12)),
            DXGI_FORMAT_NV12
        );
        assert_eq!(
            dxgi_format_from_nvenc_format(nvenc_format(PixelFormat::P010)),
            DXGI_FORMAT_P010
        );
        assert_eq!(
            dxgi_format_from_nvenc_format(nvenc_format(PixelFormat::Ayuv)),
            DXGI_FORMAT_AYUV
        );
        assert_eq!(
            dxgi_format_from_nvenc_format(nvenc_format(PixelFormat::Yuv444p16)),
            DXGI_FORMAT_R16_UINT
        );
        assert_eq!(
            dxgi_format_from_nvenc_format(NV_ENC_BUFFER_FORMAT::NV_ENC_BUFFER_FORMAT_YUV444),
            DXGI_FORMAT_UNKNOWN
        );
    }
}
