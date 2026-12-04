use meta_deck_platform::Feedback;

use crate::control::error::ControlError;
use crate::control::packet_type;

pub const CONTROL_HEADER_SIZE: usize = 4;
pub const DS_EFFECT_PAYLOAD_SIZE: usize = 10;
pub const RUMBLE_RESERVED: u32 = 0x00C0_FFEE;
pub const TERMINATION_GRACEFUL: u32 = 0x8003_0023;
pub const LOSS_STATS_MIN_SIZE: usize = 16;
pub const INVALIDATE_REF_FRAMES_MIN_SIZE: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HdrMetadata {
    pub display_primaries: [[u16; 2]; 3],
    pub white_point: [u16; 2],
    pub max_display_luminance: u16,
    pub min_display_luminance: u16,
    pub max_content_light_level: u16,
    pub max_frame_average_light_level: u16,
    pub max_full_frame_luminance: u16,
}

impl HdrMetadata {
    fn write(&self, out: &mut Vec<u8>) {
        for primary in &self.display_primaries {
            out.extend_from_slice(&primary[0].to_le_bytes());
            out.extend_from_slice(&primary[1].to_le_bytes());
        }
        out.extend_from_slice(&self.white_point[0].to_le_bytes());
        out.extend_from_slice(&self.white_point[1].to_le_bytes());
        out.extend_from_slice(&self.max_display_luminance.to_le_bytes());
        out.extend_from_slice(&self.min_display_luminance.to_le_bytes());
        out.extend_from_slice(&self.max_content_light_level.to_le_bytes());
        out.extend_from_slice(&self.max_frame_average_light_level.to_le_bytes());
        out.extend_from_slice(&self.max_full_frame_luminance.to_le_bytes());
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostMessage {
    Rumble {
        id: u16,
        low_freq: u16,
        high_freq: u16,
    },
    RumbleTriggers {
        id: u16,
        left: u16,
        right: u16,
    },
    MotionEventState {
        id: u16,
        report_rate: u16,
        motion_type: u8,
    },
    RgbLed {
        id: u16,
        r: u8,
        g: u8,
        b: u8,
    },
    PlayerLeds {
        id: u16,
        solid: u8,
        flashing: u8,
    },
    AdaptiveTriggers {
        id: u16,
        event_flags: u8,
        type_left: u8,
        type_right: u8,
        left: [u8; DS_EFFECT_PAYLOAD_SIZE],
        right: [u8; DS_EFFECT_PAYLOAD_SIZE],
    },
    HdrMode {
        enabled: bool,
        metadata: HdrMetadata,
    },
    Termination {
        reason: u32,
    },
}

impl HostMessage {
    pub fn packet_type(&self) -> u16 {
        match self {
            HostMessage::Rumble { .. } => packet_type::RUMBLE_DATA,
            HostMessage::RumbleTriggers { .. } => packet_type::RUMBLE_TRIGGER_DATA,
            HostMessage::MotionEventState { .. } => packet_type::SET_MOTION_EVENT,
            HostMessage::RgbLed { .. } => packet_type::SET_RGB_LED,
            HostMessage::PlayerLeds { .. } => packet_type::SET_PLAYER_LEDS,
            HostMessage::AdaptiveTriggers { .. } => packet_type::SET_ADAPTIVE_TRIGGERS,
            HostMessage::HdrMode { .. } => packet_type::HDR_MODE,
            HostMessage::Termination { .. } => packet_type::TERMINATION,
        }
    }

    pub fn write_payload(&self, out: &mut Vec<u8>) {
        match *self {
            HostMessage::Rumble {
                id,
                low_freq,
                high_freq,
            } => {
                out.extend_from_slice(&RUMBLE_RESERVED.to_le_bytes());
                out.extend_from_slice(&id.to_le_bytes());
                out.extend_from_slice(&low_freq.to_le_bytes());
                out.extend_from_slice(&high_freq.to_le_bytes());
            }
            HostMessage::RumbleTriggers { id, left, right } => {
                out.extend_from_slice(&id.to_le_bytes());
                out.extend_from_slice(&left.to_le_bytes());
                out.extend_from_slice(&right.to_le_bytes());
            }
            HostMessage::MotionEventState {
                id,
                report_rate,
                motion_type,
            } => {
                out.extend_from_slice(&id.to_le_bytes());
                out.extend_from_slice(&report_rate.to_le_bytes());
                out.push(motion_type);
            }
            HostMessage::RgbLed { id, r, g, b } => {
                out.extend_from_slice(&id.to_le_bytes());
                out.extend_from_slice(&[r, g, b]);
            }
            HostMessage::PlayerLeds {
                id,
                solid,
                flashing,
            } => {
                out.extend_from_slice(&id.to_le_bytes());
                out.extend_from_slice(&[solid, flashing]);
            }
            HostMessage::AdaptiveTriggers {
                id,
                event_flags,
                type_left,
                type_right,
                left,
                right,
            } => {
                out.extend_from_slice(&id.to_le_bytes());
                out.extend_from_slice(&[event_flags, type_left, type_right]);
                out.extend_from_slice(&left);
                out.extend_from_slice(&right);
            }
            HostMessage::HdrMode { enabled, metadata } => {
                out.push(u8::from(enabled));
                metadata.write(out);
            }
            HostMessage::Termination { reason } => {
                out.extend_from_slice(&reason.to_be_bytes());
            }
        }
    }

    pub fn write_plaintext(&self, out: &mut Vec<u8>) {
        let start = out.len();
        out.extend_from_slice(&self.packet_type().to_le_bytes());
        out.extend_from_slice(&[0, 0]);
        self.write_payload(out);
        let payload_length = (out.len() - start - CONTROL_HEADER_SIZE) as u16;
        out[start + 2..start + 4].copy_from_slice(&payload_length.to_le_bytes());
    }

    pub fn to_plaintext(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(CONTROL_HEADER_SIZE + 32);
        self.write_plaintext(&mut out);
        out
    }
}

impl From<Feedback> for HostMessage {
    fn from(feedback: Feedback) -> Self {
        match feedback {
            Feedback::Rumble {
                id,
                low_freq,
                high_freq,
            } => HostMessage::Rumble {
                id,
                low_freq,
                high_freq,
            },
            Feedback::RumbleTriggers {
                id,
                left_trigger,
                right_trigger,
            } => HostMessage::RumbleTriggers {
                id,
                left: left_trigger,
                right: right_trigger,
            },
            Feedback::SetMotionEventState {
                id,
                motion_type,
                report_rate,
            } => HostMessage::MotionEventState {
                id,
                report_rate,
                motion_type,
            },
            Feedback::SetRgbLed { id, r, g, b } => HostMessage::RgbLed { id, r, g, b },
            Feedback::SetPlayerLeds {
                id,
                solid,
                flashing,
            } => HostMessage::PlayerLeds {
                id,
                solid,
                flashing,
            },
            Feedback::SetAdaptiveTriggers {
                id,
                event_flags,
                type_left,
                type_right,
                left,
                right,
            } => HostMessage::AdaptiveTriggers {
                id,
                event_flags,
                type_left,
                type_right,
                left,
                right,
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LossStats {
    pub count: i32,
    pub interval_ms: i32,
    pub last_good_frame: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientMessage {
    StartA,
    StartB,
    PeriodicPing,
    RequestIdrFrame,
    LossStats(LossStats),
    InvalidateRefFrames { first_frame: i64, last_frame: i64 },
    InputData(Vec<u8>),
    Unknown { packet_type: u16, payload: Vec<u8> },
}

impl ClientMessage {
    pub fn parse(packet_type: u16, payload: &[u8]) -> Result<ClientMessage, ControlError> {
        match packet_type {
            packet_type::PERIODIC_PING => Ok(ClientMessage::PeriodicPing),
            packet_type::START_A => Ok(ClientMessage::StartA),
            packet_type::START_B => Ok(ClientMessage::StartB),
            packet_type::REQUEST_IDR_FRAME => Ok(ClientMessage::RequestIdrFrame),
            packet_type::LOSS_STATS => {
                require_length(packet_type, payload, LOSS_STATS_MIN_SIZE)?;
                Ok(ClientMessage::LossStats(LossStats {
                    count: read_i32(payload, 0),
                    interval_ms: read_i32(payload, 4),
                    last_good_frame: read_i32(payload, 12),
                }))
            }
            packet_type::INVALIDATE_REF_FRAMES => {
                require_length(packet_type, payload, INVALIDATE_REF_FRAMES_MIN_SIZE)?;
                Ok(ClientMessage::InvalidateRefFrames {
                    first_frame: read_i64(payload, 0),
                    last_frame: read_i64(payload, 8),
                })
            }
            other => Ok(ClientMessage::Unknown {
                packet_type: other,
                payload: payload.to_vec(),
            }),
        }
    }
}

fn require_length(packet_type: u16, payload: &[u8], expected: usize) -> Result<(), ControlError> {
    if payload.len() < expected {
        return Err(ControlError::PayloadTooShort {
            packet_type,
            expected,
            actual: payload.len(),
        });
    }
    Ok(())
}

fn read_i32(bytes: &[u8], offset: usize) -> i32 {
    i32::from_le_bytes(
        bytes[offset..offset + 4]
            .try_into()
            .expect("slice of 4 bytes"),
    )
}

fn read_i64(bytes: &[u8], offset: usize) -> i64 {
    i64::from_le_bytes(
        bytes[offset..offset + 8]
            .try_into()
            .expect("slice of 8 bytes"),
    )
}
