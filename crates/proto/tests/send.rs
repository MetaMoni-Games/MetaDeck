use meta_deck_proto::{
    AudioConfig, AudioPacketizer, ControlCodec, ControlConfig, InputHandler, PacketBatch,
    VideoConfig, VideoPacketizer,
};

fn assert_send<T: Send>() {}

#[test]
fn stream_state_can_move_between_threads() {
    assert_send::<VideoPacketizer>();
    assert_send::<AudioPacketizer>();
    assert_send::<ControlCodec>();
    assert_send::<InputHandler>();
    assert_send::<PacketBatch>();
}

#[test]
fn configs_do_not_print_key_material() {
    let video = VideoConfig {
        packet_size: 1392,
        fec_percentage: 20,
        min_required_fec_packets: 2,
        encryption_key: Some([0xAB; 16]),
    };
    let audio = AudioConfig {
        key: [0xAB; 16],
        session_iv: [0xCD; 16],
        encrypt: true,
        packet_duration: 5,
    };
    let control = ControlConfig {
        protocol_type: 13,
        encryption_flags: 1,
        key: [0xAB; 16],
        legacy_input_iv: [0xCD; 16],
    };
    for text in [
        format!("{video:?}"),
        format!("{audio:?}"),
        format!("{control:?}"),
    ] {
        assert!(!text.contains("171"), "{text}");
        assert!(!text.contains("205"), "{text}");
        assert!(!text.contains("[171"), "{text}");
    }
}
