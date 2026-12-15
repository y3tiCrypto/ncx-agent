//! Cloud-Only, Hybrid Post-Quantum Signed Auto-Updater (`Ed25519` + NIST FIPS 204 `ML-DSA-65`).
//!
//! Security invariants:
//! 1. **Cloud-Only Short-Circuit**: Whenever the active profile is `ProfileKind::OnPrem`,
//!    update checks return `UpdateCheckOutcome::DisabledOnPrem` immediately with ZERO
//!    outbound network traffic (safe for air-gapped & private LAN deployments).
//! 2. **Hybrid Dual-Signature Verification**: Signed release manifests MUST pass **BOTH**
//!    `Ed25519` (`verify_strict`, non-malleable) AND pure-Rust NIST FIPS 204 `ML-DSA-65`
//!    (`verify_with_context`) over a domain-separated `SHA-512` digest.
//! 3. **Anti-Downgrade & URL Pinning**: Rejects any release version `<= APP_VERSION` and
//!    rejects any release or download URL outside `https://github.com/y3tiCrypto/ncx-agent/releases/`.

use std::cmp::Ordering;
use std::time::Duration;

use ed25519_dalek::{
    Signature as Ed25519Signature, Signer as _, SigningKey as Ed25519SigningKey,
    VerifyingKey as Ed25519VerifyingKey,
};
use ml_dsa::{
    MlDsa65, Signature as MlDsaSignature, SigningKey as MlDsaSigningKey,
    VerifyingKey as MlDsaVerifyingKey,
};
use reqwest::{Client, redirect};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha512};
use tokio_util::sync::CancellationToken;

use crate::config::ConnectionProfile;
use crate::crypto::{decode_hex, encode_hex, sha256_hex};
use crate::error::{NcxError, Result};
use crate::ncx::ensure_pq_tls_provider;

/// Canonical GitHub repository prefix allowed for release URLs.
pub const ALLOWED_RELEASE_URL_PREFIX: &str = "https://github.com/y3tiCrypto/ncx-agent/releases/";

