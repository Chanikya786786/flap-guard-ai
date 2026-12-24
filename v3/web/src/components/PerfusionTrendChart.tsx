import type { PatientAssessmentRecord } from "../api/serverClient";

interface PerfusionTrendChartProps {
  patientId: string;
  records: PatientAssessmentRecord[];
}

function buildPolyline(points: Array<{ x: number; y: number }>): string {
  return points.map((p) => `${p.x.toFixed(1)},${p.y.toFixed(1)}`).join(" ");
}

/**
 * Zero-dependency, WCAG 2.2 AA accessible SVG longitudinal perfusion chart plotting
 * Tissue SpO2 (%) and Temperature Delta (°C, scaled 0-6°C -> 0-100%) across hours post-op.
 */
export function PerfusionTrendChart({ patientId, records }: PerfusionTrendChartProps) {
  if (records.length === 0) {
    return (
      <p className="subtitle" data-testid="trend-empty">
        No longitudinal perfusion history loaded yet for {patientId}.
      </p>
    );
  }

  const width = 460;
  const height = 160;
  const padL = 38;
  const padR = 16;
  const padT = 16;
  const padB = 26;
  const plotW = width - padL - padR;
  const plotH = height - padT - padB;

  const hours = records.map((r) => r.hours_post_op);
  const minH = Math.min(...hours);
  const maxH = Math.max(...hours, minH + 1);
  const xFor = (h: number, idx: number) =>
    records.length === 1 ? padL + plotW / 2 : padL + ((h - minH) / (maxH - minH || 1)) * plotW + idx * 0;

  const ySpo2 = (pct: number) => {
    const clamped = Math.max(40, Math.min(100, pct));
    return padT + plotH * (1 - (clamped - 40) / 60);
  };

  const yTempDelta = (dt: number) => {
    const clamped = Math.max(0, Math.min(5, dt));
    return padT + plotH * (1 - clamped / 5);
  };

  const spo2Pts: Array<{ x: number; y: number }> = [];
  const dtPts: Array<{ x: number; y: number }> = [];

  records.forEach((rec, i) => {
    const x = xFor(rec.hours_post_op, i);
    if (rec.tissue_spo2_pct !== null) {
      spo2Pts.push({ x, y: ySpo2(rec.tissue_spo2_pct) });
    }
    if (rec.temp_delta_c !== null) {
      dtPts.push({ x, y: yTempDelta(rec.temp_delta_c) });
    }
  });

  const latest = records[records.length - 1];

  return (
    <div data-testid="perfusion-trend-chart">
      <svg
        role="img"
        aria-label={`Longitudinal perfusion trend for ${patientId} across ${records.length} assessments`}
        viewBox={`0 0 ${width} ${height}`}
        className="trend-svg"
      >
        <title>{`Perfusion Trend — ${patientId}`}</title>
        <desc>
          {`Plots tissue SpO2 percentage and bilateral temperature delta in Celsius from ${minH}h to ${maxH}h post-op.`}
        </desc>
        <line x1={padL} y1={padT} x2={padL} y2={padT + plotH} stroke="currentColor" strokeOpacity={0.35} />
        <line x1={padL} y1={padT + plotH} x2={padL + plotW} y2={padT + plotH} stroke="currentColor" strokeOpacity={0.35} />

        {/* Clinical SpO2 warning threshold at 80% */}
        <line
          x1={padL}
          y1={ySpo2(80)}
          x2={padL + plotW}
          y2={ySpo2(80)}
          stroke="#d97706"
          strokeDasharray="4 4"
          strokeOpacity={0.8}
        />

        {spo2Pts.length >= 2 && (
          <polyline fill="none" stroke="#2563eb" strokeWidth={2.5} points={buildPolyline(spo2Pts)} />
        )}
        {spo2Pts.map((p, idx) => (
          <circle key={`spo2-${idx}`} cx={p.x} cy={p.y} r={3.5} fill="#2563eb" />
        ))}

        {dtPts.length >= 2 && (
          <polyline fill="none" stroke="#dc2626" strokeWidth={2} strokeDasharray="6 3" points={buildPolyline(dtPts)} />
        )}
        {dtPts.map((p, idx) => (
          <circle key={`dt-${idx}`} cx={p.x} cy={p.y} r={3} fill="#dc2626" />
        ))}

        <text x={4} y={padT + 8} fontSize={10} fill="currentColor">100%</text>
        <text x={4} y={padT + plotH} fontSize={10} fill="currentColor">40%</text>
        <text x={padL} y={height - 6} fontSize={10} fill="currentColor">{`${minH.toFixed(0)}h`}</text>
        <text x={padL + plotW - 24} y={height - 6} fontSize={10} fill="currentColor">{`${maxH.toFixed(0)}h`}</text>
      </svg>
      <p className="subtitle">
        Blue solid: Tissue SpO2 (%) · Red dashed: ΔT (°C) · Latest ({latest?.hours_post_op ?? 0}h):{" "}
        <strong>SpO2 {latest?.tissue_spo2_pct ?? "N/A"}%</strong> ·{" "}
        <strong>ΔT {latest?.temp_delta_c?.toFixed(2) ?? "N/A"}°C</strong> ·{" "}
        <strong>Doppler {latest?.doppler_flow_cms ?? "N/A"} cm/s</strong>
      </p>
    </div>
  );
}
