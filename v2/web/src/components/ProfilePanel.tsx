import React, { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  CheckCircle2,
  Eye,
  EyeOff,
  Lock,
  LogOut,
  Moon,
  ShieldCheck,
  Sun,
  User,
} from "lucide-react";
import { api, setSessionTokens } from "../api/client";
import type { UserProfile } from "../api/types";
import { formatClinicianName, formatShortTimestamp } from "../utils/clinical";

interface Props {
  user: UserProfile;
  theme: "light" | "dark";
  onThemeChange: (next: "light" | "dark") => void;
  onProfileUpdated: (next: UserProfile) => void;
  onSignOut: () => void;
}

export const ProfilePanel: React.FC<Props> = ({
  user,
  theme,
  onThemeChange,
  onProfileUpdated,
  onSignOut,
}) => {
  const qc = useQueryClient();

  // Personal profile state
  const [fullName, setFullName] = useState(formatClinicianName(user.full_name));
  const [phone, setPhone] = useState(user.phone_number ?? "");
  const [profileNotice, setProfileNotice] = useState<string | null>(null);
  const [profileErr, setProfileErr] = useState<string | null>(null);

  // Change password state
  const [curPw, setCurPw] = useState("");
  const [newPw, setNewPw] = useState("");
  const [confirmPw, setConfirmPw] = useState("");
  const [showPw, setShowPw] = useState(false);
  const [pwNotice, setPwNotice] = useState<string | null>(null);
  const [pwErr, setPwErr] = useState<string | null>(null);

  const sessionsQuery = useQuery({
    queryKey: ["my-sessions"],
    queryFn: () => api.listSessions(),
  });

  const profileMut = useMutation({
    mutationFn: () =>
      api.updateMe({
        full_name: fullName.trim(),
        phone_number: phone.trim() ? phone.trim() : null,
      }),
    onSuccess: (updated) => {
      setProfileErr(null);
      setProfileNotice("Profile saved.");
      onProfileUpdated(updated);
      void qc.invalidateQueries({ queryKey: ["ward-members"] });
    },
    onError: (e) => setProfileErr(e instanceof Error ? e.message : "Could not update profile."),
  });

  const pwMut = useMutation({
    mutationFn: () => {
      if (newPw.length < 12) {
        throw new Error("New password must be at least 12 characters.");
      }
      if (newPw !== confirmPw) {
        throw new Error("New password and confirmation do not match.");
      }
      return api.changePassword(curPw, newPw);
    },
    onSuccess: (pair) => {
      setSessionTokens(pair);
      onProfileUpdated(pair.user);
      setCurPw("");
      setNewPw("");
      setConfirmPw("");
      setPwErr(null);
      setPwNotice("Password updated. Other active sessions have been signed out.");
      void qc.invalidateQueries({ queryKey: ["my-sessions"] });
    },
    onError: (e) => setPwErr(e instanceof Error ? e.message : "Password change failed."),
  });

  const revokeMut = useMutation({
    mutationFn: (familyId: string) => api.revokeSession(familyId),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: ["my-sessions"] });
    },
  });

  const sessions = sessionsQuery.data ?? [];

  return (
    <div className="page-stack">
      <div className="page-header">
        <div>
          <h1 className="page-title">Profile &amp; Settings</h1>
          <p className="muted-sm">
            Manage your clinician profile, password security, active devices, and display mode.
          </p>
        </div>
        <button type="button" className="btn-secondary" onClick={onSignOut}>
          <LogOut size={15} /> Sign Out
        </button>
      </div>

      {/* Identity Summary Card */}
      <div className="panel profile-identity-card">
        <div className="avatar-circle lg">
          {formatClinicianName(user.full_name).slice(0, 2).toUpperCase()}
        </div>
        <div style={{ flex: 1 }}>
          <div className="title-inline">
            <h2 className="panel-title">{formatClinicianName(user.full_name)}</h2>
            <span className="count-pill">{user.role}</span>
            <span className={`env-pill ${user.is_sandbox ? "sandbox" : "clinical"}`}>
              {user.is_sandbox ? "SANDBOX" : "CLINICAL"}
            </span>
          </div>
          <p className="muted-sm">{user.email} &middot; {user.ward_name}</p>
        </div>
      </div>

      <div className="profile-two-col">
        {/* Left: Personal Details */}
        <form
          className="panel stack-md"
          onSubmit={(e) => {
            e.preventDefault();
            setProfileNotice(null);
            setProfileErr(null);
            profileMut.mutate();
          }}
        >
          <div className="title-inline">
            <User size={17} />
            <h3 className="panel-title">Personal Details</h3>
          </div>

          <label className="field">
            <span>Display Name</span>
            <input
              required
              minLength={2}
              value={fullName}
              onChange={(e) => setFullName(e.target.value)}
              placeholder="Dr. Meera Nair"
            />
          </label>

          <label className="field">
            <span>Hospital Email (Read-only)</span>
            <input value={user.email} disabled />
          </label>

          <label className="field">
            <span>On-Call Phone (Optional, E.164)</span>
            <input
              value={phone}
              onChange={(e) => setPhone(e.target.value)}
              placeholder="+919876543210"
            />
          </label>

          {profileNotice && (
            <div className="banner banner-success">
              <CheckCircle2 size={15} /> {profileNotice}
            </div>
          )}
          {profileErr && <div className="banner banner-danger">{profileErr}</div>}

          <div>
            <button type="submit" className="btn-primary" disabled={profileMut.isPending}>
              {profileMut.isPending ? "Saving..." : "Save Profile"}
            </button>
          </div>
        </form>

        {/* Right: Password Security */}
        <form
          className="panel stack-md"
          onSubmit={(e) => {
            e.preventDefault();
            setPwNotice(null);
            setPwErr(null);
            pwMut.mutate();
          }}
        >
          <div className="panel-head-row">
            <div className="title-inline">
              <Lock size={17} />
              <h3 className="panel-title">Change Password</h3>
            </div>
            <button
              type="button"
              className="btn-ghost-sm"
              onClick={() => setShowPw((s) => !s)}
            >
              {showPw ? <EyeOff size={14} /> : <Eye size={14} />}
              {showPw ? "Hide" : "Show"}
            </button>
          </div>

          <label className="field">
            <span>Current Password</span>
            <input
              type={showPw ? "text" : "password"}
              required
              autoComplete="current-password"
              value={curPw}
              onChange={(e) => setCurPw(e.target.value)}
              placeholder="Enter current password"
            />
          </label>

          <label className="field">
            <span>New Password (12+ characters)</span>
            <input
              type={showPw ? "text" : "password"}
              required
              minLength={12}
              autoComplete="new-password"
              value={newPw}
              onChange={(e) => setNewPw(e.target.value)}
              placeholder="Minimum 12 characters"
            />
          </label>

          <label className="field">
            <span>Confirm New Password</span>
            <input
              type={showPw ? "text" : "password"}
              required
              minLength={12}
              autoComplete="new-password"
              value={confirmPw}
              onChange={(e) => setConfirmPw(e.target.value)}
              placeholder="Repeat new password"
            />
          </label>

          {pwNotice && (
            <div className="banner banner-success">
              <CheckCircle2 size={15} /> {pwNotice}
            </div>
          )}
          {pwErr && <div className="banner banner-danger">{pwErr}</div>}

          <div>
            <button type="submit" className="btn-primary" disabled={pwMut.isPending}>
              {pwMut.isPending ? "Updating..." : "Update Password"}
            </button>
          </div>
        </form>
      </div>

      {/* Display Preferences & Active Sessions */}
      <div className="profile-two-col">
        <div className="panel stack-md">
          <div className="title-inline">
            <Sun size={17} />
            <h3 className="panel-title">Display Appearance</h3>
          </div>
          <p className="muted-sm">Choose Daylight for bright ward stations or OLED ICU Night for low-glare night rounds.</p>
          <div className="theme-choice-grid">
            <button
              type="button"
              className={`theme-choice ${theme === "light" ? "active" : ""}`}
              onClick={() => onThemeChange("light")}
            >
              <Sun size={18} />
              <strong>Daylight Clinical</strong>
              <span className="muted-xs">High-contrast white surface</span>
            </button>
            <button
              type="button"
              className={`theme-choice ${theme === "dark" ? "active" : ""}`}
              onClick={() => onThemeChange("dark")}
            >
              <Moon size={18} />
              <strong>OLED ICU Night</strong>
              <span className="muted-xs">True black dark-room view</span>
            </button>
          </div>
        </div>

        <div className="panel stack-md">
          <div className="title-inline">
            <ShieldCheck size={17} />
            <h3 className="panel-title">Active Device Sessions ({sessions.length})</h3>
          </div>
          {sessions.length === 0 ? (
            <p className="muted-sm">No active refresh token families found.</p>
          ) : (
            <div className="stack-xs">
              {sessions.map((s) => (
                <div key={s.family_id} className="session-row">
                  <div>
                    <strong>{s.device_label}</strong>
                    <div className="muted-xs tabular">
                      Signed in {formatShortTimestamp(s.created_at)}
                    </div>
                  </div>
                  <button
                    type="button"
                    className="btn-secondary-sm"
                    disabled={revokeMut.isPending}
                    onClick={() => revokeMut.mutate(s.family_id)}
                  >
                    Revoke
                  </button>
                </div>
              ))}
            </div>
          )}
        </div>
      </div>
    </div>
  );
};
