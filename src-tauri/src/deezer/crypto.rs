//! Deezer "BF_CBC_STRIPE" decryption.
//!
//! The CDN serves the audio file split into 2048-byte chunks. Every third
//! chunk (absolute chunk index `i % 3 == 0`) is Blowfish-CBC encrypted with a
//! per-track key and a fixed IV, with no padding and a fresh IV per chunk. All
//! other chunks, and a trailing chunk shorter than 2048 bytes, are plain.

use blowfish::Blowfish;
use cbc::cipher::{block_padding::NoPadding, BlockDecryptMut, InnerIvInit, KeyInit};

/// Size of one stripe chunk, in bytes.
pub const CHUNK_SIZE: usize = 2048;

const SECRET: &[u8; 16] = b"g4el58wc0zvf9na1";
const IV: [u8; 8] = [0, 1, 2, 3, 4, 5, 6, 7];

type BfCbcDec = cbc::Decryptor<Blowfish>;

/// Blowfish key for a track: `md5hex(id)[i] ^ md5hex(id)[i + 16] ^ SECRET[i]`.
///
/// `track_id` is the id of the track whose file is actually streamed (for a
/// region fallback this is the fallback's id, not the one the user picked).
pub fn track_key(track_id: u64) -> [u8; 16] {
    let hex = format!("{:x}", md5::compute(track_id.to_string().as_bytes()));
    let hex = hex.as_bytes();
    let mut key = [0u8; 16];
    for (i, k) in key.iter_mut().enumerate() {
        *k = hex[i] ^ hex[i + 16] ^ SECRET[i];
    }
    key
}

/// Blowfish state for one track key. Key expansion runs 521 block
/// encryptions over 4 KiB of S-boxes — more work than decrypting a 2048-byte
/// chunk — so it is done once per track and the state is cloned per chunk.
fn cipher_for(key: &[u8; 16]) -> Blowfish {
    // Blowfish accepts 4..=56 byte keys, so a 16-byte key cannot be refused.
    Blowfish::new_from_slice(key).expect("16-byte Blowfish key is valid")
}

/// Decrypt one full 2048-byte chunk in place with an expanded key.
fn decrypt_chunk_with(cipher: &Blowfish, chunk: &mut [u8]) {
    debug_assert_eq!(chunk.len(), CHUNK_SIZE);
    // The IV is reset for every chunk (fresh CBC chain per stripe).
    let dec = BfCbcDec::inner_iv_init(cipher.clone(), &IV.into());
    // 2048 is a multiple of the 8-byte block size, so NoPadding cannot fail.
    let _ = dec.decrypt_padded_mut::<NoPadding>(chunk);
}

/// Decrypt one full 2048-byte chunk in place (tests; the stream path keeps
/// one expanded key per track in `StripeDecryptor`).
#[cfg(test)]
pub fn decrypt_chunk(key: &[u8; 16], chunk: &mut [u8]) {
    decrypt_chunk_with(&cipher_for(key), chunk);
}

/// Incremental stripe decryptor fed with arbitrary-sized network buffers.
///
/// It must be started at a chunk boundary: `first_chunk` is the absolute
/// index (byte offset / 2048) of the first byte it will be fed.
pub struct StripeDecryptor {
    cipher: Blowfish,
    chunk_index: u64,
    pending: Vec<u8>,
}

impl StripeDecryptor {
    pub fn new(key: [u8; 16], first_chunk: u64) -> Self {
        Self {
            cipher: cipher_for(&key),
            chunk_index: first_chunk,
            pending: Vec::with_capacity(CHUNK_SIZE),
        }
    }

    /// Emit one complete chunk (decrypting it if its index says so).
    fn emit(&mut self, chunk: &mut [u8]) {
        if self.chunk_index.is_multiple_of(3) {
            decrypt_chunk_with(&self.cipher, chunk);
        }
        self.chunk_index += 1;
    }

