import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import axe from "axe-core";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import App from "./App";
import { ClinicalOutbox, generateUuidV7 } from "./offline/outbox";
import { subscribeWardStream, type StreamStatus, type WardStreamEvent } from "./realtime/sseClient";
import { computePkceS256Challenge, exchangeSmartPkceCallback, prepareSmartPkceAuthorizeUrl } from "./auth/smartPkce";
import { extractDualRoiFromRgba, packSamplesForWasmRppg, resampleTo16kHz } from "./capture/mediaCapture";
import {
  analyzeAetherRppgWasm,
  analyzeDopplerAudioWasm,
  buildMondrianSetWasm,
  canDischargeWasm,
  evaluatePhysiologicalGateWasm,
  initWasmFromBytesSync,
} from "./wasm/engine";

function hexToRgb(hex: string): [number, number, number] {
  const clean = hex.replace("#", "");
  return [
    parseInt(clean.slice(0, 2), 16),
    parseInt(clean.slice(2, 4), 16),
    parseInt(clean.slice(4, 6), 16),
  ];
}

function relativeLuminance(hex: string): number {
  const [r, g, b] = hexToRgb(hex).map((c) => {
    const s = c / 255;
    return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * (r ?? 0) + 0.7152 * (g ?? 0) + 0.0722 * (b ?? 0);
}

function contrastRatio(fg: string, bg: string): number {
  const l1 = relativeLuminance(fg);
  const l2 = relativeLuminance(bg);
  return (Math.max(l1, l2) + 0.05) / (Math.min(l1, l2) + 0.05);
}

beforeAll(() => {
  const wasmPath = resolve(process.cwd(), "src/wasm-pkg/flapguard_wasm_bg.wasm");
  const wasmBytes = readFileSync(wasmPath);
  initWasmFromBytesSync(wasmBytes);
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("Real Rust WASM Clinical Safety & DSP Parity", () => {
  it("suppresses detached NIRS probes and enforces discharge invariant", () => {
    const detached = evaluatePhysiologicalGateWasm({
      flap_temp_c: 36.0,
      control_temp_c: 36.5,
      tissue_spo2_pct: 9.0,
      doppler_flow_cms: 18.0,
    });
    expect(detached.status).toBe("artifact");
    expect(detached.artifact_code).toBe("probable_nirs_detachment");

    expect(canDischargeWasm(2)).toEqual({ allowed: false, open_alerts: 2 });
    expect(canDischargeWasm(0)).toEqual({ allowed: true, open_alerts: 0 });
  });

  it("computes Mondrian conformal ambiguity and active next-best-check in WASM", () => {
    const conf = buildMondrianSetWasm([0.1, 0.48, 0.42], [0.85, 0.8, 0.8], 0b0000_0011);
    expect(conf.abstained_ood).toBe(false);
    expect(conf.ambiguous).toBe(true);
    expect(conf.conformal_set).toEqual(["VenousCompromise", "ArterialCompromise"]);
    expect(conf.next_best_check).toBe("capture_video_rppg");
  });

  it("runs AETHER rPPG 75 BPM extraction & cancels global lighting flicker in WASM", () => {
    const fps = 30;
    const frames = 300;
    let seed = 42 >>> 0;
    const nextNoise = () => {
      seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
      return (seed / 0xffffffff - 0.5) * 2.0;
    };
    const makeGrid = (withPulse: boolean, noiseAmp: number) =>
      Array.from({ length: 16 }, (_, p) =>
        Array.from({ length: frames }, (_, t) => {
          const sec = t / fps;
          const s = withPulse ? Math.sin(2 * Math.PI * 1.25 * sec + p * 0.02) : 0;
          return [
            180 + 0.5 * s + noiseAmp * nextNoise(),
            130 + 2.2 * s + noiseAmp * nextNoise(),
            110 + 0.3 * s + noiseAmp * nextNoise(),
          ];
        }),
      );

    const perfused = analyzeAetherRppgWasm(fps, makeGrid(true, 0.25), makeGrid(false, 1.5));
    expect(Math.abs(perfused.dominant_bpm - 75)).toBeLessThanOrEqual(3.5);
    expect(perfused.reference_corrected_coherence).toBeGreaterThanOrEqual(0.6);
    expect(perfused.artifact_warning).toBe(false);

    const flicker = makeGrid(true, 0.15);
    const canceled = analyzeAetherRppgWasm(fps, flicker, flicker);
    expect(canceled.artifact_warning).toBe(true);
    expect(canceled.reference_corrected_coherence).toBeLessThanOrEqual(0.1);
  });

  it("extracts 64-band Doppler Log-Mel & distinguishes arterial pulsatility in WASM", () => {
    const sr = 16000;
    const len = sr;
    const arterial = Array.from({ length: len }, (_, i) => {
      const t = i / sr;
      const env = (t * 1.25) % 1 < 0.25 ? 0.85 : 0.04;
      return env * Math.sin(2 * Math.PI * 1200 * t);
    });
    const venous = Array.from({ length: len }, (_, i) => 0.45 * Math.sin((2 * Math.PI * 260 * i) / sr));

    const artRep = analyzeDopplerAudioWasm(sr, arterial);
    const venRep = analyzeDopplerAudioWasm(sr, venous);
    expect(artRep.n_mels).toBe(64);
    expect(artRep.pulsatility_index).toBeGreaterThan(venRep.pulsatility_index * 3);
    expect(artRep.spectral_centroid_hz).toBeGreaterThan(venRep.spectral_centroid_hz * 2);
  });
});

describe("Offline UUIDv7 Outbox, Live Rust Server Sync & WCAG 2.2 AA UI", () => {
  it("generates monotonic RFC 9562 UUIDv7 keys and flushes offline queue", async () => {
    const u1 = generateUuidV7(1_766_500_000_000);
    const u2 = generateUuidV7(1_766_500_000_000);
    expect(u1).toMatch(/^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/);
    expect(u2 > u1).toBe(true);

    const outbox = new ClinicalOutbox();
    await outbox.enqueue({
      patient_id: "SBX-102",
      actor_id: "dr-alden",
      hours_post_op: 24,
      flap_temp_c: 34.2,
      control_temp_c: 36.5,
      tissue_spo2_pct: 78.5,
      doppler_flow_cms: 9.2,
    });
    expect((await outbox.list()).length).toBe(1);
    const res = await outbox.flush(async () => true);
    expect(res).toEqual({ synced: 1, remaining: 0 });
  });

  it("renders interactive clinical station, runs WASM checks & passes axe-core + WCAG contrast ratios", async () => {
    const { container } = render(<App />);

    expect(screen.getByTestId("wasm-status").textContent).toContain("LIVE");

    fireEvent.click(screen.getByRole("button", { name: /Preset: Detached NIRS Probe/i }));
    fireEvent.click(screen.getByRole("button", { name: /Run Rust WASM Safety Check/i }));
    await waitFor(() => {
      expect(screen.getByTestId("gate-result").textContent).toContain("probable_nirs_detachment");
    });

    fireEvent.click(screen.getByRole("button", { name: /Evaluate Discharge Invariant/i }));
    expect(screen.getByTestId("discharge-result").textContent).toContain("DISCHARGE BLOCKED");

    fireEvent.click(screen.getByRole("button", { name: /Run In-Browser WASM DSP Diagnostic/i }));
    expect(screen.getByTestId("dsp-result").textContent).toContain("64 Mel bands");

    const lightAxe = await axe.run(container, {
      rules: { "color-contrast": { enabled: false } },
    });
    expect(lightAxe.violations).toEqual([]);

    fireEvent.click(screen.getByRole("button", { name: /Switch to OLED Dark/i }));
    expect(document.documentElement.getAttribute("data-theme")).toBe("oled-dark");
    const darkAxe = await axe.run(container, {
      rules: { "color-contrast": { enabled: false } },
    });
    expect(darkAxe.violations).toEqual([]);

    const tokenPairs: Array<[string, string, string, number]> = [
      ["Light primary text", "#0f172a", "#ffffff", 7.0],
      ["Light secondary text", "#334155", "#ffffff", 7.0],
      ["Light primary button", "#ffffff", "#1d4ed8", 4.5],
      ["Light ok badge", "#ffffff", "#14532d", 7.0],
      ["Light warn badge", "#ffffff", "#78350f", 7.0],
      ["Light danger badge", "#ffffff", "#991b1b", 7.0],
      ["OLED primary text", "#f8fafc", "#000000", 7.0],
      ["OLED secondary text", "#cbd5e1", "#0b1117", 7.0],
      ["OLED primary button", "#020617", "#93c5fd", 7.0],
      ["OLED ok badge", "#052e16", "#86efac", 7.0],
      ["OLED warn badge", "#1c1917", "#fde047", 7.0],
      ["OLED danger badge", "#450a0a", "#fca5a5", 7.0],
    ];
    for (const [label, fg, bg, minRatio] of tokenPairs) {
      const ratio = contrastRatio(fg, bg);
      expect(ratio, `${label} contrast ${ratio.toFixed(2)}:1 < ${minRatio}:1`).toBeGreaterThanOrEqual(minRatio);
    }
  });

  it("flushes UUIDv7 outbox to Rust server, resolves alerts & displays PQC Audit + FHIR R4 + CycloneDX 1.7 CBOM", async () => {
    const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      const okJson = (body: unknown) =>
        new Response(JSON.stringify(body), {
          status: 200,
          headers: { "Content-Type": "application/json" },
        });

      if (url.endsWith("/v3/assessments/evaluate")) {
        return okJson({
          outcome: "evaluated",
          alarm_suppressed: false,
          artifact_code: null,
          model_id: "ort-multimodal-fp32:bb990538e453",
          conformal_set: ["VenousCompromise"],
          ambiguous: false,
          abstained_ood: false,
          next_best_check: null,
          open_alerts_for_patient: 1,
          audit_seq: 1,
        });
      }
      if (url.endsWith("/alerts/resolve")) {
        return okJson({
          patient_id: "SBX-102",
          previous_open_alerts: 1,
          open_alerts: 0,
          audit_seq: 2,
        });
      }
      if (url.endsWith("/discharge")) {
        return okJson({
          patient_id: "SBX-102",
          discharged: true,
          open_alerts: 0,
          message: "Patient discharged cleanly.",
          audit_seq: 3,
        });
      }
      if (url.endsWith("/health")) {
        return okJson({
          status: "ok",
          safety_kernel: "flapguard-core-no_std-v3",
          inference_port: "ort-multimodal-fp32:bb990538e453",
          persistence: "redb-5.0-acid",
          pqc_audit: "SHA-512 + Ed25519 + NIST-FIPS-204-ML-DSA-87 (CNSA 2.0 Level 5)",
          audit_entries: 3,
          audit_intact: true,
        });
      }
      if (url.endsWith("/v3/audit/verify")) {
        return okJson({
          intact: true,
          checked_entries: 3,
          algorithms: "SHA-512 + Ed25519 + NIST-FIPS-204-ML-DSA-87 (CNSA 2.0 Level 5)",
          ed25519_public_key_hex: "aa",
          ml_dsa_87_public_key_sha512: "bb",
        });
      }
      if (url.includes("/$perfusion-bundle")) {
        return okJson({
          resourceType: "Bundle",
          entry: [{}, {}, {}, {}],
        });
      }
      if (url.endsWith("/v3/compliance/cbom")) {
        return okJson({
          bomFormat: "CycloneDX",
          specVersion: "1.7",
          components: Array.from({ length: 11 }, () => ({})),
        });
      }
      return new Response("Not Found", { status: 404 });
    });

    vi.stubGlobal("fetch", fetchMock);
    render(<App />);

    fireEvent.click(screen.getByRole("button", { name: /Run Rust WASM Safety Check/i }));
    await waitFor(() => {
      expect(screen.getByTestId("outbox-count").textContent).toContain("1");
    });

    fireEvent.click(screen.getByRole("button", { name: /Sync Outbox to Rust Server/i }));
    await waitFor(() => {
      expect(screen.getByTestId("outbox-count").textContent).toContain("0");
      expect(screen.getByTestId("server-eval-result").textContent).toContain("ort-multimodal-fp32:bb990538e453");
      expect(screen.getByTestId("compliance-result").textContent).toContain("CycloneDX v1.7");
      expect(screen.getByTestId("compliance-result").textContent).toContain("INTACT");
    });

    fireEvent.click(screen.getByRole("button", { name: /Resolve & Discharge on Server/i }));
    await waitFor(() => {
      expect(screen.getByTestId("server-discharge-result").textContent).toContain("Patient discharged cleanly.");
    });
  });

  it("preserves queued UUIDv7 outbox items safely when the Rust server is offline", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => {
        throw new Error("ECONNREFUSED");
      }),
    );

    render(<App />);
    fireEvent.click(screen.getByRole("button", { name: /Run Rust WASM Safety Check/i }));
    await waitFor(() => {
      expect(screen.getByTestId("outbox-count").textContent).toContain("1");
    });

    fireEvent.click(screen.getByRole("button", { name: /Sync Outbox to Rust Server/i }));
    await waitFor(() => {
      expect(screen.getByTestId("outbox-count").textContent).toContain("1");
      expect(screen.getByTestId("sync-status").textContent).toContain("Server offline");
    });
  });
});


