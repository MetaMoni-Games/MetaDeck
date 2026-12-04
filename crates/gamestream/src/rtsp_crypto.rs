use crate::crypto::{GCM_IV_SIZE, GCM_TAG_SIZE, GcmCipher};

pub const ENCRYPTED_HEADER_SIZE: usize = 24;
pub const ENCRYPTED_MESSAGE_TYPE_BIT: u32 = 0x8000_0000;

const CLIENT_ORIGINATED: u8 = b'C';
const HOST_ORIGINATED: u8 = b'H';
const RTSP_STREAM: u8 = b'R';

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EncryptedHeader {
    pub type_and_length: u32,
    pub sequence_number: u32,
    pub tag: [u8; GCM_TAG_SIZE],
}

impl EncryptedHeader {
    pub fn parse(bytes: &[u8; ENCRYPTED_HEADER_SIZE]) -> Self {
        let mut tag: [u8; GCM_TAG_SIZE] = [0; GCM_TAG_SIZE];
        tag.copy_from_slice(&bytes[8..]);
        Self {
            type_and_length: u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
            sequence_number: u32::from_be_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]),
            tag,
        }
    }

    pub fn is_encrypted(&self) -> bool {
        self.type_and_length & ENCRYPTED_MESSAGE_TYPE_BIT != 0
    }

    pub fn payload_length(&self) -> u32 {
        self.type_and_length & !ENCRYPTED_MESSAGE_TYPE_BIT
    }
}

fn build_iv(sequence: u32, origin: u8) -> [u8; GCM_IV_SIZE] {
    let mut iv: [u8; GCM_IV_SIZE] = [0; GCM_IV_SIZE];
    iv[..4].copy_from_slice(&sequence.to_le_bytes());
    iv[10] = origin;
    iv[11] = RTSP_STREAM;
    iv
}

pub fn client_iv(sequence: u32) -> [u8; GCM_IV_SIZE] {
    build_iv(sequence, CLIENT_ORIGINATED)
}

pub fn host_iv(counter: u32) -> [u8; GCM_IV_SIZE] {
    build_iv(counter, HOST_ORIGINATED)
}

pub fn open_request(
    cipher: &GcmCipher,
    header: &EncryptedHeader,
    payload: &[u8],
) -> Option<Vec<u8>> {
    let mut tagged: Vec<u8> = Vec::with_capacity(GCM_TAG_SIZE + payload.len());
    tagged.extend_from_slice(&header.tag);
    tagged.extend_from_slice(payload);
    cipher.decrypt(&client_iv(header.sequence_number), &tagged)
}

pub fn seal_response(cipher: &GcmCipher, counter: u32, plaintext: &[u8]) -> Option<Vec<u8>> {
    let (tag, encrypted) = cipher.encrypt(&host_iv(counter), plaintext)?;
    let type_and_length: u32 = ENCRYPTED_MESSAGE_TYPE_BIT.wrapping_add(plaintext.len() as u32);
    let mut message: Vec<u8> = Vec::with_capacity(ENCRYPTED_HEADER_SIZE + encrypted.len());
    message.extend_from_slice(&type_and_length.to_be_bytes());
    message.extend_from_slice(&counter.to_be_bytes());
    message.extend_from_slice(&tag);
    message.extend_from_slice(&encrypted);
    Some(message)
}

pub fn seal_request(cipher: &GcmCipher, sequence: u32, plaintext: &[u8]) -> Option<Vec<u8>> {
    let (tag, encrypted) = cipher.encrypt(&client_iv(sequence), plaintext)?;
    let type_and_length: u32 = ENCRYPTED_MESSAGE_TYPE_BIT.wrapping_add(plaintext.len() as u32);
    let mut message: Vec<u8> = Vec::with_capacity(ENCRYPTED_HEADER_SIZE + encrypted.len());
    message.extend_from_slice(&type_and_length.to_be_bytes());
    message.extend_from_slice(&sequence.to_be_bytes());
    message.extend_from_slice(&tag);
    message.extend_from_slice(&encrypted);
    Some(message)
}

