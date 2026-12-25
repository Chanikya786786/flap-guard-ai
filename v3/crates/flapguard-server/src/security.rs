use std::collections::HashMap;
use std::fs;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use argon2::{Algorithm, Argon2, Params, Version};
use axum::http::{HeaderName, HeaderValue, Method, header};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tower_http::cors::{AllowOrigin, CorsLayer};
use zeroize::Zeroizing;

const CLOCK_SKEW_SECS: u64 = 30;
const MAX_REVOKED_JTIS: usize = 50_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthError {
    MissingBearerToken,
    MalformedJwt,
    UnsupportedAlgorithm(String),
    UnknownKeyId,
    InvalidSignature,
    InvalidIssuer,
    InvalidAudience,
    MissingSubject,
    TokenExpired,
    TokenNotYetValid,
    TokenRevoked,
    InsufficientScope { required: &'static [&'static str] },
}

impl AuthError {
    pub fn label(&self) -> &'static str {
        match self {
            Self::MissingBearerToken => "missing_bearer_token",
            Self::MalformedJwt => "malformed_jwt",
            Self::UnsupportedAlgorithm(_) => "unsupported_algorithm",
            Self::UnknownKeyId => "unknown_key_id",
            Self::InvalidSignature => "invalid_signature",
            Self::InvalidIssuer => "invalid_issuer",
            Self::InvalidAudience => "invalid_audience",
            Self::MissingSubject => "missing_subject",
            Self::TokenExpired => "token_expired",
            Self::TokenNotYetValid => "token_not_yet_valid",
            Self::TokenRevoked => "token_revoked",
            Self::InsufficientScope { .. } => "insufficient_scope",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthenticatedClinician {
    pub subject: String,
    pub scopes: Vec<String>,
    pub jti: Option<String>,
}

impl AuthenticatedClinician {
    pub fn has_any_scope(&self, required: &[&str]) -> bool {
        if required.is_empty() {
            return true;
        }
        self.scopes
            .iter()
            .any(|s| s == "user/*.crus" || s == "system/*.crus" || required.contains(&s.as_str()))
    }
}

#[derive(Debug, Deserialize)]
struct JwtHeader {
    alg: String,
    #[serde(default)]
    kid: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum AudienceClaim {
    Single(String),
    Multiple(Vec<String>),
}

impl AudienceClaim {
    fn contains(&self, expected: &str) -> bool {
        match self {
            Self::Single(s) => s == expected,
            Self::Multiple(list) => list.iter().any(|s| s == expected),
        }
    }
}

#[derive(Debug, Deserialize)]
struct SmartJwtClaims {
    iss: String,
    sub: String,
    aud: AudienceClaim,
    exp: u64,
    #[serde(default)]
    nbf: Option<u64>,
    #[serde(default)]
    jti: Option<String>,
    #[serde(default)]
    scope: String,
}

#[derive(Debug, Deserialize)]
struct JwksDocument {
    keys: Vec<JwkEntry>,
}

#[derive(Debug, Deserialize)]
struct JwkEntry {
    kty: String,
    #[serde(default)]
    crv: Option<String>,
    #[serde(default)]
    kid: Option<String>,
    #[serde(default)]
    x: Option<String>,
}

/// Pure-Rust RFC 8037 EdDSA (Ed25519) SMART on FHIR v2.2 JWT verifier supporting
/// multi-`kid` overlapping key rotation and `jti` token revocation.
#[derive(Debug)]
pub struct SmartJwtVerifier {
    keys: HashMap<String, VerifyingKey>,
    expected_issuer: String,
    expected_audience: String,
    revoked_jtis: Mutex<HashMap<String, u64>>,
}

impl SmartJwtVerifier {
    pub fn from_ed25519_bytes(
        key_bytes: [u8; 32],
        key_id: impl Into<String>,
        expected_issuer: impl Into<String>,
        expected_audience: impl Into<String>,
    ) -> Result<Self, String> {
        let verifying_key = VerifyingKey::from_bytes(&key_bytes)
            .map_err(|e| format!("Invalid Ed25519 verifying key: {e}"))?;
        let mut keys = HashMap::new();
        keys.insert(key_id.into(), verifying_key);
        Ok(Self {
            keys,
            expected_issuer: expected_issuer.into(),
            expected_audience: expected_audience.into(),
            revoked_jtis: Mutex::new(HashMap::new()),
        })
    }

    /// Parses an RFC 7517 / RFC 8037 JWKS document containing one or more Ed25519 OKP keys.
    pub fn from_jwks_json(
        jwks_json: &str,
        expected_issuer: impl Into<String>,
        expected_audience: impl Into<String>,
    ) -> Result<Self, String> {
        let doc: JwksDocument =
            serde_json::from_str(jwks_json).map_err(|e| format!("Invalid JWKS JSON: {e}"))?;
        let mut keys = HashMap::new();
        for entry in doc.keys {
            if entry.kty != "OKP" || entry.crv.as_deref() != Some("Ed25519") {
                continue;
            }
            let Some(kid) = entry.kid.filter(|k| !k.trim().is_empty()) else {
                continue;
            };
            let Some(x_b64) = entry.x else {
                continue;
            };
            let raw = URL_SAFE_NO_PAD
                .decode(x_b64.trim())
                .map_err(|e| format!("Invalid JWKS key '{kid}' base64url: {e}"))?;
            let arr: [u8; 32] = raw
                .try_into()
                .map_err(|_| format!("JWKS key '{kid}' must be 32 bytes"))?;
            let vk = VerifyingKey::from_bytes(&arr)
                .map_err(|e| format!("Invalid Ed25519 point in JWKS key '{kid}': {e}"))?;
            keys.insert(kid, vk);
        }
        if keys.is_empty() {
            return Err("JWKS document contained zero usable Ed25519 OKP keys".to_owned());
        }
        Ok(Self {
            keys,
            expected_issuer: expected_issuer.into(),
            expected_audience: expected_audience.into(),
            revoked_jtis: Mutex::new(HashMap::new()),
        })
    }

    pub fn from_hex(
        pub_hex: &str,
        key_id: impl Into<String>,
        expected_issuer: impl Into<String>,
        expected_audience: impl Into<String>,
    ) -> Result<Self, String> {
        let decoded = hex::decode(pub_hex.trim())
            .map_err(|e| format!("Invalid hex in Ed25519 public key: {e}"))?;
        let arr: [u8; 32] = decoded
            .try_into()
            .map_err(|_| "Ed25519 public key must be exactly 32 bytes".to_owned())?;
        Self::from_ed25519_bytes(arr, key_id, expected_issuer, expected_audience)
    }

    pub fn from_b64u(
        pub_b64u: &str,
        key_id: impl Into<String>,
        expected_issuer: impl Into<String>,
        expected_audience: impl Into<String>,
    ) -> Result<Self, String> {
        let decoded = URL_SAFE_NO_PAD
            .decode(pub_b64u.trim())
            .map_err(|e| format!("Invalid base64url in Ed25519 public key: {e}"))?;
        let arr: [u8; 32] = decoded
            .try_into()
            .map_err(|_| "Ed25519 public key must be exactly 32 bytes".to_owned())?;
        Self::from_ed25519_bytes(arr, key_id, expected_issuer, expected_audience)
    }

    /// Revokes a specific JWT ID (`jti`) until `expires_epoch_secs` (pruning expired entries).
    pub fn revoke_jti(&self, jti: impl Into<String>, expires_epoch_secs: u64) {
        let now = current_epoch_secs();
        if let Ok(mut guard) = self.revoked_jtis.lock() {
            guard.retain(|_, exp| *exp > now);
            if guard.len() < MAX_REVOKED_JTIS {
                guard.insert(jti.into(), expires_epoch_secs);
            }
        }
    }

    pub fn jwks(&self) -> Vec<Value> {
        let mut entries: Vec<(&String, &VerifyingKey)> = self.keys.iter().collect();
        entries.sort_by(|a, b| a.0.cmp(b.0));
        entries
            .into_iter()
            .map(|(kid, vk)| ed25519_to_jwk(&vk.to_bytes(), kid))
            .collect()
    }

    pub fn verify_token(
        &self,
        token: &str,
        now_epoch_secs: u64,
    ) -> Result<AuthenticatedClinician, AuthError> {
        let mut parts = token.split('.');
        let (Some(header_b64), Some(payload_b64), Some(sig_b64), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(AuthError::MalformedJwt);
        };

        let header_bytes = URL_SAFE_NO_PAD
            .decode(header_b64)
            .map_err(|_| AuthError::MalformedJwt)?;
        let header: JwtHeader =
            serde_json::from_slice(&header_bytes).map_err(|_| AuthError::MalformedJwt)?;
        if header.alg != "EdDSA" {
            return Err(AuthError::UnsupportedAlgorithm(header.alg));
        }

        let verifying_key = match header.kid.as_deref() {
            Some(kid) => self.keys.get(kid).ok_or(AuthError::UnknownKeyId)?,
            None if self.keys.len() == 1 => {
                self.keys.values().next().ok_or(AuthError::UnknownKeyId)?
            }
            None => return Err(AuthError::UnknownKeyId),
        };

        let sig_bytes = URL_SAFE_NO_PAD
            .decode(sig_b64)
            .map_err(|_| AuthError::InvalidSignature)?;
        let sig =
            Signature::try_from(sig_bytes.as_slice()).map_err(|_| AuthError::InvalidSignature)?;
        let signing_input = format!("{header_b64}.{payload_b64}");
        verifying_key
            .verify_strict(signing_input.as_bytes(), &sig)
            .map_err(|_| AuthError::InvalidSignature)?;

        let payload_bytes = URL_SAFE_NO_PAD
            .decode(payload_b64)
            .map_err(|_| AuthError::MalformedJwt)?;
        let claims: SmartJwtClaims =
            serde_json::from_slice(&payload_bytes).map_err(|_| AuthError::MalformedJwt)?;

        if claims.iss != self.expected_issuer {
            return Err(AuthError::InvalidIssuer);
        }
        if !claims.aud.contains(&self.expected_audience) {
            return Err(AuthError::InvalidAudience);
        }
        if claims.sub.trim().is_empty() {
            return Err(AuthError::MissingSubject);
        }
        if claims.exp.saturating_add(CLOCK_SKEW_SECS) <= now_epoch_secs {
            return Err(AuthError::TokenExpired);
        }
        if let Some(nbf) = claims.nbf
            && nbf > now_epoch_secs.saturating_add(CLOCK_SKEW_SECS)
        {
            return Err(AuthError::TokenNotYetValid);
        }
        if let Some(ref jti) = claims.jti
            && let Ok(guard) = self.revoked_jtis.lock()
            && guard.contains_key(jti)
        {
            return Err(AuthError::TokenRevoked);
        }

        let scopes: Vec<String> = claims
            .scope
            .split_whitespace()
            .map(ToOwned::to_owned)
            .collect();

        Ok(AuthenticatedClinician {
            subject: claims.sub,
            scopes,
            jti: claims.jti,
        })
    }
}

#[derive(Debug, Clone)]
pub enum AuthPolicy {
    /// Loopback-only local development mode. Never permitted on non-loopback LAN interfaces.
    LocalDevLoopbackOnly,
    /// Hospital LAN production mode enforcing SMART on FHIR v2.2 EdDSA JWT signatures & scopes.
    StrictSmartJwt(Arc<SmartJwtVerifier>),
}

impl AuthPolicy {
    pub fn mode_label(&self) -> &'static str {
        match self {
            Self::LocalDevLoopbackOnly => "local-dev-loopback",
            Self::StrictSmartJwt(_) => "strict-smart-eddsa-jwt",
        }
    }
}

/// OWASP-exceeding RFC 9106 Argon2id parameters: 64 MiB RAM, 3 iterations, 1 lane, 32-byte KEK.
pub const ARGON2ID_MEM_KIB: u32 = 65_536;
pub const ARGON2ID_TIME_COST: u32 = 3;
pub const ARGON2ID_PARALLELISM: u32 = 1;

/// Derives a 256-bit AES-256-GCM Key Encryption Key from a human passphrase + 16-byte CSPRNG salt
/// using RFC 9106 Argon2id (memory-hard GPU/ASIC + side-channel resistant).
pub fn derive_kek_argon2id(
    passphrase: &str,
    salt: &[u8; 16],
) -> Result<Zeroizing<[u8; 32]>, String> {
    if passphrase.len() < 12 {
        return Err("Argon2id passphrase must be at least 12 characters".to_owned());
    }
    let params = Params::new(
        ARGON2ID_MEM_KIB,
        ARGON2ID_TIME_COST,
        ARGON2ID_PARALLELISM,
        Some(32),
    )
    .map_err(|e| format!("Invalid Argon2id params: {e}"))?;
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut out = Zeroizing::new([0_u8; 32]);
    argon2
        .hash_password_into(passphrase.as_bytes(), salt, &mut *out)
        .map_err(|e| format!("Argon2id KEK derivation failed: {e}"))?;
    Ok(out)
}

/// Key Encryption Key (KEK) policy for sealing Ed25519 + ML-DSA-87 signing keys inside `redb`.
#[derive(Clone)]
pub enum KeystoreKek {
    /// Loopback local development only; refused on non-loopback LAN interfaces.
    DevLoopbackPlaintext,
    /// Production AES-256-GCM envelope sealing with external 256-bit HSM/KMS KEK (wiped on drop).
    SealedAes256Gcm(Zeroizing<[u8; 32]>),
    /// Human recovery passphrase sealed via RFC 9106 Argon2id (64 MiB, t=3, p=1) + per-DB CSPRNG salt.
    PassphraseArgon2id(Zeroizing<String>),
}

impl KeystoreKek {
    pub fn from_hex(hex_str: &str) -> Result<Self, String> {
        let raw = hex::decode(hex_str.trim())
            .map_err(|e| format!("Invalid FLAPGUARD_KEY_KEK_HEX encoding: {e}"))?;
        let arr: [u8; 32] = raw.try_into().map_err(|_| {
            "FLAPGUARD_KEY_KEK_HEX must be exactly 64 hex chars (32 bytes)".to_owned()
        })?;
        Ok(Self::SealedAes256Gcm(Zeroizing::new(arr)))
    }

    pub fn from_passphrase(passphrase: impl Into<String>) -> Result<Self, String> {
        let s = passphrase.into();
        if s.len() < 12 {
            return Err("FLAPGUARD_KEY_PASSPHRASE must be at least 12 characters".to_owned());
        }
        Ok(Self::PassphraseArgon2id(Zeroizing::new(s)))
    }

    pub fn mode_label(&self) -> &'static str {
        match self {
            Self::DevLoopbackPlaintext => "dev-loopback-plaintext",
            Self::SealedAes256Gcm(_) => "aes-256-gcm-sealed",
            Self::PassphraseArgon2id(_) => "argon2id-aes-256-gcm-sealed",
        }
    }
}

/// Fail-closed KEK loader: non-loopback LAN bindings MUST supply either `FLAPGUARD_KEY_KEK_HEX`
/// (256-bit KMS/HSM key) or `FLAPGUARD_KEY_PASSPHRASE` (Argon2id 64 MiB KDF).
pub fn resolve_keystore_kek_for_bind(bind_addr: &str) -> Result<KeystoreKek, String> {
    if let Ok(hex_kek) = std::env::var("FLAPGUARD_KEY_KEK_HEX")
        && !hex_kek.trim().is_empty()
    {
        return KeystoreKek::from_hex(&hex_kek);
    }
    if let Ok(pass) = std::env::var("FLAPGUARD_KEY_PASSPHRASE")
        && !pass.is_empty()
    {
        return KeystoreKek::from_passphrase(pass);
    }
    let force_strict = std::env::var("FLAPGUARD_AUTH_MODE")
        .map(|v| v.eq_ignore_ascii_case("strict"))
        .unwrap_or(false);
    if force_strict || !is_loopback_bind(bind_addr) {
        return Err(format!(
            "Refusing to boot unsealed keystore on '{bind_addr}': set 64-hex-char FLAPGUARD_KEY_KEK_HEX (or FLAPGUARD_KEY_PASSPHRASE for Argon2id) for AES-256-GCM envelope encryption."
        ));
    }
    Ok(KeystoreKek::DevLoopbackPlaintext)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SecurityConfig {
    pub allowed_origins: Vec<String>,
}

impl Default for SecurityConfig {
    fn default() -> Self {
        Self {
            allowed_origins: vec![
                "http://127.0.0.1:5173".to_owned(),
                "http://localhost:5173".to_owned(),
            ],
        }
    }
}

impl SecurityConfig {
    pub fn from_env() -> Self {
        match std::env::var("FLAPGUARD_CORS_ORIGINS") {
            Ok(raw) => {
                let parsed: Vec<String> = raw
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && *s != "*")
                    .map(ToOwned::to_owned)
                    .collect();
                if parsed.is_empty() {
                    Self::default()
                } else {
                    Self {
                        allowed_origins: parsed,
                    }
                }
            }
            Err(_) => Self::default(),
        }
    }
}

/// Checks whether a bind address is strictly loopback (`127.0.0.1`, `::1`, or `localhost`).
pub fn is_loopback_bind(bind_addr: &str) -> bool {
    if let Ok(sock) = bind_addr.parse::<SocketAddr>() {
        return sock.ip().is_loopback();
    }
    let host = bind_addr
        .rsplit_once(':')
        .map_or(bind_addr, |(h, _)| h)
        .trim_matches(|c| c == '[' || c == ']');
    host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1" || host == "::1"
}

/// Fail-closed auth policy loader supporting multi-`kid` JWKS or single Ed25519 public key.
pub fn resolve_auth_policy_for_bind(
    bind_addr: &str,
    public_base_url: &str,
) -> Result<AuthPolicy, String> {
    let force_strict = std::env::var("FLAPGUARD_AUTH_MODE")
        .map(|v| v.eq_ignore_ascii_case("strict"))
        .unwrap_or(false);
    let non_loopback = !is_loopback_bind(bind_addr);

    let issuer = std::env::var("FLAPGUARD_JWT_ISSUER")
        .unwrap_or_else(|_| public_base_url.trim_end_matches('/').to_owned());
    let audience = std::env::var("FLAPGUARD_JWT_AUDIENCE")
        .unwrap_or_else(|_| public_base_url.trim_end_matches('/').to_owned());
    let kid = std::env::var("FLAPGUARD_JWT_KID").unwrap_or_else(|_| "smart-auth-1".to_owned());

    if let Ok(jwks_path) = std::env::var("FLAPGUARD_JWT_JWKS_PATH")
        && !jwks_path.trim().is_empty()
    {
        let content = fs::read_to_string(jwks_path.trim())
            .map_err(|e| format!("Failed reading FLAPGUARD_JWT_JWKS_PATH: {e}"))?;
        let verifier = SmartJwtVerifier::from_jwks_json(&content, issuer, audience)?;
        return Ok(AuthPolicy::StrictSmartJwt(Arc::new(verifier)));
    }
    if let Ok(jwks_json) = std::env::var("FLAPGUARD_JWT_JWKS_JSON")
        && !jwks_json.trim().is_empty()
    {
        let verifier = SmartJwtVerifier::from_jwks_json(&jwks_json, issuer, audience)?;
        return Ok(AuthPolicy::StrictSmartJwt(Arc::new(verifier)));
    }
    if let Ok(hex_key) = std::env::var("FLAPGUARD_JWT_ED25519_PUB_HEX")
        && !hex_key.trim().is_empty()
    {
        let verifier = SmartJwtVerifier::from_hex(&hex_key, kid, issuer, audience)?;
        return Ok(AuthPolicy::StrictSmartJwt(Arc::new(verifier)));
    }
    if let Ok(b64_key) = std::env::var("FLAPGUARD_JWT_ED25519_PUB_B64U")
        && !b64_key.trim().is_empty()
    {
        let verifier = SmartJwtVerifier::from_b64u(&b64_key, kid, issuer, audience)?;
        return Ok(AuthPolicy::StrictSmartJwt(Arc::new(verifier)));
    }

    if force_strict || non_loopback {
        return Err(format!(
            "Refusing to bind unauthenticated server on '{bind_addr}': set FLAPGUARD_JWT_JWKS_PATH, FLAPGUARD_JWT_JWKS_JSON, FLAPGUARD_JWT_ED25519_PUB_HEX, or FLAPGUARD_JWT_ED25519_PUB_B64U for strict SMART OAuth2 JWT enforcement."
        ));
    }

    Ok(AuthPolicy::LocalDevLoopbackOnly)
}

/// Builds a strict `tower-http` CORS allowlist (never wildcard `*`).
pub fn build_strict_cors_layer(origins: &[String]) -> CorsLayer {
    let parsed: Vec<HeaderValue> = origins
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty() && *s != "*")
        .filter_map(|s| HeaderValue::from_str(s).ok())
        .collect();

