//! Signatures for updates: ECDSA P-256 over SHA-256, done by Windows (CNG).
use std::ptr::null;
#[cfg(any(feature = "dev", test))]
use std::ptr::null_mut;
use windows_sys::{core::PCWSTR, Win32::Security::Cryptography::*};

/// What the publisher keeps. `private` is a CNG key blob; `public` is X then Y.
#[cfg(any(feature = "dev", test))]
#[cfg_attr(not(test), allow(dead_code))]
pub struct Key {
    pub private: Vec<u8>,
    pub public: [u8; 64],
}

struct Handle(BCRYPT_KEY_HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { BCryptDestroyKey(self.0) };
    }
}

/// Key blobs start with a magic number and the length of one coordinate.
fn head(magic: u32) -> [u8; 8] {
    let mut h = [32, 0, 0, 0, 32, 0, 0, 0];
    h[..4].copy_from_slice(&magic.to_le_bytes());
    h
}

fn import(kind: PCWSTR, blob: &[u8]) -> Option<Handle> {
    let mut h: BCRYPT_KEY_HANDLE = Default::default();
    let r = unsafe { BCryptImportKeyPair(BCRYPT_ECDSA_P256_ALG_HANDLE, Default::default(), kind, &mut h, blob.as_ptr(), blob.len() as u32, 0) };
    (r == 0).then_some(Handle(h))
}

pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut h = [0; 32];
    let r = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, null(), 0, data.as_ptr(), data.len() as u32, h.as_mut_ptr(), 32) };
    // A made-up hash must never pass for a real one, so there's no going on without it. Lengths past 32 bits would be cut short.
    if r != 0 || data.len() > u32::MAX as usize {
        std::process::abort();
    }
    h
}

pub fn verify(public: &[u8; 64], msg: &[u8], sig: &[u8]) -> bool {
    if sig.len() != 64 {
        return false;
    }
    // Windows refuses a key that isn't a point on the curve.
    let Some(k) = import(BCRYPT_ECCPUBLIC_BLOB, &[&head(BCRYPT_ECDSA_PUBLIC_P256_MAGIC)[..], public].concat()) else { return false };
    let h = sha256(msg);
    unsafe { BCryptVerifySignature(k.0, null(), h.as_ptr(), 32, sig.as_ptr(), 64, 0) == 0 }
}

#[cfg(any(feature = "dev", test))]
pub fn generate() -> Result<Key, String> {
    let fail = |r: i32| format!("Windows couldn't make a signing key (error {r:#x}).");
    unsafe {
        let mut h: BCRYPT_KEY_HANDLE = Default::default();
        let r = BCryptGenerateKeyPair(BCRYPT_ECDSA_P256_ALG_HANDLE, &mut h, 256, 0);
        if r != 0 {
            return Err(fail(r));
        }
        let k = Handle(h);
        let r = BCryptFinalizeKeyPair(k.0, 0);
        if r != 0 {
            return Err(fail(r));
        }
        let (mut private, mut n) = (vec![0; 104], 0);
        let r = BCryptExportKey(k.0, Default::default(), BCRYPT_ECCPRIVATE_BLOB, private.as_mut_ptr(), 104, &mut n, 0);
        if r != 0 || n != 104 {
            return Err(fail(r));
        }
        Ok(Key { public: public_of(&private)?, private })
    }
}

/// The public half; also makes sure a restored key is whole and its halves belong together.
#[cfg(any(feature = "dev", test))]
pub fn public_of(private: &[u8]) -> Result<[u8; 64], String> {
    let test = b"LomaStrap key check";
    let sig = sign(private, test)?;
    let public: [u8; 64] = private[8..72].try_into().map_err(|_| "This isn't a LomaStrap signing key.")?;
    if verify(&public, test, &sig) { Ok(public) } else { Err("This signing key is damaged.".into()) }
}

#[cfg(any(feature = "dev", test))]
pub fn sign(private: &[u8], msg: &[u8]) -> Result<[u8; 64], String> {
    if private.len() != 104 || private[..8] != head(BCRYPT_ECDSA_PRIVATE_P256_MAGIC) {
        return Err("This isn't a LomaStrap signing key.".into());
    }
    let k = import(BCRYPT_ECCPRIVATE_BLOB, private).ok_or("This signing key is damaged.")?;
    let (h, mut sig, mut n) = (sha256(msg), [0; 64], 0);
    let r = unsafe { BCryptSignHash(k.0, null_mut::<u8>() as _, h.as_ptr(), 32, sig.as_mut_ptr(), 64, &mut n, 0) };
    if r == 0 && n == 64 { Ok(sig) } else { Err(format!("Windows couldn't sign the update (error {r:#x}).")) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len() / 2).map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap()).collect()
    }

    #[test]
    fn known_hashes() {
        assert_eq!(sha256(b"")[..], hex("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"));
        assert_eq!(sha256(b"abc")[..], hex("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"));
        assert_eq!(sha256(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq")[..], hex("248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"));
    }

    /// RFC 6979, A.2.5: P-256 with SHA-256, message "sample".
    #[test]
    fn known_signature() {
        let public = hex("60FED4BA255A9D31C961EB74C6356D68C049B8923B61FA6CE669622E60F29FB67903FE1008B8BC99A41AE9E95628BC64F2F1B20C2D7E9F5177A3C294D4462299");
        let sig = hex("EFD48B2AACB6A8FD1140DD9CD45E81D69D2C877B56AAF991C34D0EA84EAF3716F7CB1C942D657C41D436C7A1B6E29F65F3E900DBB9AFF4064DC4AB2F843ACDA8");
        let p: [u8; 64] = public.clone().try_into().unwrap();
        assert!(verify(&p, b"sample", &sig) && !verify(&p, b"samplf", &sig));
        let d = hex("C9AFA9D845BA75166B5C215767B1D6934E50C3DB36E89B127B8A622B120F6721");
        let blob = [&head(BCRYPT_ECDSA_PRIVATE_P256_MAGIC)[..], &public, &d].concat();
        assert_eq!(public_of(&blob).unwrap(), p);
    }

    #[test]
    fn round_trip() {
        let (k, other) = (generate().unwrap(), generate().unwrap());
        let sig = sign(&k.private, b"hello").unwrap();
        assert!(verify(&k.public, b"hello", &sig));
        assert!(!verify(&k.public, b"hellp", &sig) && !verify(&k.public, b"", &sig) && !verify(&other.public, b"hello", &sig));
        for i in 0..64 {
            let mut bad = sig;
            bad[i] ^= 1;
            assert!(!verify(&k.public, b"hello", &bad));
            let mut bad = k.public;
            bad[i] ^= 1;
            assert!(!verify(&bad, b"hello", &sig));
        }
        assert!(!verify(&k.public, b"hello", &sig[..63]) && !verify(&k.public, b"hello", &[]) && !verify(&k.public, b"hello", &[0; 64]));
        assert!(!verify(&[0; 64], b"hello", &sig));
    }

    #[test]
    fn damaged_private_keys() {
        let (k, other) = (generate().unwrap(), generate().unwrap());
        assert!(public_of(&[]).is_err() && public_of(&k.private[..103]).is_err() && public_of(&[0; 104]).is_err());
        let mixed = [&k.private[..72], &other.private[72..]].concat();
        assert!(public_of(&mixed).is_err());
    }
}
