# MetaDeck screen protocol, version 1

This is the only description of the protocol. The host (`server/host`, GPL-3.0) and the MetaDeck client implement it
separately from this text; neither side shares or copies code with the other. Both test suites decode and encode the
byte examples at the end of this file.

Nothing here comes from GameStream. Every number below is this protocol's own: message kinds and reason codes are
identifiers counted from 1 in the order they were written down, and widths are the smallest fixed width that holds the
value the host already uses internally.

## Transport

A reliable, ordered byte stream that is already authenticated and encrypted by whatever carries it. The first carrier is
an SSH `direct-tcpip` channel to a TCP listener that the host binds on the loopback address only. The protocol itself
has no handshake secrets and no encryption. One connection carries one session.

## Framing

```
length  u32   number of bytes that follow (kind + body)
kind    u8
body    length - 1 bytes
```

All integers are big-endian. A receiver closes the connection when it reads a length of 0, an unknown kind, a body
shorter or longer than the kind's fixed size, a number this text does not define (a codec, reason or button, or a
`pressed` other than 0 or 1), or a length above its limit. Bits this text does not define are sent as 0 and ignored
when read. The limits are on `length` and are not picked numbers:

- host reading: 20, the length of `hello`, which is the longest client message.
- client reading: one video frame may not be larger than one second of the bitrate the client asked for in `hello`,
  so the limit is `bitrate_kbps * 1000 / 8` plus 18 (the kind byte and the 17-byte frame header).

A `text` message carries exactly one character (1 to 4 bytes of UTF-8); the client sends one message per typed
character.

## Messages

| kind | name | direction | body |
|---|---|---|---|
| 1 | `hello` | client → host | `version u16`, `width u32`, `height u32`, `framerate u32`, `bitrate_kbps u32`, `codecs u8` |
| 2 | `config` | host → client | `codec u8`, `width u32`, `height u32`, `framerate u32` |
| 3 | `refuse` | host → client | `reason u8` |
| 4 | `frame` | host → client | `frame_index u64`, `flags u8`, `capture_micros u64`, then the access unit (the rest of the body) |
| 5 | `keyframe_request` | client → host | empty |
| 6 | `pointer` | client → host | `x u16`, `y u16` |
| 7 | `button` | client → host | `button u8`, `pressed u8` |
| 8 | `wheel` | client → host | `units i16` |
| 9 | `key` | client → host | `virtual_key u16`, `pressed u8`, `modifiers u8` |
| 10 | `text` | client → host | one character, UTF-8 (1 to 4 bytes) |
| 11 | `bye` | either | empty |

- `hello` is the first message and is sent once; anything else first, or a second `hello`, closes the connection.
  `version` is 1. `codecs` is a bit set of what the client can decode: bit 0 H.264,
  bit 1 HEVC. `width`, `height`, `framerate` and `bitrate_kbps` are what the client would like; all must be non-zero.
- The host answers with `config` (the stream that will follow; `codec` is 1 for H.264 or 2 for HEVC, one of the offered
  bits; HEVC when both sides have it) or with `refuse` and then closes. Reasons: 1 unsupported version, 2 another session is running, 3 no offered
  codec can be encoded, 4 the request cannot be served (a zero field, a width or height above 32767, or the host has no
  working encoder, or capture or encoder failed to start).
- `frame`: `frame_index` grows by one per encoded frame. `flags` bit 0 marks a keyframe. `capture_micros` is the host's
  monotonic clock at capture, for measuring delay; 0 when unknown. The first frame after `config` is a keyframe. When
  the host has to drop frames it sends nothing until the next keyframe, so a receiver never sees a frame whose
  references are missing; a receiver that sees `frame_index` jump on a non-keyframe drops frames until a keyframe and
  sends `keyframe_request`. A frame above the client's limit is dropped like any other dropped frame; when that frame is
  a keyframe the stream cannot continue at the requested bitrate, so the host sends `bye` and closes.
- `pointer`: a position in pixels inside the `config` size, origin at the top left. Values outside are clamped by the
  host.
- `button`: 1 left, 2 middle, 3 right. `pressed` is 1 or 0.
- `wheel`: vertical scroll in Windows wheel units (120 per notch, positive away from the user).
- `key`: a Windows virtual-key code. `modifiers` bit 0 Shift, bit 1 Control, bit 2 Alt. The host ignores a code above
  `0xFF`.
- `bye`: the sender is closing on purpose.

When the connection ends for any reason the host releases every key and button the session left pressed. The host keeps
reading input, `bye` and the end of the connection while a frame it is sending is not being taken by the client.

Not in version 1: audio, gamepads, relative mouse motion, horizontal scroll, HDR, clipboard.

## Byte examples

```
hello   1920x1080, 60 fps, 20000 kbps, H.264 and HEVC
        00 00 00 14 01 00 01 00 00 07 80 00 00 04 38 00 00 00 3c 00 00 4e 20 03
config  HEVC 1920x1080 at 60
        00 00 00 0e 02 02 00 00 07 80 00 00 04 38 00 00 00 3c
refuse  another session is running
        00 00 00 02 03 02
frame   index 7, keyframe, captured at 1000000 µs, access unit de ad be ef
        00 00 00 16 04 00 00 00 00 00 00 00 07 01 00 00 00 00 00 0f 42 40 de ad be ef
keyframe_request
        00 00 00 01 05
pointer (960, 540)
        00 00 00 05 06 03 c0 02 1c
button  left pressed
        00 00 00 03 07 01 01
wheel   one notch toward the user (-120)
        00 00 00 03 08 ff 88
key     virtual key 0x0d pressed with Control
        00 00 00 05 09 00 0d 01 02
text    U+D55C
        00 00 00 04 0a ed 95 9c
bye
        00 00 00 01 0b
```