    CorsLayer::new()
        .allow_origin(AllowOrigin::list(parsed))
        .allow_methods([Method::GET, Method::POST, Method::OPTIONS])
        .allow_headers([
            header::AUTHORIZATION,
            header::CONTENT_TYPE,
            HeaderName::from_static("idempotency-key"),
            HeaderName::from_static("last-event-id"),
        ])
        .expose_headers([
            HeaderName::from_static("x-idempotent-replay"),
            header::RETRY_AFTER,
        ])
        .max_age(Duration::from_secs(600))
}

/// Formats an Ed25519 public key into an RFC 8037 OKP JSON Web Key.
pub fn ed25519_to_jwk(pub_bytes: &[u8; 32], kid: &str) -> Value {
    json!({
        "kty": "OKP",
        "crv": "Ed25519",
        "use": "sig",
        "alg": "EdDSA",
        "kid": kid,
        "x": URL_SAFE_NO_PAD.encode(pub_bytes),
    })
}

/// Determines the SMART on FHIR v2.2 scopes required for each protected API route.
pub fn required_scopes_for_path(path: &str) -> &'static [&'static str] {
    if path.starts_with("/v3/assessments/evaluate") {
        &["user/Observation.crus", "user/RiskAssessment.crus"]
    } else if path.contains("/alerts/resolve") || path.ends_with("/discharge") {
        &["user/RiskAssessment.crus"]
    } else if path.starts_with("/v3/audit/")
        || path.starts_with("/v3/compliance/cbom")
        || path == "/metrics"
    {
        &["user/AuditEvent.rs", "user/RiskAssessment.crus"]
    } else if path.starts_with("/v3/patients") {
        &[
            "patient/Observation.rs",
            "user/Observation.crus",
            "user/RiskAssessment.crus",
        ]
    } else if path.starts_with("/v3/dsp/") {
        &["user/Observation.crus"]
    } else if path.starts_with("/v3/stream") {
        &["user/Observation.crus", "user/RiskAssessment.crus"]
    } else if path.starts_with("/fhir/Patient/") {
        &["patient/Observation.rs", "user/Observation.crus"]
    } else {
        &["user/RiskAssessment.crus"]
    }
}