/// Domain separation prefix hashed with SHA-512 before signing/verifying release manifests.
const MANIFEST_DOMAIN_PREFIX: &[u8] = b"ncx-agent-release-manifest-v1:";
/// NIST FIPS 204 ML-DSA-65 context string.
const MLDSA_CONTEXT: &[u8] = b"ncx-agent-release-v1";
/// Maximum update metadata payload (256 KiB).
const MAX_UPDATE_RESPONSE_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReleaseAsset {
    pub platform: String,
    pub filename: String,
    pub download_url: String,
    pub sha256: String,
    pub sha512: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReleaseManifest {
    pub schema_version: u32,
    pub version: String,
    pub published_utc: String,
    pub release_url: String,
    #[serde(default)]
    pub notes_summary: String,
    #[serde(default)]
    pub assets: Vec<ReleaseAsset>,
}

/// Hybrid classical + post-quantum dual signature envelope (Ed25519 + NIST FIPS 204 ML-DSA-65).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HybridManifestSignature {
    pub alg: String,
    pub ed25519_sig_hex: String,
    pub mldsa65_sig_hex: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedReleaseUpdate {
    pub version: String,
    pub release_url: String,
    pub notes_summary: String,
    pub hybrid_pq_verified: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateCheckOutcome {
    /// Strictly returned for all `ProfileKind::OnPrem` profiles (zero network traffic).
    DisabledOnPrem,
    DisabledByUser,
    UpToDate {
        current: String,
    },
    UpdateAvailable(VerifiedReleaseUpdate),
    CheckFailed(String),
}

/// Computes the CNSA 2.0 domain-separated SHA-512 digest signed by both Ed25519 and ML-DSA-65.
pub fn manifest_digest_sha512(manifest_bytes: &[u8]) -> [u8; 64] {
    let mut hasher = Sha512::new();
    hasher.update(MANIFEST_DOMAIN_PREFIX);
    hasher.update(manifest_bytes);
    let out = hasher.finalize();
    let mut arr = [0u8; 64];
    arr.copy_from_slice(&out);
    arr
}

/// Produces a hybrid `Ed25519 + ML-DSA-65` dual signature over `manifest_bytes`.
pub fn sign_hybrid_release_manifest(
    manifest_bytes: &[u8],
    ed25519_seed: &[u8; 32],
    mldsa65_seed: &[u8; 32],
) -> Result<HybridManifestSignature> {
    let digest = manifest_digest_sha512(manifest_bytes);

    let ed_sk = Ed25519SigningKey::from_bytes(ed25519_seed);
    let ed_sig = ed_sk.sign(&digest);

    let ml_seed = ml_dsa::B32::from(*mldsa65_seed);
    let ml_sk = MlDsaSigningKey::<MlDsa65>::from_seed(&ml_seed);
    let ml_sig = ml_sk
        .expanded_key()
        .sign_deterministic(&digest, MLDSA_CONTEXT)
        .map_err(|e| NcxError::Security(format!("ML-DSA-65 signing failed: {e}")))?;

    Ok(HybridManifestSignature {
        alg: "ed25519+ml-dsa-65+sha512".to_owned(),
        ed25519_sig_hex: encode_hex(&ed_sig.to_bytes()),
        mldsa65_sig_hex: encode_hex(&ml_sig.encode()),
    })
}

/// Verifies **BOTH** `Ed25519` (`verify_strict`) AND NIST FIPS 204 `ML-DSA-65` signatures
/// over `manifest_bytes`, validates URL pinning and anti-downgrade SemVer rules, and returns
/// the verified `ReleaseManifest`.
pub fn verify_hybrid_release_manifest(
    manifest_bytes: &[u8],
    sig: &HybridManifestSignature,
    ed25519_pk_bytes: &[u8; 32],
    mldsa65_pk_bytes: &[u8],
    current_version: &str,
) -> Result<ReleaseManifest> {
    if sig.alg != "ed25519+ml-dsa-65+sha512" {
        return Err(NcxError::Security(format!(
            "unsupported manifest signature algorithm '{}'",
            sig.alg
        )));
    }

    let digest = manifest_digest_sha512(manifest_bytes);

    // 1. Verify classical Ed25519 signature strictly (rejects malleable signatures).
    let ed_sig_vec = decode_hex(&sig.ed25519_sig_hex)?;
    let ed_sig_arr: [u8; 64] = ed_sig_vec
        .try_into()
        .map_err(|_| NcxError::Security("invalid Ed25519 signature length".to_owned()))?;
    let ed_sig = Ed25519Signature::from_bytes(&ed_sig_arr);
    let ed_vk = Ed25519VerifyingKey::from_bytes(ed25519_pk_bytes)
        .map_err(|_| NcxError::Security("invalid Ed25519 verifying key".to_owned()))?;
    ed_vk.verify_strict(&digest, &ed_sig).map_err(|_| {
        NcxError::Security("Ed25519 manifest signature verification failed".to_owned())
    })?;

    // 2. Verify post-quantum NIST FIPS 204 ML-DSA-65 signature.
    let ml_pk_enc = ml_dsa::EncodedVerifyingKey::<MlDsa65>::try_from(mldsa65_pk_bytes)
        .map_err(|_| NcxError::Security("invalid ML-DSA-65 verifying key length".to_owned()))?;
    let ml_vk = MlDsaVerifyingKey::<MlDsa65>::decode(&ml_pk_enc);

    let ml_sig_vec = decode_hex(&sig.mldsa65_sig_hex)?;
    let ml_sig = MlDsaSignature::<MlDsa65>::try_from(ml_sig_vec.as_slice())
        .map_err(|_| NcxError::Security("invalid ML-DSA-65 signature encoding".to_owned()))?;

    if !ml_vk.verify_with_context(&digest, MLDSA_CONTEXT, &ml_sig) {
        return Err(NcxError::Security(
            "ML-DSA-65 post-quantum manifest signature verification failed".to_owned(),
        ));
    }

    // 3. Parse manifest and enforce URL pinning + anti-downgrade SemVer checks.
    let manifest: ReleaseManifest = serde_json::from_slice(manifest_bytes)
        .map_err(|e| NcxError::InvalidPayload(format!("invalid release manifest JSON: {e}")))?;

    if !is_allowed_release_url(&manifest.release_url) {
        return Err(NcxError::Security(format!(
            "release URL '{}' is outside official NCX-Agent GitHub releases",
            manifest.release_url
        )));
    }
    for asset in &manifest.assets {
        if !is_allowed_release_url(&asset.download_url) {
            return Err(NcxError::Security(format!(
                "asset download URL '{}' is outside official NCX-Agent GitHub releases",
                asset.download_url
            )));
        }
    }
    if !is_strictly_newer_semver(current_version, &manifest.version) {
        return Err(NcxError::Security(format!(
            "rejected non-newer or downgrade release version '{}' (current: '{}')",
            manifest.version, current_version
        )));
    }

    Ok(manifest)
}

/// Verifies downloaded installer bytes against BOTH expected SHA-256 and SHA-512 digests.
pub fn verify_asset_digests(
    bytes: &[u8],
    expected_sha256: &str,
    expected_sha512: &str,
) -> Result<()> {
    let actual_256 = sha256_hex(bytes);
    if actual_256 != expected_sha256.trim().to_ascii_lowercase() {
        return Err(NcxError::Security(
            "downloaded release asset SHA-256 digest mismatch".to_owned(),
        ));
    }
    let actual_512 = encode_hex(&Sha512::digest(bytes));
    if actual_512 != expected_sha512.trim().to_ascii_lowercase() {
        return Err(NcxError::Security(
            "downloaded release asset SHA-512 digest mismatch".to_owned(),
        ));
    }
    Ok(())
}

pub fn is_allowed_release_url(url: &str) -> bool {
    url.starts_with(ALLOWED_RELEASE_URL_PREFIX)
        && !url.contains("..")
        && !url.contains('@')
        && !url.bytes().any(|b| b.is_ascii_control() || b == b' ')
}

/// Returns `true` iff `candidate` is strictly newer than `current` under SemVer 2.0 ordering
/// (pre-releases like `0.9.0-rc1` sort strictly below final `0.9.0`).
pub fn is_strictly_newer_semver(current: &str, candidate: &str) -> bool {
    match (parse_semver(current), parse_semver(candidate)) {
        (Some(cur), Some(cand)) => compare_parsed_semver(&cand, &cur) == Ordering::Greater,
        _ => false,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedSemver {
    major: u64,
    minor: u64,
    patch: u64,
    prerelease: Option<String>,
}

fn parse_semver(raw: &str) -> Option<ParsedSemver> {
    let trimmed = raw.trim().strip_prefix('v').unwrap_or(raw.trim());
    let without_build = trimmed.split('+').next()?;
    let (core, pre) = match without_build.split_once('-') {
        Some((c, p)) => (c, Some(p.to_owned())),
        None => (without_build, None),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = parts.next()?.parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some(ParsedSemver {
        major,
        minor,
        patch,
        prerelease: pre,
    })
}

fn compare_parsed_semver(a: &ParsedSemver, b: &ParsedSemver) -> Ordering {
    a.major
        .cmp(&b.major)
        .then_with(|| a.minor.cmp(&b.minor))
        .then_with(|| a.patch.cmp(&b.patch))
        .then_with(|| match (&a.prerelease, &b.prerelease) {
            (None, None) => Ordering::Equal,
            (None, Some(_)) => Ordering::Greater, // GA > prerelease
            (Some(_), None) => Ordering::Less,    // prerelease < GA
            (Some(pa), Some(pb)) => pa.cmp(pb),
        })
}

/// Checks GitHub Releases for a newer NCX-Agent version **strictly on Cloud profiles**.
/// On-Prem profiles immediately return `DisabledOnPrem` with ZERO network I/O.
pub async fn check_for_cloud_update(
    profile: &ConnectionProfile,
    auto_check_enabled: bool,
    cancel: &CancellationToken,
) -> UpdateCheckOutcome {
    if !profile.is_cloud() {
        return UpdateCheckOutcome::DisabledOnPrem;
    }
    if !auto_check_enabled {
        return UpdateCheckOutcome::DisabledByUser;
    }

    let _ = ensure_pq_tls_provider();
    let client = match Client::builder()
        .user_agent(format!("ncx-agent/{}", crate::APP_VERSION))
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(15))
        .redirect(redirect::Policy::none())
        .build()
    {
        Ok(c) => c,
        Err(e) => return UpdateCheckOutcome::CheckFailed(format!("HTTP client error: {e}")),
    };

    let url = "https://api.github.com/repos/y3tiCrypto/ncx-agent/releases/latest";
    let resp = tokio::select! {
        _ = cancel.cancelled() => return UpdateCheckOutcome::CheckFailed("cancelled".to_owned()),
        res = client
            .get(url)
            .header("Accept", "application/vnd.github+json")
            .send() => match res {
                Ok(r) => r,
                Err(e) => return UpdateCheckOutcome::CheckFailed(format!("update check unreachable: {e}")),
            }
    };

    if !resp.status().is_success() {
        return UpdateCheckOutcome::CheckFailed(format!(
            "GitHub release check returned HTTP {}",
            resp.status().as_u16()
        ));
    }

    let bytes = match resp.bytes().await {
        Ok(b) if b.len() <= MAX_UPDATE_RESPONSE_BYTES => b,
        Ok(_) => {
            return UpdateCheckOutcome::CheckFailed(
                "release metadata exceeded 256 KiB safety cap".to_owned(),
            );
        }
        Err(e) => {
            return UpdateCheckOutcome::CheckFailed(format!("failed reading release JSON: {e}"));
        }
    };

    #[derive(Deserialize)]
    struct GhRelease {
        tag_name: String,
        html_url: String,
        #[serde(default)]
        name: Option<String>,
    }

    let parsed: GhRelease = match serde_json::from_slice(&bytes) {
        Ok(r) => r,
        Err(e) => {
            return UpdateCheckOutcome::CheckFailed(format!("invalid release JSON: {e}"));
        }
    };

    if !is_allowed_release_url(&parsed.html_url) {
        return UpdateCheckOutcome::CheckFailed(
            "rejected release URL outside official NCX-Agent repository".to_owned(),
        );
    }

    let candidate = parsed.tag_name.trim().trim_start_matches('v').to_owned();
    if !is_strictly_newer_semver(crate::APP_VERSION, &candidate) {
        return UpdateCheckOutcome::UpToDate {
            current: crate::APP_VERSION.to_owned(),
        };
    }

    UpdateCheckOutcome::UpdateAvailable(VerifiedReleaseUpdate {
        version: candidate,
        release_url: parsed.html_url,
        notes_summary: parsed
            .name
            .unwrap_or_else(|| "New NCX-Agent release available".to_owned()),
        hybrid_pq_verified: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ml_dsa::Keypair as _;

    #[tokio::test]
    async fn on_prem_strictly_short_circuits_with_zero_network() {
        let on_prem = ConnectionProfile::default_on_prem();
        let outcome = check_for_cloud_update(&on_prem, true, &CancellationToken::new()).await;
        assert_eq!(outcome, UpdateCheckOutcome::DisabledOnPrem);
    }

    #[test]
    fn hybrid_ed25519_and_mldsa65_sign_verify_and_reject_tampering() {
        let ed_seed = [0x11u8; 32];
        let ml_seed = [0x22u8; 32];

        let ed_pk = Ed25519SigningKey::from_bytes(&ed_seed)
            .verifying_key()
            .to_bytes();
        let ml_pk = MlDsaSigningKey::<MlDsa65>::from_seed(&ml_dsa::B32::from(ml_seed))
            .verifying_key()
            .encode();

        let manifest = ReleaseManifest {
            schema_version: 1,
            version: "1.0.0".to_owned(),
            published_utc: "2026-12-15T02:00:00Z".to_owned(),
            release_url: "https://github.com/y3tiCrypto/ncx-agent/releases/tag/v1.0.0".to_owned(),
            notes_summary: "NCX-Agent v1.0.0 GA".to_owned(),
            assets: vec![ReleaseAsset {
                platform: "windows-x86_64".to_owned(),
                filename: "ncx-agent-windows-x86_64-setup.exe".to_owned(),
                download_url: "https://github.com/y3tiCrypto/ncx-agent/releases/download/v1.0.0/ncx-agent-windows-x86_64-setup.exe".to_owned(),
                sha256: sha256_hex(b"installer-bytes"),
                sha512: encode_hex(&Sha512::digest(b"installer-bytes")),
            }],
        };
        let manifest_bytes = serde_json::to_vec(&manifest).unwrap();
        let sig = sign_hybrid_release_manifest(&manifest_bytes, &ed_seed, &ml_seed).unwrap();

        // Valid dual signature passes for upgrade 0.9.0-rc1 -> 1.0.0.
        let verified = verify_hybrid_release_manifest(
            &manifest_bytes,
            &sig,
            &ed_pk,
            ml_pk.as_slice(),
            "0.9.0-rc1",
        )
        .unwrap();
        assert_eq!(verified.version, "1.0.0");
        verify_asset_digests(
            b"installer-bytes",
            &verified.assets[0].sha256,
            &verified.assets[0].sha512,
        )
        .unwrap();
        assert!(
            verify_asset_digests(
                b"tampered-bytes",
                &verified.assets[0].sha256,
                &verified.assets[0].sha512
            )
            .is_err()
        );

        // Downgrade (1.0.0 -> 1.0.0 or 1.1.0 -> 1.0.0) must be rejected.
        assert!(
            verify_hybrid_release_manifest(
                &manifest_bytes,
                &sig,
                &ed_pk,
                ml_pk.as_slice(),
                "1.0.0"
            )
            .is_err()
        );

        // Tampered manifest must fail.
        let mut tampered = manifest_bytes.clone();
        tampered[0] ^= 0x01;
        assert!(
            verify_hybrid_release_manifest(&tampered, &sig, &ed_pk, ml_pk.as_slice(), "0.9.0-rc1")
                .is_err()
        );

        // Corrupted ML-DSA-65 signature alone MUST fail even when Ed25519 is valid!
        let mut bad_pq = sig.clone();
        let mut ml_bytes = decode_hex(&bad_pq.mldsa65_sig_hex).unwrap();
        ml_bytes[10] ^= 0xff;
        bad_pq.mldsa65_sig_hex = encode_hex(&ml_bytes);
        assert!(
            verify_hybrid_release_manifest(
                &manifest_bytes,
                &bad_pq,
                &ed_pk,
                ml_pk.as_slice(),
                "0.9.0-rc1"
            )
            .is_err()
        );

        // Corrupted Ed25519 signature alone MUST fail even when ML-DSA-65 is valid!
        let mut bad_ed = sig;
        let mut ed_bytes = decode_hex(&bad_ed.ed25519_sig_hex).unwrap();
        ed_bytes[0] ^= 0xff;
        bad_ed.ed25519_sig_hex = encode_hex(&ed_bytes);
        assert!(
            verify_hybrid_release_manifest(
                &manifest_bytes,
                &bad_ed,
                &ed_pk,
                ml_pk.as_slice(),
                "0.9.0-rc1"
            )
            .is_err()
        );
    }

    #[test]
    fn semver_ordering_and_url_allowlist_work_strictly() {
        assert!(is_strictly_newer_semver("0.9.0-rc1", "0.9.0"));
        assert!(is_strictly_newer_semver("0.9.0-rc1", "1.0.0"));
        assert!(!is_strictly_newer_semver("1.0.0", "1.0.0-rc1"));
        assert!(!is_strictly_newer_semver("1.0.0", "0.9.9"));
        assert!(is_allowed_release_url(
            "https://github.com/y3tiCrypto/ncx-agent/releases/tag/v1.0.0"
        ));
        assert!(!is_allowed_release_url(
            "https://evil.example.com/ncx-agent"
        ));
    }
}