    /// Feed bytes; returns every byte that could be completed (whole chunks).
    ///
    /// Whole chunks are copied once, straight into the output, and decrypted
    /// there; only a chunk split across two network buffers goes through
    /// `pending`.
    pub fn feed(&mut self, mut data: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(data.len() + self.pending.len());
        if !self.pending.is_empty() {
            let take = (CHUNK_SIZE - self.pending.len()).min(data.len());
            self.pending.extend_from_slice(&data[..take]);
            data = &data[take..];
            if self.pending.len() < CHUNK_SIZE {
                return out;
            }
            let mut chunk = std::mem::take(&mut self.pending);
            self.emit(&mut chunk);
            out.extend_from_slice(&chunk);
            chunk.clear();
            self.pending = chunk;
        }
        let whole = data.len() - data.len() % CHUNK_SIZE;
        let start = out.len();
        out.extend_from_slice(&data[..whole]);
        let (chunks, _) = out[start..].as_chunks_mut::<CHUNK_SIZE>();
        for chunk in chunks {
            self.emit(chunk);
        }
        self.pending.extend_from_slice(&data[whole..]);
        out
    }

    /// End of stream: a trailing partial chunk is never encrypted.
    pub fn finish(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.pending)
    }
}

#[cfg(test)]
pub(crate) fn encrypt_stripes(key: &[u8; 16], first_chunk: u64, data: &[u8]) -> Vec<u8> {
    use cbc::cipher::{BlockEncryptMut, KeyIvInit};
    type BfCbcEnc = cbc::Encryptor<Blowfish>;
    let mut out = data.to_vec();
    for (n, chunk) in out.chunks_mut(CHUNK_SIZE).enumerate() {
        if chunk.len() == CHUNK_SIZE && (first_chunk + n as u64).is_multiple_of(3) {
            let enc = BfCbcEnc::new_from_slices(key, &IV).unwrap();
            let _ = enc.encrypt_padded_mut::<NoPadding>(chunk, CHUNK_SIZE);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    #[test]
    fn deezer_key_derivation_matches_independent_vectors() {
        // Computed with Python's hashlib, outside this code.
        assert_eq!(hex(&track_key(3135556)), "6c6c666b39662c37652575603c643439");
        assert_eq!(&track_key(3135556), b"llfk9f,7e%u`<d49");
        assert_eq!(hex(&track_key(1)), "3464656e343a7d3a672c236a33696061");
    }

    #[test]
    fn deezer_chunk_decrypt_matches_openssl_vector() {
        // Ciphertext from `openssl enc -bf-cbc -K <key> -iv 0001020304050607
        // -nopad` over bytes i % 256 for i in 0..2048.
        let plain: Vec<u8> = (0..CHUNK_SIZE).map(|i| (i % 256) as u8).collect();
        let key = track_key(3135556);
        let mut ct = encrypt_stripes(&key, 0, &plain);
        assert_eq!(hex(&ct[..16]), "367d4cd324ec3aa13d894f19198289f1");
        assert_eq!(
            hex(&ct[CHUNK_SIZE - 16..]),
            "9718527e99b05b853936b86c1c9c3bbc"
        );
        decrypt_chunk(&key, &mut ct);
        assert_eq!(ct, plain);
    }

    fn sample(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i * 31 + 7) as u8).collect()
    }

    #[test]
    fn deezer_stripe_roundtrip_with_odd_tail_and_odd_feeds() {
        let key = track_key(987654321);
        let plain = sample(CHUNK_SIZE * 7 + 1001);
        let enc = encrypt_stripes(&key, 0, &plain);
        assert_ne!(enc[..CHUNK_SIZE], plain[..CHUNK_SIZE]);
        assert_eq!(
            enc[CHUNK_SIZE..2 * CHUNK_SIZE],
            plain[CHUNK_SIZE..2 * CHUNK_SIZE]
        );
        assert_eq!(enc[7 * CHUNK_SIZE..], plain[7 * CHUNK_SIZE..]);

        for feed in [1usize, 7, 500, 2047, 2048, 2049, 3000, 4097, 6145, 100_000] {
            let mut dec = StripeDecryptor::new(key, 0);
            let mut out = Vec::new();
            for piece in enc.chunks(feed) {
                out.extend(dec.feed(piece));
            }
            out.extend(dec.finish());
            assert_eq!(out, plain, "feed size {feed}");
        }
    }

    #[test]
    fn deezer_stripe_decrypt_from_mid_stream_chunk() {
        let key = track_key(42);
        let plain = sample(CHUNK_SIZE * 10 + 17);
        let enc = encrypt_stripes(&key, 0, &plain);
        for first in [1u64, 3, 4, 9] {
            let start = first as usize * CHUNK_SIZE;
            let mut dec = StripeDecryptor::new(key, first);
            let mut out = dec.feed(&enc[start..]);
            out.extend(dec.finish());
            assert_eq!(out, plain[start..], "first chunk {first}");
        }
    }
}
