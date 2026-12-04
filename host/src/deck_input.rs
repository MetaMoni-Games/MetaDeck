use meta_deck_proto::input::packet::{
    ABS_MOUSE_MOVE_SIZE, BUTTON_LEFT, BUTTON_MIDDLE, BUTTON_RIGHT, HEADER_SIZE,
    KEY_DOWN_EVENT_MAGIC, KEY_UP_EVENT_MAGIC, KEYBOARD_SIZE, MODIFIER_ALT, MODIFIER_CTRL,
    MODIFIER_SHIFT, MOUSE_BUTTON_DOWN_EVENT_MAGIC_GEN5, MOUSE_BUTTON_SIZE,
    MOUSE_BUTTON_UP_EVENT_MAGIC_GEN5, MOUSE_MOVE_ABS_MAGIC, SCROLL_MAGIC_GEN5, SCROLL_SIZE,
    UTF8_TEXT_EVENT_MAGIC,
};

use crate::deck_wire::{Button, ClientMessage, KEY_ALT, KEY_CONTROL, KEY_SHIFT};

const DECLARED_SIZE_EXCLUDES: usize = 4;
const ABS_X_OFFSET: usize = 8;
const ABS_Y_OFFSET: usize = 10;
const ABS_WIDTH_OFFSET: usize = 14;
const ABS_HEIGHT_OFFSET: usize = 16;
const BUTTON_OFFSET: usize = 8;
const SCROLL_AMOUNT_OFFSET: usize = 8;
const KEY_CODE_OFFSET: usize = 9;
const KEY_MODIFIERS_OFFSET: usize = 11;
const KEY_CODE_MAX: u16 = 0x00FF;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PointerSpace {
    width: i16,
    height: i16,
}

impl PointerSpace {
    pub fn new(width: u32, height: u32) -> Option<Self> {
        let width = i16::try_from(width).ok().filter(|&width| width > 0)?;
        let height = i16::try_from(height).ok().filter(|&height| height > 0)?;
        Some(Self { width, height })
    }
}

pub fn input_packet(message: &ClientMessage, space: PointerSpace) -> Option<Vec<u8>> {
    match *message {
        ClientMessage::Pointer { x, y } => {
            let mut packet = fixed(ABS_MOUSE_MOVE_SIZE, MOUSE_MOVE_ABS_MAGIC);
            put_i16(&mut packet, ABS_X_OFFSET, inside(x, space.width));
            put_i16(&mut packet, ABS_Y_OFFSET, inside(y, space.height));
            put_i16(&mut packet, ABS_WIDTH_OFFSET, space.width);
            put_i16(&mut packet, ABS_HEIGHT_OFFSET, space.height);
            Some(packet)
        }
        ClientMessage::Button { button, pressed } => {
            let magic = if pressed {
                MOUSE_BUTTON_DOWN_EVENT_MAGIC_GEN5
            } else {
                MOUSE_BUTTON_UP_EVENT_MAGIC_GEN5
            };
            let mut packet = fixed(MOUSE_BUTTON_SIZE, magic);
            packet[BUTTON_OFFSET] = match button {
                Button::Left => BUTTON_LEFT,
                Button::Middle => BUTTON_MIDDLE,
                Button::Right => BUTTON_RIGHT,
            };
            Some(packet)
        }
        ClientMessage::Wheel(units) => {
            let mut packet = fixed(SCROLL_SIZE, SCROLL_MAGIC_GEN5);
            put_i16(&mut packet, SCROLL_AMOUNT_OFFSET, units);
            Some(packet)
        }
        ClientMessage::Key {
            virtual_key,
            pressed,
            modifiers,
        } => {
            if virtual_key > KEY_CODE_MAX {
                return None;
            }
            let magic = if pressed {
                KEY_DOWN_EVENT_MAGIC
            } else {
                KEY_UP_EVENT_MAGIC
            };
            let mut packet = fixed(KEYBOARD_SIZE, magic);
            packet[KEY_CODE_OFFSET..KEY_CODE_OFFSET + 2]
                .copy_from_slice(&virtual_key.to_le_bytes());
            packet[KEY_MODIFIERS_OFFSET] = [
                (KEY_SHIFT, MODIFIER_SHIFT),
                (KEY_CONTROL, MODIFIER_CTRL),
                (KEY_ALT, MODIFIER_ALT),
            ]
            .into_iter()
            .filter(|&(ours, _)| modifiers & ours != 0)
            .fold(0, |bits, (_, theirs)| bits | theirs);
            Some(packet)
        }
        ClientMessage::Text(character) => {
            let mut utf8 = [0; 4];
            let text = character.encode_utf8(&mut utf8).as_bytes();
            let mut packet = header(HEADER_SIZE + text.len(), UTF8_TEXT_EVENT_MAGIC);
            packet.extend_from_slice(text);
            Some(packet)
        }
        ClientMessage::Hello(_) | ClientMessage::KeyframeRequest | ClientMessage::Bye => None,
    }
}

