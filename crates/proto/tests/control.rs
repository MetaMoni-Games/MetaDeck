use meta_deck_platform::Feedback;
use meta_deck_proto::control::message::{
    DS_EFFECT_PAYLOAD_SIZE, RUMBLE_RESERVED, TERMINATION_GRACEFUL,
};
use meta_deck_proto::control::packet_type;
use meta_deck_proto::crypto::{GcmCipher, SS_ENC_CONTROL_V2};
use meta_deck_proto::{
    ClientMessage, ControlCodec, ControlConfig, ControlError, HdrMetadata, HostMessage, LossStats,
};

const KEY: [u8; 16] = [0x5a; 16];

fn legacy_iv(rikey_id: u32) -> [u8; 16] {
    let mut iv = [0u8; 16];
    iv[..4].copy_from_slice(&rikey_id.to_be_bytes());
    iv
}

fn config(protocol_type: i32, flags: u32) -> ControlConfig {
    ControlConfig {
        protocol_type,
        encryption_flags: flags,
        key: KEY,
        legacy_input_iv: legacy_iv(0x0a0b_0c0d),
    }
}

fn encrypted_codec() -> ControlCodec {
    ControlCodec::new(&config(13, SS_ENC_CONTROL_V2))
}

fn populate_iv(sequence: u32, v2: bool, originator: u8) -> Vec<u8> {
    if v2 {
        let mut iv = vec![0u8; 12];
        iv[..4].copy_from_slice(&sequence.to_le_bytes());
        iv[10] = originator;
        iv[11] = b'C';
        iv
    } else {
        let mut iv = vec![0u8; 16];
        iv[0] = sequence as u8;
        iv
    }
}

fn client_encrypt(v2: bool, sequence: u32, message_type: u16, payload: &[u8]) -> Vec<u8> {
    let mut plaintext = Vec::new();
    plaintext.extend_from_slice(&message_type.to_le_bytes());
    plaintext.extend_from_slice(&(payload.len() as u16).to_le_bytes());
    plaintext.extend_from_slice(payload);

    let cipher = GcmCipher::new(&KEY);
    let iv = populate_iv(sequence, v2, b'C');
    let tag = cipher.encrypt_detached(&iv, &mut plaintext).unwrap();

    let mut packet = Vec::new();
    packet.extend_from_slice(&1u16.to_le_bytes());
    packet.extend_from_slice(&((4 + 16 + plaintext.len()) as u16).to_le_bytes());
    packet.extend_from_slice(&sequence.to_le_bytes());
    packet.extend_from_slice(&tag);
    packet.extend_from_slice(&plaintext);
    packet
}

fn client_decrypt(v2: bool, packet: &[u8]) -> (u32, u16, Vec<u8>) {
    assert_eq!(u16::from_le_bytes([packet[0], packet[1]]), 1);
    let length = u16::from_le_bytes([packet[2], packet[3]]) as usize;
    assert_eq!(packet.len(), length + 4);
    let sequence = u32::from_le_bytes(packet[4..8].try_into().unwrap());
    let tag = &packet[8..24];
    let mut plaintext = packet[24..].to_vec();
    let cipher = GcmCipher::new(&KEY);
    cipher
        .decrypt_detached(&populate_iv(sequence, v2, b'H'), &mut plaintext, tag)
        .unwrap();
    let message_type = u16::from_le_bytes([plaintext[0], plaintext[1]]);
    let payload_length = u16::from_le_bytes([plaintext[2], plaintext[3]]) as usize;
    assert_eq!(payload_length, plaintext.len() - 4);
    (sequence, message_type, plaintext[4..].to_vec())
}

fn sample_metadata() -> HdrMetadata {
    HdrMetadata {
        display_primaries: [[34000, 16000], [13250, 34500], [7500, 3000]],
        white_point: [15635, 16450],
        max_display_luminance: 1000,
        min_display_luminance: 1,
        max_content_light_level: 4000,
        max_frame_average_light_level: 800,
        max_full_frame_luminance: 600,
    }
}

