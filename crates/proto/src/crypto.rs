use aes::Aes128;
use aes_gcm::AesGcm;
use aes_gcm::aead::consts::{U12, U16};
use aes_gcm::aead::generic_array::GenericArray;
use aes_gcm::aead::{AeadInPlace, KeyInit};
use cbc::cipher::block_padding::Pkcs7;
use cbc::cipher::{BlockEncryptMut, KeyIvInit};
use thiserror::Error;

pub const SS_ENC_CONTROL_V2: u32 = 0x01;
pub const SS_ENC_VIDEO: u32 = 0x02;
pub const SS_ENC_AUDIO: u32 = 0x04;

pub const GCM_TAG_SIZE: usize = 16;
pub const AES_BLOCK_SIZE: usize = 16;
pub const AES_KEY_SIZE: usize = 16;

pub fn round_to_pkcs7_padded(size: usize) -> usize {
    size.div_ceil(AES_BLOCK_SIZE) * AES_BLOCK_SIZE
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum CryptoError {
    #[error("unsupported AES-GCM IV length {0}, expected 12 or 16")]
    UnsupportedIvLength(usize),
    #[error("AES-GCM tag length {0} is not 16")]
    InvalidTagLength(usize),
    #[error("AES-GCM authentication failed")]
    AuthenticationFailed,
    #[error("AES-GCM encryption failed")]
    EncryptionFailed,
    #[error("output buffer too small for the AES-CBC ciphertext")]
    OutputTooSmall,
}

pub struct GcmCipher {
    iv12: AesGcm<Aes128, U12>,
    iv16: AesGcm<Aes128, U16>,
}

impl GcmCipher {
    pub fn new(key: &[u8; AES_KEY_SIZE]) -> Self {
        let key = GenericArray::from_slice(key);
        Self {
            iv12: AesGcm::new(key),
            iv16: AesGcm::new(key),
        }
    }

    pub fn encrypt_detached(
        &self,
        iv: &[u8],
        buffer: &mut [u8],
    ) -> Result<[u8; GCM_TAG_SIZE], CryptoError> {
        let tag = match iv.len() {
            12 => self
                .iv12
                .encrypt_in_place_detached(GenericArray::from_slice(iv), b"", buffer),
            16 => self
                .iv16
                .encrypt_in_place_detached(GenericArray::from_slice(iv), b"", buffer),
            other => return Err(CryptoError::UnsupportedIvLength(other)),
        }
        .map_err(|_| CryptoError::EncryptionFailed)?;
        Ok(tag.into())
    }

    pub fn decrypt_detached(
        &self,
        iv: &[u8],
        buffer: &mut [u8],
        tag: &[u8],
    ) -> Result<(), CryptoError> {
        if tag.len() != GCM_TAG_SIZE {
            return Err(CryptoError::InvalidTagLength(tag.len()));
        }
        let tag = GenericArray::from_slice(tag);
        match iv.len() {
            12 => {
                self.iv12
                    .decrypt_in_place_detached(GenericArray::from_slice(iv), b"", buffer, tag)
            }
            16 => {
                self.iv16
                    .decrypt_in_place_detached(GenericArray::from_slice(iv), b"", buffer, tag)
            }
            other => return Err(CryptoError::UnsupportedIvLength(other)),
        }
        .map_err(|_| CryptoError::AuthenticationFailed)
    }
}

pub fn cbc_encrypt(
    key: &[u8; AES_KEY_SIZE],
    iv: &[u8; AES_BLOCK_SIZE],
    plaintext: &[u8],
    output: &mut [u8],
) -> Result<usize, CryptoError> {
    let encryptor =
        cbc::Encryptor::<Aes128>::new(GenericArray::from_slice(key), GenericArray::from_slice(iv));
    let ciphertext = encryptor
        .encrypt_padded_b2b_mut::<Pkcs7>(plaintext, output)
        .map_err(|_| CryptoError::OutputTooSmall)?;
    Ok(ciphertext.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cbc::cipher::BlockDecryptMut;

    #[test]
    fn round_to_pkcs7_padded_matches_sunshine_formula() {
        assert_eq!(round_to_pkcs7_padded(0), 0);
        assert_eq!(round_to_pkcs7_padded(1), 16);
        assert_eq!(round_to_pkcs7_padded(16), 16);
        assert_eq!(round_to_pkcs7_padded(17), 32);
        assert_eq!(round_to_pkcs7_padded(2048), 2048);
    }

    #[test]
    fn gcm_round_trip_for_both_iv_sizes() {
        let cipher = GcmCipher::new(&[7u8; 16]);
        for iv in [vec![1u8; 12], vec![2u8; 16]] {
            let mut data = b"control stream message".to_vec();
            let tag = cipher.encrypt_detached(&iv, &mut data).unwrap();
            assert_ne!(data, b"control stream message");
            cipher.decrypt_detached(&iv, &mut data, &tag).unwrap();
            assert_eq!(data, b"control stream message");
        }
    }

    #[test]
    fn gcm_rejects_tampering_and_bad_lengths() {
        let cipher = GcmCipher::new(&[7u8; 16]);
        let iv = [3u8; 12];
        let mut data = b"payload".to_vec();
        let tag = cipher.encrypt_detached(&iv, &mut data).unwrap();
        data[0] ^= 1;
        assert_eq!(
            cipher.decrypt_detached(&iv, &mut data, &tag),
            Err(CryptoError::AuthenticationFailed)
        );
        assert_eq!(
            cipher.encrypt_detached(&[0u8; 8], &mut data),
            Err(CryptoError::UnsupportedIvLength(8))
        );
        assert_eq!(
            cipher.decrypt_detached(&iv, &mut data, &tag[..8]),
            Err(CryptoError::InvalidTagLength(8))
        );
    }

    #[test]
    fn gcm_matches_nist_test_case_with_96_bit_iv() {
        let key = [0u8; 16];
        let cipher = GcmCipher::new(&key);
        let iv = [0u8; 12];
        let mut data = [0u8; 16];
        let tag = cipher.encrypt_detached(&iv, &mut data).unwrap();
        assert_eq!(
            data,
            [
                0x03, 0x88, 0xda, 0xce, 0x60, 0xb6, 0xa3, 0x92, 0xf3, 0x28, 0xc2, 0xb9, 0x71, 0xb2,
                0xfe, 0x78
            ]
        );
        assert_eq!(
            tag,
            [
                0xab, 0x6e, 0x47, 0xd4, 0x2c, 0xec, 0x13, 0xbd, 0xf5, 0x3a, 0x67, 0xb2, 0x12, 0x57,
                0xbd, 0xdf
            ]
        );
    }

    #[test]
    fn gcm_with_128_bit_iv_round_trips_and_changes_data() {
        let key = [0u8; 16];
        let cipher = GcmCipher::new(&key);
        let iv = [0u8; 16];
        let mut data = [0u8; 16];
        let tag = cipher.encrypt_detached(&iv, &mut data).unwrap();
        let mut again = data;
        cipher.decrypt_detached(&iv, &mut again, &tag).unwrap();
        assert_eq!(again, [0u8; 16]);
        assert_ne!(data, [0u8; 16]);
    }

    #[test]
    fn cbc_round_trip_and_padding() {
        let key = [9u8; 16];
        let iv = [4u8; 16];
        for length in [0usize, 1, 15, 16, 17, 100] {
            let plaintext: Vec<u8> = (0..length).map(|index| index as u8).collect();
            let mut output = vec![0u8; 2048];
            let written = cbc_encrypt(&key, &iv, &plaintext, &mut output).unwrap();
            assert_eq!(written, (length / 16 + 1) * 16);
            let decryptor = cbc::Decryptor::<Aes128>::new(
                GenericArray::from_slice(&key),
                GenericArray::from_slice(&iv),
            );
            let mut buffer = output[..written].to_vec();
            let decrypted = decryptor.decrypt_padded_mut::<Pkcs7>(&mut buffer).unwrap();
            assert_eq!(decrypted, plaintext.as_slice());
        }
    }

    #[test]
    fn cbc_reports_small_output() {
        let key = [9u8; 16];
        let iv = [4u8; 16];
        let mut output = [0u8; 16];
        assert_eq!(
            cbc_encrypt(&key, &iv, &[1u8; 16], &mut output),
            Err(CryptoError::OutputTooSmall)
        );
    }
}