fn header(size: usize, magic: u32) -> Vec<u8> {
    let declared = (size - DECLARED_SIZE_EXCLUDES) as u32;
    let mut packet = Vec::with_capacity(size);
    packet.extend_from_slice(&declared.to_be_bytes());
    packet.extend_from_slice(&magic.to_le_bytes());
    packet
}

fn fixed(size: usize, magic: u32) -> Vec<u8> {
    let mut packet = header(size, magic);
    packet.resize(size, 0);
    packet
}

fn put_i16(packet: &mut [u8], offset: usize, value: i16) {
    packet[offset..offset + 2].copy_from_slice(&value.to_be_bytes());
}

fn inside(position: u16, extent: i16) -> i16 {
    i16::try_from(position).unwrap_or(i16::MAX).min(extent - 1)
}

#[cfg(test)]
mod tests {
    use meta_deck_proto::input::packet::{InputPacket, KeyboardPacket};

    use super::*;

    fn space() -> PointerSpace {
        PointerSpace::new(1920, 1080).expect("1920x1080 fits")
    }

    fn packet(message: ClientMessage) -> Vec<u8> {
        input_packet(&message, space()).expect("an input message")
    }

    #[test]
    fn a_pointer_space_needs_sizes_the_packet_can_hold() {
        assert!(PointerSpace::new(1920, 1080).is_some());
        assert!(PointerSpace::new(32767, 1).is_some());
        assert!(PointerSpace::new(32768, 1080).is_none());
        assert!(PointerSpace::new(0, 1080).is_none());
        assert!(PointerSpace::new(1920, 0).is_none());
    }

    #[test]
    fn a_pointer_becomes_an_absolute_move_inside_the_stream() {
        let bytes = packet(ClientMessage::Pointer { x: 960, y: 540 });
        assert_eq!(
            InputPacket::parse(&bytes),
            Ok(InputPacket::AbsoluteMouse {
                x: 960,
                y: 540,
                width: 1920,
                height: 1080
            })
        );
        let bytes = packet(ClientMessage::Pointer {
            x: u16::MAX,
            y: 1080,
        });
        assert_eq!(
            InputPacket::parse(&bytes),
            Ok(InputPacket::AbsoluteMouse {
                x: 1919,
                y: 1079,
                width: 1920,
                height: 1080
            })
        );
    }

    #[test]
    fn buttons_keep_their_side_and_direction() {
        for (button, number) in [
            (Button::Left, BUTTON_LEFT),
            (Button::Middle, BUTTON_MIDDLE),
            (Button::Right, BUTTON_RIGHT),
        ] {
            for pressed in [true, false] {
                let bytes = packet(ClientMessage::Button { button, pressed });
                assert_eq!(
                    InputPacket::parse(&bytes),
                    Ok(InputPacket::MouseButton {
                        release: !pressed,
                        button: number
                    })
                );
            }
        }
    }

    #[test]
    fn wheel_units_pass_through() {
        for units in [-120, 120, 1, i16::MIN, i16::MAX] {
            let bytes = packet(ClientMessage::Wheel(units));
            assert_eq!(
                InputPacket::parse(&bytes),
                Ok(InputPacket::Scroll { amount: units })
            );
        }
    }

    #[test]
    fn a_key_carries_its_code_direction_and_modifiers() {
        let bytes = packet(ClientMessage::Key {
            virtual_key: 0x0d,
            pressed: true,
            modifiers: KEY_CONTROL,
        });
        assert_eq!(
            InputPacket::parse(&bytes),
            Ok(InputPacket::Keyboard(KeyboardPacket {
                release: false,
                flags: 0,
                key_code: 0x0d,
                modifiers: MODIFIER_CTRL as i8,
            }))
        );
        let bytes = packet(ClientMessage::Key {
            virtual_key: 0x87,
            pressed: false,
            modifiers: KEY_SHIFT | KEY_ALT,
        });
        assert_eq!(
            InputPacket::parse(&bytes),
            Ok(InputPacket::Keyboard(KeyboardPacket {
                release: true,
                flags: 0,
                key_code: 0x87,
                modifiers: (MODIFIER_SHIFT | MODIFIER_ALT) as i8,
            }))
        );
    }

    #[test]
    fn a_key_the_packet_cannot_name_is_not_sent() {
        let message = ClientMessage::Key {
            virtual_key: 0x100,
            pressed: true,
            modifiers: 0,
        };
        assert_eq!(input_packet(&message, space()), None);
    }

    #[test]
    fn text_becomes_the_utf8_packet() {
        for character in ['a', '\u{d55c}', '\u{1f600}'] {
            let bytes = packet(ClientMessage::Text(character));
            let mut utf8 = [0; 4];
            let expected = character.encode_utf8(&mut utf8).as_bytes();
            assert_eq!(
                InputPacket::parse(&bytes),
                Ok(InputPacket::Unicode { text: expected })
            );
        }
    }

    #[test]
    fn messages_that_are_not_input_have_no_packet() {
        assert_eq!(input_packet(&ClientMessage::Bye, space()), None);
        assert_eq!(input_packet(&ClientMessage::KeyframeRequest, space()), None);
    }
}