fn all_host_messages() -> Vec<HostMessage> {
    let mut left = [0u8; DS_EFFECT_PAYLOAD_SIZE];
    let mut right = [0u8; DS_EFFECT_PAYLOAD_SIZE];
    for index in 0..DS_EFFECT_PAYLOAD_SIZE {
        left[index] = index as u8 + 1;
        right[index] = 0x80 + index as u8;
    }
    vec![
        HostMessage::Rumble {
            id: 1,
            low_freq: 0x1234,
            high_freq: 0xabcd,
        },
        HostMessage::RumbleTriggers {
            id: 2,
            left: 0x1111,
            right: 0x2222,
        },
        HostMessage::MotionEventState {
            id: 3,
            report_rate: 100,
            motion_type: 2,
        },
        HostMessage::RgbLed {
            id: 4,
            r: 10,
            g: 20,
            b: 30,
        },
        HostMessage::PlayerLeds {
            id: 5,
            solid: 0x0a,
            flashing: 0x05,
        },
        HostMessage::AdaptiveTriggers {
            id: 6,
            event_flags: 0x0c,
            type_left: 1,
            type_right: 2,
            left,
            right,
        },
        HostMessage::HdrMode {
            enabled: true,
            metadata: sample_metadata(),
        },
        HostMessage::Termination {
            reason: TERMINATION_GRACEFUL,
        },
    ]
}

fn le16(payload: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([payload[offset], payload[offset + 1]])
}

fn client_parse(message_type: u16, payload: &[u8]) -> HostMessage {
    match message_type {
        packet_type::RUMBLE_DATA => HostMessage::Rumble {
            id: le16(payload, 4),
            low_freq: le16(payload, 6),
            high_freq: le16(payload, 8),
        },
        packet_type::RUMBLE_TRIGGER_DATA => HostMessage::RumbleTriggers {
            id: le16(payload, 0),
            left: le16(payload, 2),
            right: le16(payload, 4),
        },
        packet_type::SET_MOTION_EVENT => HostMessage::MotionEventState {
            id: le16(payload, 0),
            report_rate: le16(payload, 2),
            motion_type: payload[4],
        },
        packet_type::SET_RGB_LED => HostMessage::RgbLed {
            id: le16(payload, 0),
            r: payload[2],
            g: payload[3],
            b: payload[4],
        },
        packet_type::SET_PLAYER_LEDS => HostMessage::PlayerLeds {
            id: le16(payload, 0),
            solid: payload[2],
            flashing: payload[3],
        },
        packet_type::SET_ADAPTIVE_TRIGGERS => HostMessage::AdaptiveTriggers {
            id: le16(payload, 0),
            event_flags: payload[2],
            type_left: payload[3],
            type_right: payload[4],
            left: payload[5..15].try_into().unwrap(),
            right: payload[15..25].try_into().unwrap(),
        },
        packet_type::HDR_MODE => {
            let mut metadata = HdrMetadata::default();
            for (index, primary) in metadata.display_primaries.iter_mut().enumerate() {
                *primary = [le16(payload, 1 + index * 4), le16(payload, 3 + index * 4)];
            }
            metadata.white_point = [le16(payload, 13), le16(payload, 15)];
            metadata.max_display_luminance = le16(payload, 17);
            metadata.min_display_luminance = le16(payload, 19);
            metadata.max_content_light_level = le16(payload, 21);
            metadata.max_frame_average_light_level = le16(payload, 23);
            metadata.max_full_frame_luminance = le16(payload, 25);
            HostMessage::HdrMode {
                enabled: payload[0] != 0,
                metadata,
            }
        }
        packet_type::TERMINATION => HostMessage::Termination {
            reason: u32::from_be_bytes(payload[..4].try_into().unwrap()),
        },
        other => panic!("unexpected host message type {other:#06x}"),
    }
}

#[test]
fn packet_type_ids_match_the_sunshine_table() {
    let table = [
        (packet_type::START_A, 0x0305),
        (packet_type::START_B, 0x0307),
        (packet_type::INVALIDATE_REF_FRAMES, 0x0301),
        (packet_type::LOSS_STATS, 0x0201),
        (packet_type::FRAME_STATS, 0x0204),
        (packet_type::INPUT_DATA, 0x0206),
        (packet_type::RUMBLE_DATA, 0x010b),
        (packet_type::TERMINATION, 0x0109),
        (packet_type::PERIODIC_PING, 0x0200),
        (packet_type::REQUEST_IDR_FRAME, 0x0302),
        (packet_type::ENCRYPTED, 0x0001),
        (packet_type::HDR_MODE, 0x010e),
        (packet_type::RUMBLE_TRIGGER_DATA, 0x5500),
        (packet_type::SET_MOTION_EVENT, 0x5501),
        (packet_type::SET_RGB_LED, 0x5502),
        (packet_type::SET_ADAPTIVE_TRIGGERS, 0x5503),
        (packet_type::SET_PLAYER_LEDS, 0x5504),
    ];
    for (actual, expected) in table {
        assert_eq!(actual, expected);
    }
}

