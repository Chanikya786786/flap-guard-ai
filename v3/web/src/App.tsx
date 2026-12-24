import { useEffect, useRef, useState } from "react";
import {
  fetchAuditVerification,
  fetchCycloneDxCbom,
  fetchPatientFhirBundle,
  fetchPatientHistory,
  fetchServerHealth,
  fetchWardRoster,
  postResolvePatientAlerts,
  postServerAssessment,
  postServerDischarge,
  type CycloneDxCbomSummary,
  type FhirBundleSummary,
  type PatientAssessmentRecord,
  type PatientRosterSummary,
  type ServerAuditVerification,
  type ServerDischargeResponse,
  type ServerEvaluateResponse,
  type ServerHealthResponse,
} from "./api/serverClient";
import { exchangeSmartPkceCallback, prepareSmartPkceAuthorizeUrl } from "./auth/smartPkce";
import {
  captureLiveMicrophoneDoppler,
  captureLiveWebcamRppgAndPhoto,
} from "./capture/mediaCapture";
import { PerfusionTrendChart } from "./components/PerfusionTrendChart";
import { ClinicalOutbox, type OutboxAssessmentPayload } from "./offline/outbox";
import { subscribeWardStream, type StreamStatus, type WardStreamEvent } from "./realtime/sseClient";
import {
  analyzeAetherRppgWasm,
  analyzeDopplerAudioWasm,
  buildMondrianSetWasm,
  canDischargeWasm,
  ensureWasmReady,
  evaluatePhysiologicalGateWasm,
  isWasmReady,
  type AetherRppgReport,
  type ConformalResult,
  type DischargeResult,
  type DopplerAcousticReport,
  type GateDecisionResult,
} from "./wasm/engine";

type ThemeMode = "light" | "oled-dark";

function computeDemoProbabilities(dt: number, spo2: number, doppler: number): [number, number, number] {
  const venous = Math.max(0, dt - 1.4) * 1.1 + Math.max(0, 88 - spo2) * 0.14;
  const arterial = Math.max(0, 11 - doppler) * 0.35 + Math.max(0, dt - 2.0) * 0.7;
  const eNorm = Math.exp(Math.max(-10, Math.min(10, 2.2 - venous - arterial)));
  const eVen = Math.exp(Math.max(-10, Math.min(10, venous - 0.3)));
  const eArt = Math.exp(Math.max(-10, Math.min(10, arterial - 0.5)));
  const sum = eNorm + eVen + eArt;
  return [eNorm / sum, eVen / sum, eArt / sum];
}

