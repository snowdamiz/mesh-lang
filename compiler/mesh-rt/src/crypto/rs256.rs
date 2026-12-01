//! RSASSA-PKCS1-v1_5 with SHA-256 (RFC 8017; RS256 in RFC 7518).
//!
//! Verification uses the existing ring provider on every target. As for
//! BR1, signing uses AWS-LC on Linux and macOS, where provider-owned private
//! allocations are cleansed on free. There is no alternate padding or
//! target-dependent algorithm fallback. This module operates on bytes,
//! not tokens, headers, or application claims.

use pkcs1::RsaPublicKey;
use ring::signature::{RsaPublicKeyComponents, RSA_PKCS1_2048_8192_SHA256};
use spki::{
    der::{asn1::AnyRef, Decode},
    ObjectIdentifier, SubjectPublicKeyInfoRef,
};
#[cfg(any(feature = "fuzzing", target_os = "linux", target_os = "macos"))]
use zeroize::Zeroizing;

use super::{failure, CryptoFailure};
use crate::secret::CryptoErrorTag;

pub(crate) const MAX_PEM_BYTES: usize = 8 * 1024;
pub(crate) const MAX_SIGNATURE_BYTES: usize = 512;
const MIN_MODULUS_BITS: usize = 2048;
const MAX_MODULUS_BITS: usize = 4096;
const MAX_PUBLIC_EXPONENT: u64 = (1 << 33) - 1;
const RSA_ENCRYPTION: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.1.1");

#[cfg(any(feature = "fuzzing", target_os = "linux", target_os = "macos"))]
fn invalid_key() -> CryptoFailure {
    failure(CryptoErrorTag::InvalidKey, 0, 0)
}

fn invalid_public_key() -> CryptoFailure {
    failure(CryptoErrorTag::InvalidPublicKey, 0, 0)
}

/// Keep decoded private DER in a zeroizing caller-owned buffer even on
/// decoder failure. In particular, do not use decode_vec for private PEM.
fn decode_pem<'i, 'o>(
    pem: &'i [u8],
    output: &'o mut [u8],
    invalid: CryptoFailure,
) -> Result<(&'i str, &'o [u8]), CryptoFailure> {
    if pem.len() > MAX_PEM_BYTES {
        return Err(failure(
            CryptoErrorTag::InvalidLength,
            MAX_PEM_BYTES as i64,
            i64::try_from(pem.len()).unwrap_or(i64::MAX),
        ));
    }
    pem_rfc7468::decode(pem.trim_ascii(), output).map_err(|_| invalid)
}

/// Strictly parse the historical PKCS#1 and rsaEncryption SPKI public
/// encodings. The caller owns the scratch buffer; no borrowed DER escapes.
fn public_key<'o>(
    pem: &[u8],
    output: &'o mut [u8],
) -> Result<RsaPublicKeyComponents<&'o [u8]>, CryptoFailure> {
    let (label, der) = decode_pem(pem, output, invalid_public_key())?;
    let pkcs1 = match label {
        "RSA PUBLIC KEY" => der,
        "PUBLIC KEY" => {
            let spki = SubjectPublicKeyInfoRef::from_der(der).map_err(|_| invalid_public_key())?;
            if spki.algorithm.oid != RSA_ENCRYPTION
                || !matches!(spki.algorithm.parameters, None | Some(AnyRef::NULL))
            {
                return Err(invalid_public_key());
            }
            spki.subject_public_key
                .as_bytes()
                .ok_or_else(invalid_public_key)?
        }
        _ => return Err(invalid_public_key()),
    };
    let key = RsaPublicKey::from_der(pkcs1).map_err(|_| invalid_public_key())?;
    let n = key.modulus.as_bytes();
    let e = key.public_exponent.as_bytes();
    // ring's minimum modulus is rounded to a byte boundary. Enforce a
    // genuine 2048-bit minimum and the historical 4096-bit maximum.
    let modulus_bits = n
        .first()
        .map(|first| n.len() * 8 - first.leading_zeros() as usize)
        .unwrap_or(0);
    if !(MIN_MODULUS_BITS..=MAX_MODULUS_BITS).contains(&modulus_bits)
        || n.last().is_none_or(|last| last & 1 == 0)
        || e.len() > 5
    {
        return Err(invalid_public_key());
    }
    let exponent = e
        .iter()
        .fold(0u64, |value, byte| (value << 8) | u64::from(*byte));
    if !(3..=MAX_PUBLIC_EXPONENT).contains(&exponent) || exponent & 1 == 0 {
        return Err(invalid_public_key());
    }
    Ok(RsaPublicKeyComponents { n, e })
}

