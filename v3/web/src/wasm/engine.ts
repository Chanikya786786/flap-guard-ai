import init, {
  analyze_aether_rppg_json,
  analyze_doppler_audio_json,
  build_mondrian_set_json,
  can_discharge_json,
  evaluate_physiological_gate_json,
  initSync,
} from "../wasm-pkg/flapguard_wasm.js";

export interface RawVitalsInput {
  flap_temp_c: number | null;
  control_temp_c: number | null;
  tissue_spo2_pct: number | null;
  doppler_flow_cms: number | null;
}

export interface GateDecisionResult {
  status: "valid" | "artifact" | "insufficient_modalities";
  temp_delta_c: number | null;
  tissue_spo2_pct: number | null;
  doppler_flow_cms: number | null;
  modality_count: number;
  artifact_code: string | null;
}

export interface DischargeResult {
  allowed: boolean;
  open_alerts: number;
}

export interface ConformalResult {
  abstained_ood: boolean;
  ambiguous: boolean;
  conformal_set: string[];
  next_best_check: string | null;
}

export interface AetherRppgReport {
  flap_patch_count: number;
  reference_patch_count: number;
  dominant_bpm: number;
  flap_spatial_coherence: number;
  reference_spatial_coherence: number;
  reference_corrected_coherence: number;
  snr_db: number;
  pulse_amplitude_ratio: number;
  artifact_warning: boolean;
  rppg_features: [number, number, number, number];
}

export interface DopplerAcousticReport {
  sample_rate_hz: number;
  n_mels: number;
  n_frames: number;
  rms_energy: number;
  pulsatility_index: number;
  spectral_centroid_hz: number;
  high_to_low_band_ratio: number;
  audio_features: [number, number, number, number, number, number, number, number];
}

let wasmReady = false;
let initPromise: Promise<void> | null = null;

export async function ensureWasmReady(): Promise<void> {
  if (wasmReady) return;
  if (!initPromise) {
    initPromise = init().then(() => {
      wasmReady = true;
    });
  }
  await initPromise;
}

export function initWasmFromBytesSync(wasmBytes: BufferSource): void {
  if (wasmReady) return;
  initSync({ module: wasmBytes });
  wasmReady = true;
}

export function isWasmReady(): boolean {
  return wasmReady;
}

export function evaluatePhysiologicalGateWasm(input: RawVitalsInput): GateDecisionResult {
  const raw = evaluate_physiological_gate_json(JSON.stringify(input));
  return JSON.parse(raw) as GateDecisionResult;
}

export function canDischargeWasm(openAlerts: number): DischargeResult {
  const raw = can_discharge_json(openAlerts >>> 0);
  return JSON.parse(raw) as DischargeResult;
}

export function buildMondrianSetWasm(
  probs: [number, number, number],
  quantiles: [number, number, number],
  availableModalityBits: number,
): ConformalResult {
  const raw = build_mondrian_set_json(
    probs[0],
    probs[1],
    probs[2],
    quantiles[0],
    quantiles[1],
    quantiles[2],
    availableModalityBits & 0xff,
  );
  return JSON.parse(raw) as ConformalResult;
}

export function analyzeAetherRppgWasm(
  fps: number,
  flapPatchesRgb: number[][][],
  refPatchesRgb: number[][][],
): AetherRppgReport {
  const raw = analyze_aether_rppg_json(
    JSON.stringify({
      fps,
      flap_patches_rgb: flapPatchesRgb,
      ref_patches_rgb: refPatchesRgb,
    }),
  );
  return JSON.parse(raw) as AetherRppgReport;
}

export function analyzeDopplerAudioWasm(
  sampleRateHz: number,
  pcm: number[],
): DopplerAcousticReport {
  const raw = analyze_doppler_audio_json(
    JSON.stringify({
      sample_rate_hz: sampleRateHz,
      pcm,
    }),
  );
  return JSON.parse(raw) as DopplerAcousticReport;
}