#[test]
fn host_message_plaintext_layouts() {
    let metadata = sample_metadata();
    let mut hdr = vec![0x0e, 0x01, 27, 0, 1];
    for value in [
        34000u16, 16000, 13250, 34500, 7500, 3000, 15635, 16450, 1000, 1, 4000, 800, 600,
    ] {
        hdr.extend_from_slice(&value.to_le_bytes());
    }

    let mut adaptive = vec![0x03, 0x55, 25, 0, 6, 0, 0x0c, 1, 2];
    adaptive.extend((1..=10).map(|value: u8| value));
    adaptive.extend((0..10).map(|value: u8| 0x80 + value));

    let cases: Vec<(HostMessage, Vec<u8>)> = vec![
        (
            HostMessage::Rumble {
                id: 1,
                low_freq: 0x1234,
                high_freq: 0xabcd,
            },
            vec![
                0x0b, 0x01, 10, 0, 0xee, 0xff, 0xc0, 0x00, 1, 0, 0x34, 0x12, 0xcd, 0xab,
            ],
        ),
        (
            HostMessage::RumbleTriggers {
                id: 2,
                left: 0x1111,
                right: 0x2222,
            },
            vec![0x00, 0x55, 6, 0, 2, 0, 0x11, 0x11, 0x22, 0x22],
        ),
        (
            HostMessage::MotionEventState {
                id: 3,
                report_rate: 100,
                motion_type: 2,
            },
            vec![0x01, 0x55, 5, 0, 3, 0, 100, 0, 2],
        ),
        (
            HostMessage::RgbLed {
                id: 4,
                r: 10,
                g: 20,
                b: 30,
            },
            vec![0x02, 0x55, 5, 0, 4, 0, 10, 20, 30],
        ),
        (
            HostMessage::PlayerLeds {
                id: 5,
                solid: 0x0a,
                flashing: 0x05,
            },
            vec![0x04, 0x55, 4, 0, 5, 0, 0x0a, 0x05],
        ),
        (all_host_messages()[5], adaptive),
        (
            HostMessage::HdrMode {
                enabled: true,
                metadata,
            },
            hdr,
        ),
        (
            HostMessage::HdrMode {
                enabled: false,
                metadata: HdrMetadata::default(),
            },
            {
                let mut bytes = vec![0x0e, 0x01, 27, 0];
                bytes.extend(std::iter::repeat_n(0u8, 27));
                bytes
            },
        ),
        (
            HostMessage::Termination {
                reason: TERMINATION_GRACEFUL,
            },
            vec![0x09, 0x01, 4, 0, 0x80, 0x03, 0x00, 0x23],
        ),
    ];

    for (message, expected) in cases {
        assert_eq!(message.to_plaintext(), expected, "{message:?}");
        assert_eq!(
            message.packet_type(),
            u16::from_le_bytes([expected[0], expected[1]])
        );
    }
    assert_eq!(RUMBLE_RESERVED, 0xC0FFEE);
}

#[test]
fn unencrypted_protocol_sends_plaintext_without_consuming_sequence_numbers() {
    let mut codec = ControlCodec::new(&config(0, 0));
    assert!(!codec.is_encrypted());
    let message = HostMessage::Rumble {
        id: 1,
        low_freq: 2,
        high_freq: 3,
    };
    assert_eq!(codec.encode(&message).unwrap(), message.to_plaintext());
    assert_eq!(codec.next_sequence(), 0);
}

#[test]
fn encrypted_host_messages_round_trip_through_the_client_decryptor() {
    let mut codec = encrypted_codec();
    assert!(codec.is_encrypted());
    for (index, message) in all_host_messages().into_iter().enumerate() {
        let packet = codec.encode(&message).unwrap();
        assert_eq!(&packet[..2], &[0x01, 0x00]);
        let (sequence, message_type, payload) = client_decrypt(true, &packet);
        assert_eq!(sequence as usize, index);
        assert_eq!(message_type, message.packet_type());
        assert_eq!(client_parse(message_type, &payload), message);
    }
    assert_eq!(codec.next_sequence(), 8);
}