export function App() {
  const [theme, setTheme] = useState<ThemeMode>("light");
  const [wasmLoaded, setWasmLoaded] = useState<boolean>(() => isWasmReady());
  const [wasmError, setWasmError] = useState<string | null>(null);
  const [streamStatus, setStreamStatus] = useState<StreamStatus>("offline");
  const [feed, setFeed] = useState<WardStreamEvent[]>([]);
  const [queuedCount, setQueuedCount] = useState<number>(0);

  // Kept strictly in React session memory (never persisted to localStorage)
  const [smartBearerToken, setSmartBearerToken] = useState("");
  const [smartStatus, setSmartStatus] = useState<string>("");
  const [patientId, setPatientId] = useState("SBX-102");
  const [actorId, setActorId] = useState("dr-alden");
  const [flapTemp, setFlapTemp] = useState("34.2");
  const [ctrlTemp, setCtrlTemp] = useState("36.5");
  const [spo2, setSpo2] = useState("78.5");
  const [doppler, setDoppler] = useState("9.2");
  const [openAlerts, setOpenAlerts] = useState<number>(1);
  const [resolveNote, setResolveNote] = useState("Pedicle verified patent on bedside re-check");

  const [gateResult, setGateResult] = useState<GateDecisionResult | null>(null);
  const [conformalResult, setConformalResult] = useState<ConformalResult | null>(null);
  const [dischargeResult, setDischargeResult] = useState<DischargeResult | null>(null);
  const [rppgReport, setRppgReport] = useState<AetherRppgReport | null>(null);
  const [dopplerReport, setDopplerReport] = useState<DopplerAcousticReport | null>(null);
  const [capturedPhotoB64, setCapturedPhotoB64] = useState<string | null>(null);
  const [hardwareStatus, setHardwareStatus] = useState<string>("");
  const [syncMessage, setSyncMessage] = useState<string>("");

  const [wardRoster, setWardRoster] = useState<PatientRosterSummary[]>([]);
  const [patientHistory, setPatientHistory] = useState<PatientAssessmentRecord[]>([]);
  const [serverHealth, setServerHealth] = useState<ServerHealthResponse | null>(null);
  const [serverLastEval, setServerLastEval] = useState<ServerEvaluateResponse | null>(null);
  const [serverDischarge, setServerDischarge] = useState<ServerDischargeResponse | null>(null);
  const [auditSummary, setAuditSummary] = useState<ServerAuditVerification | null>(null);
  const [fhirBundle, setFhirBundle] = useState<FhirBundleSummary | null>(null);
  const [cbomSummary, setCbomSummary] = useState<CycloneDxCbomSummary | null>(null);
  const [complianceError, setComplianceError] = useState<string | null>(null);

  const outboxRef = useRef<ClinicalOutbox | null>(null);
  if (!outboxRef.current) {
    outboxRef.current = new ClinicalOutbox();
  }

  useEffect(() => {
    document.documentElement.setAttribute("data-theme", theme);
  }, [theme]);

  useEffect(() => {
    let active = true;
    ensureWasmReady()
      .then(() => {
        if (active) setWasmLoaded(true);
      })
      .catch((err: unknown) => {
        if (active) setWasmError(err instanceof Error ? err.message : "WASM init failed");
      });

    outboxRef.current
      ?.listRawEnvelopes()
      .then((items) => {
        if (active) setQueuedCount(items.length);
      })
      .catch(() => {});

    // Handle SMART on FHIR OAuth2 PKCE redirect callback (?code=...&state=...) if present
    if (typeof window !== "undefined") {
      const sp = new URLSearchParams(window.location.search);
      const code = sp.get("code");
      const state = sp.get("state");
      if (code && state) {
        exchangeSmartPkceCallback(code, state)
          .then((tok) => {
            if (!active) return;
            setSmartBearerToken(tok.access_token);
            setSmartStatus("SMART v2.2 PKCE S256 session authenticated");
            window.history.replaceState({}, document.title, window.location.pathname);
          })
          .catch((err: unknown) => {
            if (active) {
              setSmartStatus(err instanceof Error ? err.message : "SMART PKCE callback failed");
            }
          });
      }
    }

    return () => {
      active = false;
    };
  }, []);

  useEffect(() => {
    const unsub = subscribeWardStream(
      "/v3/stream",
      (ev) => setFeed((prev) => [ev, ...prev].slice(0, 12)),
      (status) => setStreamStatus(status),
      { bearerToken: smartBearerToken },
    );
    return unsub;
  }, [smartBearerToken]);

  const applyPreset = (preset: "normal" | "venous" | "detached") => {
    if (preset === "normal") {
      setFlapTemp("36.2");
      setCtrlTemp("36.6");
      setSpo2("95.0");
      setDoppler("19.5");
    } else if (preset === "venous") {
      setFlapTemp("34.0");
      setCtrlTemp("36.5");
      setSpo2("76.0");
      setDoppler("9.0");
    } else {
      setFlapTemp("36.0");
      setCtrlTemp("36.5");
      setSpo2("9.0");
      setDoppler("18.0");
    }
  };

  const runLocalSafetyCheck = async () => {
    if (!wasmLoaded) return;
    const payload: OutboxAssessmentPayload = {
      patient_id: patientId,
      actor_id: actorId,
      hours_post_op: 24,
      flap_temp_c: flapTemp.trim() === "" ? null : Number(flapTemp),
      control_temp_c: ctrlTemp.trim() === "" ? null : Number(ctrlTemp),
      tissue_spo2_pct: spo2.trim() === "" ? null : Number(spo2),
      doppler_flow_cms: doppler.trim() === "" ? null : Number(doppler),
      has_raw_photo: capturedPhotoB64 !== null,
      has_video_rppg: rppgReport !== null,
      has_doppler_audio: dopplerReport !== null,
      ...(capturedPhotoB64 ? { flap_image_b64: capturedPhotoB64 } : {}),
    };

    const gate = evaluatePhysiologicalGateWasm({
      flap_temp_c: payload.flap_temp_c,
      control_temp_c: payload.control_temp_c,
      tissue_spo2_pct: payload.tissue_spo2_pct,
      doppler_flow_cms: payload.doppler_flow_cms,
    });
    setGateResult(gate);

    if (gate.status === "valid") {
      const probs = computeDemoProbabilities(
        gate.temp_delta_c ?? 0.5,
        gate.tissue_spo2_pct ?? 94,
        gate.doppler_flow_cms ?? 18,
      );
      const availBits =
        (gate.temp_delta_c !== null ? 1 : 0) |
        (gate.tissue_spo2_pct !== null ? 2 : 0) |
        (gate.doppler_flow_cms !== null ? 4 : 0) |
        (capturedPhotoB64 ? 8 : 0) |
        (rppgReport ? 16 : 0) |
        (dopplerReport ? 32 : 0);
      const conf = buildMondrianSetWasm(probs, [0.85, 0.85, 0.85], availBits);
      setConformalResult(conf);

      if (
        conf.abstained_ood ||
        conf.conformal_set.includes("VenousCompromise") ||
        conf.conformal_set.includes("ArterialCompromise")
      ) {
        setOpenAlerts((prev) => prev + 1);
      }
    } else {
      setConformalResult(null);
    }

    if (outboxRef.current) {
      const queued = await outboxRef.current.enqueue(payload);
      const all = await outboxRef.current.listRawEnvelopes();
      setQueuedCount(all.length);
      setSyncMessage(`Sealed in AES-256-GCM outbox with UUIDv7 ${queued.idempotencyKey}`);
    }
  };

  const refreshWardAndHistory = async (targetPatient = patientId) => {
    setComplianceError(null);
    try {
      const [roster, hist] = await Promise.all([
        fetchWardRoster(smartBearerToken),
        fetchPatientHistory(targetPatient, smartBearerToken),
      ]);
      setWardRoster(roster.patients);
      setPatientHistory(hist.assessments);
      setOpenAlerts(hist.open_alerts);
    } catch (err: unknown) {
      setComplianceError(err instanceof Error ? err.message : "Ward roster unavailable");
    }
  };

  const refreshCompliancePanel = async () => {
    setComplianceError(null);
    try {
      const [health, audit, bundle, cbom] = await Promise.all([
        fetchServerHealth(),
        fetchAuditVerification(smartBearerToken),
        fetchPatientFhirBundle(patientId, smartBearerToken),
        fetchCycloneDxCbom(smartBearerToken),
      ]);
      setServerHealth(health);
      setAuditSummary(audit);
      setFhirBundle(bundle);
      setCbomSummary(cbom);
    } catch (err: unknown) {
      setComplianceError(err instanceof Error ? err.message : "Rust server unreachable");
    }
  };

  const syncOutboxToServer = async () => {
    if (!outboxRef.current) return;
    setComplianceError(null);
    let lastResp: ServerEvaluateResponse | null = null;
    const result = await outboxRef.current.flush(async (item) => {
      try {
        lastResp = await postServerAssessment(item.payload, item.idempotencyKey, smartBearerToken);
        return true;
      } catch {
        return false;
      }
    });
    setQueuedCount(result.remaining);
    if (lastResp !== null) {
      const confirmed: ServerEvaluateResponse = lastResp;
      setServerLastEval(confirmed);
      setOpenAlerts(confirmed.open_alerts_for_patient);
      setSyncMessage(
        `Synced ${result.synced} item(s) to Rust server (audit #${confirmed.audit_seq}, remaining: ${result.remaining})`,
      );
      await refreshCompliancePanel();
    } else if (result.remaining > 0) {
      setSyncMessage(`Server offline or unauthorized — kept ${result.remaining} encrypted UUIDv7 item(s) queued locally.`);
    } else {
      setSyncMessage("Encrypted offline outbox is already empty.");
    }
  };

  const runDischargeCheck = () => {
    if (!wasmLoaded) return;
    setDischargeResult(canDischargeWasm(openAlerts));
  };

  const resolveAlertsOnServer = async () => {
    setComplianceError(null);
    try {
      const res = await postResolvePatientAlerts(patientId, actorId, resolveNote, smartBearerToken);
      setOpenAlerts(res.open_alerts);
      setDischargeResult(canDischargeWasm(res.open_alerts));
      setSyncMessage(
        `Resolved ${res.previous_open_alerts} open alert(s) on server (PQC audit #${res.audit_seq})`,
      );
      const dis = await postServerDischarge(patientId, actorId, smartBearerToken);
      setServerDischarge(dis.body);
      await refreshCompliancePanel();
    } catch (err: unknown) {
      setComplianceError(err instanceof Error ? err.message : "Alert resolution failed");
    }
  };

  const startSmartPkceLogin = async () => {
    setSmartStatus("Discovering SMART v2.2 PKCE endpoints...");
    try {
      const origin = typeof window !== "undefined" ? window.location.origin : "http://127.0.0.1:5173";
      const { authorizeUrl } = await prepareSmartPkceAuthorizeUrl({
        fhirBaseUrl: `${origin}/fhir`,
        clientId: "flapguard-v3-web-station",
        redirectUri: `${origin}/`,
      });
      setSmartStatus(`Prepared SMART PKCE S256 redirect: ${authorizeUrl}`);
    } catch (err: unknown) {
      setSmartStatus(err instanceof Error ? err.message : "SMART PKCE setup failed");
    }
  };

  const runLiveWebcamCapture = async () => {
    if (!wasmLoaded) return;
    setHardwareStatus("Capturing 3s live webcam ROI + JPEG snapshot...");
    try {
      const cap = await captureLiveWebcamRppgAndPhoto(90, 30);
      const rep = analyzeAetherRppgWasm(cap.fps, cap.flapPatchesRgb, cap.refPatchesRgb);
      setRppgReport(rep);
      setCapturedPhotoB64(cap.photoJpegB64);
      setHardwareStatus(
        `Live webcam AETHER rPPG: ${rep.dominant_bpm.toFixed(1)} BPM (photo ${cap.photoJpegB64 ? "attached" : "none"})`,
      );
    } catch (err: unknown) {
      setHardwareStatus(err instanceof Error ? err.message : "Webcam capture unavailable");
    }
  };

  const runLiveMicCapture = async () => {
    if (!wasmLoaded) return;
    setHardwareStatus("Capturing 2s live microphone Doppler PCM...");
    try {
      const cap = await captureLiveMicrophoneDoppler(2000);
      const rep = analyzeDopplerAudioWasm(cap.sampleRateHz, cap.pcm);
      setDopplerReport(rep);
      setHardwareStatus(
        `Live Doppler: PI=${rep.pulsatility_index.toFixed(2)} · Centroid=${rep.spectral_centroid_hz.toFixed(0)} Hz`,
      );
    } catch (err: unknown) {
      setHardwareStatus(err instanceof Error ? err.message : "Microphone capture unavailable");
    }
  };

  const runInBrowserDspSandbox = () => {
    if (!wasmLoaded) return;
    const fps = 30;
    const frames = 120;
    const flapPatch: number[][] = [];
    const refPatch: number[][] = [];
    for (let t = 0; t < frames; t += 1) {
      const pulse = Math.sin((2 * Math.PI * 1.25 * t) / fps);
      flapPatch.push([180 + 0.5 * pulse, 130 + 2.2 * pulse, 110 + 0.3 * pulse]);
      const jitter = ((t * 17) % 11) * 0.1;
      refPatch.push([200 + jitter, 200 - jitter, 200 + jitter]);
    }
    setRppgReport(analyzeAetherRppgWasm(fps, [flapPatch], [refPatch]));

    const sr = 16000;
    const pcm: number[] = [];
    for (let i = 0; i < 4096; i += 1) {
      const sec = i / sr;
      const env = (sec * 1.25) % 1 < 0.25 ? 0.85 : 0.05;
      pcm.push(env * Math.sin(2 * Math.PI * 1200 * sec));
    }
    setDopplerReport(analyzeDopplerAudioWasm(sr, pcm));
  };

  return (
    <div className="app-shell">
      <header className="topbar">
        <div>
          <h1>FlapGuard v3 Clinical Station</h1>
          <p className="subtitle">
            Formally Verified Rust WASM · AES-256-GCM Offline PWA · Multi-Bed ICU Trends · SMART v2.2 PKCE · PQC Audit &amp; FHIR R4
          </p>
        </div>
        <div className="status-row">
          <span className={`badge ${wasmLoaded ? "badge-ok" : "badge-warn"}`} data-testid="wasm-status">
            {wasmLoaded ? "Rust WASM Kernel: LIVE" : wasmError ? `WASM Error: ${wasmError}` : "WASM Loading..."}
          </span>
          <span
            className={`badge ${
              streamStatus === "live" ? "badge-ok" : streamStatus === "unauthorized" ? "badge-danger" : ""
            }`}
            data-testid="sse-status"
          >
            SSE Stream: {streamStatus.toUpperCase()}
          </span>
          <span className="badge" data-testid="outbox-count">
            Encrypted Outbox: {queuedCount}
          </span>
          <button
            type="button"
            aria-pressed={theme === "oled-dark"}
            onClick={() => setTheme((t) => (t === "light" ? "oled-dark" : "light"))}
          >
            {theme === "light" ? "Switch to OLED Dark" : "Switch to Light Mode"}
          </button>
        </div>
      </header>

      <main className="grid">
        <section className="card" aria-labelledby="bedside-heading">
          <h2 id="bedside-heading">Bedside Safety Gate &amp; Conformal Triage</h2>
          <div className="btn-row">
            <button type="button" onClick={() => applyPreset("normal")}>
              Preset: Normal Flap
            </button>
            <button type="button" onClick={() => applyPreset("venous")}>
              Preset: Venous Compromise
            </button>
            <button type="button" onClick={() => applyPreset("detached")}>
              Preset: Detached NIRS Probe
            </button>
          </div>

          <div className="field-grid">
            <label>
              Patient ID
              <input value={patientId} onChange={(e) => setPatientId(e.target.value)} />
            </label>
            <label>
              Clinician Actor ID
              <input value={actorId} onChange={(e) => setActorId(e.target.value)} />
            </label>
            <label>
              Flap Temp (°C)
              <input value={flapTemp} onChange={(e) => setFlapTemp(e.target.value)} />
            </label>
            <label>
              Control Temp (°C)
              <input value={ctrlTemp} onChange={(e) => setCtrlTemp(e.target.value)} />
            </label>
            <label>
              Tissue SpO2 (%)
              <input value={spo2} onChange={(e) => setSpo2(e.target.value)} />
            </label>
            <label>
              Doppler Flow (cm/s)
              <input value={doppler} onChange={(e) => setDoppler(e.target.value)} />
            </label>
          </div>

          <div className="btn-row">
            <button type="button" className="primary" onClick={runLocalSafetyCheck} disabled={!wasmLoaded}>
              Run Rust WASM Safety Check
            </button>
            <button type="button" onClick={syncOutboxToServer}>
              Sync Outbox to Rust Server
            </button>
          </div>

          {(gateResult || syncMessage) && (
            <div className="result-box" role="status" data-testid="gate-result">
              {gateResult?.status === "artifact" ? (
                <>
                  <span className="badge badge-warn">ALARM SUPPRESSED · ARTIFACT</span>
                  <p>
                    Artifact Code: <strong>{gateResult.artifact_code}</strong> — verify sensor contact before escalation.
                  </p>
                </>
              ) : gateResult?.status === "insufficient_modalities" ? (
                <p>Insufficient modalities ({gateResult.modality_count}/2 required).</p>
              ) : gateResult?.status === "valid" ? (
                <>
                  <span className="badge badge-ok">PHYSIOLOGY VERIFIED ({gateResult.modality_count} MODALITIES)</span>
                  <p>
                    Temp Delta: <strong>{gateResult.temp_delta_c?.toFixed(2) ?? "N/A"} °C</strong>
                  </p>
                  {conformalResult && (
                    <>
                      <p>
                        Mondrian 90% Set: <strong>{conformalResult.conformal_set.join(", ") || "ABSTAIN (OOD)"}</strong>
                      </p>
                      {conformalResult.next_best_check && (
                        <p>
                          Recommended Next Check: <strong>{conformalResult.next_best_check}</strong>
                        </p>
                      )}
                    </>
                  )}
                </>
              ) : null}
              {serverLastEval && (
                <p data-testid="server-eval-result">
                  Server ONNX Eval: <strong>{serverLastEval.model_id ?? "artifact-gate"}</strong> · Audit{" "}
                  <strong>#{serverLastEval.audit_seq}</strong>
                  {serverLastEval.idempotent_replay ? " (Idempotent Replay)" : ""}
                </p>
              )}
              {syncMessage && <p data-testid="sync-status">{syncMessage}</p>}
            </div>
          )}
        </section>

        <section className="card" aria-labelledby="ward-roster-heading">
          <h2 id="ward-roster-heading">Multi-Bed ICU Ward Roster &amp; Longitudinal Trends</h2>
          <p className="subtitle">
            Loads live ward priority roster (<code>/v3/patients</code>) and longitudinal perfusion time-series (<code>/v3/patients/:id/assessments</code>).
          </p>
          <div className="btn-row">
            <button type="button" className="primary" onClick={() => refreshWardAndHistory(patientId)}>
              Load ICU Ward Roster &amp; Trends
            </button>
          </div>
          {wardRoster.length > 0 && (
            <ul className="roster-list" data-testid="ward-roster-list">
              {wardRoster.map((bed) => (
                <li key={bed.patient_id} className="roster-item">
                  <span>
                    <strong>{bed.patient_id}</strong> · {bed.assessment_count} check(s) ·{" "}
                    <span className={`badge ${bed.open_alerts > 0 ? "badge-danger" : "badge-ok"}`}>
                      {bed.open_alerts} alert(s)
                    </span>
                  </span>
                  <button
                    type="button"
                    onClick={() => {
                      setPatientId(bed.patient_id);
                      void refreshWardAndHistory(bed.patient_id);
                    }}
                  >
                    Inspect
                  </button>
                </li>
              ))}
            </ul>
          )}
          <PerfusionTrendChart patientId={patientId} records={patientHistory} />
        </section>

        <section className="card" aria-labelledby="discharge-heading">
          <h2 id="discharge-heading">Formally Verified Discharge Guard &amp; Alert Resolution</h2>
          <p className="subtitle">
            Backed by Kani-proven <code>flapguard_core::can_discharge</code> and server-side PQC-signed alert resolution.
          </p>
          <div className="field-grid">
            <label>
              Unresolved Open Alerts
              <input
                type="number"
                min={0}
                value={openAlerts}
                onChange={(e) => setOpenAlerts(Math.max(0, Number(e.target.value) || 0))}
              />
            </label>
            <label>
              Resolution Clinical Note
              <input value={resolveNote} onChange={(e) => setResolveNote(e.target.value)} />
            </label>
          </div>
          <div className="btn-row">
            <button type="button" className="primary" onClick={runDischargeCheck} disabled={!wasmLoaded}>
              Evaluate Discharge Invariant
            </button>
            <button type="button" onClick={resolveAlertsOnServer}>
              Resolve &amp; Discharge on Server
            </button>
          </div>
          {(dischargeResult || serverDischarge) && (
            <div className="result-box" role="status" data-testid="discharge-result">
              {dischargeResult &&
                (dischargeResult.allowed ? (
                  <span className="badge badge-ok">DISCHARGE ALLOWED (0 OPEN ALERTS)</span>
                ) : (
                  <span className="badge badge-danger">
                    DISCHARGE BLOCKED (HTTP 409 · {dischargeResult.open_alerts} OPEN ALERT(S))
                  </span>
                ))}
              {serverDischarge && (
                <p data-testid="server-discharge-result">
                  Server Decision: <strong>{serverDischarge.message}</strong> (Audit #{serverDischarge.audit_seq})
                </p>
              )}
            </div>
          )}
        </section>

        <section className="card" aria-labelledby="compliance-heading">
          <h2 id="compliance-heading">SMART v2.2 PKCE · PQC Audit · HL7 FHIR R4 · CBOM</h2>
          <p className="subtitle">
            Session-memory SMART EdDSA Bearer token (or S256 PKCE launch) plus live <code>redb 5.0</code> PQC Audit, FHIR R4 &amp; CycloneDX 1.7 CBOM.
          </p>
          <div className="field-grid">
            <label>
              SMART OAuth2 Bearer Token
              <input
                type="password"
                autoComplete="off"
                placeholder="Optional on localhost; required on LAN"
                value={smartBearerToken}
                onChange={(e) => setSmartBearerToken(e.target.value)}
              />
            </label>
          </div>
          <div className="btn-row">
            <button type="button" className="primary" onClick={refreshCompliancePanel}>
              Inspect Live Compliance &amp; EHR
            </button>
            <button type="button" onClick={startSmartPkceLogin}>
              Prepare SMART PKCE (S256) Launch
            </button>
          </div>
          {smartStatus && <p className="subtitle" data-testid="smart-pkce-status">{smartStatus}</p>}
          {complianceError && (
            <div className="result-box" role="status" data-testid="compliance-error">
              <span className="badge badge-warn">SERVER OFFLINE · LOCAL WASM ACTIVE</span>
              <p>{complianceError}</p>
            </div>
          )}
          {(serverHealth || auditSummary || cbomSummary) && (
            <div className="result-box" role="status" data-testid="compliance-result">
              {serverHealth && (
                <p>
                  Engine: <strong>{serverHealth.inference_port}</strong> · DB: <strong>{serverHealth.persistence}</strong>
                </p>
              )}
              {auditSummary && (
                <p>
                  PQC Ledger: <strong>{auditSummary.intact ? "INTACT" : "TAMPERED"}</strong> (
                  {auditSummary.checked_entries} entries · {auditSummary.algorithms})
                </p>
              )}
              {fhirBundle && (
                <p>
                  FHIR R4 Bundle: <strong>{fhirBundle.resourceType}</strong> ({fhirBundle.entry?.length ?? 0} resources)
                </p>
              )}
              {cbomSummary && (
                <p>
                  CBOM: <strong>{cbomSummary.bomFormat} v{cbomSummary.specVersion}</strong> (
                  {cbomSummary.components?.length ?? 0} inventory assets)
                </p>
              )}
            </div>
          )}
        </section>

        <section className="card" aria-labelledby="dsp-heading">
          <h2 id="dsp-heading">On-Device Rust WASM AETHER rPPG &amp; Doppler DSP</h2>
          <p className="subtitle">
            Live webcam ROI + microphone Doppler capture (or deterministic diagnostic sandbox) executed locally in Rust WebAssembly.
          </p>
          <div className="btn-row">
            <button type="button" className="primary" onClick={runInBrowserDspSandbox} disabled={!wasmLoaded}>
              Run In-Browser WASM DSP Diagnostic
            </button>
            <button type="button" onClick={runLiveWebcamCapture} disabled={!wasmLoaded}>
              Capture Live Webcam rPPG
            </button>
            <button type="button" onClick={runLiveMicCapture} disabled={!wasmLoaded}>
              Capture Live Mic Doppler
            </button>
          </div>
          {hardwareStatus && <p className="subtitle" data-testid="hardware-status">{hardwareStatus}</p>}
          {rppgReport && dopplerReport && (
            <div className="result-box" role="status" data-testid="dsp-result">
              <p>
                AETHER Pulse: <strong>{rppgReport.dominant_bpm.toFixed(1)} BPM</strong> · Ref-Corrected Coherence:{" "}
                <strong>{rppgReport.reference_corrected_coherence.toFixed(2)}</strong>
              </p>
              <p>
                Doppler Acoustic: <strong>{dopplerReport.n_mels} Mel bands</strong> · Pulsatility Index:{" "}
                <strong>{dopplerReport.pulsatility_index.toFixed(2)}</strong> · Centroid:{" "}
                <strong>{dopplerReport.spectral_centroid_hz.toFixed(0)} Hz</strong>
              </p>
            </div>
          )}
        </section>

        <section className="card" aria-labelledby="feed-heading">
          <h2 id="feed-heading">Live Ward Push Feed (Authenticated SSE)</h2>
          {feed.length === 0 ? (
            <p className="subtitle">Waiting for live events from Rust Axum server (/v3/stream)...</p>
          ) : (
            <ul className="feed-list">
              {feed.map((ev) => (
                <li key={`${ev.audit_seq}-${ev.patient_id}`} className="feed-item">
                  <strong>#{ev.audit_seq} {ev.patient_id}</strong> ({ev.event_type}) — {ev.summary}
                </li>
              ))}
            </ul>
          )}
        </section>
      </main>
    </div>
  );
}

export default App;
