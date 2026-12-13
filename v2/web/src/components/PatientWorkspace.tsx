import React, { useMemo, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Activity,
  AlertTriangle,
  Archive,
  Camera,
  CheckCircle2,
  Download,
  FileCheck2,
  History,
  Pencil,
  Plus,
  Printer,
  RotateCcw,
  Stethoscope,
  X,
} from "lucide-react";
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
  buildFhirR4PatientBundle,
  computeLiveDeltaT,
  derivePatientStatus,
  downloadCsv,
  downloadJson,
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

type WorkspaceTab = "trends" | "check" | "history" | "outcome";

export const PatientWorkspace: React.FC<Props> = ({ patient, user }) => {
  const qc = useQueryClient();
  const [subTab, setSubTab] = useState<WorkspaceTab>("trends");

  // Bedside vitals form state
  const [flapTemp, setFlapTemp] = useState("");
  const [controlTemp, setControlTemp] = useState("");
  const [spo2, setSpo2] = useState("");
  const [doppler, setDoppler] = useState("");
  const [capRefill, setCapRefill] = useState<CapillaryRefill | "">("");
  const [turgor, setTurgor] = useState<FlapTurgor | "">("");
  const [pinprick, setPinprick] = useState<PinprickBleeding | "">("");
  const [artDoppler, setArtDoppler] = useState<ArterialDoppler | "">("");
  const [showPhoto, setShowPhoto] = useState(false);
  const [visionResult, setVisionResult] = useState<VisionAnalyzeResponse | null>(null);
  const [formError, setFormError] = useState<string | null>(null);
  const [lastSubmitted, setLastSubmitted] = useState<Assessment | null>(null);

  // Edit Patient modal state
  const [showEdit, setShowEdit] = useState(false);
  const [editName, setEditName] = useState(patient.full_name);
  const [editAge, setEditAge] = useState(String(patient.age));
  const [editFlap, setEditFlap] = useState(patient.flap_type);
  const [editSite, setEditSite] = useState(patient.reconstruction_site);
  const [editInterval, setEditInterval] = useState(String(patient.check_interval_hours));
  const [editErr, setEditErr] = useState<string | null>(null);

  // Soft-void modal state
  const [voidTarget, setVoidTarget] = useState<Assessment | null>(null);
  const [voidReason, setVoidReason] = useState("");

  // Outcome form state
  const [outDiag, setOutDiag] = useState<OutcomeRecord["confirmed_diagnosis"]>("Normal");
  const [outMethod, setOutMethod] = useState<OutcomeRecord["verification_method"]>("bedside_exam");
  const [outNotes, setOutNotes] = useState("");
  const [outNotice, setOutNotice] = useState<string | null>(null);

  const seriesQuery = useQuery({
    queryKey: ["series", patient.id],
    queryFn: () => api.getPatientSeries(patient.id, true),
    refetchInterval: 3000,
  });

  const outcomesQuery = useQuery({
    queryKey: ["outcomes", patient.id],
    queryFn: () => api.listOutcomes(patient.id),
    refetchInterval: 5000,
  });

  const assessments = seriesQuery.data ?? [];
  const outcomes = outcomesQuery.data ?? [];

  const latestValid = useMemo(() => {
    const valid = assessments.filter((a) => !a.is_artifact && !a.entered_in_error);
    return valid.length > 0 ? valid[valid.length - 1] : null;
  }, [assessments]);

  const statusBadge = derivePatientStatus(patient);

  const liveDeltaT = computeLiveDeltaT(flapTemp, controlTemp);
  const parsedFlap = flapTemp.trim() ? Number(flapTemp) : null;
  const parsedCtrl = controlTemp.trim() ? Number(controlTemp) : null;
  const parsedSpo2 = spo2.trim() ? Number(spo2) : null;
  const parsedDoppler = doppler.trim() ? Number(doppler) : null;

  const artifactPreview = previewProbeArtifactWarning({
    flapTemp: Number.isFinite(parsedFlap) ? parsedFlap : null,
    controlTemp: Number.isFinite(parsedCtrl) ? parsedCtrl : null,
    deltaT: liveDeltaT,
    spo2: Number.isFinite(parsedSpo2) ? parsedSpo2 : null,
    doppler: Number.isFinite(parsedDoppler) ? parsedDoppler : null,
  });

  const hasTempPair =
    parsedFlap !== null &&
    parsedCtrl !== null &&
    Number.isFinite(parsedFlap) &&
    Number.isFinite(parsedCtrl);
  const numericModalityCount =
    Number(hasTempPair) +
    Number(parsedSpo2 !== null && Number.isFinite(parsedSpo2)) +
    Number(parsedDoppler !== null && Number.isFinite(parsedDoppler));

  const submitMut = useMutation({
    mutationFn: () => {
      if ((flapTemp.trim() !== "") !== (controlTemp.trim() !== "")) {
        throw new Error("Enter both Flap Temp and Control Skin Temp to compute Delta-T.");
      }
      if (numericModalityCount < 2) {
        throw new Error("Enter at least 2 measurements (Temperature pair, Tissue SpO2, or Doppler Flow).");
      }
      return api.recordAssessment(patient.id, {
        flap_temp_c: hasTempPair ? parsedFlap : null,
        control_temp_c: hasTempPair ? parsedCtrl : null,
        tissue_spo2_pct: parsedSpo2,
        doppler_flow_cms: parsedDoppler,
        capillary_refill: capRefill || null,
        flap_turgor: turgor || null,
        pinprick_bleeding: pinprick || null,
        arterial_doppler: artDoppler || null,
        visual_delta_a: visionResult?.quality_passed ? visionResult.delta_a : null,
        visual_delta_l: visionResult?.quality_passed ? visionResult.delta_l : null,
      });
    },
    onSuccess: (created) => {
      setFormError(null);
      setLastSubmitted(created);
      setFlapTemp("");
      setControlTemp("");
      setSpo2("");
      setDoppler("");
      setCapRefill("");
      setTurgor("");
      setPinprick("");
      setArtDoppler("");
      setVisionResult(null);
      setShowPhoto(false);
      void qc.invalidateQueries({ queryKey: ["series", patient.id] });
      void qc.invalidateQueries({ queryKey: ["patients"] });
      void qc.invalidateQueries({ queryKey: ["alerts"] });
      void qc.invalidateQueries({ queryKey: ["audit-verify"] });
      setSubTab("trends");
    },
    onError: (err) => {
      setFormError(err instanceof Error ? err.message : "Failed to save assessment.");
    },
  });

  const editPatientMut = useMutation({
    mutationFn: () => {
      const ageNum = Number.parseInt(editAge, 10);
      const intNum = Number.parseInt(editInterval, 10);
      if (editName.trim().length < 2) throw new Error("Enter patient full name.");
      if (!Number.isFinite(ageNum) || ageNum < 0 || ageNum > 120) throw new Error("Age must be 0–120.");
      if (editFlap.trim().length < 2) throw new Error("Enter free-flap type.");
      if (editSite.trim().length < 2) throw new Error("Enter reconstruction site.");
      if (!Number.isFinite(intNum) || intNum < 1 || intNum > 24) throw new Error("Check interval must be 1–24 hours.");
      return api.updatePatient(patient.id, {
        full_name: editName.trim(),
        age: ageNum,
        flap_type: editFlap.trim(),
        reconstruction_site: editSite.trim(),
        check_interval_hours: intNum,
      });
    },
    onSuccess: () => {
      setShowEdit(false);
      setEditErr(null);
      void qc.invalidateQueries({ queryKey: ["patients"] });
      void qc.invalidateQueries({ queryKey: ["audit-verify"] });
    },
    onError: (e) => setEditErr(e instanceof Error ? e.message : "Failed to update patient."),
  });

  const dischargeMut = useMutation({
    mutationFn: (discharged: boolean) => api.updatePatient(patient.id, { is_discharged: discharged }),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: ["patients"] });
      void qc.invalidateQueries({ queryKey: ["audit-verify"] });
    },
  });

  const voidMut = useMutation({
    mutationFn: ({ id, reason }: { id: string; reason: string }) => api.voidAssessment(id, reason),
    onSuccess: () => {
      setVoidTarget(null);
      setVoidReason("");
      void qc.invalidateQueries({ queryKey: ["series", patient.id] });
      void qc.invalidateQueries({ queryKey: ["patients"] });
    },
  });

  const outcomeMut = useMutation({
    mutationFn: () =>
      api.recordOutcome(patient.id, {
        assessment_id: latestValid?.id ?? null,
        confirmed_diagnosis: outDiag,
        verification_method: outMethod,
        notes: outNotes.trim(),
      }),
    onSuccess: () => {
      setOutNotes("");
      setOutNotice("Confirmed outcome saved.");
      void qc.invalidateQueries({ queryKey: ["outcomes", patient.id] });
      void qc.invalidateQueries({ queryKey: ["model-status"] });
    },
  });

  const exportHistoryCsv = () => {
    downloadCsv(
      `flapguard_${patient.mrn.toLowerCase()}_history.csv`,
      [
        "Recorded At (UTC)",
        "Status",
        "Classification",
        "Risk Band",
        "Risk Score (%)",
        "Flap Temp (C)",
        "Control Temp (C)",
        "Delta-T (C)",
        "Tissue SpO2 (%)",
        "Doppler (cm/s)",
        "Artifact Reason",
        "Void Reason",
      ],
      assessments.map((a) => [
        a.recorded_at,
        a.entered_in_error ? "Voided" : a.is_artifact ? "Artifact" : "Valid",
        a.classification,
        a.risk_band,
        a.risk_score != null ? (a.risk_score * 100).toFixed(1) : "",
        a.flap_temp_c ?? "",
        a.control_temp_c ?? "",
        a.temp_delta_c ?? "",
        a.tissue_spo2_pct ?? "",
        a.doppler_flow_cms ?? "",
        a.artifact_reason ?? "",
        a.void_reason ?? "",
      ])
    );
  };

  const exportFhirR4 = () => {
    const bundle = buildFhirR4PatientBundle(patient, assessments);
    downloadJson(`flapguard_${patient.mrn.toLowerCase()}_fhir_r4.json`, bundle);
  };

  const canRecordOutcome = user.role === "Admin" || user.role === "Surgeon";

  return (
    <div className="stack-md">
      {/* Clean Patient Header Bar */}
      <div className="panel patient-banner">
        <div className="panel-head-row">
          <div>
            <div className="title-inline">
              <h2 className="patient-banner-name">{patient.full_name}</h2>
              <span className={`pill pill-${statusBadge.tone}`}>{statusBadge.label}</span>
            </div>
            <p className="muted-sm tabular">
              {patient.mrn} &middot; {patient.age}y &middot; {formatHoursPostOp(patient.surgery_completed_at)} &middot; Q{patient.check_interval_hours}h checks
            </p>
            <p className="muted-sm">
              {patient.flap_type} &mdash; {patient.reconstruction_site}
            </p>
          </div>

          <div className="row-actions no-print">
            <button
              type="button"
              className="btn-secondary-sm"
              onClick={() => {
                setEditName(patient.full_name);
                setEditAge(String(patient.age));
                setEditFlap(patient.flap_type);
                setEditSite(patient.reconstruction_site);
                setEditInterval(String(patient.check_interval_hours));
                setEditErr(null);
                setShowEdit(true);
              }}
            >
              <Pencil size={13} /> Edit
            </button>
            <button
              type="button"
              className="btn-secondary-sm"
              disabled={dischargeMut.isPending}
              onClick={() => dischargeMut.mutate(!patient.is_discharged)}
            >
              {patient.is_discharged ? <RotateCcw size={13} /> : <Archive size={13} />}
              {patient.is_discharged ? "Re-Admit" : "Discharge"}
            </button>
            <button
              type="button"
              className="btn-secondary-sm"
              onClick={() => window.print()}
            >
              <Printer size={13} /> Print
            </button>
            {!patient.is_discharged && subTab !== "check" && (
              <button
                type="button"
                className="btn-primary"
                onClick={() => {
                  setLastSubmitted(null);
                  setFormError(null);
                  setSubTab("check");
                }}
              >
                <Plus size={15} /> Record Bedside Check
              </button>
            )}
          </div>
        </div>

        {/* 4 Focused Sub-Tabs */}
        {dischargeMut.isError && (
          <div className="banner banner-danger" role="alert">
            <div className="banner-head-row">
              <span>{dischargeMut.error instanceof Error ? dischargeMut.error.message : "Could not update patient status."}</span>
              <button type="button" className="btn-ghost-sm" aria-label="Dismiss error" onClick={() => dischargeMut.reset()}>
                <X size={14} />
              </button>
            </div>
          </div>
        )}

      <div className="subtab-bar no-print" role="tablist" aria-label="Patient Workspace Sections">
          <button
            type="button"
            role="tab"
            aria-selected={subTab === "trends"}
            className={`subtab-btn ${subTab === "trends" ? "active" : ""}`}
            onClick={() => setSubTab("trends")}
          >
            <Activity size={14} /> Trends &amp; Vitals
          </button>
          {!patient.is_discharged && (
            <button
              type="button"
              role="tab"
              aria-selected={subTab === "check"}
              className={`subtab-btn ${subTab === "check" ? "active" : ""}`}
              onClick={() => setSubTab("check")}
            >
              <Stethoscope size={14} /> New Check
            </button>
          )}
          <button
            type="button"
            role="tab"
            aria-selected={subTab === "history"}
            className={`subtab-btn ${subTab === "history" ? "active" : ""}`}
            onClick={() => setSubTab("history")}
          >
            <History size={14} /> History ({assessments.length})
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={subTab === "outcome"}
            className={`subtab-btn ${subTab === "outcome" ? "active" : ""}`}
            onClick={() => setSubTab("outcome")}
          >
            <FileCheck2 size={14} /> Outcomes ({outcomes.length})
          </button>
        </div>
      </div>

      {lastSubmitted && subTab === "trends" && (
        <div className={`banner ${lastSubmitted.is_artifact ? "banner-warn" : "banner-success"}`}>
          <div className="banner-head-row">
            <strong>
              {lastSubmitted.is_artifact
                ? `Sensor Issue Flagged: ${lastSubmitted.artifact_reason}`
                : `Check Recorded: ${lastSubmitted.classification} (${Math.round((lastSubmitted.risk_score ?? 0) * 100)}% risk)`}
            </strong>
            <button type="button" className="btn-ghost-sm" onClick={() => setLastSubmitted(null)}>
              <X size={14} />
            </button>
          </div>
        </div>
      )}

      {/* TAB 1: TRENDS & LATEST VITALS */}
      {subTab === "trends" && (
        <div className="stack-md">
          <div className="vitals-strip">
            <div className="vital-tile">
              <span className="vital-label">Tissue SpO2</span>
              <strong className="vital-val tabular">
                {latestValid?.tissue_spo2_pct != null ? `${latestValid.tissue_spo2_pct.toFixed(1)}%` : "—"}
              </strong>
            </div>
            <div className="vital-tile">
              <span className="vital-label">Delta-T (Ctrl − Flap)</span>
              <strong className="vital-val tabular">
                {latestValid?.temp_delta_c != null ? `${latestValid.temp_delta_c.toFixed(1)}°C` : "—"}
              </strong>
            </div>
            <div className="vital-tile">
              <span className="vital-label">Doppler Flow</span>
              <strong className="vital-val tabular">
                {latestValid?.doppler_flow_cms != null ? `${latestValid.doppler_flow_cms.toFixed(1)} cm/s` : "—"}
              </strong>
            </div>
            <div className="vital-tile">
              <span className="vital-label">AI Risk Score</span>
              <strong className="vital-val tabular">
                {latestValid?.risk_score != null ? `${Math.round(latestValid.risk_score * 100)}%` : "—"}
              </strong>
            </div>
          </div>

          <TimeScaledTrendChart assessments={assessments} />
        </div>
      )}

      {/* TAB 2: FOCUSED BEDSIDE ASSESSMENT ENTRY */}
      {subTab === "check" && !patient.is_discharged && (
        <form
          className="panel stack-md"
          onSubmit={(e) => {
            e.preventDefault();
            setFormError(null);
            submitMut.mutate();
          }}
        >
          <div className="panel-head-row">
            <div>
              <h3 className="panel-title">New Bedside Assessment</h3>
              <p className="muted-sm">
                Enter at least 2 measurements below. Detached sensor readings are flagged automatically.
              </p>
            </div>
            {liveDeltaT !== null && (
              <span className={`pill tabular ${liveDeltaT >= 1.8 ? "pill-warning" : "pill-normal"}`}>
                Live &Delta;T: {liveDeltaT.toFixed(2)}°C
              </span>
            )}
          </div>

          <div className="grid-4">
            <label className="field">
              <span>Flap Temp (°C)</span>
              <input
                type="number"
                step="0.1"
                value={flapTemp}
                onChange={(e) => setFlapTemp(e.target.value)}
                placeholder="35.5 – 37.5"
              />
            </label>
            <label className="field">
              <span>Control Skin (°C)</span>
              <input
                type="number"
                step="0.1"
                value={controlTemp}
                onChange={(e) => setControlTemp(e.target.value)}
                placeholder="Normal ΔT < 1.5"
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

          {artifactPreview && (
            <div className="banner banner-warn">
              <div className="banner-title-row">
                <AlertTriangle size={16} />
                <strong>Sensor Check:</strong> {artifactPreview}
              </div>
            </div>
          )}

          <div className="section-divider" />

          <div>
            <strong className="field-section-label">Clinical Bedside Exam (Optional)</strong>
            <div className="grid-4" style={{ marginTop: 10 }}>
              <label className="field">
                <span>Capillary Refill</span>
                <select value={capRefill} onChange={(e) => setCapRefill(e.target.value as CapillaryRefill | "")}>
                  <option value="">Not recorded</option>
                  <option value="1-3s">1–3s (Normal)</option>
                  <option value="<1s Brisk">&lt;1s Brisk (Venous)</option>
                  <option value=">3s Slow">&gt;3s Slow (Arterial)</option>
                  <option value="Absent">Absent</option>
                </select>
              </label>
              <label className="field">
                <span>Flap Turgor</span>
                <select value={turgor} onChange={(e) => setTurgor(e.target.value as FlapTurgor | "")}>
                  <option value="">Not recorded</option>
                  <option value="Soft">Soft</option>
                  <option value="Tense">Tense</option>
                  <option value="Flaccid">Flaccid</option>
                </select>
              </label>
              <label className="field">
                <span>Pinprick Bleeding</span>
                <select value={pinprick} onChange={(e) => setPinprick(e.target.value as PinprickBleeding | "")}>
                  <option value="">Not recorded</option>
                  <option value="Bright Red">Bright Red</option>
                  <option value="Dark Rapid">Dark Rapid</option>
                  <option value="Minimal">Minimal</option>
                </select>
              </label>
              <label className="field">
                <span>Arterial Doppler</span>
                <select value={artDoppler} onChange={(e) => setArtDoppler(e.target.value as ArterialDoppler | "")}>
                  <option value="">Not recorded</option>
                  <option value="Tri">Triphasic</option>
                  <option value="Bi">Biphasic</option>
                  <option value="Weak">Weak</option>
                  <option value="Ven Only">Venous Only</option>
                  <option value="Absent">Absent</option>
                </select>
              </label>
            </div>
          </div>

          <div className="section-divider" />

          <div>
            <button
              type="button"
              className="btn-secondary"
              onClick={() => setShowPhoto((v) => !v)}
            >
              <Camera size={15} /> {showPhoto ? "Hide Photo Check" : "Add Flap Photo (Camera / USB HD Camera)"}
            </button>
            {showPhoto && (
              <div style={{ marginTop: 12 }}>
                <VisionReticleCapture onVisionPassed={setVisionResult} />
              </div>
            )}
          </div>

          {formError && <div className="banner banner-danger">{formError}</div>}

          <div className="row-actions">
            <button type="submit" className="btn-primary" disabled={submitMut.isPending}>
              {submitMut.isPending ? "Evaluating..." : "Submit Bedside Assessment"}
            </button>
            <button type="button" className="btn-secondary" onClick={() => setSubTab("trends")}>
              Cancel
            </button>
          </div>
        </form>
      )}

      {/* TAB 3: ASSESSMENT HISTORY */}
      {subTab === "history" && (
        <div className="panel stack-md">
          <div className="panel-head-row">
            <div>
              <h3 className="panel-title">Assessment History ({assessments.length})</h3>
              <p className="muted-sm">Complete timeline of bedside checks. Corrected entries stay recorded.</p>
            </div>
            {assessments.length > 0 && (
              <div className="row-actions no-print">
                <button type="button" className="btn-secondary-sm" onClick={exportHistoryCsv}>
                  <Download size={13} /> Export CSV
                </button>
                <button type="button" className="btn-secondary-sm" onClick={exportFhirR4}>
                  <Download size={13} /> Export FHIR R4
                </button>
              </div>
            )}
          </div>

          {assessments.length === 0 ? (
            <div className="empty-state">
              <History size={24} />
              <p>No bedside assessments recorded yet for {patient.full_name}.</p>
            </div>
          ) : (
            <div className="clean-table-wrap">
              <table className="clean-table">
                <thead>
                  <tr>
                    <th>Time</th>
                    <th>Classification</th>
                    <th>Vitals</th>
                    <th>AI Risk &amp; Range</th>
                    <th className="no-print" />
                  </tr>
                </thead>
                <tbody>
                  {[...assessments].reverse().map((a) => (
                    <tr key={a.id} className={a.entered_in_error ? "row-voided" : ""}>
                      <td className="tabular muted-xs">{formatShortTimestamp(a.recorded_at)}</td>
                      <td>
                        <span className={`pill pill-${a.entered_in_error ? "neutral" : a.is_artifact ? "warning" : a.risk_band}`}>
                          {a.entered_in_error ? "Voided" : a.is_artifact ? "Sensor Issue" : a.classification}
                        </span>
                        {a.void_reason && <div className="muted-xs">Reason: {a.void_reason}</div>}
                        {a.artifact_reason && <div className="muted-xs">{a.artifact_reason}</div>}
                      </td>
                      <td className="tabular muted-xs">
                        SpO2: {a.tissue_spo2_pct ?? "—"}% &middot; &Delta;T: {a.temp_delta_c?.toFixed(1) ?? "—"}°C &middot; Dop: {a.doppler_flow_cms ?? "—"}
                      </td>
                      <td className="tabular muted-xs">
                        {a.risk_score != null ? `${Math.round(a.risk_score * 100)}%` : "—"}
                        {a.conformal_set.length > 0 && ` · [${a.conformal_set.join(", ")}]`}
                      </td>
                      <td className="text-right no-print">
                        {!a.entered_in_error && (
                          <button
                            type="button"
                            className="btn-ghost-sm"
                            onClick={() => setVoidTarget(a)}
                          >
                            Void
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

      {/* TAB 4: VERIFIED OUTCOMES */}
      {subTab === "outcome" && (
        <div className="stack-md">
          {canRecordOutcome && (
            <form
              className="panel stack-md"
              onSubmit={(e) => {
                e.preventDefault();
                setOutNotice(null);
                outcomeMut.mutate();
              }}
            >
              <div>
                <h3 className="panel-title">Log Confirmed Outcome</h3>
                <p className="muted-sm">
                  Record confirmed bedside or surgical outcomes to track clinical accuracy.
                </p>
              </div>
              <div className="grid-2">
                <label className="field">
                  <span>Confirmed Diagnosis</span>
                  <select
                    value={outDiag}
                    onChange={(e) => setOutDiag(e.target.value as OutcomeRecord["confirmed_diagnosis"])}
                  >
                    <option value="Normal">Normal / Viable Flap</option>
                    <option value="Venous Compromise">Venous Compromise</option>
                    <option value="Arterial Compromise">Arterial Compromise</option>
                  </select>
                </label>
                <label className="field">
                  <span>Verification Method</span>
                  <select
                    value={outMethod}
                    onChange={(e) => setOutMethod(e.target.value as OutcomeRecord["verification_method"])}
                  >
                    <option value="bedside_exam">Bedside Clinical Exam</option>
                    <option value="or_reexploration">OR Re-Exploration</option>
                    <option value="doppler_confirm">Doppler / Imaging Confirmation</option>
                    <option value="discharge_viable">Discharged Viable</option>
                  </select>
                </label>
              </div>
              <label className="field">
                <span>Clinical Notes (Optional)</span>
                <input
                  value={outNotes}
                  onChange={(e) => setOutNotes(e.target.value)}
                  placeholder="e.g. Venous pedicle kinking corrected in OR, brisk capillary refill restored"
                />
              </label>
              {outNotice && (
                <div className="banner banner-success">
                  <CheckCircle2 size={15} /> {outNotice}
                </div>
              )}
              <div>
                <button type="submit" className="btn-primary" disabled={outcomeMut.isPending}>
                  {outcomeMut.isPending ? "Saving..." : "Save Verified Outcome"}
                </button>
              </div>
            </form>
          )}

          <div className="panel stack-sm">
            <h3 className="panel-title">Recorded Outcomes ({outcomes.length})</h3>
            {outcomes.length === 0 ? (
              <div className="empty-state">
                <FileCheck2 size={24} />
                <p>No verified clinical outcomes logged yet for {patient.full_name}.</p>
              </div>
            ) : (
              outcomes.map((o) => (
                <div key={o.id} className="alert-card">
                  <div className="panel-head-row">
                    <strong>{o.confirmed_diagnosis}</strong>
                    <span className="muted-xs tabular">{formatShortTimestamp(o.recorded_at)}</span>
                  </div>
                  <p className="muted-xs">
                    Method: {o.verification_method.replace(/_/g, " ")}
                    {o.notes ? ` — ${o.notes}` : ""}
                  </p>
                </div>
              ))
            )}
          </div>
        </div>
      )}

      {/* Edit Patient Modal */}
      {showEdit && (
        <div className="modal-backdrop" role="dialog" aria-modal="true" aria-label="Edit Patient">
          <div className="modal-card">
            <div className="panel-head-row">
              <h3>Edit Patient ({patient.mrn})</h3>
              <button type="button" className="icon-btn" onClick={() => setShowEdit(false)}>
                <X size={16} />
              </button>
            </div>
            <form
              noValidate
              className="stack-sm"
              onSubmit={(e) => {
                e.preventDefault();
                setEditErr(null);
                editPatientMut.mutate();
              }}
            >
              <label className="field">
                <span>Patient Full Name</span>
                <input value={editName} onChange={(e) => setEditName(e.target.value)} />
              </label>
              <div className="grid-2">
                <label className="field">
                  <span>Age (yrs)</span>
                  <input type="number" min={0} max={120} value={editAge} onChange={(e) => setEditAge(e.target.value)} />
                </label>
                <label className="field">
                  <span>Check Interval (h)</span>
                  <input type="number" min={1} max={24} value={editInterval} onChange={(e) => setEditInterval(e.target.value)} />
                </label>
              </div>
              <label className="field">
                <span>Free-Flap Type</span>
                <input value={editFlap} onChange={(e) => setEditFlap(e.target.value)} />
              </label>
              <label className="field">
                <span>Reconstruction Site</span>
                <input value={editSite} onChange={(e) => setEditSite(e.target.value)} />
              </label>
              {editErr && <div className="banner banner-danger">{editErr}</div>}
              <div className="row-actions">
                <button type="submit" className="btn-primary" disabled={editPatientMut.isPending}>
                  {editPatientMut.isPending ? "Saving..." : "Save Changes"}
                </button>
                <button type="button" className="btn-secondary" onClick={() => setShowEdit(false)}>
                  Cancel
                </button>
              </div>
            </form>
          </div>
        </div>
      )}

      {/* Soft-Void Modal */}
      {voidTarget && (
        <div className="modal-backdrop" role="dialog" aria-modal="true" aria-label="Void Assessment">
          <div className="modal-card">
            <div className="panel-head-row">
              <h3>Void Incorrect Entry</h3>
              <button type="button" className="icon-btn" onClick={() => setVoidTarget(null)}>
                <X size={16} />
              </button>
            </div>
            <p className="muted-sm">
              Voided entries are removed from charts but kept in the activity log.
            </p>
            <label className="field">
              <span>Reason (min 5 characters)</span>
              <input
                value={voidReason}
                onChange={(e) => setVoidReason(e.target.value)}
                placeholder="e.g. Typo in flap temp entry, re-entered accurately"
              />
            </label>
            <div className="row-actions">
              <button
                type="button"
                className="btn-primary"
                disabled={voidReason.trim().length < 5 || voidMut.isPending}
                onClick={() => voidMut.mutate({ id: voidTarget.id, reason: voidReason.trim() })}
              >
                {voidMut.isPending ? "Voiding..." : "Confirm Void"}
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