#[test]
fn encrypted_packet_layout_has_tag_before_ciphertext() {
    let mut codec = encrypted_codec();
    let message = HostMessage::RgbLed {
        id: 1,
        r: 1,
        g: 2,
        b: 3,
    };
    let packet = codec.encode(&message).unwrap();
    let plaintext_length = message.to_plaintext().len();
    assert_eq!(packet.len(), 8 + 16 + plaintext_length);
    assert_eq!(
        u16::from_le_bytes([packet[2], packet[3]]) as usize,
        16 + 4 + plaintext_length
    );
    assert_eq!(&packet[4..8], &0u32.to_le_bytes());
}

#[test]
fn legacy_sixteen_byte_iv_is_used_without_control_v2() {
    let mut codec = ControlCodec::new(&config(13, 0));
    for (index, message) in all_host_messages().into_iter().enumerate() {
        let packet = codec.encode(&message).unwrap();
        let (sequence, message_type, payload) = client_decrypt(false, &packet);
        assert_eq!(sequence as usize, index);
        assert_eq!(client_parse(message_type, &payload), message);
    }
}

#[test]
fn client_messages_decode_from_encrypted_envelopes() {
    let mut codec = encrypted_codec();

    let mut loss_payload = Vec::new();
    for value in [3i32, 50, 1000, 4242, 0, 0, 0, 0x14] {
        loss_payload.extend_from_slice(&value.to_le_bytes());
    }
    assert_eq!(loss_payload.len(), 32);

    let mut rfi_payload = Vec::new();
    rfi_payload.extend_from_slice(&100u32.to_le_bytes());
    rfi_payload.extend_from_slice(&0u32.to_le_bytes());
    rfi_payload.extend_from_slice(&120u32.to_le_bytes());
    rfi_payload.extend_from_slice(&[0u8; 12]);

    let mut ping_payload = Vec::new();
    ping_payload.extend_from_slice(&4u32.to_le_bytes());
    ping_payload.extend_from_slice(&0u32.to_le_bytes());

    let cases: Vec<(u16, Vec<u8>, ClientMessage)> = vec![
        (packet_type::START_A, vec![0, 0], ClientMessage::StartA),
        (packet_type::START_B, vec![0], ClientMessage::StartB),
        (
            packet_type::REQUEST_IDR_FRAME,
            vec![0, 0],
            ClientMessage::RequestIdrFrame,
        ),
        (
            packet_type::PERIODIC_PING,
            ping_payload,
            ClientMessage::PeriodicPing,
        ),
        (
            packet_type::LOSS_STATS,
            loss_payload,
            ClientMessage::LossStats(LossStats {
                count: 3,
                interval_ms: 50,
                last_good_frame: 4242,
            }),
        ),
        (
            packet_type::INVALIDATE_REF_FRAMES,
            rfi_payload,
            ClientMessage::InvalidateRefFrames {
                first_frame: 100,
                last_frame: 120,
            },
        ),
        (
            packet_type::FRAME_STATS,
            vec![1, 2, 3],
            ClientMessage::Unknown {
                packet_type: packet_type::FRAME_STATS,
                payload: vec![1, 2, 3],
            },
        ),
    ];

    for (sequence, (message_type, payload, expected)) in cases.into_iter().enumerate() {
        let packet = client_encrypt(true, sequence as u32 * 7, message_type, &payload);
        assert_eq!(codec.decode(&packet).unwrap(), expected);
    }
}

#[test]
fn input_inside_the_envelope_has_the_secondary_header_removed() {
    let mut codec = encrypted_codec();
    let input = vec![0, 0, 0, 12, 7, 0, 0, 0, 1, 0, 2, 0];
    let packet = client_encrypt(true, 5, packet_type::INPUT_DATA, &input);
    assert_eq!(
        codec.decode(&packet).unwrap(),
        ClientMessage::InputData(input)
    );
}

#[test]
fn legacy_envelope_with_sixteen_byte_iv_decodes() {
    let mut codec = ControlCodec::new(&config(13, 0));
    let packet = client_encrypt(false, 300, packet_type::START_B, &[0]);
    assert_eq!(codec.decode(&packet).unwrap(), ClientMessage::StartB);
}

#[test]
fn unencrypted_messages_are_rejected_on_the_encrypted_stream() {
    let mut codec = encrypted_codec();
    let packet = [0x00, 0x02, 8, 0, 4, 0, 0, 0, 0, 0, 0, 0];
    assert_eq!(
        codec.decode(&packet),
        Err(ControlError::UnencryptedOnEncryptedStream(
            packet_type::PERIODIC_PING
        ))
    );
}

