import React, { useMemo, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { AlertTriangle, CheckCircle2, Download, RefreshCw, ShieldCheck } from "lucide-react";
import { api } from "../api/client";
import type { UserProfile } from "../api/types";
import { downloadCsv, formatShortTimestamp } from "../utils/clinical";

interface Props {
  user: UserProfile;
}

export const GovernancePanel: React.FC<Props> = ({ user }) => {
  const [tab, setTab] = useState<"model" | "audit">("model");
  const [actionFilter, setActionFilter] = useState<string>("ALL");
  const canAudit = user.role === "Admin" || user.role === "Surgeon";

  const modelQuery = useQuery({
    queryKey: ["model-status"],
    queryFn: () => api.getModelStatus(),
  });

  const verifyQuery = useQuery({
    queryKey: ["audit-verify"],
    queryFn: () => api.verifyAudit(),
    enabled: canAudit,
  });

  const eventsQuery = useQuery({
    queryKey: ["audit-events"],
    queryFn: () => api.listAuditEvents(),
    enabled: canAudit,
  });

  const m = modelQuery.data;
  const v = verifyQuery.data;
  // Backend returns AuditEvent.seq.desc() (newest first) — preserve newest-first ordering
  const events = eventsQuery.data ?? [];

  const actionTypes = useMemo(() => {
    const s = new Set(events.map((e) => e.action));
    return ["ALL", ...Array.from(s).sort()];
  }, [events]);

  const filteredEvents = useMemo(
    () => (actionFilter === "ALL" ? events : events.filter((e) => e.action === actionFilter)),
    [events, actionFilter]
  );

  const exportAuditCsv = () => {
    downloadCsv(
      "flapguard_ward_audit_log.csv",
      ["Seq", "Timestamp (UTC)", "Action", "Resource Type", "Resource ID", "Detail", "SHA-256 Hash"],
      filteredEvents.map((ev) => [
        ev.seq,
        ev.occurred_at_iso,
        ev.action,
        ev.resource_type,
        ev.resource_id,
        ev.detail,
        ev.event_hash,
      ])
    );
  };

  return (
    <div className="page-stack">
      <div className="page-header">
        <div>
          <h1 className="page-title">AI Confidence &amp; Activity Log</h1>
          <p className="muted-sm">
            How the AI estimates risk honestly, plus a tamper-proof log of every ward action.
          </p>
        </div>

        <div className="segmented-track compact nowrap-track">
          <button
            type="button"
            className={`seg-btn ${tab === "model" ? "active" : ""}`}
            onClick={() => setTab("model")}
          >
            AI Accuracy
          </button>
          <button
            type="button"
            className={`seg-btn ${tab === "audit" ? "active" : ""}`}
            onClick={() => setTab("audit")}
          >
            Activity Log
          </button>
        </div>
      </div>

      {tab === "model" && (
        <div className="panel stack-md">
          <div>
            <h2 className="panel-title">AI Confidence &amp; Accuracy (90% Range)</h2>
            <p className="muted-sm">
              Instead of a blind single guess, the AI reports a 90% confidence range. Always confirm findings at bedside.
            </p>
          </div>

          {m && (
            <>
              <div className="vitals-strip">
                <div className="vital-tile">
                  <span className="vital-label">90% Range Accuracy</span>
                  <strong className="vital-val tabular">{(m.empirical_coverage_90 * 100).toFixed(1)}%</strong>
                </div>
                <div className="vital-tile">
                  <span className="vital-label">Avg Outcomes Listed</span>
                  <strong className="vital-val tabular">{m.mean_conformal_set_size.toFixed(2)}</strong>
                </div>
                <div className="vital-tile">
                  <span className="vital-label">Test Accuracy</span>
                  <strong className="vital-val tabular">{(m.test_accuracy * 100).toFixed(1)}%</strong>
                </div>
                <div className="vital-tile">
                  <span className="vital-label">Confirmed Bedside Cases</span>
                  <strong className="vital-val tabular">{m.verified_clinical_outcomes_count}</strong>
                </div>
              </div>

              <div className="muted-xs tabular">
                <strong>Version:</strong> {m.model_version} &middot; <strong>Brier Score:</strong> {m.test_brier_compromise.toFixed(4)}
                <div style={{ marginTop: 4 }}>{m.dataset_basis}</div>
              </div>

              <div className="banner banner-warn">
                <AlertTriangle size={16} /> {m.regulatory_notice}
              </div>
            </>
          )}
        </div>
      )}

      {tab === "audit" && (
        <div className="panel stack-md">
          <div className="panel-head-row">
            <div>
              <h2 className="panel-title">Tamper-Proof Activity Log</h2>
              <p className="muted-sm">Newest events first. Every check and alert is cryptographically linked (SHA-256) so records cannot be secretly altered.</p>
            </div>
            {canAudit && (
              <div className="row-actions">
                <select
                  className="inline-select"
                  aria-label="Filter Audit Actions"
                  value={actionFilter}
                  onChange={(e) => setActionFilter(e.target.value)}
                >
                  {actionTypes.map((act) => (
                    <option key={act} value={act}>
                      {act === "ALL" ? "All Actions" : act}
                    </option>
                  ))}
                </select>
                <button type="button" className="btn-secondary-sm" onClick={exportAuditCsv}>
                  <Download size={13} /> Export CSV
                </button>
                <button
                  type="button"
                  className="btn-secondary-sm"
                  onClick={() => {
                    void verifyQuery.refetch();
                    void eventsQuery.refetch();
                  }}
                >
                  <RefreshCw size={13} /> Check Integrity
                </button>
              </div>
            )}
          </div>

          {!canAudit ? (
            <div className="empty-state">
              <ShieldCheck size={24} />
              <p>Audit log inspection is restricted to Ward Admin and Surgeon roles.</p>
            </div>
          ) : (
            <>
              {v && (
                <div className={`banner ${v.valid ? "banner-success" : "banner-danger"}`}>
                  <div className="banner-title-row">
                    {v.valid ? <CheckCircle2 size={16} /> : <AlertTriangle size={16} />}
                    <strong>
                      {v.valid
                        ? `All ${v.checked_events} activity records verified intact.`
                        : `Tamper Detected at sequence #${v.broken_seq}!`}
                    </strong>
                  </div>
                </div>
              )}

              <div className="clean-table-wrap">
                <table className="clean-table">
                  <thead>
                    <tr>
                      <th>#</th>
                      <th>Time</th>
                      <th>Action</th>
                      <th>Detail</th>
                      <th>SHA-256</th>
                    </tr>
                  </thead>
                  <tbody>
                    {filteredEvents.map((ev) => (
                      <tr key={ev.seq}>
                        <td className="tabular muted-xs">{ev.seq}</td>
                        <td className="tabular muted-xs">{formatShortTimestamp(ev.occurred_at_iso)}</td>
                        <td><code className="action-tag">{ev.action}</code></td>
                        <td className="muted-xs">{ev.detail}</td>
                        <td className="tabular muted-xs"><code>{ev.event_hash.slice(0, 12)}</code></td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            </>
          )}
        </div>
      )}
    </div>
  );
};
