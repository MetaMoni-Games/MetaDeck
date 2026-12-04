use std::fmt;

pub const VERSION: u16 = 1;
pub const LENGTH_PREFIX_SIZE: usize = 4;
pub const CLIENT_MESSAGE_LIMIT: usize = 1 + HELLO_BODY;

const HELLO: u8 = 1;
const CONFIG: u8 = 2;
const REFUSE: u8 = 3;
const FRAME: u8 = 4;
const KEYFRAME_REQUEST: u8 = 5;
const POINTER: u8 = 6;
const BUTTON: u8 = 7;
const WHEEL: u8 = 8;
const KEY: u8 = 9;
const TEXT: u8 = 10;
const BYE: u8 = 11;

const HELLO_BODY: usize = 2 + 4 * 4 + 1;
const POINTER_BODY: usize = 2 + 2;
const BUTTON_BODY: usize = 1 + 1;
const WHEEL_BODY: usize = 2;
const KEY_BODY: usize = 2 + 1 + 1;

const OFFER_H264: u8 = 0b01;
const OFFER_HEVC: u8 = 0b10;
const KEYFRAME_FLAG: u8 = 0b1;

pub const KEY_SHIFT: u8 = 0b001;
pub const KEY_CONTROL: u8 = 0b010;
pub const KEY_ALT: u8 = 0b100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WireError {
    Empty,
    OverLimit(usize),
    UnknownKind(u8),
    NotFromClient(u8),
    BodySize { kind: u8, size: usize },
    Undefined { kind: u8 },
}

impl fmt::Display for WireError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WireError::Empty => formatter.write_str("zero-length message"),
            WireError::OverLimit(length) => write!(formatter, "message of {length} bytes"),
            WireError::UnknownKind(kind) => write!(formatter, "unknown kind {kind}"),
            WireError::NotFromClient(kind) => write!(formatter, "kind {kind} from a client"),
            WireError::BodySize { kind, size } => {
                write!(formatter, "kind {kind} with a {size}-byte body")
            }
            WireError::Undefined { kind } => write!(formatter, "undefined value in kind {kind}"),
        }
    }
}