#[test]
fn unencrypted_protocol_decodes_plain_messages() {
    let mut codec = ControlCodec::new(&config(0, 0));
    assert_eq!(
        codec.decode(&[0x05, 0x03, 0, 0]).unwrap(),
        ClientMessage::StartA
    );
    assert_eq!(
        codec.decode(&[0x02, 0x03, 0]).unwrap(),
        ClientMessage::RequestIdrFrame
    );

    let mut payload = Vec::new();
    payload.extend_from_slice(&7i64.to_le_bytes());
    payload.extend_from_slice(&9i64.to_le_bytes());
    payload.extend_from_slice(&0i64.to_le_bytes());
    let mut packet = vec![0x01, 0x03];
    packet.extend_from_slice(&payload);
    assert_eq!(
        codec.decode(&packet).unwrap(),
        ClientMessage::InvalidateRefFrames {
            first_frame: 7,
            last_frame: 9
        }
    );
}

fn legacy_input_packet(iv: &[u8; 16], plaintext: &[u8]) -> Vec<u8> {
    let cipher = GcmCipher::new(&KEY);
    let mut ciphertext = plaintext.to_vec();
    let tag = cipher.encrypt_detached(iv, &mut ciphertext).unwrap();
    let mut tagged = tag.to_vec();
    tagged.extend_from_slice(&ciphertext);

    let mut packet = vec![0x06, 0x02];
    packet.extend_from_slice(&(tagged.len() as i32).to_be_bytes());
    packet.extend_from_slice(&tagged);
    packet
}

#[test]
fn legacy_input_rolls_the_iv_to_the_last_sixteen_payload_bytes() {
    let mut codec = ControlCodec::new(&config(0, 0));
    let mut iv = legacy_iv(0x0a0b_0c0d);

    let first = vec![1u8; 20];
    let packet = legacy_input_packet(&iv, &first);
    assert_eq!(
        codec.decode(&packet).unwrap(),
        ClientMessage::InputData(first)
    );
    iv.copy_from_slice(&packet[packet.len() - 16..]);

    let short = vec![2u8; 8];
    let packet = legacy_input_packet(&iv, &short);
    assert_eq!(
        codec.decode(&packet).unwrap(),
        ClientMessage::InputData(short.clone())
    );

    let third = vec![3u8; 64];
    let packet = legacy_input_packet(&iv, &third);
    assert_eq!(
        codec.decode(&packet).unwrap(),
        ClientMessage::InputData(third)
    );
}

#[test]
fn legacy_input_with_the_wrong_iv_fails_authentication() {
    let mut codec = ControlCodec::new(&config(0, 0));
    let packet = legacy_input_packet(&legacy_iv(1), &[9u8; 24]);
    assert!(matches!(
        codec.decode(&packet),
        Err(ControlError::Crypto(_))
    ));
}

#[test]
fn legacy_input_length_prefix_is_bounds_checked() {
    let mut codec = ControlCodec::new(&config(0, 0));

    let mut packet = vec![0x06, 0x02];
    packet.extend_from_slice(&1000i32.to_be_bytes());
    packet.extend_from_slice(&[0u8; 40]);
    assert!(matches!(
        codec.decode(&packet),
        Err(ControlError::LegacyInputLength { declared: 1000, .. })
    ));

    let mut packet = vec![0x06, 0x02];
    packet.extend_from_slice(&(-5i32).to_be_bytes());
    packet.extend_from_slice(&[0u8; 40]);
    assert!(matches!(
        codec.decode(&packet),
        Err(ControlError::LegacyInputLength { declared: -5, .. })
    ));

    let mut packet = vec![0x06, 0x02];
    packet.extend_from_slice(&8i32.to_be_bytes());
    packet.extend_from_slice(&[0u8; 8]);
    assert!(matches!(
        codec.decode(&packet),
        Err(ControlError::LegacyInputLength { declared: 8, .. })
    ));

    assert_eq!(
        codec.decode(&[0x06, 0x02, 0, 0]),
        Err(ControlError::Truncated(2))
    );
}

