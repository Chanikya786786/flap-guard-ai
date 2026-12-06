import type { Assessment } from "../api/types";

export type ChartMetric = "spo2" | "deltaT" | "doppler" | "risk";

export interface MetricSpec {
  key: ChartMetric;
  label: string;
  unit: string;
  minY: number;
  maxY: number;
  alertThreshold: number;
  alertDirection: "below" | "above";
  alertLabel: string;
  color: string;
  extract: (a: Assessment) => number | null;
  format: (v: number) => string;
}

export const METRIC_SPECS: Record<ChartMetric, MetricSpec> = {
  spo2: {
    key: "spo2",
    label: "Tissue SpO2",
    unit: "%",
    minY: 60,
    maxY: 100,
    alertThreshold: 90,
    alertDirection: "below",
    alertLabel: "Alert < 90%",
    color: "#007aff",
    extract: (a) => a.tissue_spo2_pct,
    format: (v) => `${v.toFixed(1)}%`,
  },
  deltaT: {
    key: "deltaT",
    label: "Delta-T",
    unit: "\u00b0C",
    minY: -1,
    maxY: 4.5,
    alertThreshold: 1.8,
    alertDirection: "above",
    alertLabel: "Alert >= 1.8\u00b0C",
    color: "#ff9500",
    extract: (a) => a.temp_delta_c,
    format: (v) => `${v.toFixed(1)}\u00b0C`,
  },
  doppler: {
    key: "doppler",
    label: "Doppler",
    unit: "cm/s",
    minY: 0,
    maxY: 35,
    alertThreshold: 12,
    alertDirection: "below",
    alertLabel: "Alert < 12 cm/s",
    color: "#34c759",
    extract: (a) => a.doppler_flow_cms,
    format: (v) => `${v.toFixed(1)} cm/s`,
  },
  risk: {
    key: "risk",
    label: "Conformal Risk",
    unit: "%",
    minY: 0,
    maxY: 100,
    alertThreshold: 70,
    alertDirection: "above",
    alertLabel: "Critical >= 70%",
    color: "#ff3b30",
    extract: (a) => (a.risk_score === null ? null : Math.round(a.risk_score * 1000) / 10),
    format: (v) => `${v.toFixed(0)}%`,
  },
};

export interface ProjectedPoint {
  assessment: Assessment;
  tsMs: number;
  value: number;
  lowValue: number | null;
  highValue: number | null;
  x: number;
  y: number;
  yLow: number | null;
  yHigh: number | null;
}

export interface ExcludedMarker {
  assessment: Assessment;
  tsMs: number;
  x: number;
  kind: "artifact" | "voided";
}

export interface TimeScaledProjection {
  points: ProjectedPoint[];
  excluded: ExcludedMarker[];
  minTs: number;
  maxTs: number;
  yMin: number;
  yMax: number;
  thresholdY: number;
}

/**
 * Pure time-scaled projection: X coordinates are strictly proportional to real elapsed time,
 * and excluded artifacts/voided entries NEVER stretch the physiological Y-axis.
 */
