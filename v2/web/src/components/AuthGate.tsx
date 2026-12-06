import React, { useState } from "react";
import { ShieldCheck } from "lucide-react";
import { api, setSessionTokens } from "../api/client";
import type { TokenPairResponse } from "../api/types";

interface Props {
  onAuthenticated: (pair: TokenPairResponse) => void;
}

type AuthMode = "login" | "invite" | "bootstrap";

export const AuthGate: React.FC<Props> = ({ onAuthenticated }) => {
  const [mode, setMode] = useState<AuthMode>("login");
  const [email, setEmail] = useState("");
  const [password, setPassword] = useState("");
  const [fullName, setFullName] = useState("");
  const [inviteToken, setInviteToken] = useState("");
  const [wardName, setWardName] = useState("OMFS Microsurgery ICU");
  const [specialty, setSpecialty] = useState("Microvascular Reconstruction");
  const [isSandbox, setIsSandbox] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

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
      setError(err instanceof Error ? err.message : "Authentication failed.");
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="auth-shell">
      <div className="auth-card">
        <div className="auth-header">
          <img src="/logo.svg" alt="FlapGuard Logo" className="brand-mark-lg" />
          <h1>FlapGuard</h1>
          <p className="muted">v2.0 Clean-Sheet Microvascular Monitoring</p>
        </div>

        <div className="segmented-track" role="tablist" aria-label="Authentication Mode">
          <button
            type="button"
            role="tab"
            aria-selected={mode === "login"}
            className={`seg-btn ${mode === "login" ? "active" : ""}`}
            onClick={() => {
              setMode("login");
              setError(null);
            }}
          >
            Sign In
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={mode === "invite"}
            className={`seg-btn ${mode === "invite" ? "active" : ""}`}
            onClick={() => {
              setMode("invite");
              setError(null);
            }}
          >
            Join Ward
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={mode === "bootstrap"}
            className={`seg-btn ${mode === "bootstrap" ? "active" : ""}`}
            onClick={() => {
              setMode("bootstrap");
              setError(null);
            }}
          >
            New Ward
          </button>
        </div>

        <form onSubmit={handleSubmit} className="stack-md">
          {mode === "bootstrap" && (
            <>
              <label className="field">
                <span>Hospital Ward Name</span>
                <input
                  required
                  minLength={2}
                  value={wardName}
                  onChange={(e) => setWardName(e.target.value)}
                  placeholder="e.g. OMFS Microsurgery ICU"
                />
              </label>
              <label className="field">
                <span>Specialty</span>
                <input
                  required
                  minLength={2}
                  value={specialty}
                  onChange={(e) => setSpecialty(e.target.value)}
                />
              </label>
              <label className="sandbox-toggle">
                <input
                  type="checkbox"
                  checked={isSandbox}
                  onChange={(e) => setIsSandbox(e.target.checked)}
                />
                <span>
                  <strong>Training Sandbox Ward</strong> (allows synthetic demo cases; isolated from clinical wards)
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
                value={inviteToken}
                onChange={(e) => setInviteToken(e.target.value)}
                placeholder="Paste ward invite token from Admin"
              />
            </label>
          )}

          {mode !== "login" && (
            <label className="field">
              <span>Clinician Full Name</span>
              <input
                required
                minLength={2}
                value={fullName}
                onChange={(e) => setFullName(e.target.value)}
                placeholder="Dr. Meera Nair"
              />
            </label>
          )}

          <label className="field">
            <span>Hospital Email</span>
            <input
              type="email"
              required
              autoComplete="email"
              value={email}
              onChange={(e) => setEmail(e.target.value)}
              placeholder="clinician@hospital.org"
            />
          </label>

          <label className="field">
            <span>Password {mode !== "login" ? "(12+ characters)" : ""}</span>
            <input
              type="password"
              required
              minLength={mode === "login" ? 8 : 12}
              autoComplete={mode === "login" ? "current-password" : "new-password"}
              value={password}
              onChange={(e) => setPassword(e.target.value)}
              placeholder="Enter password"
            />
          </label>

          {error && <div className="banner banner-danger">{error}</div>}

          <button type="submit" className="btn-primary full-width" disabled={busy}>
            {busy
              ? "Authenticating..."
              : mode === "login"
              ? "Sign In"
              : mode === "invite"
              ? "Join Ward with Invite"
              : "Bootstrap Isolated Ward"}
          </button>
        </form>

        <div className="auth-footer">
          <div className="security-chip">
            <ShieldCheck size={14} /> Argon2id &middot; Rotating Refresh Tokens &middot; Ward Tenant Isolation
          </div>
          <p className="muted-xs">
            Research Prototype &middot; Not CDSCO/FDA/CE Cleared &middot; MIT License
          </p>
        </div>
      </div>
    </div>
  );
};
