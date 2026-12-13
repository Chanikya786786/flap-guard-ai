import React, { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  AlertTriangle,
  Camera,
  CheckCircle2,
  Eye,
  EyeOff,
  Lock,
  Moon,
  ShieldCheck,
  Sun,
  Trash2,
  User,
  X,
} from "lucide-react";
import { api, clearSessionTokens, getStoredSessionFamilyId, setSessionTokens } from "../api/client";
import type { UserProfile } from "../api/types";
import {
  formatClinicianName,
  formatShortTimestamp,
  resizeAvatarToDataUrl,
} from "../utils/clinical";
import { AvatarBadge } from "./AvatarBadge";

interface Props {
  user: UserProfile;
  theme: "light" | "dark";
  onThemeChange: (next: "light" | "dark") => void;
  onProfileUpdated: (next: UserProfile) => void;
  onAccountDeleted?: () => void;
  onSignOut: () => void;
}

export const ProfilePanel: React.FC<Props> = ({
  user,
  theme,
  onThemeChange,
  onProfileUpdated,
  onAccountDeleted,
  onSignOut,
}) => {
  const qc = useQueryClient();
  const currentFamilyId = getStoredSessionFamilyId();

  // Personal profile state
  const [fullName, setFullName] = useState(formatClinicianName(user.full_name));
  const [phone, setPhone] = useState(user.phone_number ?? "");
  const [avatarBusy, setAvatarBusy] = useState(false);
  const [profileNotice, setProfileNotice] = useState<string | null>(null);
  const [profileErr, setProfileErr] = useState<string | null>(null);

  // Change password state
  const [curPw, setCurPw] = useState("");
  const [newPw, setNewPw] = useState("");
  const [confirmPw, setConfirmPw] = useState("");
  const [showPw, setShowPw] = useState(false);
  const [pwNotice, setPwNotice] = useState<string | null>(null);
  const [pwErr, setPwErr] = useState<string | null>(null);

  // Delete Account modal state
  const [showDelete, setShowDelete] = useState(false);
  const [delPw, setDelPw] = useState("");
  const [delConfirm, setDelConfirm] = useState("");
  const [delErr, setDelErr] = useState<string | null>(null);
  const [showDelPw, setShowDelPw] = useState(false);

  const sessionsQuery = useQuery({
    queryKey: ["my-sessions"],
    queryFn: () => api.listSessions(),
    refetchInterval: 5000,
  });

  const profileMut = useMutation({
    mutationFn: (override?: { avatar_data_url?: string | null; clear_avatar?: boolean }) =>
      api.updateMe({
        full_name: fullName.trim() || user.full_name,
        phone_number: phone.trim() ? phone.trim() : null,
        ...override,
      }),
    onSuccess: (updated) => {
      setProfileErr(null);
      setProfileNotice("Profile saved.");
      onProfileUpdated(updated);
      void qc.invalidateQueries({ queryKey: ["ward-members"] });
    },
    onError: (e) => setProfileErr(e instanceof Error ? e.message : "Could not update profile."),
  });

  const handleAvatarUpload = async (e: React.ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    e.target.value = "";
    if (!file) return;
    setProfileErr(null);
    setProfileNotice(null);
    setAvatarBusy(true);
    try {
      const dataUrl = await resizeAvatarToDataUrl(file, 256);
      await profileMut.mutateAsync({ avatar_data_url: dataUrl });
      setProfileNotice("Profile photo updated.");
    } catch (err) {
      setProfileErr(err instanceof Error ? err.message : "Could not process profile photo.");
    } finally {
      setAvatarBusy(false);
    }
  };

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

  const revokeOthersMut = useMutation({
    mutationFn: (keepId: string) => api.revokeOtherSessions(keepId),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: ["my-sessions"] });
    },
  });

  const deleteAccountMut = useMutation({
    mutationFn: () => api.deleteAccount(delPw),
    onSuccess: () => {
      clearSessionTokens();
      setShowDelete(false);
      onAccountDeleted?.();
      onSignOut();
    },
    onError: (e) => setDelErr(e instanceof Error ? e.message : "Could not delete account."),
  });

  const sessions = sessionsQuery.data ?? [];

  return (
    <div className="page-stack">
      <div className="page-header">
        <div>
          <h1 className="page-title">Profile &amp; Settings</h1>
          <p className="muted-sm">
            Manage your clinician photo, profile details, password security, active devices, and display mode.
          </p>
        </div>
      </div>

      {/* Identity + Profile Photo Card */}
      <div className="panel profile-identity-card">
        <AvatarBadge name={user.full_name} avatarUrl={user.avatar_data_url} size="lg" />
        <div style={{ flex: 1, minWidth: 200 }}>
          <div className="title-inline">
            <h2 className="panel-title">{formatClinicianName(user.full_name)}</h2>
            <span className="count-pill">{user.role}</span>
            <span className={`env-pill ${user.is_sandbox ? "sandbox" : "clinical"}`}>
              {user.is_sandbox ? "DEMO" : "CLINICAL"}
            </span>
          </div>
          <p className="muted-sm">{user.email} &middot; {user.ward_name}</p>
        </div>

        <div className="row-actions">
          <label className="btn-secondary-sm file-btn">
            <Camera size={14} /> {avatarBusy ? "Uploading..." : user.avatar_data_url ? "Change Photo" : "Upload Photo"}
            <input
              type="file"
              accept="image/jpeg,image/png,image/webp"
              hidden
              disabled={avatarBusy || profileMut.isPending}
              onChange={(e) => void handleAvatarUpload(e)}
            />
          </label>
          {user.avatar_data_url && (
            <button
              type="button"
              className="btn-secondary-sm"
              disabled={profileMut.isPending}
              onClick={() => profileMut.mutate({ clear_avatar: true })}
            >
              <Trash2 size={14} /> Remove
            </button>
          )}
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
            profileMut.mutate(undefined);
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
            <span>On-Call Phone (Optional)</span>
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
          <div className="panel-head-row">
            <div className="title-inline">
              <ShieldCheck size={17} />
              <h3 className="panel-title">Active Device Sessions ({sessions.length})</h3>
            </div>
            {currentFamilyId && sessions.length > 1 && (
              <button
                type="button"
                className="btn-secondary-sm"
                disabled={revokeOthersMut.isPending}
                onClick={() => revokeOthersMut.mutate(currentFamilyId)}
              >
                Sign Out Other Devices
              </button>
            )}
          </div>

          {sessions.length === 0 ? (
            <p className="muted-sm">No active sessions found.</p>
          ) : (
            <div className="stack-xs">
              {sessions.map((s) => {
                const isCurrent = Boolean(currentFamilyId && s.family_id === currentFamilyId);
                return (
                  <div key={s.family_id} className="session-row">
                    <div>
                      <div className="title-inline">
                        <strong>{s.device_label}</strong>
                        {isCurrent && <span className="pill pill-normal">This Device</span>}
                      </div>
                      <div className="muted-xs tabular">
                        Signed in {formatShortTimestamp(s.created_at)}
                      </div>
                    </div>
                    {!isCurrent && (
                      <button
                        type="button"
                        className="btn-secondary-sm"
                        disabled={revokeMut.isPending}
                        onClick={() => revokeMut.mutate(s.family_id)}
                      >
                        Revoke
                      </button>
                    )}
                  </div>
                );
              })}
            </div>
          )}
        </div>
      </div>

      {/* Clinically Safe Account Deletion (PII Erasure) */}
      <div className="panel stack-sm">
        <div className="panel-head-row">
          <div>
            <div className="title-inline">
              <AlertTriangle size={17} />
              <h3 className="panel-title">Delete Account</h3>
            </div>
            <p className="muted-sm">
              Permanently erase your name, email, phone, photo, and login access. Past bedside entries remain in the ward&rsquo;s tamper-proof medical log.
            </p>
          </div>
          <button
            type="button"
            className="btn-danger-outline"
            onClick={() => {
              setDelPw("");
              setDelConfirm("");
              setDelErr(null);
              setShowDelPw(false);
              setShowDelete(true);
            }}
          >
            <Trash2 size={14} /> Delete Account
          </button>
        </div>
      </div>

      {showDelete && (
        <div
          className="modal-backdrop"
          role="dialog"
          aria-modal="true"
          aria-label="Delete Account"
          onClick={(e) => {
            if (e.target === e.currentTarget) setShowDelete(false);
          }}
        >
          <div className="modal-card">
            <div className="panel-head-row">
              <h3>Permanently Delete Account</h3>
              <button
                type="button"
                className="icon-btn"
                aria-label="Close"
                onClick={() => setShowDelete(false)}
              >
                <X size={16} />
              </button>
            </div>
            <p className="muted-sm">
              This permanently erases your personal profile (name, email, phone, photo) and signs out every device. Recorded clinical assessments stay intact for medical audit continuity.
            </p>
            <form
              className="stack-sm"
              onSubmit={(e) => {
                e.preventDefault();
                setDelErr(null);
                deleteAccountMut.mutate();
              }}
            >
              <label className="field">
                <span>Current Password</span>
                <div className="pwd-wrap">
                  <input
                    type={showDelPw ? "text" : "password"}
                    required
                    autoComplete="current-password"
                    value={delPw}
                    onChange={(e) => setDelPw(e.target.value)}
                    placeholder="Confirm your password"
                  />
                  <button
                    type="button"
                    className="pwd-icon-btn"
                    aria-label={showDelPw ? "Hide password" : "Show password"}
                    onClick={() => setShowDelPw((s) => !s)}
                  >
                    {showDelPw ? <EyeOff size={15} /> : <Eye size={15} />}
                  </button>
                </div>
              </label>
              <label className="field">
                <span>Type DELETE to confirm</span>
                <input
                  required
                  autoComplete="off"
                  value={delConfirm}
                  onChange={(e) => setDelConfirm(e.target.value)}
                  placeholder="DELETE"
                />
              </label>
              {delErr && <div className="banner banner-danger">{delErr}</div>}
              <div className="row-actions">
                <button
                  type="submit"
                  className="btn-danger"
                  disabled={delPw.length < 8 || delConfirm.trim() !== "DELETE" || deleteAccountMut.isPending}
                >
                  {deleteAccountMut.isPending ? "Deleting..." : "Permanently Delete Account"}
                </button>
                <button type="button" className="btn-secondary" onClick={() => setShowDelete(false)}>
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