/// Well-formed public key, exact-size signature: a failed verification is
/// Ok(false). Malformed keys and signature lengths have typed errors.
pub(crate) fn verify(pem: &[u8], message: &[u8], signature: &[u8]) -> Result<bool, CryptoFailure> {
    let mut der = [0u8; MAX_PEM_BYTES];
    let key = public_key(pem, &mut der)?;
    if signature.len() != key.n.len() {
        return Err(failure(
            CryptoErrorTag::InvalidSignature,
            key.n.len() as i64,
            i64::try_from(signature.len()).unwrap_or(i64::MAX),
        ));
    }
    Ok(key
        .verify(&RSA_PKCS1_2048_8192_SHA256, message, signature)
        .is_ok())
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod signer {
    use aws_lc_sys as lc;

    use super::*;

    fn internal() -> CryptoFailure {
        failure(CryptoErrorTag::InternalFailure, 0, 0)
    }

    /// Empty the thread-local provider error queue on every exit without
    /// returning provider diagnostics or key material to the caller.
    struct ClearErrors;
    impl Drop for ClearErrors {
        fn drop(&mut self) {
            unsafe { lc::ERR_clear_error() };
        }
    }

    /// AWS-LC frees its private bignums via cleansing OPENSSL_free, the
    /// same ownership pattern used by Mesh's existing BR1 signer.
    struct Rsa(*mut lc::RSA);
    impl Drop for Rsa {
        fn drop(&mut self) {
            unsafe { lc::RSA_free(self.0) };
        }
    }

    struct Pkey(*mut lc::EVP_PKEY);
    impl Drop for Pkey {
        fn drop(&mut self) {
            unsafe { lc::EVP_PKEY_free(self.0) };
        }
    }

    fn parse_private_key(label: &str, der: &[u8]) -> Result<Rsa, CryptoFailure> {
        unsafe {
            let mut input = std::mem::zeroed::<lc::CBS>();
            lc::CBS_init(&mut input, der.as_ptr(), der.len());
            let raw = match label {
                "RSA PRIVATE KEY" => lc::RSA_parse_private_key(&mut input),
                "PRIVATE KEY" => {
                    let pkey = lc::EVP_parse_private_key(&mut input);
                    if pkey.is_null() {
                        return Err(invalid_key());
                    }
                    let pkey = Pkey(pkey);
                    if lc::EVP_PKEY_id(pkey.0) != lc::EVP_PKEY_RSA {
                        return Err(invalid_key());
                    }
                    lc::EVP_PKEY_get1_RSA(pkey.0)
                }
                _ => return Err(invalid_key()),
            };
            if raw.is_null() {
                return Err(invalid_key());
            }
            let rsa = Rsa(raw);
            let exponent = lc::RSA_get0_e(rsa.0);
            let modulus = lc::RSA_get0_n(rsa.0);
            if lc::CBS_len(&input) != 0
                || exponent.is_null()
                || modulus.is_null()
                || lc::RSA_get0_d(rsa.0).is_null()
                || !(MIN_MODULUS_BITS..=MAX_MODULUS_BITS).contains(&(lc::RSA_bits(rsa.0) as usize))
                || lc::BN_is_negative(modulus) != 0
                || lc::BN_is_odd(modulus) != 1
                || lc::BN_is_negative(exponent) != 0
                || lc::BN_is_odd(exponent) != 1
                || lc::BN_num_bits(exponent) > 33
                || lc::BN_get_word(exponent) < 65_537
                || lc::RSA_flags(rsa.0) & lc::RSA_FLAG_NO_BLINDING != 0
                || lc::RSA_check_key(rsa.0) != 1
            {
                return Err(invalid_key());
            }
            Ok(rsa)
        }
    }

    #[cfg(feature = "fuzzing")]
    pub(super) fn fuzz_parse_private(pem: &[u8]) {
        let _clear_errors = ClearErrors;
        let mut der = Zeroizing::new([0; MAX_PEM_BYTES]);
        if let Ok((label, decoded)) = decode_pem(pem, &mut der[..], invalid_key()) {
            let _ = parse_private_key(label, decoded);
        }
    }

    pub(super) fn sign(pem: &[u8], message: &[u8]) -> Result<Vec<u8>, CryptoFailure> {
        let _clear_errors = ClearErrors;
        let mut der = Zeroizing::new([0u8; MAX_PEM_BYTES]);
        let (label, decoded) = decode_pem(pem, &mut der[..], invalid_key())?;
        let rsa = parse_private_key(label, decoded)?;
        drop(der);

        // The provider constructs DigestInfo and the PKCS#1 v1.5 padding.
        // The public API takes an ordinary message, never a raw RSA element
        // or externally supplied digest.
        let digest = ring::digest::digest(&ring::digest::SHA256, message);
        let bytes = unsafe { lc::RSA_size(rsa.0) as usize };
        if !(MIN_MODULUS_BITS / 8..=MAX_SIGNATURE_BYTES).contains(&bytes) {
            return Err(internal());
        }
        let mut signature = vec![0; bytes];
        let mut length = 0;
        let signed = unsafe {
            lc::RSA_sign(
                lc::NID_sha256,
                digest.as_ref().as_ptr(),
                digest.as_ref().len(),
                signature.as_mut_ptr(),
                &mut length,
                rsa.0,
            )
        };
        if signed != 1 || length as usize != bytes {
            return Err(internal());
        }
        // Before release, verify the ordinary signature using the independent
        // existing verifier and the public components of this same key.
        let mut n = vec![0; bytes];
        let mut e = [0u8; 5];
        unsafe {
            if lc::BN_bn2bin_padded(n.as_mut_ptr(), n.len(), lc::RSA_get0_n(rsa.0)) != 1
                || lc::BN_bn2bin_padded(e.as_mut_ptr(), e.len(), lc::RSA_get0_e(rsa.0)) != 1
            {
                return Err(internal());
            }
        }
        let first = e.iter().position(|byte| *byte != 0).ok_or_else(internal)?;
        RsaPublicKeyComponents {
            n: &n[..],
            e: &e[first..],
        }
        .verify(&RSA_PKCS1_2048_8192_SHA256, message, &signature)
        .map_err(|_| internal())?;
        Ok(signature)
    }
}

pub(crate) fn sign(pem: &[u8], message: &[u8]) -> Result<Vec<u8>, CryptoFailure> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        signer::sign(pem, message)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = (pem, message);
        Err(failure(CryptoErrorTag::UnsupportedTarget, 0, 0))
    }
}

/// Exercise bounded encoding/parser boundaries only, with arbitrary bytes.
#[cfg(feature = "fuzzing")]
pub(crate) fn fuzz_boundaries(input: &[u8]) {
    let mut scratch = [0; MAX_PEM_BYTES];
    let _ = public_key(input, &mut scratch);
    let _ = verify(input, input, input);
    // Keep the PEM BEGIN marker reachable by the fuzzer; selecting on
    // the first byte would exclude otherwise valid RFC 7468 documents.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    signer::fuzz_parse_private(input);
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let mut private_scratch = Zeroizing::new([0; MAX_PEM_BYTES]);
        let _ = decode_pem(input, &mut private_scratch[..], invalid_key());
    }
}