pub fn current_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
pub(crate) fn mint_test_eddsa_jwt(
    signing_key: &ed25519_dalek::SigningKey,
    kid: &str,
    alg: &str,
    claims: &Value,
) -> String {
    use ed25519_dalek::Signer as _;
    let header_json = json!({ "alg": alg, "typ": "JWT", "kid": kid });
    let h_b64 = URL_SAFE_NO_PAD.encode(header_json.to_string().as_bytes());
    let p_b64 = URL_SAFE_NO_PAD.encode(claims.to_string().as_bytes());
    let signing_input = format!("{h_b64}.{p_b64}");
    let sig = signing_key.sign(signing_input.as_bytes());
    let s_b64 = URL_SAFE_NO_PAD.encode(sig.to_bytes());
    format!("{signing_input}.{s_b64}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::SigningKey;

    fn random_signing_key() -> SigningKey {
        let mut seed = [0_u8; 32];
        getrandom::fill(&mut seed).expect("os csprng");
        SigningKey::from_bytes(&seed)
    }

    #[test]
    fn loopback_guard_allows_localhost_and_blocks_lan_without_jwt_or_kek() {
        assert!(is_loopback_bind("127.0.0.1:8080"));
        assert!(is_loopback_bind("[::1]:8080"));
        assert!(is_loopback_bind("localhost:8080"));
        assert!(!is_loopback_bind("0.0.0.0:8080"));
        assert!(!is_loopback_bind("10.24.0.15:8080"));

        assert!(resolve_auth_policy_for_bind("0.0.0.0:8080", "https://icu.hospital.org").is_err());
        assert!(resolve_keystore_kek_for_bind("0.0.0.0:8080").is_err());
    }

    #[test]
    fn multi_kid_jwks_rotation_and_jti_revocation_work() {
        let sk1 = random_signing_key();
        let sk2 = random_signing_key();
        let jwks = json!({
            "keys": [
                ed25519_to_jwk(&sk1.verifying_key().to_bytes(), "rot-2026-q3"),
                ed25519_to_jwk(&sk2.verifying_key().to_bytes(), "rot-2026-q4"),
            ]
        })
        .to_string();

        let verifier = SmartJwtVerifier::from_jwks_json(
            &jwks,
            "https://ehr.hospital.org",
            "https://flapguard.hospital.org",
        )
        .expect("jwks parse");
        assert_eq!(verifier.jwks().len(), 2);

        let now = current_epoch_secs();
        let claims = json!({
            "iss": "https://ehr.hospital.org",
            "aud": "https://flapguard.hospital.org",
            "sub": "practitioner/dr-patel",
            "jti": "tok-rev-001",
            "exp": now + 600,
            "scope": "user/Observation.crus"
        });
        let tok1 = mint_test_eddsa_jwt(&sk1, "rot-2026-q3", "EdDSA", &claims);
        let tok2 = mint_test_eddsa_jwt(&sk2, "rot-2026-q4", "EdDSA", &claims);
        assert_eq!(
            verifier.verify_token(&tok1, now).expect("kid1").subject,
            "practitioner/dr-patel"
        );
        assert_eq!(
            verifier.verify_token(&tok2, now).expect("kid2").subject,
            "practitioner/dr-patel"
        );

        // Unknown kid rejected
        let bad_kid = mint_test_eddsa_jwt(&sk1, "unknown-kid", "EdDSA", &claims);
        assert_eq!(
            verifier.verify_token(&bad_kid, now),
            Err(AuthError::UnknownKeyId)
        );

        // Revoked jti rejected immediately
        verifier.revoke_jti("tok-rev-001", now + 600);
        assert_eq!(
            verifier.verify_token(&tok2, now),
            Err(AuthError::TokenRevoked)
        );
    }

    #[test]
    fn eddsa_jwt_verifier_accepts_valid_and_rejects_alg_none_and_expired() {
        let sk = random_signing_key();
        let verifier = SmartJwtVerifier::from_ed25519_bytes(
            sk.verifying_key().to_bytes(),
            "smart-auth-1",
            "https://ehr.hospital.org",
            "https://flapguard.hospital.org",
        )
        .expect("verifier");

        let now = 1_800_000_000_u64;
        let valid_claims = json!({
            "iss": "https://ehr.hospital.org",
            "aud": "https://flapguard.hospital.org",
            "sub": "practitioner/dr-patel",
            "exp": now + 600,
            "scope": "user/Observation.crus user/RiskAssessment.crus"
        });
        let token = mint_test_eddsa_jwt(&sk, "smart-auth-1", "EdDSA", &valid_claims);
        let auth = verifier.verify_token(&token, now).expect("valid token");
        assert_eq!(auth.subject, "practitioner/dr-patel");
        assert!(auth.has_any_scope(&["user/RiskAssessment.crus"]));

        let alg_none = mint_test_eddsa_jwt(&sk, "smart-auth-1", "none", &valid_claims);
        assert_eq!(
            verifier.verify_token(&alg_none, now),
            Err(AuthError::UnsupportedAlgorithm("none".to_owned()))
        );

        let expired_claims = json!({
            "iss": "https://ehr.hospital.org",
            "aud": "https://flapguard.hospital.org",
            "sub": "practitioner/dr-patel",
            "exp": now - 120,
            "scope": "user/Observation.crus"
        });
        let exp_tok = mint_test_eddsa_jwt(&sk, "smart-auth-1", "EdDSA", &expired_claims);
        assert_eq!(
            verifier.verify_token(&exp_tok, now),
            Err(AuthError::TokenExpired)
        );
    }
}
