import React, { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ArrowRight, Bell, CheckCircle2, X } from "lucide-react";
import { api } from "../api/client";
import type { ActionCode, ClinicalAlert, Patient } from "../api/types";
import { formatShortTimestamp } from "../utils/clinical";

export const ACTION_CODE_LABELS: Record<ActionCode, string> = {
  bedside_normal: "Bedside Exam Normal",
  probe_repositioned: "Probe Repositioned / Artifact Cleared",
  attending_notified: "Attending Microsurgeon Notified",
  or_takeback_initiated: "OR Take-Back Initiated",
  anticoagulation_adjusted: "Anticoagulation / Leech Therapy Adjusted",
  other: "Other Documented Clinical Action",
};

interface ModalProps {
  alert: ClinicalAlert;
  pending: boolean;
  onCancel: () => void;
  onConfirm: (code: ActionCode, note: string) => void;
}

export const AlertAckModal: React.FC<ModalProps> = ({
  alert,
  pending,
  onCancel,
  onConfirm,
}) => {
  const [actionCode, setActionCode] = useState<ActionCode | "">("");
  const [note, setNote] = useState("");

  return (
    <div className="modal-backdrop" role="dialog" aria-modal="true" aria-label="Acknowledge Clinical Alert">
      <div className="modal-card">
        <div className="panel-head-row">
          <h3>Acknowledge Clinical Alert</h3>
          <button type="button" className="icon-btn" aria-label="Close" onClick={onCancel}>
            <X size={16} />
          </button>
        </div>
        <p className="muted-sm">{alert.summary}</p>
        <label className="field">
          <span>Bedside Action Taken</span>
          <select
            aria-label="Mandatory Bedside Action Code"
            value={actionCode}
            onChange={(e) => setActionCode(e.target.value as ActionCode | "")}
          >
            <option value="">Choose action taken at bedside...</option>
            {(Object.keys(ACTION_CODE_LABELS) as ActionCode[]).map((code) => (
              <option key={code} value={code}>
                {ACTION_CODE_LABELS[code]}
              </option>
            ))}
          </select>
        </label>
        <label className="field">
          <span>Clinical Note (Optional)</span>
          <input
            value={note}
            onChange={(e) => setNote(e.target.value)}
            placeholder="e.g. Pink flap, brisk capillary refill 2s, attending aware"
          />
        </label>
        <div className="row-actions">
          <button
            type="button"
            className="btn-primary"
            disabled={!actionCode || pending}
            onClick={() => actionCode && onConfirm(actionCode, note.trim())}
          >
            {pending ? "Recording..." : "Confirm Acknowledgement"}
          </button>
          <button type="button" className="btn-secondary" onClick={onCancel}>
            Cancel
          </button>
        </div>
      </div>
    </div>
  );
};

interface AlertsPanelProps {
  patients?: Patient[];
  onOpenPatient?: (patientId: string) => void;
}

export const AlertsPanel: React.FC<AlertsPanelProps> = ({ patients = [], onOpenPatient }) => {
  const qc = useQueryClient();
  const [filter, setFilter] = useState<"open" | "acknowledged">("open");
  const [ackTarget, setAckTarget] = useState<ClinicalAlert | null>(null);

  const alertsQuery = useQuery({
    queryKey: ["alerts", filter],
    queryFn: () => api.listAlerts(filter),
    refetchInterval: 3000,
  });

  const ackMut = useMutation({
    mutationFn: ({ id, code, note }: { id: string; code: ActionCode; note: string }) =>
      api.acknowledgeAlert(id, code, note),
    onSuccess: () => {
      setAckTarget(null);
      void qc.invalidateQueries({ queryKey: ["alerts"] });
    },
  });

  const patientMap = new Map(patients.map((p) => [p.id, p]));
  const alerts = alertsQuery.data ?? [];

  return (
    <div className="page-stack">
      <div className="page-header">
        <div>
          <h1 className="page-title">Clinical Alerts</h1>
          <p className="muted-sm">
            Repeated alerts for the same patient are grouped automatically. Pick the bedside action taken to resolve an alert.
          </p>
        </div>
        <div className="segmented-track compact nowrap-track">
          <button
            type="button"
            className={`seg-btn ${filter === "open" ? "active" : ""}`}
            onClick={() => setFilter("open")}
          >
            Needs Action
          </button>
          <button
            type="button"
            className={`seg-btn ${filter === "acknowledged" ? "active" : ""}`}
            onClick={() => setFilter("acknowledged")}
          >
            Resolved
          </button>
        </div>
      </div>

      <div className="panel stack-md">
        {alerts.length === 0 ? (
          <div className="empty-state">
            <CheckCircle2 size={26} />
            <p>No {filter === "open" ? "active alerts requiring action" : "resolved alerts yet"}.</p>
          </div>
        ) : (
          <div className="stack-sm">
            {alerts.map((a) => {
              const pat = patientMap.get(a.patient_id);
              return (
                <div key={a.id} className="alert-card">
                  <div className="alert-card-head">
                    <div className="title-inline">
                      <Bell size={15} />
                      <strong>{pat ? `${pat.full_name} (${pat.mrn})` : a.etiology}</strong>
                      <span className={`pill pill-${a.severity}`}>{a.severity}</span>
                      {a.occurrence_count > 1 && (
                        <span className="count-pill tabular">×{a.occurrence_count} repeated</span>
                      )}
                    </div>
                    <span className="muted-xs tabular">
                      Last: {formatShortTimestamp(a.last_triggered_at)}
                    </span>
                  </div>
                  <p className="alert-summary">{a.summary}</p>
                  {a.status === "open" ? (
                    <div className="row-actions">
                      <button
                        type="button"
                        className="btn-primary-sm"
                        onClick={() => setAckTarget(a)}
                      >
                        Resolve Alert
                      </button>
                      {onOpenPatient && pat && (
                        <button
                          type="button"
                          className="btn-secondary-sm"
                          onClick={() => onOpenPatient(pat.id)}
                        >
                          Open Chart <ArrowRight size={13} />
                        </button>
                      )}
                    </div>
                  ) : (
                    <div className="panel-head-row">
                      <p className="muted-xs">
                        Action: <strong>{a.action_code ? ACTION_CODE_LABELS[a.action_code] : "Recorded"}</strong>
                        {a.action_note ? ` \u2014 ${a.action_note}` : ""}
                      </p>
                      {onOpenPatient && pat && (
                        <button
                          type="button"
                          className="btn-secondary-sm"
                          onClick={() => onOpenPatient(pat.id)}
                        >
                          Open Chart <ArrowRight size={13} />
                        </button>
                      )}
                    </div>
                  )}
                </div>
              );
            })}
          </div>
        )}
      </div>

      {ackTarget && (
        <AlertAckModal
          alert={ackTarget}
          pending={ackMut.isPending}
          onCancel={() => setAckTarget(null)}
          onConfirm={(code, note) => ackMut.mutate({ id: ackTarget.id, code, note })}
        />
      )}
    </div>
  );
};
