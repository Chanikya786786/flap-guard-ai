import React, { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Building2, Check, Copy, KeyRound, Trash2, UserCog, Users } from "lucide-react";
import { api } from "../api/client";
import type { InviteResponse, Role, UserProfile, WardMember } from "../api/types";
import { formatClinicianName, formatShortTimestamp } from "../utils/clinical";
import { AvatarBadge } from "./AvatarBadge";

interface Props {
  user: UserProfile;
  onWardUpdated?: (name: string, specialty: string) => void;
}

const ROLES: Role[] = ["Admin", "Surgeon", "Nurse", "Resident"];

export const TeamPanel: React.FC<Props> = ({ user, onWardUpdated }) => {
  const qc = useQueryClient();
  const isAdmin = user.role === "Admin";
  const [inviteRole, setInviteRole] = useState<Role>("Nurse");
  const [latestInvite, setLatestInvite] = useState<InviteResponse | null>(null);
  const [copied, setCopied] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  // Admin Ward Settings
  const [wardName, setWardName] = useState(user.ward_name);
  const [wardSpec, setWardSpec] = useState(user.ward_specialty ?? "Microvascular Reconstruction");

  const membersQuery = useQuery({
    queryKey: ["ward-members"],
    queryFn: () => api.listMembers(),
  });

  const invitesQuery = useQuery({
    queryKey: ["ward-invites"],
    queryFn: () => api.listInvites(),
    enabled: isAdmin,
  });

  const inviteMut = useMutation({
    mutationFn: () => api.createInvite(inviteRole, 24),
    onSuccess: (inv) => {
      setLatestInvite(inv);
      setCopied(false);
      setError(null);
      setNotice(`${inv.role} invite code created (valid 24 hours).`);
      void qc.invalidateQueries({ queryKey: ["ward-invites"] });
      void qc.invalidateQueries({ queryKey: ["audit-verify"] });
      void qc.invalidateQueries({ queryKey: ["audit-events"] });
    },
    onError: (e) => setError(e instanceof Error ? e.message : "Could not mint invite."),
  });

  const revokeInviteMut = useMutation({
    mutationFn: (id: string) => api.revokeInvite(id),
    onSuccess: () => {
      setError(null);
      setNotice("Invite code revoked.");
      void qc.invalidateQueries({ queryKey: ["ward-invites"] });
      void qc.invalidateQueries({ queryKey: ["audit-verify"] });
      void qc.invalidateQueries({ queryKey: ["audit-events"] });
    },
    onError: (e) => setError(e instanceof Error ? e.message : "Could not revoke invite."),
  });

  const memberMut = useMutation({
    mutationFn: ({ id, payload }: { id: string; payload: { role?: Role; is_active?: boolean } }) =>
      api.updateMember(id, payload),
    onSuccess: (updated) => {
      setError(null);
      setNotice(`Updated ${formatClinicianName(updated.full_name)} (${updated.role}, ${updated.is_active ? "Active" : "Disabled"}).`);
      void qc.invalidateQueries({ queryKey: ["ward-members"] });
      void qc.invalidateQueries({ queryKey: ["audit-verify"] });
    },
    onError: (e) => setError(e instanceof Error ? e.message : "Could not update clinician."),
  });

  const wardMut = useMutation({
    mutationFn: () => api.updateWard({ name: wardName.trim(), specialty: wardSpec.trim() }),
    onSuccess: (updated) => {
      setError(null);
      setNotice(`Ward settings updated to "${updated.name}".`);
      onWardUpdated?.(updated.name, updated.specialty);
      void qc.invalidateQueries({ queryKey: ["audit-verify"] });
    },
    onError: (e) => setError(e instanceof Error ? e.message : "Could not update ward settings."),
  });

  const members: WardMember[] = membersQuery.data ?? [];
  const invites = invitesQuery.data ?? [];

  const copyToken = async (tok: string) => {
    try {
      await navigator.clipboard.writeText(tok);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 2000);
    } catch {
      setError("Could not copy token automatically — select and copy it manually.");
    }
  };

  return (
    <div className="page-stack">
      <div className="page-header">
        <div>
          <h1 className="page-title">Team &amp; Access</h1>
          <p className="muted-sm">
            Clinicians in {user.ward_name}. New staff can only join using an Admin invite code.
          </p>
        </div>
      </div>

      {notice && <div className="banner banner-success">{notice}</div>}
      {error && <div className="banner banner-danger">{error}</div>}

      {/* Clinician Directory */}
      <div className="panel stack-md">
        <div className="panel-head-row">
          <div className="title-inline">
            <Users size={18} />
            <h2 className="panel-title">Ward Clinicians ({members.length})</h2>
          </div>
        </div>

        <div className="clean-table-wrap">
          <table className="clean-table">
            <thead>
              <tr>
                <th>Clinician</th>
                <th>Role</th>
                <th>Status</th>
                <th>Joined</th>
                {isAdmin && <th />}
              </tr>
            </thead>
            <tbody>
              {members.map((m) => {
                const isSelf = m.id === user.id;
                const isDeleted = m.email.endsWith("@deleted.example.com");
                return (
                  <tr key={m.id}>
                    <td>
                      <div className="title-inline">
                        <AvatarBadge name={m.full_name} avatarUrl={m.avatar_data_url} size="sm" />
                        <div>
                          <strong>
                            {formatClinicianName(m.full_name)} {isSelf && <span className="muted-xs">(You)</span>}
                          </strong>
                          <div className="muted-xs">{m.email}</div>
                        </div>
                      </div>
                    </td>
                    <td>
                      {isAdmin && !isSelf && !isDeleted ? (
                        <select
                          className="inline-select"
                          aria-label={`Role for ${m.full_name}`}
                          value={m.role}
                          disabled={memberMut.isPending}
                          onChange={(e) =>
                            memberMut.mutate({ id: m.id, payload: { role: e.target.value as Role } })
                          }
                        >
                          {ROLES.map((r) => (
                            <option key={r} value={r}>{r}</option>
                          ))}
                        </select>
                      ) : (
                        <span className="count-pill">{m.role}</span>
                      )}
                    </td>
                    <td>
                      <span className={`pill ${m.is_active ? "pill-normal" : "pill-neutral"}`}>
                        {m.is_active ? "Active" : isDeleted ? "Deleted" : "Disabled"}
                      </span>
                    </td>
                    <td className="muted-xs tabular">{formatShortTimestamp(m.created_at)}</td>
                    {isAdmin && (
                      <td className="text-right">
                        {!isSelf && !isDeleted && (
                          <button
                            type="button"
                            className="btn-secondary-sm"
                            disabled={memberMut.isPending}
                            onClick={() =>
                              memberMut.mutate({ id: m.id, payload: { is_active: !m.is_active } })
                            }
                          >
                            {m.is_active ? "Disable" : "Reactivate"}
                          </button>
                        )}
                      </td>
                    )}
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      </div>

      {/* Admin Single-Use Invites */}
      {isAdmin && (
        <div className="panel stack-md">
          <div className="panel-head-row">
            <div>
              <div className="title-inline">
                <UserCog size={18} />
                <h2 className="panel-title">Invite Clinicians</h2>
              </div>
              <p className="muted-sm">Create a one-time 24-hour invite code for a new team member.</p>
            </div>
            <div className="row-actions">
              <select
                className="inline-select"
                aria-label="Invite Role"
                value={inviteRole}
                onChange={(e) => setInviteRole(e.target.value as Role)}
              >
                <option value="Nurse">Nurse</option>
                <option value="Resident">Resident</option>
                <option value="Surgeon">Surgeon</option>
                <option value="Admin">Admin</option>
              </select>
              <button
                type="button"
                className="btn-primary"
                disabled={inviteMut.isPending}
                onClick={() => inviteMut.mutate()}
              >
                <KeyRound size={15} /> {inviteMut.isPending ? "Creating..." : "Create Invite Code"}
              </button>
            </div>
          </div>

          {latestInvite && (
            <div className="banner banner-success stack-xs">
              <div className="panel-head-row">
                <strong>New {latestInvite.role} Invite Code (copy now — shown once)</strong>
                <button
                  type="button"
                  className="btn-secondary-sm"
                  onClick={() => void copyToken(latestInvite.invite_token)}
                >
                  {copied ? <Check size={13} /> : <Copy size={13} />}
                  {copied ? "Copied" : "Copy Code"}
                </button>
              </div>
              <code className="token-code">{latestInvite.invite_token}</code>
            </div>
          )}

          {invites.length > 0 && (
            <div className="clean-table-wrap">
              <table className="clean-table">
                <thead>
                  <tr>
                    <th>Role</th>
                    <th>Status</th>
                    <th>Created</th>
                    <th>Expires</th>
                    <th />
                  </tr>
                </thead>
                <tbody>
                  {invites.map((inv) => (
                    <tr key={inv.id}>
                      <td><strong>{inv.role}</strong></td>
                      <td>
                        <span
                          className={`pill ${
                            inv.status === "active"
                              ? "pill-normal"
                              : inv.status === "used"
                              ? "pill-neutral"
                              : "pill-warning"
                          }`}
                        >
                          {inv.status}
                        </span>
                      </td>
                      <td className="muted-xs tabular">{formatShortTimestamp(inv.created_at)}</td>
                      <td className="muted-xs tabular">{formatShortTimestamp(inv.expires_at)}</td>
                      <td className="text-right">
                        {inv.status === "active" && (
                          <button
                            type="button"
                            className="btn-secondary-sm"
                            disabled={revokeInviteMut.isPending}
                            onClick={() => revokeInviteMut.mutate(inv.id)}
                          >
                            <Trash2 size={13} /> Revoke
                          </button>
                        )}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
        </div>
      )}

      {/* Admin Ward Settings */}
      {isAdmin && (
        <form
          className="panel stack-md"
          onSubmit={(e) => {
            e.preventDefault();
            wardMut.mutate();
          }}
        >
          <div className="title-inline">
            <Building2 size={18} />
            <h2 className="panel-title">Ward Settings</h2>
          </div>
          <div className="grid-2">
            <label className="field">
              <span>Ward Name</span>
              <input
                required
                minLength={2}
                value={wardName}
                onChange={(e) => setWardName(e.target.value)}
              />
            </label>
            <label className="field">
              <span>Clinical Specialty</span>
              <input
                required
                minLength={2}
                value={wardSpec}
                onChange={(e) => setWardSpec(e.target.value)}
              />
            </label>
          </div>
          <div>
            <button type="submit" className="btn-primary" disabled={wardMut.isPending}>
              {wardMut.isPending ? "Saving..." : "Save Ward Settings"}
            </button>
          </div>
        </form>
      )}
    </div>
  );
};
