import React, { useCallback, useEffect, useState } from "react";
import { AlertTriangle, Eye, EyeOff, X } from "lucide-react";
import { api, setSessionTokens } from "../api/client";
import type { TokenPairResponse } from "../api/types";

interface Props {
  notice?: string | null;
  onAuthenticated: (pair: TokenPairResponse) => void;
}

type OnboardingModal = "invite" | "bootstrap" | null;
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

export const AuthGate: React.FC<Props> = ({ notice = null, onAuthenticated }) => {
  // Stationary Sign In form state
  const [loginEmail, setLoginEmail] = useState("");
  const [loginPassword, setLoginPassword] = useState("");
  const [showLoginPassword, setShowLoginPassword] = useState(false);
  const [loginBusy, setLoginBusy] = useState(false);
  const [loginError, setLoginError] = useState<string | null>(null);

  // Isolated onboarding modal state (Join Ward / Create New Ward)
  const [modal, setModal] = useState<OnboardingModal>(null);
  const [fullName, setFullName] = useState("");
  const [modalEmail, setModalEmail] = useState("");
  const [modalPassword, setModalPassword] = useState("");
  const [showModalPassword, setShowModalPassword] = useState(false);
  const [inviteToken, setInviteToken] = useState("");
  const [wardName, setWardName] = useState("OMFS Microsurgery ICU");
  const [specialty, setSpecialty] = useState("Microvascular Reconstruction");
  const [isSandbox, setIsSandbox] = useState(false);
  const [modalBusy, setModalBusy] = useState(false);
  const [modalError, setModalError] = useState<string | null>(null);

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

  useEffect(() => {
    if (!modal) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !modalBusy) {
        setModal(null);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [modal, modalBusy]);

  const openModal = (next: Exclude<OnboardingModal, null>) => {
    setModalError(null);
    setShowModalPassword(false);
    setModalPassword("");
    setModal(next);
  };

  const closeModal = () => {
    if (modalBusy) return;
    setModalError(null);
    setModal(null);
  };

  const handleLoginSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    setLoginError(null);
    setLoginBusy(true);
    try {
      const pair = await api.login(loginEmail.trim(), loginPassword);
      setSessionTokens(pair);
      onAuthenticated(pair);
    } catch (err) {
      const msg = friendlyAuthError(err);
      if (msg.includes("not running") || msg.includes("waking up")) {
        setHealth("offline");
      }
      setLoginError(msg);
    } finally {
      setLoginBusy(false);
    }
  };

  const handleModalSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!modal) return;
    setModalError(null);
    setModalBusy(true);
    try {
      let pair: TokenPairResponse;
      if (modal === "invite") {
        pair = await api.registerWithInvite({
          invite_token: inviteToken.trim(),
          full_name: fullName.trim(),
          email: modalEmail.trim(),
          password: modalPassword,
        });
      } else {
        pair = await api.bootstrapWard({
          ward_name: wardName.trim(),
          specialty: specialty.trim(),
          is_sandbox: isSandbox,
          admin_full_name: fullName.trim(),
          admin_email: modalEmail.trim(),
          admin_password: modalPassword,
        });
      }
      setSessionTokens(pair);
      onAuthenticated(pair);
    } catch (err) {
      const msg = friendlyAuthError(err);
      if (msg.includes("not running") || msg.includes("waking up")) {
        setHealth("offline");
      }
      setModalError(msg);
    } finally {
      setModalBusy(false);
    }
  };

  return (
    <div className="auth-shell">
      <section className="auth-card-single" aria-label="FlapGuard Sign In">
        <div className="auth-single-head">
          <img src="/logo.svg" alt="FlapGuard" className="brand-mark-lg" />
          <div>
            <h1 className="auth-single-title">FlapGuard</h1>
            <p className="muted-xs">Free-Flap Clinical Monitor</p>
          </div>
        </div>

        {notice && (
          <div className="banner banner-success" role="status">
            {notice}
          </div>
        )}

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
          id="fg-auth-login"
          name="fg-auth-login"
          onSubmit={handleLoginSubmit}
          className="auth-form-body"
        >
          <div className="auth-fields-stack">
            <label className="field">
              <span>Hospital Email</span>
              <input
                id="fg-login-email"
                name="username"
                type="email"
                required
                autoComplete="username"
                value={loginEmail}
                onChange={(e) => setLoginEmail(e.target.value)}
                placeholder="clinician@hospital.org"
              />
            </label>

            <label className="field">
              <span>Password</span>
              <div className="pwd-wrap">
                <input
                  id="fg-login-pwd"
                  name="current-password"
                  type={showLoginPassword ? "text" : "password"}
                  required
                  autoComplete="current-password"
                  spellCheck={false}
                  value={loginPassword}
                  onChange={(e) => setLoginPassword(e.target.value)}
                  placeholder="Enter your password"
                />
                {loginPassword.length > 0 && (
                  <button
                    type="button"
                    className="pwd-icon-btn"
                    aria-label="Clear password"
                    title="Clear password"
                    onClick={() => setLoginPassword("")}
                  >
                    <X size={15} />
                  </button>
                )}
                <button
                  type="button"
                  className="pwd-icon-btn"
                  aria-label={showLoginPassword ? "Hide password" : "Show password"}
                  title={showLoginPassword ? "Hide password" : "Show password"}
                  onClick={() => setShowLoginPassword((s) => !s)}
                >
                  {showLoginPassword ? <EyeOff size={15} /> : <Eye size={15} />}
                </button>
              </div>
            </label>

            {loginError && (
              <div className="banner banner-danger" role="alert">
                {loginError}
              </div>
            )}
          </div>

          <div className="auth-submit-foot">
            <button
              type="submit"
              className="btn-primary full-width"
              disabled={loginBusy || health === "offline"}
            >
              {loginBusy
                ? "Signing in..."
                : health === "offline"
                ? (isLocalHost() ? "Server Offline - Run START_DEMO.ps1" : "Server Offline - Click Recheck")
                : "Sign In"}
            </button>
          </div>
        </form>

        <div className="auth-nav-footer">
          <button
            type="button"
            className="auth-link-btn"
            onClick={() => openModal("invite")}
          >
            Join with Invite Code
          </button>
          <span className="auth-nav-dot" aria-hidden="true">&middot;</span>
          <button
            type="button"
            className="auth-link-btn"
            onClick={() => openModal("bootstrap")}
          >
            Create New Ward
          </button>
        </div>
      </section>

      {modal && (
        <div
          className="modal-backdrop"
          role="dialog"
          aria-modal="true"
          aria-labelledby="auth-modal-title"
          onClick={(e) => {
            if (e.target === e.currentTarget) closeModal();
          }}
        >
          <div className="modal-card auth-modal-card">
            <div className="panel-head-row">
              <div>
                <h2 id="auth-modal-title" className="auth-modal-title">
                  {modal === "invite" ? "Join an Existing Ward" : "Create a New Ward"}
                </h2>
                <p className="muted-xs">
                  {modal === "invite"
                    ? "Paste the 24-hour invite code from your Ward Admin."
                    : "Set up an isolated clinical or demo ward with an Admin account."}
                </p>
              </div>
              <button
                type="button"
                className="icon-btn"
                aria-label="Close"
                onClick={closeModal}
              >
                <X size={16} />
              </button>
            </div>

            <form
              key={modal}
              id={`fg-auth-${modal}`}
              name={`fg-auth-${modal}`}
              onSubmit={handleModalSubmit}
              className="auth-form-body"
            >
              <div className="auth-fields-stack">
                {modal === "bootstrap" && (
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

                {modal === "invite" && (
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
                      id={`fg-${modal}-email`}
                      name="email"
                      type="email"
                      required
                      autoComplete="email"
                      value={modalEmail}
                      onChange={(e) => setModalEmail(e.target.value)}
                      placeholder="clinician@hospital.org"
                    />
                  </label>
                </div>

                <label className="field">
                  <span>Password (12+ characters)</span>
                  <div className="pwd-wrap">
                    <input
                      id={`fg-${modal}-pwd`}
                      name="new-password"
                      type={showModalPassword ? "text" : "password"}
                      required
                      minLength={12}
                      autoComplete="new-password"
                      spellCheck={false}
                      value={modalPassword}
                      onChange={(e) => setModalPassword(e.target.value)}
                      placeholder="Minimum 12 characters"
                    />
                    {modalPassword.length > 0 && (
                      <button
                        type="button"
                        className="pwd-icon-btn"
                        aria-label="Clear modal password"
                        title="Clear password"
                        onClick={() => setModalPassword("")}
                      >
                        <X size={15} />
                      </button>
                    )}
                    <button
                      type="button"
                      className="pwd-icon-btn"
                      aria-label={showModalPassword ? "Hide modal password" : "Show modal password"}
                      title={showModalPassword ? "Hide password" : "Show password"}
                      onClick={() => setShowModalPassword((s) => !s)}
                    >
                      {showModalPassword ? <EyeOff size={15} /> : <Eye size={15} />}
                    </button>
                  </div>
                </label>

                {modalError && (
                  <div className="banner banner-danger" role="alert">
                    {modalError}
                  </div>
                )}
              </div>

              <div className="row-actions auth-modal-actions">
                <button
                  type="submit"
                  className="btn-primary"
                  disabled={modalBusy || health === "offline"}
                >
                  {modalBusy
                    ? "Please wait..."
                    : modal === "invite"
                    ? "Join Ward"
                    : "Create Ward"}
                </button>
                <button
                  type="button"
                  className="btn-secondary"
                  disabled={modalBusy}
                  onClick={closeModal}
                >
                  Cancel
                </button>
              </div>
            </form>
          </div>
        </div>
      )}
    </div>
  );
};
