use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Nonce};
use hkdf::Hkdf;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256, Sha512};
use zeroize::Zeroizing;

use crate::error::{NcxError, Result};
use crate::vault::{SecretString, SecretVault};

/// Vault account identifier storing the 256-bit local at-rest master encryption key.
pub const LOCAL_MASTER_KEY_VAULT_ACCOUNT: &str = "local:master_key_v1";

/// Current crypto-agile local envelope version.
pub const ENVELOPE_VERSION_V1: u32 = 1;
/// CNSA 2.0 HKDF-SHA-512 key derivation + 256-bit ChaCha20-Poly1305 AEAD (128-bit PQ security margin).
pub const ENVELOPE_ALG_V1: &str = "hkdf-sha512+chacha20poly1305";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EncryptedEnvelope {
    pub ncx_encrypted: bool,
    pub v: u32,
    pub alg: String,
    pub salt_hex: String,
    pub nonce_hex: String,
    pub ciphertext_hex: String,
}

/// Computes lowercase hex SHA-256 digest of `data` (used for TLS certificate pinning and integrity).
pub fn sha256_hex(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    encode_hex(&digest)
}

/// Normalizes and validates an optional SHA-256 certificate pin (`sha256:<64 hex>` or `<64 hex>`).
pub fn normalize_sha256_pin(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix("sha256:")
        .or_else(|| trimmed.strip_prefix("SHA256:"))
        .unwrap_or(trimmed)
        .replace(':', "")
        .to_ascii_lowercase();
    if stripped.len() != 64 || !stripped.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(NcxError::Config(
            "TLS SHA-256 pin must be 64 hexadecimal characters (optionally prefixed with sha256:)"
                .to_owned(),
        ));
    }
    Ok(stripped)
}

/// Retrieves (or CSPRNG-generates and saves) the 256-bit local master key in the OS Credential Vault.
pub fn get_or_create_local_master_key(vault: &dyn SecretVault) -> Result<Zeroizing<[u8; 32]>> {
    if let Some(existing) = vault.get_secret(LOCAL_MASTER_KEY_VAULT_ACCOUNT)? {
        let decoded = decode_hex(existing.expose_secret().trim())?;
        if decoded.len() == 32 {
            let mut key = Zeroizing::new([0u8; 32]);
            key.copy_from_slice(&decoded);
            return Ok(key);
        }
        return Err(NcxError::Vault(
            "stored local master encryption key has invalid length".to_owned(),
        ));
    }

    let mut key = Zeroizing::new([0u8; 32]);
    getrandom::fill(&mut *key)
        .map_err(|e| NcxError::Vault(format!("OS CSPRNG failed generating master key: {e}")))?;
    let encoded = SecretString::new(encode_hex(&*key));
    vault.set_secret(LOCAL_MASTER_KEY_VAULT_ACCOUNT, &encoded)?;
    Ok(key)
}

/// Fetches the existing 256-bit local master key if present in the OS Credential Vault.
pub fn try_get_local_master_key(vault: &dyn SecretVault) -> Result<Option<Zeroizing<[u8; 32]>>> {
    let Some(existing) = vault.get_secret(LOCAL_MASTER_KEY_VAULT_ACCOUNT)? else {
        return Ok(None);
    };
    let decoded = decode_hex(existing.expose_secret().trim())?;
    if decoded.len() != 32 {
        return Err(NcxError::Vault(
            "stored local master encryption key has invalid length".to_owned(),
        ));
    }
    let mut key = Zeroizing::new([0u8; 32]);
    key.copy_from_slice(&decoded);
    Ok(Some(key))
}

/// Encrypts `plaintext` with a per-file HKDF-SHA-512 subkey and ChaCha20-Poly1305 AEAD,
/// binding `context_label` as Associated Authenticated Data (AAD) to prevent file swap attacks.
pub fn encrypt_envelope(
    master_key: &[u8; 32],
    context_label: &str,
    plaintext: &[u8],
) -> Result<EncryptedEnvelope> {
    let mut salt = [0u8; 32];
    let mut nonce_bytes = [0u8; 12];
    getrandom::fill(&mut salt)
        .map_err(|e| NcxError::Storage(format!("CSPRNG salt failure: {e}")))?;
    getrandom::fill(&mut nonce_bytes)
        .map_err(|e| NcxError::Storage(format!("CSPRNG nonce failure: {e}")))?;

    let subkey = derive_subkey(master_key, &salt, context_label)?;
    let cipher = ChaCha20Poly1305::new_from_slice(&*subkey)
        .map_err(|_| NcxError::Storage("failed initializing ChaCha20-Poly1305".to_owned()))?;
    let nonce = Nonce::from(nonce_bytes);
    let aad = format!("ncx-agent:v1:{context_label}");
    let ciphertext = cipher
        .encrypt(
            &nonce,
            Payload {
                msg: plaintext,
                aad: aad.as_bytes(),
            },
        )
        .map_err(|_| NcxError::Storage("local at-rest encryption failed".to_owned()))?;

    Ok(EncryptedEnvelope {
        ncx_encrypted: true,
        v: ENVELOPE_VERSION_V1,
        alg: ENVELOPE_ALG_V1.to_owned(),
        salt_hex: encode_hex(&salt),
        nonce_hex: encode_hex(&nonce_bytes),
        ciphertext_hex: encode_hex(&ciphertext),
    })
}