impl std::error::Error for WireError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamCodec {
    H264,
    Hevc,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    Version,
    Busy,
    NoCodec,
    CannotServe,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Left,
    Middle,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hello {
    pub version: u16,
    pub width: u32,
    pub height: u32,
    pub framerate: u32,
    pub bitrate_kbps: u32,
    pub h264: bool,
    pub hevc: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamConfig {
    pub codec: StreamCodec,
    pub width: u32,
    pub height: u32,
    pub framerate: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientMessage {
    Hello(Hello),
    KeyframeRequest,
    Pointer {
        x: u16,
        y: u16,
    },
    Button {
        button: Button,
        pressed: bool,
    },
    Wheel(i16),
    Key {
        virtual_key: u16,
        pressed: bool,
        modifiers: u8,
    },
    Text(char),
    Bye,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostMessage<'a> {
    Config(StreamConfig),
    Refuse(Refusal),
    Frame {
        frame_index: u64,
        keyframe: bool,
        capture_micros: u64,
        access_unit: &'a [u8],
    },
    Bye,
}

pub fn check_length(length: u32) -> Result<usize, WireError> {
    let length = length as usize;
    match length {
        0 => Err(WireError::Empty),
        over if over > CLIENT_MESSAGE_LIMIT => Err(WireError::OverLimit(over)),
        fine => Ok(fine),
    }
}

pub fn parse_client(message: &[u8]) -> Result<ClientMessage, WireError> {
    let (&kind, body) = message.split_first().ok_or(WireError::Empty)?;
    let expect = |size: usize| {
        if body.len() == size {
            Ok(())
        } else {
            Err(WireError::BodySize {
                kind,
                size: body.len(),
            })
        }
    };
    let undefined = WireError::Undefined { kind };
    let pressed = |byte: u8| match byte {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(undefined),
    };

    match kind {
        HELLO => {
            expect(HELLO_BODY)?;
            let mut fields = Fields(body);
            let version = fields.u16();
            let width = fields.u32();
            let height = fields.u32();
            let framerate = fields.u32();
            let bitrate_kbps = fields.u32();
            let offered = fields.u8();
            Ok(ClientMessage::Hello(Hello {
                version,
                width,
                height,
                framerate,
                bitrate_kbps,
                h264: offered & OFFER_H264 != 0,
                hevc: offered & OFFER_HEVC != 0,
            }))
        }
        KEYFRAME_REQUEST => expect(0).map(|()| ClientMessage::KeyframeRequest),
        POINTER => {
            expect(POINTER_BODY)?;
            let mut fields = Fields(body);
            Ok(ClientMessage::Pointer {
                x: fields.u16(),
                y: fields.u16(),
            })
        }
        BUTTON => {
            expect(BUTTON_BODY)?;
            let button = match body[0] {
                1 => Button::Left,
                2 => Button::Middle,
                3 => Button::Right,
                _ => return Err(undefined),
            };
            Ok(ClientMessage::Button {
                button,
                pressed: pressed(body[1])?,
            })
        }
        WHEEL => {
            expect(WHEEL_BODY)?;
            Ok(ClientMessage::Wheel(Fields(body).u16() as i16))
        }
        KEY => {
            expect(KEY_BODY)?;
            let mut fields = Fields(body);
            let virtual_key = fields.u16();
            let pressed = pressed(fields.u8())?;
            let modifiers = fields.u8() & (KEY_SHIFT | KEY_CONTROL | KEY_ALT);
            Ok(ClientMessage::Key {
                virtual_key,
                pressed,
                modifiers,
            })
        }
        TEXT => {
            let text = std::str::from_utf8(body).map_err(|_| undefined)?;
            let mut characters = text.chars();
            let first = characters.next();
            match (first, characters.next()) {
                (Some(character), None) => Ok(ClientMessage::Text(character)),
                _ => Err(WireError::BodySize {
                    kind,
                    size: body.len(),
                }),
            }
        }
        BYE => expect(0).map(|()| ClientMessage::Bye),
        CONFIG | REFUSE | FRAME => Err(WireError::NotFromClient(kind)),
        other => Err(WireError::UnknownKind(other)),
    }
}

pub fn write_host(message: &HostMessage<'_>, out: &mut Vec<u8>) {
    let prefix_at = out.len();
    out.extend_from_slice(&[0; LENGTH_PREFIX_SIZE]);
    match *message {
        HostMessage::Config(config) => {
            out.push(CONFIG);
            out.push(match config.codec {
                StreamCodec::H264 => 1,
                StreamCodec::Hevc => 2,
            });
            for field in [config.width, config.height, config.framerate] {
                out.extend_from_slice(&field.to_be_bytes());
            }
        }
        HostMessage::Refuse(refusal) => {
            out.push(REFUSE);
            out.push(match refusal {
                Refusal::Version => 1,
                Refusal::Busy => 2,
                Refusal::NoCodec => 3,
                Refusal::CannotServe => 4,
            });
        }
        HostMessage::Frame {
            frame_index,
            keyframe,
            capture_micros,
            access_unit,
        } => {
            out.push(FRAME);
            out.extend_from_slice(&frame_index.to_be_bytes());
            out.push(if keyframe { KEYFRAME_FLAG } else { 0 });
            out.extend_from_slice(&capture_micros.to_be_bytes());
            out.extend_from_slice(access_unit);
        }
        HostMessage::Bye => out.push(BYE),
    }
    let length = (out.len() - prefix_at - LENGTH_PREFIX_SIZE) as u32;
    out[prefix_at..prefix_at + LENGTH_PREFIX_SIZE].copy_from_slice(&length.to_be_bytes());
}

struct Fields<'a>(&'a [u8]);

impl Fields<'_> {
    fn take<const N: usize>(&mut self) -> [u8; N] {
        let (head, rest) = self.0.split_at(N);
        self.0 = rest;
        head.try_into().expect("split_at returned N bytes")
    }

    fn u8(&mut self) -> u8 {
        self.take::<1>()[0]
    }

    fn u16(&mut self) -> u16 {
        u16::from_be_bytes(self.take())
    }

    fn u32(&mut self) -> u32 {
        u32::from_be_bytes(self.take())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(text: &str) -> Vec<u8> {
        text.split(' ')
            .map(|byte| u8::from_str_radix(byte, 16).expect("hex byte"))
            .collect()
    }

    fn parsed(text: &str) -> Result<ClientMessage, WireError> {
        let bytes = hex(text);
        let length = u32::from_be_bytes(bytes[..4].try_into().expect("length prefix"));
        let length = check_length(length)?;
        assert_eq!(bytes.len(), LENGTH_PREFIX_SIZE + length);
        parse_client(&bytes[LENGTH_PREFIX_SIZE..])
    }

    fn written(message: HostMessage<'_>) -> Vec<u8> {
        let mut out = Vec::new();
        write_host(&message, &mut out);
        out
    }

    #[test]
    fn reads_the_documented_client_examples() {
        assert_eq!(
            parsed("00 00 00 14 01 00 01 00 00 07 80 00 00 04 38 00 00 00 3c 00 00 4e 20 03"),
            Ok(ClientMessage::Hello(Hello {
                version: VERSION,
                width: 1920,
                height: 1080,
                framerate: 60,
                bitrate_kbps: 20000,
                h264: true,
                hevc: true,
            }))
        );
        assert_eq!(parsed("00 00 00 01 05"), Ok(ClientMessage::KeyframeRequest));
        assert_eq!(
            parsed("00 00 00 05 06 03 c0 02 1c"),
            Ok(ClientMessage::Pointer { x: 960, y: 540 })
        );
        assert_eq!(
            parsed("00 00 00 03 07 01 01"),
            Ok(ClientMessage::Button {
                button: Button::Left,
                pressed: true
            })
        );
        assert_eq!(
            parsed("00 00 00 03 08 ff 88"),
            Ok(ClientMessage::Wheel(-120))
        );
        assert_eq!(
            parsed("00 00 00 05 09 00 0d 01 02"),
            Ok(ClientMessage::Key {
                virtual_key: 0x0d,
                pressed: true,
                modifiers: KEY_CONTROL
            })
        );
        assert_eq!(
            parsed("00 00 00 04 0a ed 95 9c"),
            Ok(ClientMessage::Text('\u{d55c}'))
        );
        assert_eq!(parsed("00 00 00 01 0b"), Ok(ClientMessage::Bye));
    }

    #[test]
    fn writes_the_documented_host_examples() {
        assert_eq!(
            written(HostMessage::Config(StreamConfig {
                codec: StreamCodec::Hevc,
                width: 1920,
                height: 1080,
                framerate: 60,
            })),
            hex("00 00 00 0e 02 02 00 00 07 80 00 00 04 38 00 00 00 3c")
        );
        assert_eq!(
            written(HostMessage::Refuse(Refusal::Busy)),
            hex("00 00 00 02 03 02")
        );
        assert_eq!(
            written(HostMessage::Frame {
                frame_index: 7,
                keyframe: true,
                capture_micros: 1_000_000,
                access_unit: &[0xde, 0xad, 0xbe, 0xef],
            }),
            hex("00 00 00 16 04 00 00 00 00 00 00 00 07 01 00 00 00 00 00 0f 42 40 de ad be ef")
        );
        assert_eq!(written(HostMessage::Bye), hex("00 00 00 01 0b"));
    }

    #[test]
    fn writing_keeps_what_the_buffer_already_holds() {
        let mut out = vec![0xaa];
        write_host(&HostMessage::Bye, &mut out);
        write_host(&HostMessage::Refuse(Refusal::Version), &mut out);
        assert_eq!(out, hex("aa 00 00 00 01 0b 00 00 00 02 03 01"));
    }

    #[test]
    fn the_limit_is_the_hello_length() {
        assert_eq!(CLIENT_MESSAGE_LIMIT, 20);
        assert_eq!(check_length(20), Ok(20));
        assert_eq!(check_length(21), Err(WireError::OverLimit(21)));
        assert_eq!(check_length(0), Err(WireError::Empty));
        assert!(check_length(u32::MAX).is_err());
    }

    #[test]
    fn refuses_kinds_a_client_does_not_send() {
        assert_eq!(parse_client(&[2]), Err(WireError::NotFromClient(2)));
        assert_eq!(parse_client(&[3, 1]), Err(WireError::NotFromClient(3)));
        assert_eq!(parse_client(&[4]), Err(WireError::NotFromClient(4)));
        assert_eq!(parse_client(&[0]), Err(WireError::UnknownKind(0)));
        assert_eq!(parse_client(&[12]), Err(WireError::UnknownKind(12)));
        assert_eq!(parse_client(&[]), Err(WireError::Empty));
    }

    #[test]
    fn refuses_wrong_sizes_and_undefined_numbers() {
        assert_eq!(
            parse_client(&[6, 0, 1, 2]),
            Err(WireError::BodySize { kind: 6, size: 3 })
        );
        assert_eq!(
            parse_client(&[11, 0]),
            Err(WireError::BodySize { kind: 11, size: 1 })
        );
        assert_eq!(
            parse_client(&[7, 4, 1]),
            Err(WireError::Undefined { kind: 7 })
        );
        assert_eq!(
            parse_client(&[7, 1, 2]),
            Err(WireError::Undefined { kind: 7 })
        );
        assert_eq!(
            parse_client(&[9, 0, 0x41, 2, 0]),
            Err(WireError::Undefined { kind: 9 })
        );
        assert_eq!(
            parse_client(&[10]),
            Err(WireError::BodySize { kind: 10, size: 0 })
        );
        assert_eq!(
            parse_client(&[10, b'a', b'b']),
            Err(WireError::BodySize { kind: 10, size: 2 })
        );
        assert_eq!(
            parse_client(&[10, 0xed, 0x95]),
            Err(WireError::Undefined { kind: 10 })
        );
    }

    #[test]
    fn drops_modifier_and_codec_bits_the_text_does_not_define() {
        assert_eq!(
            parse_client(&[9, 0, 0x41, 0, 0xf9]),
            Ok(ClientMessage::Key {
                virtual_key: 0x41,
                pressed: false,
                modifiers: KEY_SHIFT
            })
        );
        let mut hello = hex("01 00 01 00 00 07 80 00 00 04 38 00 00 00 3c 00 00 4e 20 fe");
        assert!(matches!(
            parse_client(&hello),
            Ok(ClientMessage::Hello(Hello {
                h264: false,
                hevc: true,
                ..
            }))
        ));
        hello[19] = 0;
        assert!(matches!(
            parse_client(&hello),
            Ok(ClientMessage::Hello(Hello {
                h264: false,
                hevc: false,
                ..
            }))
        ));
    }
}