describe("Authenticated fetch() ReadableStream SSE & SMART Bearer Forwarding", () => {
  it("streams chunked SSE frames with Authorization Bearer header and dispatches resync events", async () => {
    const encoder = new TextEncoder();
    const chunk1 = encoder.encode('event: assessment_evaluated\nid: 7\ndata: {"event_type":"assessment_evaluated",');
    const chunk2 = encoder.encode('"patient_id":"SBX-SSE-1","summary":"Set=[Normal]","audit_seq":7}\n\nevent: resync\ndata: {"skipped":3}\n\n');

    let capturedAuth: string | null = null;
    vi.stubGlobal(
      "fetch",
      vi.fn(async (_url: RequestInfo | URL, init?: RequestInit) => {
        const hdrs = (init?.headers ?? {}) as Record<string, string>;
        capturedAuth = hdrs.Authorization ?? null;
        const stream = new ReadableStream<Uint8Array>({
          start(controller) {
            controller.enqueue(chunk1);
            controller.enqueue(chunk2);
            controller.close();
          },
        });
        return new Response(stream, {
          status: 200,
          headers: { "Content-Type": "text/event-stream" },
        });
      }),
    );

    const events: WardStreamEvent[] = [];
    const statuses: StreamStatus[] = [];
    let resyncSkipped = 0;

    const unsub = subscribeWardStream(
      "http://127.0.0.1:8080/v3/stream",
      (ev) => events.push(ev),
      (st) => statuses.push(st),
      {
        bearerToken: "eyJ-smart-eddsa-demo",
        reconnectDelayMs: 0,
        onResync: (s) => {
          resyncSkipped = s;
        },
      },
    );

    await waitFor(() => {
      expect(events.length).toBe(1);
      expect(resyncSkipped).toBe(3);
    });

    expect(capturedAuth).toBe("Bearer eyJ-smart-eddsa-demo");
    expect(statuses).toContain("live");
    expect(events[0]?.patient_id).toBe("SBX-SSE-1");
    expect(events[0]?.audit_seq).toBe(7);
    unsub();
  });

  it("forwards session SMART Bearer token on protected REST calls & flags 401 SSE as unauthorized", async () => {
    const seenAuthHeaders: string[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        const hdrs = (init?.headers ?? {}) as Record<string, string>;
        if (hdrs.Authorization) seenAuthHeaders.push(`${url}|${hdrs.Authorization}`);
        if (url.endsWith("/v3/stream")) {
          return new Response("Unauthorized", { status: 401 });
        }
        return new Response(
          JSON.stringify(
            url.endsWith("/health")
              ? { status: "ok", safety_kernel: "core", inference_port: "ort", persistence: "redb", pqc_audit: "pqc", audit_entries: 1, audit_intact: true }
              : url.endsWith("/v3/audit/verify")
                ? { intact: true, checked_entries: 1, algorithms: "SHA-256 + Ed25519 + ML-DSA-87", ed25519_public_key_hex: "aa", ml_dsa_87_public_key_sha512: "bb" }
                : url.endsWith("/v3/compliance/cbom")
                  ? { bomFormat: "CycloneDX", specVersion: "1.7", components: [{}] }
                  : { resourceType: "Bundle", entry: [{}] },
          ),
          { status: 200, headers: { "Content-Type": "application/json" } },
        );
      }),
    );

    render(<App />);
    const tokenInput = screen.getByLabelText(/SMART OAuth2 Bearer Token/i);
    fireEvent.change(tokenInput, { target: { value: "smart-jwt-token-xyz" } });
    fireEvent.click(screen.getByRole("button", { name: /Inspect Live Compliance & EHR/i }));

    await waitFor(() => {
      expect(screen.getByTestId("sse-status").textContent).toContain("UNAUTHORIZED");
      expect(screen.getByTestId("compliance-result").textContent).toContain("CycloneDX v1.7");
    });

    expect(seenAuthHeaders.some((h) => h.includes("/v3/audit/verify|Bearer smart-jwt-token-xyz"))).toBe(true);
    expect(seenAuthHeaders.some((h) => h.includes("/v3/compliance/cbom|Bearer smart-jwt-token-xyz"))).toBe(true);
  });
});


