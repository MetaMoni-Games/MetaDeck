use meta_deck_amf::{AmdOptions, AmfEncoder, AmfStreamEncoder, EncodeRequest};
use meta_deck_nvenc::{Codec, Colorspace, ColorspaceKind, VideoConfig};
use meta_deck_video::validate_sps;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice, ID3D11Device,
};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter, IDXGIFactory1};
use windows::core::Interface;

const AMD_VENDOR_ID: u32 = 0x1002;

fn amd_device() -> Option<ID3D11Device> {
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }.ok()?;
    let mut index = 0;
    loop {
        let adapter = unsafe { factory.EnumAdapters1(index) }.ok()?;
        let desc = unsafe { adapter.GetDesc1() }.ok()?;
        if desc.VendorId == AMD_VENDOR_ID && unsafe { adapter.EnumOutputs(0) }.is_ok() {
            let adapter: IDXGIAdapter = adapter.cast().ok()?;
            let feature_levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0];
            let mut device = None;
            unsafe {
                D3D11CreateDevice(
                    &adapter,
                    D3D_DRIVER_TYPE_UNKNOWN,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                    Some(&feature_levels),
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    None,
                )
            }
            .ok()?;
            return device;
        }
        index += 1;
    }
}

fn idr_packet(device: &ID3D11Device, codec: Codec, csc_mode: u32) -> Vec<u8> {
    let mut video = VideoConfig::new(1920, 1080, 60, 1000, codec);
    video.encoder_csc_mode = csc_mode;
    video.num_ref_frames = 1;
    let colorspace = Colorspace {
        kind: if csc_mode >> 1 == 0 {
            ColorspaceKind::Rec601
        } else {
            ColorspaceKind::Rec709
        },
        full_range: csc_mode & 1 != 0,
        bit_depth: 8,
    };
    let options = AmdOptions::default();
    let request = EncodeRequest {
        video: &video,
        colorspace,
        options: &options,
        ref_frames_restrict: true,
        max_bitrate_kbps: 0,
        hdr: None,
    };
    let encoder = AmfEncoder::new(device, &request).expect("AMF encoder on this GPU");
    let mut stream = AmfStreamEncoder::new(encoder);
    stream.request_idr_frame();
    let mut packets = stream.encode_frame(1).expect("first frame encodes");
    assert_eq!(packets.len(), 1);
    let packet = packets.swap_remove(0);
    assert!(packet.idr, "{codec:?}: first packet is an IDR");
    packet.data
}

#[test]
fn amf_sps_carries_vui_parameters() {
    let Some(device) = amd_device() else {
        eprintln!("no AMD adapter with an output, skipping");
        return;
    };
    for (codec, csc_mode) in [
        (Codec::H264, 1),
        (Codec::H264, 3),
        (Codec::Hevc, 1),
        (Codec::Hevc, 3),
    ] {
        let data = idr_packet(&device, codec, csc_mode);
        let has_vui = validate_sps(&data, codec);
        eprintln!(
            "{codec:?} csc {csc_mode}: IDR {} bytes, first bytes {:02x?}, sps->vui {has_vui}",
            data.len(),
            &data[..data.len().min(48)]
        );
        assert!(has_vui, "{codec:?} csc {csc_mode}: AMF SPS without VUI");
    }
}
