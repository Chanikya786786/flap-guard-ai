import React, { useCallback, useEffect, useState } from "react";
import {
  AlertTriangle,
  CheckCircle2,
  Eye,
  EyeOff,
  Lock,
  RefreshCw,
  ShieldCheck,
  X,
} from "lucide-react";
import { api, setSessionTokens } from "../api/client";
import type { TokenPairResponse } from "../api/types";

interface Props {
  onAuthenticated: (pair: TokenPairResponse) => void;
}

type AuthMode = "login" | "invite" | "bootstrap";
type HealthState = "checking" | "online" | "offline";

function isLocalHost(): boolean {
  if (typeof window === "undefined") return true;
  const h = window.location.hostname;
  return h === "localhost" || h === "127.0.0.1" || h === "::1";
}

function friendlyAuthError(err: unknown): string {
  const raw = err instanceof Error ? err.message : "Authentication failed.";
  const lower = raw.toLowerCase();
  if (
    lower.includes("failed to fetch") ||
    lower.includes("networkerror") ||
    lower.includes("http 500") ||
    lower.includes("http 502") ||
    lower.includes("http 503") ||
    lower.includes("http 504")
  ) {
    return isLocalHost()
      ? "Local backend is unreachable on port 8000. Run .\\start_v2.ps1 (or start Uvicorn) and click Recheck."
      : "Cloud server is waking up or temporarily unreachable. Wait 15–30 seconds and click Recheck.";
  }
  return raw;
}

