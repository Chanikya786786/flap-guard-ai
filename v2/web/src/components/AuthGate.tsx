import React, { useCallback, useEffect, useState } from "react";
import { AlertTriangle, ArrowLeft, Eye, EyeOff, X } from "lucide-react";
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
      ? "Local server is not running on port 8000. Run .\\START_DEMO.ps1 and click Recheck."
      : "Cloud server is waking up. Wait 15-30 seconds and click Recheck.";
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
      const data = (await res.json()) as { status?: string };
      setHealth(data.status === "ok" ? "online" : "offline");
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
      if (msg.includes("not running") || msg.includes("waking up")) {
        setHealth("offline");
      }
      setError(msg);
    } finally {
      setBusy(false);
    }
  };

  const heading =
    mode === "login"
      ? "Sign in to your ward"
      : mode === "invite"
      ? "Join an existing ward"
      : "Create a new ward";

  const subheading =
    mode === "login"
      ? "Free-Flap Clinical Monitor"
      : mode === "invite"
      ? "Paste the 24-hour invite code from your Ward Admin"
      : "Set up an isolated clinical or demo ward";

  return (
    <div className="auth-shell">
      <section className="auth-card-single" aria-label="FlapGuard Authentication">
        <div className="auth-single-head">
          <img src="/logo.svg" alt="FlapGuard" className="brand-mark-lg" />
          <div>
            <h1 className="auth-single-title">FlapGuard</h1>
            <p className="muted-xs">{subheading}</p>
          </div>
        </div>

        <h2 className="auth-mode-heading">{heading}</h2>

        {health === "offline" && (
          <div className="banner banner-danger auth-offline-row" role="alert">
            <span className="title-inline">
              <AlertTriangle size={15} />
              <span>
                {isLocalHost()
                  ? "Local server offline - run .\\START_DEMO.ps1"
                  : "Cloud server waking up - try again in a few seconds"}
              </span>
            </span>
            <button
              type="button"
              className="btn-secondary-sm"
              onClick={() => void checkHealth()}
            >
              Recheck
            </button>
          </div>
        )}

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
                    <strong>Demo / Practice Ward</strong> &mdash; lets you load sample patients
                  </span>
                </label>
              </>
            )}

            {mode === "invite" && (
              <label className="field">
                <span>Ward Invite Code</span>
                <input
                  required
                  minLength={16}
                  autoComplete="off"
                  value={inviteToken}
                  onChange={(e) => setInviteToken(e.target.value)}
                  placeholder="Paste invite code from Ward Admin"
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
                ? "Please wait..."
                : health === "offline"
                ? (isLocalHost() ? "Server Offline - Run START_DEMO.ps1" : "Server Offline - Click Recheck")
                : mode === "login"
                ? "Sign In"
                : mode === "invite"
                ? "Join Ward"
                : "Create Ward"}
            </button>
          </div>
        </form>

        <div className="auth-nav-footer">
          {mode === "login" ? (
            <>
              <button
                type="button"
                className="auth-link-btn"
                onClick={() => switchMode("invite")}
              >
                Join with Invite Code
              </button>
              <span className="auth-nav-dot" aria-hidden="true">&middot;</span>
              <button
                type="button"
                className="auth-link-btn"
                onClick={() => switchMode("bootstrap")}
              >
                Create New Ward
              </button>
            </>
          ) : (
            <button
              type="button"
              className="auth-link-btn auth-back-link"
              onClick={() => switchMode("login")}
            >
              <ArrowLeft size={14} /> Back to Sign In
            </button>
          )}
        </div>
      </section>
    </div>
  );
};
