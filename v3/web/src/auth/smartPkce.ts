export interface SmartConfiguration {
  authorization_endpoint: string;
  token_endpoint: string;
  code_challenge_methods_supported?: string[];
  jwks_uri?: string;
}

export interface SmartPkceSession {
  state: string;
  codeVerifier: string;
  tokenEndpoint: string;
  clientId: string;
  redirectUri: string;
}

export interface SmartTokenResponse {
  access_token: string;
  token_type: string;
  expires_in?: number;
  scope?: string;
  patient?: string;
}

const PKCE_STORAGE_KEY = "flapguard_v3_smart_pkce_state";

function toBase64Url(bytes: Uint8Array): string {
  let bin = "";
  for (let i = 0; i < bytes.length; i += 1) {
    bin += String.fromCharCode(bytes[i] ?? 0);
  }
  return btoa(bin).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/g, "");
}

/** Generates a 43-char RFC 7636 cryptographic PKCE code_verifier (256 bits of entropy). */
export function generatePkceCodeVerifier(): string {
  const bytes = new Uint8Array(32);
  globalThis.crypto.getRandomValues(bytes);
  return toBase64Url(bytes);
}

/** Computes RFC 7636 S256 code_challenge = BASE64URL(SHA-256(ASCII(code_verifier))). */
export async function computePkceS256Challenge(codeVerifier: string): Promise<string> {
  const data = Uint8Array.from(new TextEncoder().encode(codeVerifier));
  const hashBuf = await globalThis.crypto.subtle.digest("SHA-256", data);
  return toBase64Url(new Uint8Array(hashBuf));
}

export async function discoverSmartConfiguration(fhirBaseUrl: string): Promise<SmartConfiguration> {
  const clean = fhirBaseUrl.replace(/\/+$/g, "");
  const res = await fetch(`${clean}/.well-known/smart-configuration`, {
    headers: { Accept: "application/json" },
  });
  if (!res.ok) {
    throw new Error(`SMART discovery failed (HTTP ${res.status})`);
  }
  const cfg = (await res.json()) as SmartConfiguration;
  if (!cfg.authorization_endpoint || !cfg.token_endpoint) {
    throw new Error("SMART configuration missing authorization_endpoint or token_endpoint");
  }
  if (
    cfg.code_challenge_methods_supported &&
    !cfg.code_challenge_methods_supported.includes("S256")
  ) {
    throw new Error("SMART server does not advertise mandatory S256 PKCE support");
  }
  return cfg;
}

/**
 * Initiates a SMART App Launch v2.2 Authorization Code + PKCE (S256) request,
 * storing transient verifier/state strictly in sessionStorage (never localStorage).
 */
export async function prepareSmartPkceAuthorizeUrl(params: {
  fhirBaseUrl: string;
  clientId: string;
  redirectUri: string;
  scope?: string;
  launch?: string;
}): Promise<{ authorizeUrl: string; session: SmartPkceSession }> {
  const cfg = await discoverSmartConfiguration(params.fhirBaseUrl);
  const codeVerifier = generatePkceCodeVerifier();
  const codeChallenge = await computePkceS256Challenge(codeVerifier);
  const state = generatePkceCodeVerifier().slice(0, 24);
  const scope =
    params.scope ??
    "openid fhirUser user/Observation.crus user/RiskAssessment.crus user/AuditEvent.rs";

  const authUrl = new URL(cfg.authorization_endpoint);
  authUrl.searchParams.set("response_type", "code");
  authUrl.searchParams.set("client_id", params.clientId);
  authUrl.searchParams.set("redirect_uri", params.redirectUri);
  authUrl.searchParams.set("scope", scope);
  authUrl.searchParams.set("state", state);
  authUrl.searchParams.set("aud", params.fhirBaseUrl.replace(/\/+$/g, ""));
  authUrl.searchParams.set("code_challenge", codeChallenge);
  authUrl.searchParams.set("code_challenge_method", "S256");
  if (params.launch) {
    authUrl.searchParams.set("launch", params.launch);
  }

  const session: SmartPkceSession = {
    state,
    codeVerifier,
    tokenEndpoint: cfg.token_endpoint,
    clientId: params.clientId,
    redirectUri: params.redirectUri,
  };
  if (typeof sessionStorage !== "undefined") {
    sessionStorage.setItem(PKCE_STORAGE_KEY, JSON.stringify(session));
  }
  return { authorizeUrl: authUrl.toString(), session };
}

/**
 * Exchanges the SMART OAuth2 authorization `code` for an access token, enforcing
 * strict CSRF `state` equality and immediately wiping transient PKCE secrets.
 */
export async function exchangeSmartPkceCallback(
  code: string,
  returnedState: string,
  explicitSession?: SmartPkceSession,
): Promise<SmartTokenResponse> {
  let session = explicitSession;
  if (!session && typeof sessionStorage !== "undefined") {
    const raw = sessionStorage.getItem(PKCE_STORAGE_KEY);
    if (raw) {
      session = JSON.parse(raw) as SmartPkceSession;
    }
  }
  if (typeof sessionStorage !== "undefined") {
    sessionStorage.removeItem(PKCE_STORAGE_KEY);
  }
  if (!session) {
    throw new Error("Missing transient SMART PKCE session state");
  }
  if (returnedState !== session.state) {
    throw new Error("SMART OAuth2 CSRF state mismatch; refusing token exchange");
  }

  const form = new URLSearchParams();
  form.set("grant_type", "authorization_code");
  form.set("code", code);
  form.set("redirect_uri", session.redirectUri);
  form.set("client_id", session.clientId);
  form.set("code_verifier", session.codeVerifier);

  const res = await fetch(session.tokenEndpoint, {
    method: "POST",
    headers: {
      "Content-Type": "application/x-www-form-urlencoded",
      Accept: "application/json",
    },
    body: form.toString(),
  });
  if (!res.ok) {
    throw new Error(`SMART token exchange failed (HTTP ${res.status})`);
  }
  const token = (await res.json()) as SmartTokenResponse;
  if (!token.access_token) {
    throw new Error("SMART token response missing access_token");
  }
  return token;
}