export const AuthGate: React.FC<Props> = ({ onAuthenticated }) => {
  const [mode, setMode] = useState<AuthMode>("login");
  const [email, setEmail] = useState("");
  const [password, setPassword] = useState("");
  const [showPassword, setShowPassword] = useState(false);
  const [fullName, setFullName] = useState("");
  const [inviteToken, setInviteToken] = useState("");
  const [wardName, setWardName] = useState("OMFS Microsurgery ICU");
  const [specialty, setSpecialty] = useState("Microvascular Reconstruction");
  const [isSandbox, setIsSandbox] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [health, setHealth] = useState<HealthState>("checking");
  const [apiVersion, setApiVersion] = useState<string>("v2.0");

  const checkHealth = useCallback(async () => {
    if (typeof fetch !== "function") {
      setHealth("online");
      return;
    }
    setHealth("checking");
    try {
      const res = await fetch("/api/v2/health", { cache: "no-store" });
      if (!res.ok) {
        setHealth("offline");
        return;
      }
      const data = (await res.json()) as { status?: string; version?: string };
      if (data.status === "ok") {
        if (data.version) setApiVersion(`v${data.version}`);
        setHealth("online");
      } else {
        setHealth("offline");
      }
    } catch {
      setHealth("offline");
    }
  }, []);

  useEffect(() => {
    void checkHealth();
  }, [checkHealth]);

  const switchMode = (next: AuthMode) => {
    setMode(next);
    setError(null);
    setShowPassword(false);
  };

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    setError(null);
    setBusy(true);
    try {
      let pair: TokenPairResponse;
      if (mode === "login") {
        pair = await api.login(email.trim(), password);
      } else if (mode === "invite") {
        pair = await api.registerWithInvite({
          invite_token: inviteToken.trim(),
          full_name: fullName.trim(),
          email: email.trim(),
          password,
        });
      } else {
        pair = await api.bootstrapWard({
          ward_name: wardName.trim(),
          specialty: specialty.trim(),
          is_sandbox: isSandbox,
          admin_full_name: fullName.trim(),
          admin_email: email.trim(),
          admin_password: password,
        });
      }
      setSessionTokens(pair);
      onAuthenticated(pair);
    } catch (err) {
      const msg = friendlyAuthError(err);
      if (msg.includes("unreachable")) {
        setHealth("offline");
      }
      setError(msg);
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="auth-shell">
      <div className="auth-split">
        <aside className="auth-hero">
          <div className="auth-hero-top">
            <div className="auth-brand-row">
              <img src="/logo.svg" alt="FlapGuard Logo" className="brand-mark-lg" />
              <div>
                <div className="auth-brand-title">
                  <h1>FlapGuard</h1>
                  <span className="auth-ver-pill">{apiVersion}</span>
                </div>
                <p className="auth-hero-sub">Microvascular Free-Flap Monitoring</p>
              </div>
            </div>

            <div className={`health-pill health-${health}`} role="status">
              <span className="health-pill-left">
                {health === "online" ? (
                  <CheckCircle2 size={14} />
                ) : health === "offline" ? (
                  <AlertTriangle size={14} />
                ) : (
                  <RefreshCw size={14} className="spin" />
                )}
                <span>
                  {health === "online"
                    ? (isLocalHost() ? "Local API Online (Port 8000)" : "Cloud API Online (HTTPS)")
                    : health === "offline"
                    ? (isLocalHost() ? "Backend Offline — Start Port 8000" : "Cloud Server Waking / Offline")
                    : "Checking API Health..."}
                </span>
              </span>
              {health !== "checking" && (
                <button
                  type="button"
                  className="health-retry-btn"
                  onClick={() => void checkHealth()}
                >
                  Recheck
                </button>
              )}
            </div>

            <div className="auth-feature-list">
              <div className="auth-feature-item">
                <ShieldCheck size={16} />
                <div>
                  <strong>Ward Tenant Isolation</strong>
                  <span>Invite-only onboarding, Argon2id &amp; rotating refresh tokens</span>
                </div>
              </div>
              <div className="auth-feature-item">
                <Lock size={16} />
                <div>
                  <strong>Tamper-Evident Audit &amp; Conformal ML</strong>
                  <span>SHA-256 hash chain, 90% uncertainty bands &amp; IEC 61966 vision gate</span>
                </div>
              </div>
            </div>
          </div>

          <p className="auth-hero-disclaimer">
            Research Prototype &middot; Not CDSCO/FDA/CE Cleared &middot; Confirm all findings clinically at bedside.
          </p>
        </aside>

        <section className="auth-pane">
          <div className="auth-pane-head">
            <h2>
              {mode === "login"
                ? "Clinician Sign In"
                : mode === "invite"
                ? "Join Existing Ward"
                : "Create Isolated Ward"}
            </h2>
            <p className="muted-xs">
              {mode === "login"
                ? "Sign in with your ward-registered clinician account."
                : mode === "invite"
                ? "Use a single-use 24h invite token minted by your Ward Admin."
                : "Bootstrap a new tenant ward and initial Admin clinician."}
            </p>
          </div>

          <div className="segmented-track" role="tablist" aria-label="Authentication Mode">
            <button
              type="button"
              role="tab"
              aria-selected={mode === "login"}
              className={`seg-btn ${mode === "login" ? "active" : ""}`}
              onClick={() => switchMode("login")}
            >
              Sign In
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={mode === "invite"}
              className={`seg-btn ${mode === "invite" ? "active" : ""}`}
              onClick={() => switchMode("invite")}
            >
              Join Ward
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={mode === "bootstrap"}
              className={`seg-btn ${mode === "bootstrap" ? "active" : ""}`}
              onClick={() => switchMode("bootstrap")}
            >
              New Ward
            </button>
          </div>

          {/* Isolated keyed form per mode prevents Chrome Password Manager from misclassifying Sign In as Signup */}
          <form
            key={mode}
            id={`fg-auth-${mode}`}
            name={`fg-auth-${mode}`}
            onSubmit={handleSubmit}
            className="auth-form-body"
          >
            <div className="auth-fields-stack">
              {mode === "bootstrap" && (
                <>
                  <div className="auth-grid-2">
                    <label className="field">
                      <span>Hospital Ward Name</span>
                      <input
                        required
                        minLength={2}
                        value={wardName}
                        onChange={(e) => setWardName(e.target.value)}
                        placeholder="OMFS Microsurgery ICU"
                      />
                    </label>
                    <label className="field">
                      <span>Specialty</span>
                      <input
                        required
                        minLength={2}
                        value={specialty}
                        onChange={(e) => setSpecialty(e.target.value)}
                        placeholder="Microvascular Reconstruction"
                      />
                    </label>
                  </div>
                  <label className="sandbox-toggle">
                    <input
                      type="checkbox"
                      checked={isSandbox}
                      onChange={(e) => setIsSandbox(e.target.checked)}
                    />
                    <span>
                      <strong>Training Sandbox Ward</strong> — allows synthetic demo cases, isolated from clinical wards
                    </span>
                  </label>
                </>
              )}

              {mode === "invite" && (
                <label className="field">
                  <span>Single-Use Admin Invite Token</span>
                  <input
                    required
                    minLength={16}
                    autoComplete="off"
                    value={inviteToken}
                    onChange={(e) => setInviteToken(e.target.value)}
                    placeholder="Paste 24h ward invite token from Admin"
                  />
                </label>
              )}

              {mode === "login" ? (
                <label className="field">
                  <span>Hospital Email</span>
                  <input
                    key="login-email"
                    id="fg-login-email"
                    name="username"
                    type="email"
                    required
                    autoComplete="username"
                    value={email}
                    onChange={(e) => setEmail(e.target.value)}
                    placeholder="clinician@hospital.org"
                  />
                </label>
              ) : (
                <div className="auth-grid-2">
                  <label className="field">
                    <span>Clinician Full Name</span>
                    <input
                      required
                      minLength={2}
                      autoComplete="name"
                      value={fullName}
                      onChange={(e) => setFullName(e.target.value)}
                      placeholder="Dr. Meera Nair"
                    />
                  </label>
                  <label className="field">
                    <span>Hospital Email</span>
                    <input
                      key={`${mode}-email`}
                      id={`fg-${mode}-email`}
                      name="email"
                      type="email"
                      required
                      autoComplete="email"
                      value={email}
                      onChange={(e) => setEmail(e.target.value)}
                      placeholder="clinician@hospital.org"
                    />
                  </label>
                </div>
              )}

              <label className="field">
                <span>Password {mode !== "login" ? "(12+ characters)" : ""}</span>
                <div className="pwd-wrap">
                  <input
                    key={`${mode}-pwd`}
                    id={`fg-${mode}-pwd`}
                    name={mode === "login" ? "current-password" : "new-password"}
                    type={showPassword ? "text" : "password"}
                    required
                    minLength={mode === "login" ? undefined : 12}
                    autoComplete={mode === "login" ? "current-password" : "new-password"}
                    spellCheck={false}
                    value={password}
                    onChange={(e) => setPassword(e.target.value)}
                    placeholder={mode === "login" ? "Enter your password" : "Minimum 12 characters"}
                  />
                  {password.length > 0 && (
                    <button
                      type="button"
                      className="pwd-icon-btn"
                      aria-label="Clear password"
                      title="Clear password"
                      onClick={() => setPassword("")}
                    >
                      <X size={15} />
                    </button>
                  )}
                  <button
                    type="button"
                    className="pwd-icon-btn"
                    aria-label={showPassword ? "Hide password" : "Show password"}
                    title={showPassword ? "Hide password" : "Show password"}
                    onClick={() => setShowPassword((s) => !s)}
                  >
                    {showPassword ? <EyeOff size={15} /> : <Eye size={15} />}
                  </button>
                </div>
              </label>

              {error && (
                <div className="banner banner-danger" role="alert">
                  {error}
                </div>
              )}
            </div>

            <div className="auth-submit-foot">
              <button
                type="submit"
                className="btn-primary full-width"
                disabled={busy || health === "offline"}
              >
                {busy
                  ? "Authenticating..."
                  : health === "offline"
                  ? (isLocalHost() ? "Backend Offline (Port 8000)" : "Server Offline — Click Recheck")
                  : mode === "login"
                  ? "Sign In"
                  : mode === "invite"
                  ? "Join Ward with Invite"
                  : "Bootstrap Isolated Ward"}
              </button>
            </div>
          </form>
        </section>
      </div>
    </div>
  );
};
