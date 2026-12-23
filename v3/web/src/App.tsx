import { useEffect, useRef, useState } from "react";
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

  const [patientId, setPatientId] = useState("SBX-102");
  const [flapTemp, setFlapTemp] = useState("34.2");
  const [ctrlTemp, setCtrlTemp] = useState("36.5");
  const [spo2, setSpo2] = useState("78.5");
  const [doppler, setDoppler] = useState("9.2");
  const [openAlerts, setOpenAlerts] = useState<number>(1);

  const [gateResult, setGateResult] = useState<GateDecisionResult | null>(null);
  const [conformalResult, setConformalResult] = useState<ConformalResult | null>(null);
  const [dischargeResult, setDischargeResult] = useState<DischargeResult | null>(null);
  const [rppgReport, setRppgReport] = useState<AetherRppgReport | null>(null);
  const [dopplerReport, setDopplerReport] = useState<DopplerAcousticReport | null>(null);
  const [syncMessage, setSyncMessage] = useState<string>("");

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

    const unsub = subscribeWardStream(
      "/v3/stream",
      (ev) => setFeed((prev) => [ev, ...prev].slice(0, 12)),
      (status) => setStreamStatus(status),
    );

    outboxRef.current
      ?.list()
      .then((items) => {
        if (active) setQueuedCount(items.length);
      })
      .catch(() => {});

    return () => {
      active = false;
      unsub();
    };
  }, []);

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
      actor_id: "bedside-station",
      hours_post_op: 24,
      flap_temp_c: flapTemp.trim() === "" ? null : Number(flapTemp),
      control_temp_c: ctrlTemp.trim() === "" ? null : Number(ctrlTemp),
      tissue_spo2_pct: spo2.trim() === "" ? null : Number(spo2),
      doppler_flow_cms: doppler.trim() === "" ? null : Number(doppler),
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
        (gate.doppler_flow_cms !== null ? 4 : 0);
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
      const all = await outboxRef.current.list();
      setQueuedCount(all.length);
      setSyncMessage(`Queued locally with UUIDv7 ${queued.idempotencyKey}`);
    }
  };

  const runDischargeCheck = () => {
    if (!wasmLoaded) return;
    setDischargeResult(canDischargeWasm(openAlerts));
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
            Formally Verified Rust WASM Safety Kernel · Mondrian Conformal · AETHER rPPG &amp; Doppler DSP
          </p>
        </div>
        <div className="status-row">
          <span className={`badge ${wasmLoaded ? "badge-ok" : "badge-warn"}`} data-testid="wasm-status">
            {wasmLoaded ? "Rust WASM Kernel: LIVE" : wasmError ? `WASM Error: ${wasmError}` : "WASM Loading..."}
          </span>
          <span className={`badge ${streamStatus === "live" ? "badge-ok" : ""}`} data-testid="sse-status">
            SSE Stream: {streamStatus.toUpperCase()}
          </span>
          <span className="badge" data-testid="outbox-count">
            Offline Outbox: {queuedCount}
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

          <button type="button" className="primary" onClick={runLocalSafetyCheck} disabled={!wasmLoaded}>
            Run Rust WASM Safety Check
          </button>

          {gateResult && (
            <div className="result-box" role="status" data-testid="gate-result">
              {gateResult.status === "artifact" ? (
                <>
                  <span className="badge badge-warn">ALARM SUPPRESSED · ARTIFACT</span>
                  <p>
                    Artifact Code: <strong>{gateResult.artifact_code}</strong> — verify sensor contact before escalation.
                  </p>
                </>
              ) : gateResult.status === "insufficient_modalities" ? (
                <p>Insufficient modalities ({gateResult.modality_count}/2 required).</p>
              ) : (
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
              )}
              {syncMessage && <p>{syncMessage}</p>}
            </div>
          )}
        </section>

        <section className="card" aria-labelledby="discharge-heading">
          <h2 id="discharge-heading">Formally Verified Discharge Guard</h2>
          <p className="subtitle">
            Backed by Kani-proven <code>flapguard_core::can_discharge</code> (blocks discharge while any open alert exists).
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
          </div>
          <button type="button" className="primary" onClick={runDischargeCheck} disabled={!wasmLoaded}>
            Evaluate Discharge Invariant
          </button>
          {dischargeResult && (
            <div className="result-box" role="status" data-testid="discharge-result">
              {dischargeResult.allowed ? (
                <span className="badge badge-ok">DISCHARGE ALLOWED (0 OPEN ALERTS)</span>
              ) : (
                <span className="badge badge-danger">
                  DISCHARGE BLOCKED (HTTP 409 · {dischargeResult.open_alerts} OPEN ALERT(S))
                </span>
              )}
            </div>
          )}
        </section>

        <section className="card" aria-labelledby="dsp-heading">
          <h2 id="dsp-heading">On-Device Rust WASM AETHER rPPG &amp; Doppler DSP</h2>
          <p className="subtitle">
            Executes Plane-Orthogonal-to-Skin (POS) + zero-phase Butterworth bandpass + 64-band Log-Mel FFT locally in browser WebAssembly.
          </p>
          <button type="button" className="primary" onClick={runInBrowserDspSandbox} disabled={!wasmLoaded}>
            Run In-Browser WASM DSP Diagnostic
          </button>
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
          <h2 id="feed-heading">Live Ward Push Feed (SSE)</h2>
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