#[test]
fn malformed_envelopes_are_rejected() {
    let mut codec = encrypted_codec();

    assert_eq!(codec.decode(&[]), Err(ControlError::Truncated(0)));
    assert_eq!(codec.decode(&[1]), Err(ControlError::Truncated(1)));
    assert_eq!(
        codec.decode(&[1, 0, 24, 0, 0]),
        Err(ControlError::Truncated(5))
    );

    let mut runt = vec![1, 0, 23, 0, 0, 0, 0, 0];
    runt.extend_from_slice(&[0u8; 30]);
    assert_eq!(
        codec.decode(&runt),
        Err(ControlError::RuntEncryptedPacket(23))
    );

    let mut long_claim = client_encrypt(true, 0, packet_type::START_B, &[0]);
    long_claim[2] = 200;
    assert!(matches!(
        codec.decode(&long_claim),
        Err(ControlError::EncryptedLengthExceedsPacket { .. })
    ));
}

#[test]
fn tampered_or_nested_envelopes_are_rejected() {
    let mut codec = encrypted_codec();

    let mut tampered = client_encrypt(true, 0, packet_type::START_B, &[0]);
    let last = tampered.len() - 1;
    tampered[last] ^= 0x01;
    assert!(matches!(
        codec.decode(&tampered),
        Err(ControlError::Crypto(_))
    ));

    let mut wrong_sequence = client_encrypt(true, 0, packet_type::START_B, &[0]);
    wrong_sequence[4] = 1;
    assert!(matches!(
        codec.decode(&wrong_sequence),
        Err(ControlError::Crypto(_))
    ));

    let nested = client_encrypt(true, 0, packet_type::ENCRYPTED, &[0, 0, 0, 0]);
    assert_eq!(codec.decode(&nested), Err(ControlError::NestedEncryption));
}

#[test]
fn short_stats_payloads_are_reported() {
    let mut codec = encrypted_codec();
    let packet = client_encrypt(true, 0, packet_type::LOSS_STATS, &[0u8; 8]);
    assert_eq!(
        codec.decode(&packet),
        Err(ControlError::PayloadTooShort {
            packet_type: packet_type::LOSS_STATS,
            expected: 16,
            actual: 8
        })
    );
    let packet = client_encrypt(true, 1, packet_type::INVALIDATE_REF_FRAMES, &[0u8; 15]);
    assert_eq!(
        codec.decode(&packet),
        Err(ControlError::PayloadTooShort {
            packet_type: packet_type::INVALIDATE_REF_FRAMES,
            expected: 16,
            actual: 15
        })
    );
}

#[test]
fn oversized_plaintext_is_rejected() {
    let mut codec = encrypted_codec();
    let result = codec.encode_plaintext(&vec![0u8; 70_000]);
    assert_eq!(result, Err(ControlError::MessageTooLarge(70_000)));
    assert_eq!(codec.next_sequence(), 0);
}

#[test]
fn feedback_converts_to_host_messages() {
    let cases = [
        (
            Feedback::Rumble {
                id: 1,
                low_freq: 2,
                high_freq: 3,
            },
            HostMessage::Rumble {
                id: 1,
                low_freq: 2,
                high_freq: 3,
            },
        ),
        (
            Feedback::RumbleTriggers {
                id: 1,
                left_trigger: 2,
                right_trigger: 3,
            },
            HostMessage::RumbleTriggers {
                id: 1,
                left: 2,
                right: 3,
            },
        ),
        (
            Feedback::SetMotionEventState {
                id: 1,
                motion_type: 2,
                report_rate: 3,
            },
            HostMessage::MotionEventState {
                id: 1,
                report_rate: 3,
                motion_type: 2,
            },
        ),
        (
            Feedback::SetRgbLed {
                id: 1,
                r: 2,
                g: 3,
                b: 4,
            },
            HostMessage::RgbLed {
                id: 1,
                r: 2,
                g: 3,
                b: 4,
            },
        ),
        (
            Feedback::SetPlayerLeds {
                id: 1,
                solid: 2,
                flashing: 3,
            },
            HostMessage::PlayerLeds {
                id: 1,
                solid: 2,
                flashing: 3,
            },
        ),
        (
            Feedback::SetAdaptiveTriggers {
                id: 1,
                event_flags: 2,
                type_left: 3,
                type_right: 4,
                left: [5; 10],
                right: [6; 10],
            },
            HostMessage::AdaptiveTriggers {
                id: 1,
                event_flags: 2,
                type_left: 3,
                type_right: 4,
                left: [5; 10],
                right: [6; 10],
            },
        ),
    ];
    for (feedback, expected) in cases {
        assert_eq!(HostMessage::from(feedback), expected);
    }
}