describe("Module 11 Clinical Ward Web Station (AES-GCM Outbox, SMART PKCE S256, Hardware Capture, ICU Roster & SVG Trends)", () => {
  it("seals offline outbox records with Web Crypto AES-256-GCM and fails closed on 1-byte tamper", async () => {
    const outbox = new ClinicalOutbox();
    const queued = await outbox.enqueue({
      patient_id: "BED-CRYPTO-9",
      actor_id: "dr-alden",
      hours_post_op: 16,
      flap_temp_c: 34.1,
      control_temp_c: 36.5,
      tissue_spo2_pct: 77.0,
      doppler_flow_cms: 9.5,
    });

    const rawEnvelopes = await outbox.listRawEnvelopes();
    expect(rawEnvelopes.length).toBe(1);
    expect(rawEnvelopes[0]?.alg).toBe("AES-256-GCM");
    expect(rawEnvelopes[0]?.ciphertextB64).not.toContain("BED-CRYPTO-9");

    const decrypted = await outbox.list();
    expect(decrypted[0]?.payload.patient_id).toBe("BED-CRYPTO-9");

    // Flip 1 byte in AES-256-GCM ciphertext/tag -> decryption MUST fail closed
    await outbox.tamperEnvelopeForTest(queued.idempotencyKey);
    await expect(outbox.list()).rejects.toThrow();
  });

  it("executes SMART App Launch v2.2 PKCE S256 discovery, blocks CSRF state mismatch & exchanges token", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        if (url.endsWith("/.well-known/smart-configuration")) {
          return new Response(
            JSON.stringify({
              authorization_endpoint: "https://ehr.hospital.lan/oauth/authorize",
              token_endpoint: "https://ehr.hospital.lan/oauth/token",
              code_challenge_methods_supported: ["S256"],
            }),
            { status: 200, headers: { "Content-Type": "application/json" } },
          );
        }
        if (url === "https://ehr.hospital.lan/oauth/token") {
          const body = String(init?.body ?? "");
          expect(body).toContain("grant_type=authorization_code");
          expect(body).toContain("code_verifier=");
          return new Response(
            JSON.stringify({ access_token: "eyJ-smart-pkce-token", token_type: "Bearer", expires_in: 900 }),
            { status: 200, headers: { "Content-Type": "application/json" } },
          );
        }
        return new Response("Not Found", { status: 404 });
      }),
    );

    const { authorizeUrl, session } = await prepareSmartPkceAuthorizeUrl({
      fhirBaseUrl: "https://flapguard.hospital.lan/fhir",
      clientId: "flapguard-v3-web-station",
      redirectUri: "https://ward.hospital.lan/",
    });
    const parsedUrl = new URL(authorizeUrl);
    expect(parsedUrl.searchParams.get("code_challenge_method")).toBe("S256");
    const expectedChallenge = await computePkceS256Challenge(session.codeVerifier);
    expect(parsedUrl.searchParams.get("code_challenge")).toBe(expectedChallenge);

    // CSRF mismatch MUST be rejected
    await expect(exchangeSmartPkceCallback("auth-code-1", "forged-state", session)).rejects.toThrow(/CSRF/i);

    // Matching state exchanges code cleanly
    const token = await exchangeSmartPkceCallback("auth-code-1", session.state, session);
    expect(token.access_token).toBe("eyJ-smart-pkce-token");
  });

  it("extracts dual-ROI RGBA webcam frames -> Rust WASM 75 BPM rPPG and resamples 48kHz Doppler audio", () => {
    const width = 40;
    const height = 40;
    const fps = 30;
    const frames = 120;
    const samples = [];

    for (let t = 0; t < frames; t += 1) {
      const pulse = Math.sin((2 * Math.PI * 1.25 * t) / fps);
      const rgba = new Uint8ClampedArray(width * height * 4);
      for (let py = 0; py < height; py += 1) {
        for (let px = 0; px < width; px += 1) {
          const inFlap = px >= 12 && px < 28 && py >= 12 && py < 28;
          const idx = (py * width + px) * 4;
          rgba[idx] = inFlap ? Math.round(180 + 1.0 * pulse) : 200;
          rgba[idx + 1] = inFlap ? Math.round(130 + 8.0 * pulse) : 195;
          rgba[idx + 2] = inFlap ? Math.round(110 + 0.5 * pulse) : 190;
          rgba[idx + 3] = 255;
        }
      }
      samples.push(extractDualRoiFromRgba(rgba, width, height));
    }

    const packed = packSamplesForWasmRppg(samples);
    const rep = analyzeAetherRppgWasm(fps, packed.flapPatchesRgb, packed.refPatchesRgb);
    expect(Math.abs(rep.dominant_bpm - 75)).toBeLessThanOrEqual(5);

    // 48 kHz -> 16 kHz resampling feeds Rust WASM 64-Mel Doppler analyzer cleanly
    const sr48 = 48000;
    const pcm48 = new Float32Array(sr48);
    for (let i = 0; i < sr48; i += 1) {
      const sec = i / sr48;
      const env = (sec * 1.25) % 1 < 0.25 ? 0.85 : 0.05;
      pcm48[i] = env * Math.sin(2 * Math.PI * 1100 * sec);
    }
    const pcm16 = resampleTo16kHz(pcm48, sr48);
    expect(pcm16.length).toBe(16000);
    const dopp = analyzeDopplerAudioWasm(16000, pcm16);
    expect(dopp.n_mels).toBe(64);
    expect(dopp.pulsatility_index).toBeGreaterThan(1.5);
  });

  it("renders multi-bed ICU ward roster and accessible SVG longitudinal perfusion trend chart", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const url = String(input);
        if (url.endsWith("/v3/patients")) {
          return new Response(
            JSON.stringify({
              total_patients: 2,
              patients: [
                {
                  patient_id: "BED-02",
                  open_alerts: 1,
                  assessment_count: 2,
                  latest_outcome: "evaluated",
                  latest_conformal_set: ["VenousCompromise"],
                  last_audit_seq: 3,
                  last_timestamp_epoch_ms: 1_800_000_000_000,
                },
                {
                  patient_id: "BED-01",
                  open_alerts: 0,
                  assessment_count: 1,
                  latest_outcome: "evaluated",
                  latest_conformal_set: ["Normal"],
                  last_audit_seq: 1,
                  last_timestamp_epoch_ms: 1_799_990_000_000,
                },
              ],
            }),
            { status: 200, headers: { "Content-Type": "application/json" } },
          );
        }
        if (url.includes("/assessments")) {
          return new Response(
            JSON.stringify({
              patient_id: "BED-02",
              open_alerts: 1,
              total_assessments: 2,
              assessments: [
                {
                  audit_seq: 2,
                  timestamp_epoch_ms: 1_799_995_000_000,
                  patient_id: "BED-02",
                  actor_id: "dr-alden",
                  hours_post_op: 6,
                  flap_temp_c: 36.1,
                  control_temp_c: 36.5,
                  temp_delta_c: 0.4,
                  tissue_spo2_pct: 94.0,
                  doppler_flow_cms: 18.5,
                  outcome: "evaluated",
                  artifact_code: null,
                  model_id: "ort",
                  conformal_set: ["Normal"],
                  ambiguous: false,
                  abstained_ood: false,
                  next_best_check: null,
                  open_alerts_after: 0,
                },
                {
                  audit_seq: 3,
                  timestamp_epoch_ms: 1_800_000_000_000,
                  patient_id: "BED-02",
                  actor_id: "dr-alden",
                  hours_post_op: 18,
                  flap_temp_c: 33.9,
                  control_temp_c: 36.5,
                  temp_delta_c: 2.6,
                  tissue_spo2_pct: 75.0,
                  doppler_flow_cms: 8.8,
                  outcome: "evaluated",
                  artifact_code: null,
                  model_id: "ort",
                  conformal_set: ["VenousCompromise"],
                  ambiguous: false,
                  abstained_ood: false,
                  next_best_check: null,
                  open_alerts_after: 1,
                },
              ],
            }),
            { status: 200, headers: { "Content-Type": "application/json" } },
          );
        }
        return new Response("Offline", { status: 503 });
      }),
    );

    render(<App />);
    fireEvent.click(screen.getByRole("button", { name: /Load ICU Ward Roster & Trends/i }));

    await waitFor(() => {
      expect(screen.getByTestId("ward-roster-list").textContent).toContain("BED-02");
      expect(screen.getByTestId("perfusion-trend-chart").textContent).toContain("SpO2 75%");
    });
  });
});