/// Decrypts an `EncryptedEnvelope` verifying its AEAD tag and AAD context binding.
pub fn decrypt_envelope(
    master_key: &[u8; 32],
    context_label: &str,
    envelope: &EncryptedEnvelope,
) -> Result<Vec<u8>> {
    if !envelope.ncx_encrypted || envelope.v != ENVELOPE_VERSION_V1 {
        return Err(NcxError::Storage(format!(
            "unsupported encrypted envelope version {}",
            envelope.v
        )));
    }
    if envelope.alg != ENVELOPE_ALG_V1 {
        return Err(NcxError::Storage(format!(
            "unsupported encryption algorithm '{}'",
            envelope.alg
        )));
    }

    let salt = decode_hex(&envelope.salt_hex)?;
    let nonce_vec = decode_hex(&envelope.nonce_hex)?;
    let ciphertext = decode_hex(&envelope.ciphertext_hex)?;
    if salt.len() != 32 || nonce_vec.len() != 12 {
        return Err(NcxError::Storage(
            "corrupt encrypted envelope salt or nonce length".to_owned(),
        ));
    }
    let mut nonce_arr = [0u8; 12];
    nonce_arr.copy_from_slice(&nonce_vec);

    let subkey = derive_subkey(master_key, &salt, context_label)?;
    let cipher = ChaCha20Poly1305::new_from_slice(&*subkey)
        .map_err(|_| NcxError::Storage("failed initializing ChaCha20-Poly1305".to_owned()))?;
    let nonce = Nonce::from(nonce_arr);
    let aad = format!("ncx-agent:v1:{context_label}");
    cipher
        .decrypt(
            &nonce,
            Payload {
                msg: &ciphertext,
                aad: aad.as_bytes(),
            },
        )
        .map_err(|_| {
            NcxError::Security(
                "failed to decrypt local encrypted conversation (wrong OS vault key or tampered file)"
                    .to_owned(),
            )
        })
}

fn derive_subkey(
    master_key: &[u8; 32],
    salt: &[u8],
    context_label: &str,
) -> Result<Zeroizing<[u8; 32]>> {
    let hk = Hkdf::<Sha512>::new(Some(salt), master_key);
    let info = format!("ncx-agent:at-rest:v1:{context_label}");
    let mut okm = Zeroizing::new([0u8; 32]);
    hk.expand(info.as_bytes(), &mut *okm)
        .map_err(|_| NcxError::Storage("HKDF-SHA-512 key expansion failed".to_owned()))?;
    Ok(okm)
}

pub fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

pub fn decode_hex(s: &str) -> Result<Vec<u8>> {
    let bytes = s.as_bytes();
    if !bytes.len().is_multiple_of(2) {
        return Err(NcxError::Storage(
            "invalid odd-length hex string".to_owned(),
        ));
    }
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for chunk in bytes.as_chunks::<2>().0 {
        let hi = hex_nibble(chunk[0])?;
        let lo = hex_nibble(chunk[1])?;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

fn hex_nibble(b: u8) -> Result<u8> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        b'A'..=b'F' => Ok(b - b'A' + 10),
        _ => Err(NcxError::Storage(
            "invalid hexadecimal character".to_owned(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::InMemoryVault;

    #[test]
    fn encrypts_decrypts_and_rejects_tampering_or_context_swap() {
        let vault = InMemoryVault::new();
        let master = get_or_create_local_master_key(&vault).unwrap();
        let master_again = get_or_create_local_master_key(&vault).unwrap();
        assert_eq!(&*master, &*master_again);

        let plaintext = br#"{"title":"Confidential NCX Chat"}"#;
        let mut env = encrypt_envelope(&master, "conversation:abc", plaintext).unwrap();
        assert_eq!(env.v, ENVELOPE_VERSION_V1);
        assert_eq!(env.alg, ENVELOPE_ALG_V1);

        let decrypted = decrypt_envelope(&master, "conversation:abc", &env).unwrap();
        assert_eq!(decrypted, plaintext);

        // Wrong context AAD must fail (prevents cross-file ciphertext swapping).
        assert!(decrypt_envelope(&master, "conversation:other", &env).is_err());

        // Wrong master key must fail.
        let wrong_key = [7u8; 32];
        assert!(decrypt_envelope(&wrong_key, "conversation:abc", &env).is_err());

        // Tampered ciphertext must fail AEAD authentication.
        let mut ct_bytes = decode_hex(&env.ciphertext_hex).unwrap();
        ct_bytes[0] ^= 0xff;
        env.ciphertext_hex = encode_hex(&ct_bytes);
        assert!(decrypt_envelope(&master, "conversation:abc", &env).is_err());
    }

    #[test]
    fn normalizes_valid_and_rejects_invalid_tls_pins() {
        let raw = "SHA256:AA:BB:cc:dd:00:11:22:33:44:55:66:77:88:99:aa:bb:cc:dd:ee:ff:00:11:22:33:44:55:66:77:88:99:aa:bb";
        let norm = normalize_sha256_pin(raw).unwrap();
        assert_eq!(norm.len(), 64);
        assert!(normalize_sha256_pin("not-a-pin").is_err());
    }
}
