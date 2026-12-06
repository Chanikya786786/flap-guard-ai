import React, { useMemo, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { AlertTriangle, Ban, CheckCircle2, ClipboardCheck } from "lucide-react";
import { api } from "../api/client";
import type {
  ArterialDoppler,
  Assessment,
  CapillaryRefill,
  FlapTurgor,
  OutcomeRecord,
  Patient,
  PinprickBleeding,
  UserProfile,
  VisionAnalyzeResponse,
} from "../api/types";
import {
  computeLiveDeltaT,
  formatHoursPostOp,
  formatShortTimestamp,
  previewProbeArtifactWarning,
} from "../utils/clinical";
import { TimeScaledTrendChart } from "./TimeScaledTrendChart";
import { VisionReticleCapture } from "./VisionReticleCapture";

interface Props {
  patient: Patient;
  user: UserProfile;
}

export const PatientWorkspace: React.FC<Props> = ({ patient, user }) => {
  const qc = useQueryClient();

  const seriesQuery = useQuery({
    queryKey: ["series", patient.id],
    queryFn: () => api.getPatientSeries(patient.id, true),
  });

  const outcomesQuery = useQuery({
    queryKey: ["outcomes", patient.id],
    queryFn: () => api.listOutcomes(patient.id),
  });

  // Bedside Assess Form State
  const [flapTemp, setFlapTemp] = useState("");
  const [controlTemp, setControlTemp] = useState("");
  const [spo2, setSpo2] = useState("");
  const [doppler, setDoppler] = useState("");
  const [capRefill, setCapRefill] = useState<CapillaryRefill | "">("");
  const [turgor, setTurgor] = useState<FlapTurgor | "">("");
  const [pinprick, setPinprick] = useState<PinprickBleeding | "">("");
  const [artDoppler, setArtDoppler] = useState<ArterialDoppler | "">("");
  const [visionRes, setVisionRes] = useState<VisionAnalyzeResponse | null>(null);
  const [formError, setFormError] = useState<string | null>(null);
  const [lastSubmitted, setLastSubmitted] = useState<Assessment | null>(null);

  // Soft-Void Modal State
  const [voidTarget, setVoidTarget] = useState<Assessment | null>(null);
  const [voidReason, setVoidReason] = useState("");

  // Verified Outcome State (Surgeon/Admin)
  const [showOutcomeForm, setShowOutcomeForm] = useState(false);
  const [confirmedDiag, setConfirmedDiag] =
    useState<OutcomeRecord["confirmed_diagnosis"]>("Normal");
  const [verifMethod, setVerifMethod] =
    useState<OutcomeRecord["verification_method"]>("bedside_exam");
  const [outcomeNotes, setOutcomeNotes] = useState("");

  const liveDeltaT = useMemo(
    () => computeLiveDeltaT(flapTemp, controlTemp),
    [flapTemp, controlTemp]
  );

  const probeWarning = useMemo(() => {
    const f = flapTemp ? Number.parseFloat(flapTemp) : null;
    const c = controlTemp ? Number.parseFloat(controlTemp) : null;
    const s = spo2 ? Number.parseFloat(spo2) : null;
    const d = doppler ? Number.parseFloat(doppler) : null;
    return previewProbeArtifactWarning({
      flapTemp: Number.isFinite(f) ? f : null,
      controlTemp: Number.isFinite(c) ? c : null,
      deltaT: liveDeltaT,
      spo2: Number.isFinite(s) ? s : null,
      doppler: Number.isFinite(d) ? d : null,
    });
  }, [flapTemp, controlTemp, liveDeltaT, spo2, doppler]);

  const recordMut = useMutation({
    mutationFn: () =>
      api.recordAssessment(patient.id, {
        flap_temp_c: flapTemp ? Number.parseFloat(flapTemp) : null,
        control_temp_c: controlTemp ? Number.parseFloat(controlTemp) : null,
        tissue_spo2_pct: spo2 ? Number.parseFloat(spo2) : null,
        doppler_flow_cms: doppler ? Number.parseFloat(doppler) : null,
        capillary_refill: capRefill || null,
        flap_turgor: turgor || null,
        pinprick_bleeding: pinprick || null,
        arterial_doppler: artDoppler || null,
        visual_delta_a: visionRes?.quality_passed ? visionRes.delta_a : null,
        visual_delta_l: visionRes?.quality_passed ? visionRes.delta_l : null,
      }),
    onSuccess: (created) => {
      setLastSubmitted(created);
      setFormError(null);
      setFlapTemp("");
      setControlTemp("");
      setSpo2("");
      setDoppler("");
      setCapRefill("");
      setTurgor("");
      setPinprick("");
      setArtDoppler("");
      void qc.invalidateQueries({ queryKey: ["series", patient.id] });
      void qc.invalidateQueries({ queryKey: ["alerts"] });
    },
    onError: (err) => {
      setFormError(err instanceof Error ? err.message : "Could not record assessment.");
    },
  });

  const voidMut = useMutation({
    mutationFn: () => {
      if (!voidTarget) throw new Error("No assessment selected.");
      return api.voidAssessment(voidTarget.id, voidReason.trim());
    },
    onSuccess: () => {
      setVoidTarget(null);
      setVoidReason("");
      void qc.invalidateQueries({ queryKey: ["series", patient.id] });
    },
  });

  const outcomeMut = useMutation({
    mutationFn: () =>
      api.recordOutcome(patient.id, {
        confirmed_diagnosis: confirmedDiag,
        verification_method: verifMethod,
        notes: outcomeNotes.trim(),
      }),
    onSuccess: () => {
      setShowOutcomeForm(false);
      setOutcomeNotes("");
      void qc.invalidateQueries({ queryKey: ["outcomes", patient.id] });
      void qc.invalidateQueries({ queryKey: ["modelStatus"] });
    },
  });

  const assessments = seriesQuery.data ?? [];
  const validAssessments = assessments.filter((a) => !a.is_artifact && !a.entered_in_error);
  const latestValid = validAssessments[validAssessments.length - 1] ?? null;
  const canRecordOutcome = user.role === "Admin" || user.role === "Surgeon";

  return (
    <div className="stack-lg">
      <div className="panel">
        <div className="panel-head-row">
          <div>
            <div className="title-inline">
              <h2>{patient.full_name}</h2>
              {latestValid && (
                <span className={`pill pill-${latestValid.risk_band}`}>
                  {latestValid.classification}
                </span>
              )}
            </div>
            <p className="muted-sm tabular">
              {patient.mrn} &middot; {patient.age}y &middot; {formatHoursPostOp(patient.surgery_completed_at)} &middot; Q{patient.check_interval_hours}h
            </p>
            <p className="flap-subtitle">
              {patient.flap_type} &mdash; {patient.reconstruction_site}
            </p>
          </div>

          {canRecordOutcome && (
            <button
              type="button"
              className="btn-secondary"
              onClick={() => setShowOutcomeForm((v) => !v)}
            >
              <ClipboardCheck size={15} /> Record Confirmed Outcome
            </button>
          )}
        </div>

        {latestValid && (
          <div className="vitals-strip tabular">
            <div className="vital-cell">
              <span className="vital-num">
                {latestValid.temp_delta_c !== null ? `${latestValid.temp_delta_c.toFixed(1)}\u00b0C` : "\u2014"}
              </span>
              <span className="vital-lbl">&Delta;T</span>
            </div>
            <div className="vital-cell">
              <span className="vital-num">
                {latestValid.tissue_spo2_pct !== null ? `${latestValid.tissue_spo2_pct.toFixed(1)}%` : "\u2014"}
              </span>
              <span className="vital-lbl">SpO2</span>
            </div>
            <div className="vital-cell">
              <span className="vital-num">
                {latestValid.doppler_flow_cms !== null ? `${latestValid.doppler_flow_cms.toFixed(1)} cm/s` : "\u2014"}
              </span>
              <span className="vital-lbl">Doppler</span>
            </div>
            <div className="vital-cell">
              <span className="vital-num">
                {latestValid.risk_score !== null ? `${Math.round(latestValid.risk_score * 100)}%` : "\u2014"}
              </span>
              <span className="vital-lbl">
                90% CI{" "}
                {latestValid.risk_interval_low !== null && latestValid.risk_interval_high !== null
                  ? `${Math.round(latestValid.risk_interval_low * 100)}-${Math.round(latestValid.risk_interval_high * 100)}%`
                  : "\u2014"}
              </span>
            </div>
          </div>
        )}

        {latestValid && latestValid.conformal_set.length > 0 && (
          <div className="conformal-row">
            <span className="muted-xs">90% Conformal Set:</span>
            {latestValid.conformal_set.map((cls) => (
              <span
                key={cls}
                className={`conformal-chip ${latestValid.conformal_set.length > 1 ? "uncertain" : ""}`}
              >
                {cls}
              </span>
            ))}
            <span className="muted-xs">&middot; Reliability: {latestValid.reliability}</span>
          </div>
        )}
      </div>

      {showOutcomeForm && canRecordOutcome && (
        <div className="panel">
          <h3 className="panel-title">Record Verified Clinical Outcome</h3>
          <p className="muted-sm">
            Ground-truth diagnosis verified by bedside exam or OR re-exploration (audited).
          </p>
          <div className="grid-2">
            <label className="field">
              <span>Confirmed Diagnosis</span>
              <select
                value={confirmedDiag}
                onChange={(e) =>
                  setConfirmedDiag(e.target.value as OutcomeRecord["confirmed_diagnosis"])
                }
              >
                <option value="Normal">Normal (Viable)</option>
                <option value="Venous Compromise">Venous Compromise</option>
                <option value="Arterial Compromise">Arterial Compromise</option>
              </select>
            </label>
            <label className="field">
              <span>Verification Method</span>
              <select
                value={verifMethod}
                onChange={(e) =>
                  setVerifMethod(e.target.value as OutcomeRecord["verification_method"])
                }
              >
                <option value="bedside_exam">Bedside Exam</option>
                <option value="or_reexploration">OR Re-exploration</option>
                <option value="doppler_confirm">Doppler Confirmation</option>
                <option value="discharge_viable">Discharged Viable</option>
              </select>
            </label>
          </div>
          <label className="field">
            <span>Surgeon Notes (Optional)</span>
            <input
              value={outcomeNotes}
              onChange={(e) => setOutcomeNotes(e.target.value)}
              placeholder="Intra-op pedicle status, hematoma evacuated, etc."
            />
          </label>
          <div className="row-actions">
            <button
              type="button"
              className="btn-primary"
              disabled={outcomeMut.isPending}
              onClick={() => outcomeMut.mutate()}
            >
              {outcomeMut.isPending ? "Saving..." : "Save Verified Outcome"}
            </button>
            <button type="button" className="btn-secondary" onClick={() => setShowOutcomeForm(false)}>
              Cancel
            </button>
          </div>
        </div>
      )}

      <TimeScaledTrendChart assessments={assessments} />

      <div className="panel">
        <div className="panel-head-row">
          <div>
            <h3 className="panel-title">Record Bedside Assessment</h3>
            <p className="muted-sm">
              Enter at least 2 modalities. Detached probes are flagged without triggering false compromise alarms.
            </p>
          </div>
          {liveDeltaT !== null && (
            <div
              className={`live-delta-badge tabular ${liveDeltaT >= 1.8 ? "danger" : "ok"}`}
              data-testid="live-delta-t"
            >
              Live &Delta;T: {liveDeltaT >= 0 ? "+" : ""}
              {liveDeltaT.toFixed(1)}&deg;C
            </div>
          )}
        </div>

        <form
          className="stack-md"
          onSubmit={(e) => {
            e.preventDefault();
            recordMut.mutate();
          }}
        >
          <div className="grid-4">
            <label className="field">
              <span>Flap Temp (&deg;C)</span>
              <input
                type="number"
                step="0.1"
                value={flapTemp}
                onChange={(e) => setFlapTemp(e.target.value)}
                placeholder="35.5 - 37.5"
              />
            </label>
            <label className="field">
              <span>Control Skin (&deg;C)</span>
              <input
                type="number"
                step="0.1"
                value={controlTemp}
                onChange={(e) => setControlTemp(e.target.value)}
                placeholder={"Normal \u0394T < 1.5"}
              />
            </label>
            <label className="field">
              <span>Tissue SpO2 (%)</span>
              <input
                type="number"
                step="0.1"
                value={spo2}
                onChange={(e) => setSpo2(e.target.value)}
                placeholder="Alert < 90%"
              />
            </label>
            <label className="field">
              <span>Doppler (cm/s)</span>
              <input
                type="number"
                step="0.1"
                value={doppler}
                onChange={(e) => setDoppler(e.target.value)}
                placeholder="Alert < 12"
              />
            </label>
          </div>

          {probeWarning && (
            <div className="banner banner-warn" data-testid="probe-warning">
              <AlertTriangle size={15} /> <strong>Pre-Submit Probe Check:</strong> {probeWarning}
            </div>
          )}

          <div className="grid-4">
            <label className="field">
              <span>Capillary Refill</span>
              <select
                value={capRefill}
                onChange={(e) => setCapRefill(e.target.value as CapillaryRefill | "")}
              >
                <option value="">Not recorded</option>
                <option value="1-3s">1-3s (Normal)</option>
                <option value="<1s Brisk">&lt;1s Brisk</option>
                <option value=">3s Slow">&gt;3s Slow</option>
                <option value="Absent">Absent</option>
              </select>
            </label>
            <label className="field">
              <span>Flap Turgor</span>
              <select
                value={turgor}
                onChange={(e) => setTurgor(e.target.value as FlapTurgor | "")}
              >
                <option value="">Not recorded</option>
                <option value="Soft">Soft</option>
                <option value="Tense">Tense</option>
                <option value="Flaccid">Flaccid</option>
              </select>
            </label>
            <label className="field">
              <span>Pinprick Bleeding</span>
              <select
                value={pinprick}
                onChange={(e) => setPinprick(e.target.value as PinprickBleeding | "")}
              >
                <option value="">Not recorded</option>
                <option value="Bright Red">Bright Red</option>
                <option value="Dark Rapid">Dark Rapid</option>
                <option value="Minimal">Minimal</option>
              </select>
            </label>
            <label className="field">
              <span>Arterial Doppler</span>
              <select
                value={artDoppler}
                onChange={(e) => setArtDoppler(e.target.value as ArterialDoppler | "")}
              >
                <option value="">Not recorded</option>
                <option value="Tri">Triphasic</option>
                <option value="Bi">Biphasic</option>
                <option value="Weak">Weak</option>
                <option value="Ven Only">Venous Only</option>
                <option value="Absent">Absent</option>
              </select>
            </label>
          </div>

          <VisionReticleCapture onVisionPassed={setVisionRes} />

          {formError && <div className="banner banner-danger">{formError}</div>}

          {lastSubmitted && (
            <div
              className={`banner ${
                lastSubmitted.is_artifact
                  ? "banner-warn"
                  : lastSubmitted.risk_band === "normal"
                  ? "banner-success"
                  : "banner-danger"
              }`}
            >
              <CheckCircle2 size={15} />{" "}
              <strong>{lastSubmitted.classification}</strong>
              {lastSubmitted.is_artifact
                ? ` \u2014 Probe artifact flagged (${lastSubmitted.artifact_reason}). Risk scoring suppressed.`
                : ` \u2014 Risk ${Math.round((lastSubmitted.risk_score ?? 0) * 100)}% (90% CI ${Math.round(
                    (lastSubmitted.risk_interval_low ?? 0) * 100
                  )}-${Math.round((lastSubmitted.risk_interval_high ?? 0) * 100)}%) | Set: ${lastSubmitted.conformal_set.join(
                    ", "
                  )}`}
            </div>
          )}

          <button type="submit" className="btn-primary" disabled={recordMut.isPending}>
            {recordMut.isPending ? "Evaluating..." : "Submit Bedside Assessment"}
          </button>
        </form>
      </div>

      <div className="panel">
        <div className="panel-head-row">
          <h3 className="panel-title">Assessment Log ({assessments.length})</h3>
          {outcomesQuery.data && outcomesQuery.data.length > 0 && (
            <span className="muted-sm">
              Verified Outcomes: {outcomesQuery.data.length}
            </span>
          )}
        </div>

        {assessments.length === 0 ? (
          <p className="muted-sm">No assessments recorded yet for this patient.</p>
        ) : (
          <div className="log-list">
            {[...assessments].reverse().map((a) => (
              <div
                key={a.id}
                className={`log-item ${a.entered_in_error ? "voided" : ""} ${
                  a.is_artifact ? "artifact" : ""
                }`}
              >
                <div className="log-main">
                  <div className="title-inline">
                    <span className={`pill pill-${a.entered_in_error ? "voided" : a.risk_band}`}>
                      {a.entered_in_error ? "Entered in Error" : a.classification}
                    </span>
                    {!a.is_artifact && !a.entered_in_error && a.risk_score !== null && (
                      <strong className="tabular">
                        {Math.round(a.risk_score * 100)}% (
                        {Math.round((a.risk_interval_low ?? 0) * 100)}&ndash;
                        {Math.round((a.risk_interval_high ?? 0) * 100)}%)
                      </strong>
                    )}
                    <span className="muted-xs tabular">{formatShortTimestamp(a.recorded_at)}</span>
                  </div>
                  <div className="log-vitals tabular">
                    <span>&Delta;T {a.temp_delta_c !== null ? `${a.temp_delta_c.toFixed(1)}\u00b0C` : "\u2014"}</span>
                    <span>SpO2 {a.tissue_spo2_pct !== null ? `${a.tissue_spo2_pct.toFixed(1)}%` : "\u2014"}</span>
                    <span>Doppler {a.doppler_flow_cms !== null ? `${a.doppler_flow_cms.toFixed(1)} cm/s` : "\u2014"}</span>
                  </div>
                  {a.is_artifact && a.artifact_reason && (
                    <p className="muted-xs">Artifact: {a.artifact_reason}</p>
                  )}
                  {a.entered_in_error && a.void_reason && (
                    <p className="muted-xs">Voided: {a.void_reason}</p>
                  )}
                </div>

                {!a.entered_in_error && (
                  <button
                    type="button"
                    className="btn-ghost-sm"
                    onClick={() => {
                      setVoidTarget(a);
                      setVoidReason("");
                    }}
                  >
                    <Ban size={13} /> Void
                  </button>
                )}
              </div>
            ))}
          </div>
        )}
      </div>

      {voidTarget && (
        <div className="modal-backdrop" role="dialog" aria-modal="true" aria-label="Mark Entered in Error">
          <div className="modal-card">
            <h3>Mark Reading Entered in Error</h3>
            <p className="muted-sm">
              Clinical records are never hard-deleted. Voiding excludes this reading from trends while keeping an immutable audit trail.
            </p>
            <label className="field">
              <span>Audit Reason (min 5 characters)</span>
              <input
                autoFocus
                minLength={5}
                value={voidReason}
                onChange={(e) => setVoidReason(e.target.value)}
                placeholder="e.g. Probe fell off patient skin during transfer"
              />
            </label>
            <div className="row-actions">
              <button
                type="button"
                className="btn-danger"
                disabled={voidReason.trim().length < 5 || voidMut.isPending}
                onClick={() => voidMut.mutate()}
              >
                {voidMut.isPending ? "Voiding..." : "Confirm Entered in Error"}
              </button>
              <button type="button" className="btn-secondary" onClick={() => setVoidTarget(null)}>
                Cancel
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
};