export function buildTimeScaledProjection(
  assessments: Assessment[],
  metric: ChartMetric,
  plotRect: { left: number; top: number; width: number; height: number }
): TimeScaledProjection {
  const spec = METRIC_SPECS[metric];
  const sorted = [...assessments].sort(
    (a, b) => Date.parse(a.recorded_at) - Date.parse(b.recorded_at)
  );

  const validRaw: { assessment: Assessment; tsMs: number; value: number }[] = [];
  const excludedRaw: { assessment: Assessment; tsMs: number; kind: "artifact" | "voided" }[] = [];

  for (const a of sorted) {
    const tsMs = Date.parse(a.recorded_at);
    if (!Number.isFinite(tsMs)) continue;
    if (a.entered_in_error) {
      excludedRaw.push({ assessment: a, tsMs, kind: "voided" });
      continue;
    }
    if (a.is_artifact) {
      excludedRaw.push({ assessment: a, tsMs, kind: "artifact" });
      continue;
    }
    const v = spec.extract(a);
    if (v !== null && Number.isFinite(v)) {
      validRaw.push({ assessment: a, tsMs, value: v });
    }
  }

  const allTs = [...validRaw.map((p) => p.tsMs), ...excludedRaw.map((e) => e.tsMs)];
  const minTs = allTs.length > 0 ? Math.min(...allTs) : 0;
  const maxTs = allTs.length > 0 ? Math.max(...allTs) : 0;
  const spanMs = maxTs - minTs;

  // Dynamic Y bounds only from valid physiological points
  let yMin = spec.minY;
  let yMax = spec.maxY;
  for (const p of validRaw) {
    if (p.value < yMin) yMin = Math.floor(p.value - 2);
    if (p.value > yMax) yMax = Math.ceil(p.value + 2);
  }
  const ySpan = Math.max(0.001, yMax - yMin);

  const mapX = (tsMs: number): number => {
    if (spanMs <= 0) return plotRect.left + plotRect.width / 2;
    return plotRect.left + ((tsMs - minTs) / spanMs) * plotRect.width;
  };

  const mapY = (val: number): number => {
    const clamped = Math.max(yMin, Math.min(yMax, val));
    return plotRect.top + (1 - (clamped - yMin) / ySpan) * plotRect.height;
  };

  const points: ProjectedPoint[] = validRaw.map((item) => {
    const lowValue =
      metric === "risk" && item.assessment.risk_interval_low !== null
        ? Math.round(item.assessment.risk_interval_low * 1000) / 10
        : null;
    const highValue =
      metric === "risk" && item.assessment.risk_interval_high !== null
        ? Math.round(item.assessment.risk_interval_high * 1000) / 10
        : null;
    return {
      assessment: item.assessment,
      tsMs: item.tsMs,
      value: item.value,
      lowValue,
      highValue,
      x: mapX(item.tsMs),
      y: mapY(item.value),
      yLow: lowValue !== null ? mapY(lowValue) : null,
      yHigh: highValue !== null ? mapY(highValue) : null,
    };
  });

  const excluded: ExcludedMarker[] = excludedRaw.map((e) => ({
    assessment: e.assessment,
    tsMs: e.tsMs,
    x: mapX(e.tsMs),
    kind: e.kind,
  }));

  return {
    points,
    excluded,
    minTs,
    maxTs,
    yMin,
    yMax,
    thresholdY: mapY(spec.alertThreshold),
  };
}

export function computeLiveDeltaT(flapStr: string, controlStr: string): number | null {
  const f = Number.parseFloat(flapStr);
  const c = Number.parseFloat(controlStr);
  if (!Number.isFinite(f) || !Number.isFinite(c)) return null;
  return Math.round((c - f) * 100) / 100;
}

export function previewProbeArtifactWarning(vals: {
  flapTemp?: number | null;
  controlTemp?: number | null;
  deltaT?: number | null;
  spo2?: number | null;
  doppler?: number | null;
}): string | null {
  const issues: string[] = [];
  if (vals.flapTemp != null && (vals.flapTemp < 24 || vals.flapTemp > 42)) {
    issues.push("Flap temp out of physiological range (24-42\u00b0C)");
  }
  if (vals.controlTemp != null && (vals.controlTemp < 28 || vals.controlTemp > 42)) {
    issues.push("Control temp out of physiological range (28-42\u00b0C)");
  }
  if (vals.deltaT != null && (vals.deltaT < -4 || vals.deltaT > 6)) {
    issues.push("Delta-T exceeds contact gradient (-4 to +6\u00b0C)");
  }
  if (vals.spo2 != null && (vals.spo2 < 35 || vals.spo2 > 100)) {
    issues.push("SpO2 < 35% indicates probable probe detachment");
  }
  if (vals.doppler != null && (vals.doppler < 0 || vals.doppler > 60)) {
    issues.push("Doppler outside instrument bounds (0-60 cm/s)");
  }
  return issues.length > 0 ? issues.join(" \u00b7 ") : null;
}

export function formatClinicianName(raw: string): string {
  const t = raw.trim();
  if (!t) return t;
  const isAllCaps = t === t.toUpperCase() && /[A-Z]/.test(t);
  if (!isAllCaps) return t;
  return t
    .toLowerCase()
    .split(/\s+/)
    .map((w) => (w ? w[0].toUpperCase() + w.slice(1) : ""))
    .join(" ");
}

export function formatShortTimestamp(iso: string): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  return d.toLocaleString(undefined, {
    month: "short",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
    hour12: false,
  });
}

export function formatHoursPostOp(surgeryCompletedAt: string): string {
  const ms = Date.now() - Date.parse(surgeryCompletedAt);
  if (!Number.isFinite(ms) || ms < 0) return "0.0h post-op";
  const hrs = ms / 3_600_000;
  if (hrs >= 72) {
    const days = Math.floor(hrs / 24);
    const remH = Math.round(hrs % 24);
    return `POD ${days} (${remH}h)`;
  }
  return `${hrs.toFixed(1)}h post-op`;
}
