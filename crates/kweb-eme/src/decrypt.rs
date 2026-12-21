//! Decrypting a sample of Common Encryption (ISO/IEC 23001-7): "cenc", AES-CTR over the
//! encrypted parts of the sample one after the other; "cbcs", AES-CBC over a pattern of 16-byte
//! blocks of each encrypted part (one encrypted, nine clear, …), from the IV again in each.

use aes::Aes128;
use cbc::cipher::BlockModeDecrypt;
use ctr::cipher::common::KeyIvInit;
use ctr::cipher::StreamCipher;

use crate::Key;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scheme {
    Cenc,
    /// With the pattern: blocks encrypted, blocks left clear (0 and 0: every block).
    Cbcs {
        crypt: u8,
        skip: u8,
    },
}

/// A sample's parts: bytes left clear, then bytes encrypted.
pub type Subsample = (u32, u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// The IV is neither 8 nor 16 bytes.
    BadIv,
    /// The parts are longer than the sample.
    BadSubsamples,
}

/// Decrypts `data` in place. Without parts, all of it is encrypted.
pub fn decrypt(scheme: Scheme, key: &Key, iv: &[u8], subsamples: &[Subsample], data: &mut [u8]) -> Result<(), Fault> {
    let iv: [u8; 16] = match iv.len() {
        8 => {
            let mut whole = [0; 16];
            whole[..8].copy_from_slice(iv);
            whole
        }
        16 => iv.try_into().map_err(|_| Fault::BadIv)?,
        _ => return Err(Fault::BadIv),
    };
    // The encrypted ranges of the sample.
    let whole = [(0, data.len() as u32)];
    let parts = if subsamples.is_empty() { &whole[..] } else { subsamples };
    let mut ranges = Vec::with_capacity(parts.len());
    let mut at = 0usize;
    for &(clear, encrypted) in parts {
        let start = at + clear as usize;
        let end = start + encrypted as usize;
        if end > data.len() {
            return Err(Fault::BadSubsamples);
        }
        ranges.push(start..end);
        at = end;
    }
    let key = (&key[..]).try_into().map_err(|_| Fault::BadIv)?;
    let counter = (&iv[..]).try_into().map_err(|_| Fault::BadIv)?;
    match scheme {
        Scheme::Cenc => {
            // One keystream across the parts.
            let mut cipher = ctr::Ctr128BE::<Aes128>::new(key, counter);
            for range in ranges {
                cipher.apply_keystream(&mut data[range]);
            }
        }
        Scheme::Cbcs { crypt, skip } => {
            let (crypt, skip) = if crypt == 0 && skip == 0 { (1, 0) } else { (crypt as usize, skip as usize) };
            for range in ranges {
                let mut cipher = cbc::Decryptor::<Aes128>::new(key, counter);
                let blocks = range.len() / 16;
                let mut block = 0;
                while block < blocks {
                    for _ in 0..crypt.min(blocks - block) {
                        let start = range.start + block * 16;
                        let chunk: &mut cbc::cipher::Block<cbc::Decryptor<Aes128>> =
                            (&mut data[start..start + 16]).try_into().map_err(|_| Fault::BadSubsamples)?;
                        cipher.decrypt_block(chunk);
                        block += 1;
                    }
                    block += skip;
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cbc::cipher::BlockModeEncrypt;

    const KEY: Key = [0xa0, 0xa1, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xab, 0xac, 0xad, 0xae, 0xaf];

    fn sample() -> Vec<u8> {
        (0..300u32).map(|n| (n * 7 % 251) as u8).collect()
    }

    #[test]
    fn cenc_with_parts() {
        let clear = sample();
        let parts = [(10, 100), (5, 150), (35, 0)];
        // Encrypted as a packager does: one keystream over the encrypted parts.
        let mut data = clear.clone();
        let iv = [1, 2, 3, 4, 5, 6, 7, 8];
        let mut counter = [0u8; 16];
        counter[..8].copy_from_slice(&iv);
        let mut cipher = ctr::Ctr128BE::<Aes128>::new((&KEY[..]).try_into().unwrap(), (&counter[..]).try_into().unwrap());
        cipher.apply_keystream(&mut data[10..110]);
        cipher.apply_keystream(&mut data[115..265]);
        assert_ne!(data, clear);
        decrypt(Scheme::Cenc, &KEY, &iv, &parts, &mut data).unwrap();
        assert_eq!(data, clear);
        assert_eq!(decrypt(Scheme::Cenc, &KEY, &iv, &[(10, 1000)], &mut data), Err(Fault::BadSubsamples));
        assert_eq!(decrypt(Scheme::Cenc, &KEY, &[1, 2, 3], &[], &mut data), Err(Fault::BadIv));
    }

    #[test]
    fn cbcs_pattern() {
        let clear = sample();
        let iv = [9u8; 16];
        // One part: 20 clear bytes, 260 encrypted ones (16 blocks and 4 bytes), pattern 1:9.
        let mut data = clear.clone();
        let mut cipher = cbc::Encryptor::<Aes128>::new((&KEY[..]).try_into().unwrap(), (&iv[..]).try_into().unwrap());
        for block in [0usize, 10] {
            let start = 20 + block * 16;
            let chunk: &mut cbc::cipher::Block<cbc::Encryptor<Aes128>> = (&mut data[start..start + 16]).try_into().unwrap();
            cipher.encrypt_block(chunk);
        }
        assert_ne!(data, clear);
        decrypt(Scheme::Cbcs { crypt: 1, skip: 9 }, &KEY, &iv, &[(20, 260)], &mut data).unwrap();
        assert_eq!(data, clear);
    }
}
