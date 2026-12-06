import React, { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { CheckCircle2, Copy, KeyRound, ShieldAlert, ShieldCheck } from "lucide-react";
import { api } from "../api/client";
import type { InviteResponse, Role, UserProfile } from "../api/types";

interface Props {
  user: UserProfile;
}

export const GovernancePanel: React.FC<Props> = ({ user }) => {
  const canAudit = user.role === "Admin" || user.role === "Surgeon";
  const isAdmin = user.role === "Admin";

  const qc = useQueryClient();
  const [inviteRole, setInviteRole] = useState<Role>("Nurse");
  const [latestInvite, setLatestInvite] = useState<InviteResponse | null>(null);
  const [copiedToken, setCopiedToken] = useState(false);

  const modelQuery = useQuery({
    queryKey: ["modelStatus"],
    queryFn: () => api.getModelStatus(),
  });

  const auditVerifyQuery = useQuery({
    queryKey: ["auditVerify"],
    queryFn: () => api.verifyAudit(),
    enabled: canAudit,
  });

  const auditEventsQuery = useQuery({
    queryKey: ["auditEvents"],
    queryFn: () => api.listAuditEvents(),
    enabled: canAudit,
  });

  const inviteMut = useMutation({
    mutationFn: () => api.createInvite(inviteRole, 24),
    onSuccess: (inv) => {
      setLatestInvite(inv);
      setCopiedToken(false);
      void qc.invalidateQueries({ queryKey: ["auditVerify"] });
      void qc.invalidateQueries({ queryKey: ["auditEvents"] });
    },
  });

  const ms = modelQuery.data;

  return (
    <div className="stack-lg">
      <div className="panel stack-sm">
        <h2 className="panel-title">Conformal Model Calibration &amp; Transparency</h2>
        {ms && (
          <>
            <div className="vitals-strip tabular">
              <div className="vital-cell">
                <span className="vital-num">{(ms.empirical_coverage_90 * 100).toFixed(1)}%</span>
                <span className="vital-lbl">Empirical 90% Coverage</span>
              </div>
              <div className="vital-cell">
                <span className="vital-num">{ms.mean_conformal_set_size.toFixed(2)}</span>
                <span className="vital-lbl">Mean Set Size</span>
              </div>
              <div className="vital-cell">
                <span className="vital-num">{(ms.test_accuracy * 100).toFixed(1)}%</span>
                <span className="vital-lbl">Held-Out Synthetic Acc</span>
              </div>
              <div className="vital-cell">
                <span className="vital-num">{ms.verified_clinical_outcomes_count}</span>
                <span className="vital-lbl">Verified Ward Outcomes</span>
              </div>
            </div>
            <p className="muted-sm">
              <strong>Version:</strong> {ms.model_version} &middot;{" "}
              <strong>Brier Score:</strong> {ms.test_brier_compromise.toFixed(4)}
            </p>
            <p className="muted-xs">{ms.dataset_basis}</p>
            <div className="banner banner-warn">{ms.regulatory_notice}</div>
          </>
        )}
      </div>

      {isAdmin && (
        <div className="panel stack-sm">
          <div className="panel-head-row">
            <div>
              <h3 className="panel-title">Clinician Ward Invites</h3>
              <p className="muted-sm">
                Open self-registration is disabled. Generate a single-use 24h invite token for a verified clinician.
              </p>
            </div>
          </div>
          <div className="row-actions">
            <select
              className="styled-select"
              aria-label="Invite Role"
              value={inviteRole}
              onChange={(e) => setInviteRole(e.target.value as Role)}
            >
              <option value="Surgeon">Surgeon</option>
              <option value="Nurse">Nurse</option>
              <option value="Resident">Resident</option>
              <option value="Admin">Admin</option>
            </select>
            <button
              type="button"
              className="btn-primary"
              disabled={inviteMut.isPending}
              onClick={() => inviteMut.mutate()}
            >
              <KeyRound size={14} /> Generate Invite Token
            </button>
          </div>
          {latestInvite && (
            <div className="banner banner-success">
              <div className="panel-head-row">
                <strong>Single-Use {latestInvite.role} Token:</strong>
                <button
                  type="button"
                  className="btn-ghost-sm"
                  onClick={() => {
                    void navigator.clipboard.writeText(latestInvite.invite_token);
                    setCopiedToken(true);
                  }}
                >
                  <Copy size={13} /> {copiedToken ? "Copied" : "Copy Token"}
                </button>
              </div>
              <code className="token-code">{latestInvite.invite_token}</code>
            </div>
          )}
        </div>
      )}

      {canAudit && (
        <div className="panel stack-sm">
          <div className="panel-head-row">
            <div>
              <h3 className="panel-title">Tamper-Evident Audit Chain</h3>
              <p className="muted-sm">Per-ward SHA-256 hash chain over every security and clinical event.</p>
            </div>
            <button
              type="button"
              className="btn-secondary"
              onClick={() => {
                void auditVerifyQuery.refetch();
                void auditEventsQuery.refetch();
              }}
            >
              Verify Hash Chain
            </button>
          </div>

          {auditVerifyQuery.data && (
            <div
              className={`banner ${
                auditVerifyQuery.data.valid ? "banner-success" : "banner-danger"
              }`}
            >
              {auditVerifyQuery.data.valid ? <ShieldCheck size={16} /> : <ShieldAlert size={16} />}
              {auditVerifyQuery.data.valid
                ? `Integrity Verified \u2014 ${auditVerifyQuery.data.checked_events} sequential hash-chained events intact.`
                : `TAMPER DETECTED at sequence #${auditVerifyQuery.data.broken_seq}!`}
            </div>
          )}

          <div className="audit-table-wrap">
            <table className="audit-table tabular">
              <thead>
                <tr>
                  <th>#</th>
                  <th>Action</th>
                  <th>Resource</th>
                  <th>Detail</th>
                  <th>SHA-256 Prefix</th>
                </tr>
              </thead>
              <tbody>
                {(auditEventsQuery.data ?? []).slice(0, 20).map((ev) => (
                  <tr key={ev.seq}>
                    <td>{ev.seq}</td>
                    <td>{ev.action}</td>
                    <td>{ev.resource_type}</td>
                    <td>{ev.detail}</td>
                    <td>
                      <code>{ev.event_hash.slice(0, 12)}</code>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </div>
      )}

      {!canAudit && (
        <div className="panel">
          <p className="muted-sm">
            <CheckCircle2 size={14} /> Signed in as <strong>{user.role}</strong>. Full audit-chain verification is restricted to Surgeon and Admin roles.
          </p>
        </div>
      )}
    </div>
  );
};