pub fn open_response(cipher: &GcmCipher, message: &[u8]) -> Option<Vec<u8>> {
    let header_bytes: &[u8; ENCRYPTED_HEADER_SIZE] =
        message.get(..ENCRYPTED_HEADER_SIZE)?.try_into().ok()?;
    let header: EncryptedHeader = EncryptedHeader::parse(header_bytes);
    if !header.is_encrypted() {
        return None;
    }
    let payload: &[u8] = &message[ENCRYPTED_HEADER_SIZE..];
    if payload.len() != header.payload_length() as usize {
        return None;
    }
    let mut tagged: Vec<u8> = Vec::with_capacity(GCM_TAG_SIZE + payload.len());
    tagged.extend_from_slice(&header.tag);
    tagged.extend_from_slice(payload);
    cipher.decrypt(&host_iv(header.sequence_number), &tagged)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cipher() -> GcmCipher {
        GcmCipher::new(&[0x42; 16]).expect("cipher")
    }

    #[test]
    fn ivs_use_little_endian_sequence_and_origin_markers() {
        assert_eq!(client_iv(1), [1, 0, 0, 0, 0, 0, 0, 0, 0, 0, b'C', b'R']);
        assert_eq!(
            host_iv(0x0102_0304),
            [4, 3, 2, 1, 0, 0, 0, 0, 0, 0, b'H', b'R']
        );
    }

    #[test]
    fn header_fields_decode_big_endian() {
        let mut bytes: [u8; ENCRYPTED_HEADER_SIZE] = [0; ENCRYPTED_HEADER_SIZE];
        bytes[..4].copy_from_slice(&(ENCRYPTED_MESSAGE_TYPE_BIT | 0x1234).to_be_bytes());
        bytes[4..8].copy_from_slice(&7_u32.to_be_bytes());
        bytes[8..].fill(0xaa);
        let header: EncryptedHeader = EncryptedHeader::parse(&bytes);
        assert!(header.is_encrypted());
        assert_eq!(header.payload_length(), 0x1234);
        assert_eq!(header.sequence_number, 7);
        assert_eq!(header.tag, [0xaa; 16]);
        bytes[0] = 0;
        assert!(!EncryptedHeader::parse(&bytes).is_encrypted());
    }

    #[test]
    fn client_requests_open_and_host_responses_round_trip() {
        let cipher: GcmCipher = cipher();
        let request: Vec<u8> =
            seal_request(&cipher, 3, b"OPTIONS rtsp://x RTSP/1.0\r\nCSeq: 1\r\n\r\n")
                .expect("seal");
        let header_bytes: &[u8; ENCRYPTED_HEADER_SIZE] =
            request[..ENCRYPTED_HEADER_SIZE].try_into().expect("header");
        let header: EncryptedHeader = EncryptedHeader::parse(header_bytes);
        assert!(header.is_encrypted());
        assert_eq!(header.sequence_number, 3);
        let plaintext: Vec<u8> =
            open_request(&cipher, &header, &request[ENCRYPTED_HEADER_SIZE..]).expect("open");
        assert_eq!(plaintext, b"OPTIONS rtsp://x RTSP/1.0\r\nCSeq: 1\r\n\r\n");

        let response: Vec<u8> =
            seal_response(&cipher, 1, b"RTSP/1.0 200 OK\r\n\r\n").expect("seal");
        assert_eq!(
            open_response(&cipher, &response).expect("open"),
            b"RTSP/1.0 200 OK\r\n\r\n"
        );
    }

    #[test]
    fn tampering_and_wrong_direction_are_rejected() {
        let cipher: GcmCipher = cipher();
        let mut response: Vec<u8> = seal_response(&cipher, 1, b"payload").expect("seal");
        assert!(open_response(&cipher, &response[..10]).is_none());
        assert!(open_response(&cipher, &response[..response.len() - 1]).is_none());
        let last: usize = response.len() - 1;
        response[last] ^= 1;
        assert!(open_response(&cipher, &response).is_none());

        let request: Vec<u8> = seal_request(&cipher, 1, b"payload").expect("seal");
        assert!(open_response(&cipher, &request).is_none());
    }
}
