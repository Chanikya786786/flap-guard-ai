import React, { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Check, CheckCircle2, ClipboardList, Clock, Copy, Printer } from "lucide-react";
import { api } from "../api/client";
import type { ShiftHandoff, UserProfile } from "../api/types";
import { formatClinicianName, formatShortTimestamp } from "../utils/clinical";

interface Props {
  user: UserProfile;
}

function parseSbarLines(sbarText: string) {
  const lines = sbarText
    .split(/\r?\n/)
    .map((l) => l.trim())
    .filter(Boolean);
  let outgoing = "Ward Clinician";
  let activeCount = "0";
  let alertCount = "0";
  const patientLines: string[] = [];

  for (const line of lines) {
    if (line.includes("Outgoing:")) {
      const m = line.match(/Outgoing:\s*(.+)$/);
      if (m) outgoing = m[1].trim();
    } else if (line.startsWith("Active Patients:")) {
      const m = line.match(/Active Patients:\s*(\d+)\s*\|\s*Open Alerts:\s*(\d+)/);
      if (m) {
        activeCount = m[1];
        alertCount = m[2];
      }
    } else if (line.startsWith("- ")) {
      patientLines.push(line.slice(2));
    }
  }
  return { outgoing: formatClinicianName(outgoing), activeCount, alertCount, patientLines };
}

export const HandoffPanel: React.FC<Props> = ({ user }) => {
  const qc = useQueryClient();
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [err, setErr] = useState<string | null>(null);

  const handoffsQuery = useQuery({
    queryKey: ["handoffs"],
    queryFn: () => api.listHandoffs(),
    refetchInterval: 5000,
  });

  const createMut = useMutation({
    mutationFn: () => api.createHandoff(),
    onSuccess: () => {
      setErr(null);
      setNotice("Shift handoff created. Waiting for incoming clinician to sign off.");
      void qc.invalidateQueries({ queryKey: ["handoffs"] });
      void qc.invalidateQueries({ queryKey: ["audit-verify"] });
    },
    onError: (e) => setErr(e instanceof Error ? e.message : "Could not create handoff."),
  });

  const signMut = useMutation({
    mutationFn: (id: string) => api.signOffHandoff(id),
    onSuccess: () => {
      setErr(null);
      setNotice("Shift handoff acknowledged and signed off.");
      void qc.invalidateQueries({ queryKey: ["handoffs"] });
    },
    onError: (e) => setErr(e instanceof Error ? e.message : "Sign-off failed."),
  });

  const handleCopy = async (h: ShiftHandoff) => {
    try {
      await navigator.clipboard.writeText(h.sbar_text);
      setCopiedId(h.id);
      window.setTimeout(() => setCopiedId((cur) => (cur === h.id ? null : cur)), 2000);
    } catch {
      setErr("Clipboard copy unavailable in this browser context.");
    }
  };

  const handoffs = handoffsQuery.data ?? [];

  return (
    <div className="page-stack">
      <div className="page-header">
        <div>
          <h1 className="page-title">Shift Handoffs</h1>
          <p className="muted-sm">
            Create a shift summary for the incoming clinician to review and sign off.
          </p>
        </div>
        <div className="row-actions no-print">
          <button type="button" className="btn-secondary" disabled={handoffs.length === 0} onClick={() => window.print()}>
            <Printer size={15} /> Print
          </button>
          <button
            type="button"
            className="btn-primary"
            disabled={createMut.isPending}
          onClick={() => createMut.mutate()}
        >
            <ClipboardList size={15} /> {createMut.isPending ? "Saving..." : "Create Handoff"}
          </button>
        </div>
      </div>

      {notice && <div className="banner banner-success">{notice}</div>}
      {err && <div className="banner banner-danger">{err}</div>}

      {handoffs.length === 0 ? (
        <div className="panel empty-state">
          <ClipboardList size={26} />
          <p>No shift handoff snapshots recorded yet.</p>
        </div>
      ) : (
        <div className="stack-md">
          {handoffs.map((h) => {
            const parsed = parseSbarLines(h.sbar_text);
            const signed = Boolean(h.acknowledged_at);
            const isOwn = h.outgoing_user_id === user.id;

            return (
              <div key={h.id} className="panel handoff-card">
                <div className="panel-head-row">
                  <div className="title-inline">
                    <span className={`pill ${signed ? "pill-normal" : "pill-warning"}`}>
                      {signed ? <CheckCircle2 size={12} /> : <Clock size={12} />}
                      {signed ? "Signed Off" : "Awaiting Incoming Sign-Off"}
                    </span>
                    <span className="muted-xs tabular">{formatShortTimestamp(h.created_at)}</span>
                  </div>

                  <div className="row-actions">
                    <button
                      type="button"
                      className="btn-secondary-sm"
                      onClick={() => void handleCopy(h)}
                    >
                      {copiedId === h.id ? <Check size={13} /> : <Copy size={13} />}
                      {copiedId === h.id ? "Copied" : "Copy Summary"}
                    </button>
                    {!signed && (
                      <button
                        type="button"
                        className={isOwn ? "btn-muted-disabled" : "btn-primary-sm"}
                        disabled={isOwn || signMut.isPending}
                        title={isOwn ? "An incoming clinician other than the author must sign off." : "Accept shift handoff"}
                        onClick={() => signMut.mutate(h.id)}
                      >
                        {isOwn ? "Waiting for Incoming Clinician" : "Accept & Sign Off"}
                      </button>
                    )}
                  </div>
                </div>

                <div className="handoff-meta-strip">
                  <span>Outgoing: <strong>{parsed.outgoing}</strong></span>
                  <span className="count-pill tabular">
                    {parsed.activeCount} Active {Number(parsed.activeCount) === 1 ? "Patient" : "Patients"}
                  </span>
                  <span className={`count-pill tabular ${Number(parsed.alertCount) > 0 ? "danger-tint" : ""}`}>
                    {parsed.alertCount} Open {Number(parsed.alertCount) === 1 ? "Alert" : "Alerts"}
                  </span>
                </div>

                {parsed.patientLines.length > 0 ? (
                  <ul className="handoff-patient-list">
                    {parsed.patientLines.map((line, idx) => (
                      <li key={idx}>{line}</li>
                    ))}
                  </ul>
                ) : (
                  <p className="muted-sm">No active patients were enrolled at snapshot time.</p>
                )}
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
};
