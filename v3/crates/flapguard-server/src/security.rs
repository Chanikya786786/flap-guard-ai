use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::http::{HeaderName, HeaderValue, Method, header};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tower_http::cors::{AllowOrigin, CorsLayer};

const CLOCK_SKEW_SECS: u64 = 30;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthError {
    MissingBearerToken,
    MalformedJwt,
    UnsupportedAlgorithm(String),
    InvalidSignature,
    InvalidIssuer,
    InvalidAudience,
    MissingSubject,
    TokenExpired,
    TokenNotYetValid,
    InsufficientScope { required: &'static [&'static str] },
}

impl AuthError {
    pub fn label(&self) -> &'static str {
        match self {
            Self::MissingBearerToken => "missing_bearer_token",
            Self::MalformedJwt => "malformed_jwt",
            Self::UnsupportedAlgorithm(_) => "unsupported_algorithm",
            Self::InvalidSignature => "invalid_signature",
            Self::InvalidIssuer => "invalid_issuer",
            Self::InvalidAudience => "invalid_audience",
            Self::MissingSubject => "missing_subject",
            Self::TokenExpired => "token_expired",
            Self::TokenNotYetValid => "token_not_yet_valid",
            Self::InsufficientScope { .. } => "insufficient_scope",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthenticatedClinician {
    pub subject: String,
    pub scopes: Vec<String>,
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
    scope: String,
}

/// Pure-Rust RFC 8037 EdDSA (Ed25519) SMART on FHIR v2.2 JWT verifier.
#[derive(Debug, Clone)]
pub struct SmartJwtVerifier {
    verifying_key: VerifyingKey,
    key_id: String,
    expected_issuer: String,
    expected_audience: String,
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
        Ok(Self {
            verifying_key,
            key_id: key_id.into(),
            expected_issuer: expected_issuer.into(),
            expected_audience: expected_audience.into(),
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

    pub fn jwk(&self) -> Value {
        ed25519_to_jwk(&self.verifying_key.to_bytes(), &self.key_id)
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
        if let Some(ref kid) = header.kid
            && kid != &self.key_id
        {
            return Err(AuthError::InvalidSignature);
        }

        let sig_bytes = URL_SAFE_NO_PAD
            .decode(sig_b64)
            .map_err(|_| AuthError::InvalidSignature)?;
        let sig =
            Signature::try_from(sig_bytes.as_slice()).map_err(|_| AuthError::InvalidSignature)?;
        let signing_input = format!("{header_b64}.{payload_b64}");
        self.verifying_key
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

        let scopes: Vec<String> = claims
            .scope
            .split_whitespace()
            .map(ToOwned::to_owned)
            .collect();

        Ok(AuthenticatedClinician {
            subject: claims.sub,
            scopes,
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

/// Fail-closed policy loader: binding to any non-loopback LAN interface requires an explicit
/// Ed25519 SMART JWT public key (`FLAPGUARD_JWT_ED25519_PUB_HEX` or `FLAPGUARD_JWT_ED25519_PUB_B64U`).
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
            "Refusing to bind unauthenticated server on '{bind_addr}': set FLAPGUARD_JWT_ED25519_PUB_HEX or FLAPGUARD_JWT_ED25519_PUB_B64U for strict SMART OAuth2 JWT enforcement."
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
        .expose_headers([HeaderName::from_static("x-idempotent-replay")])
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
    } else if path.starts_with("/v3/audit/verify") || path.starts_with("/v3/compliance/cbom") {
        &["user/AuditEvent.rs", "user/RiskAssessment.crus"]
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

    #[test]
    fn loopback_guard_allows_localhost_and_blocks_lan_without_jwt_key() {
        assert!(is_loopback_bind("127.0.0.1:8080"));
        assert!(is_loopback_bind("[::1]:8080"));
        assert!(is_loopback_bind("localhost:8080"));
        assert!(!is_loopback_bind("0.0.0.0:8080"));
        assert!(!is_loopback_bind("10.24.0.15:8080"));

        // Non-loopback bind MUST fail closed when no JWT public key env is set
        let err = resolve_auth_policy_for_bind("0.0.0.0:8080", "https://icu.hospital.org");
        assert!(err.is_err());
    }

    #[test]
    fn eddsa_jwt_verifier_accepts_valid_and_rejects_alg_none_and_expired() {
        let mut seed = [0_u8; 32];
        getrandom::fill(&mut seed).expect("os csprng");
        let sk = SigningKey::from_bytes(&seed);
        let pk_bytes = sk.verifying_key().to_bytes();
        let verifier = SmartJwtVerifier::from_ed25519_bytes(
            pk_bytes,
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

        // Reject alg: none downgrade
        let alg_none = mint_test_eddsa_jwt(&sk, "smart-auth-1", "none", &valid_claims);
        assert_eq!(
            verifier.verify_token(&alg_none, now),
            Err(AuthError::UnsupportedAlgorithm("none".to_owned()))
        );

        // Reject expired token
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
