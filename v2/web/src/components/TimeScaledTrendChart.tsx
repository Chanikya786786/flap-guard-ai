import React, { useMemo, useState } from "react";
import type { Assessment } from "../api/types";
import {
  buildTimeScaledProjection,
  formatShortTimestamp,
  METRIC_SPECS,
  type ChartMetric,
} from "../utils/clinical";

interface Props {
  assessments: Assessment[];
}

const SVG_W = 680;
const SVG_H = 248;
const PLOT = { left: 48, top: 24, width: 612, height: 184 };

export const TimeScaledTrendChart: React.FC<Props> = ({ assessments }) => {
  const [metric, setMetric] = useState<ChartMetric>("spo2");
  const [showExcluded, setShowExcluded] = useState(false);
  const [selectedIdx, setSelectedIdx] = useState<number | null>(null);

  const spec = METRIC_SPECS[metric];
  const proj = useMemo(
    () => buildTimeScaledProjection(assessments, metric, PLOT),
    [assessments, metric]
  );

  const activePoint =
    selectedIdx !== null && proj.points[selectedIdx]
      ? proj.points[selectedIdx]
      : proj.points.length > 0
      ? proj.points[proj.points.length - 1]
      : null;

  const linePath = useMemo(() => {
    if (proj.points.length === 0) return "";
    return proj.points
      .map((p, i) => `${i === 0 ? "M" : "L"}${p.x.toFixed(1)},${p.y.toFixed(1)}`)
      .join(" ");
  }, [proj.points]);

  const areaPath = useMemo(() => {
    if (proj.points.length < 2) return "";
    const first = proj.points[0];
    const last = proj.points[proj.points.length - 1];
    const bottomY = PLOT.top + PLOT.height;
    return `${linePath} L${last.x.toFixed(1)},${bottomY} L${first.x.toFixed(1)},${bottomY} Z`;
  }, [linePath, proj.points]);

  const conformalRibbonPath = useMemo(() => {
    if (metric !== "risk" || proj.points.length < 2) return "";
    const valid = proj.points.filter((p) => p.yHigh !== null && p.yLow !== null);
    if (valid.length < 2) return "";
    const upper = valid
      .map((p, i) => `${i === 0 ? "M" : "L"}${p.x.toFixed(1)},${(p.yHigh as number).toFixed(1)}`)
      .join(" ");
    const lower = [...valid]
      .reverse()
      .map((p) => `L${p.x.toFixed(1)},${(p.yLow as number).toFixed(1)}`)
      .join(" ");
    return `${upper} ${lower} Z`;
  }, [metric, proj.points]);

  const handleScrub = (clientX: number, svgEl: SVGSVGElement | null) => {
    if (!svgEl || proj.points.length === 0) return;
    const rect = svgEl.getBoundingClientRect();
    if (rect.width <= 0) return;
    const relX = ((clientX - rect.left) / rect.width) * SVG_W;
    let bestIdx = 0;
    let bestDist = Infinity;
    for (let i = 0; i < proj.points.length; i++) {
      const d = Math.abs(proj.points[i].x - relX);
      if (d < bestDist) {
        bestDist = d;
        bestIdx = i;
      }
    }
    setSelectedIdx(bestIdx);
  };

  const alertBandTop =
    spec.alertDirection === "above" ? PLOT.top : proj.thresholdY;
  const alertBandHeight =
    spec.alertDirection === "above"
      ? Math.max(0, proj.thresholdY - PLOT.top)
      : Math.max(0, PLOT.top + PLOT.height - proj.thresholdY);

  const yTicks = [proj.yMax, (proj.yMax + proj.yMin) / 2, proj.yMin];

  return (
    <div className="panel chart-panel">
      <div className="panel-head-row">
        <div>
          <h3 className="panel-title">Perfusion Trajectory</h3>
          <p className="muted-sm">
            True elapsed-time X-axis &middot; Artifacts &amp; voided rows excluded from curve
          </p>
        </div>
        <div className="chart-head-right">
          <span className="threshold-pill">{spec.alertLabel}</span>
          {proj.excluded.length > 0 && (
            <label className="toggle-inline">
              <input
                type="checkbox"
                checked={showExcluded}
                onChange={(e) => setShowExcluded(e.target.checked)}
              />
              <span>Show excluded ({proj.excluded.length})</span>
            </label>
          )}
        </div>
      </div>

      <div className="segmented-track" role="tablist" aria-label="Trend Metric">
        {(Object.keys(METRIC_SPECS) as ChartMetric[]).map((m) => (
          <button
            key={m}
            type="button"
            role="tab"
            aria-selected={metric === m}
            className={`seg-btn ${metric === m ? "active" : ""}`}
            onClick={() => {
              setMetric(m);
              setSelectedIdx(null);
            }}
          >
            {METRIC_SPECS[m].label}
          </button>
        ))}
      </div>

      {activePoint ? (
        <div className="scrub-readout" data-testid="chart-readout">
          <span className="scrub-val tabular" style={{ color: spec.color }}>
            {spec.format(activePoint.value)}
          </span>
          {metric === "risk" && activePoint.lowValue !== null && activePoint.highValue !== null && (
            <span className="scrub-ci tabular">
              90% interval {activePoint.lowValue.toFixed(0)}&ndash;{activePoint.highValue.toFixed(0)}%
            </span>
          )}
          <span className="scrub-meta">
            {formatShortTimestamp(activePoint.assessment.recorded_at)} &middot;{" "}
            {activePoint.assessment.classification}
          </span>
        </div>
      ) : (
        <div className="empty-chart-box">
          No valid physiological readings yet for {spec.label}.
        </div>
      )}

      {proj.points.length > 0 && (
        <svg
          className="trend-svg"
          viewBox={`0 0 ${SVG_W} ${SVG_H}`}
          role="img"
          aria-label={`${spec.label} time-scaled trend chart`}
          onPointerDown={(e) => handleScrub(e.clientX, e.currentTarget)}
          onPointerMove={(e) => {
            if (e.buttons === 1 || e.pointerType === "mouse") {
              handleScrub(e.clientX, e.currentTarget);
            }
          }}
          onPointerLeave={() => setSelectedIdx(null)}
        >
          <defs>
            <linearGradient id={`grad-${metric}`} x1="0" y1="0" x2="0" y2="1">
              <stop offset="0%" stopColor={spec.color} stopOpacity="0.20" />
              <stop offset="100%" stopColor={spec.color} stopOpacity="0.01" />
            </linearGradient>
          </defs>

          <rect
            x={PLOT.left}
            y={alertBandTop}
            width={PLOT.width}
            height={alertBandHeight}
            fill="#ff3b30"
            fillOpacity="0.055"
          />

          {yTicks.map((val, idx) => {
            const y = PLOT.top + (idx / 2) * PLOT.height;
            return (
              <g key={idx}>
                <line
                  x1={PLOT.left}
                  x2={PLOT.left + PLOT.width}
                  y1={y}
                  y2={y}
                  stroke="var(--border)"
                  strokeWidth="1"
                />
                <text
                  x={PLOT.left - 8}
                  y={y + 4}
                  textAnchor="end"
                  className="svg-axis-label tabular"
                >
                  {metric === "deltaT" ? val.toFixed(1) : Math.round(val)}
                </text>
              </g>
            );
          })}

          <line
            x1={PLOT.left}
            x2={PLOT.left + PLOT.width}
            y1={proj.thresholdY}
            y2={proj.thresholdY}
            stroke="#ff3b30"
            strokeDasharray="4 4"
            strokeWidth="1.2"
            strokeOpacity="0.7"
          />

          {conformalRibbonPath && (
            <path
              d={conformalRibbonPath}
              fill={spec.color}
              fillOpacity="0.16"
              data-testid="conformal-ribbon"
            />
          )}

          {areaPath && <path d={areaPath} fill={`url(#grad-${metric})`} />}
          {proj.points.length > 1 && (
            <path
              d={linePath}
              fill="none"
              stroke={spec.color}
              strokeWidth="2.5"
              strokeLinecap="round"
              strokeLinejoin="round"
            />
          )}

          {showExcluded &&
            proj.excluded.map((ex) => (
              <g key={ex.assessment.id} data-testid="excluded-marker">
                <line
                  x1={ex.x}
                  x2={ex.x}
                  y1={PLOT.top}
                  y2={PLOT.top + PLOT.height}
                  stroke="var(--muted)"
                  strokeDasharray="2 3"
                  strokeOpacity="0.35"
                />
                <circle
                  cx={ex.x}
                  cy={PLOT.top + PLOT.height - 6}
                  r="4"
                  fill="var(--surface)"
                  stroke={ex.kind === "artifact" ? "#ff9500" : "#8e8e93"}
                  strokeWidth="1.8"
                />
              </g>
            ))}

          {proj.points.map((p, idx) => {
            const isSelected = activePoint?.assessment.id === p.assessment.id;
            const showDot = proj.points.length <= 10 || idx === proj.points.length - 1 || isSelected;
            if (!showDot) return null;
            return (
              <circle
                key={p.assessment.id}
                cx={p.x}
                cy={p.y}
                r={isSelected ? 5.2 : 3.2}
                fill={isSelected ? spec.color : "var(--surface)"}
                stroke={isSelected ? "var(--surface)" : spec.color}
                strokeWidth="2"
              />
            );
          })}

          {activePoint && (
            <line
              x1={activePoint.x}
              x2={activePoint.x}
              y1={PLOT.top}
              y2={PLOT.top + PLOT.height}
              stroke={spec.color}
              strokeWidth="1"
              strokeOpacity="0.45"
            />
          )}

          <text x={PLOT.left} y={SVG_H - 8} textAnchor="start" className="svg-axis-label">
            {formatShortTimestamp(new Date(proj.minTs).toISOString())}
          </text>
          {proj.maxTs > proj.minTs && (
            <text
              x={PLOT.left + PLOT.width}
              y={SVG_H - 8}
              textAnchor="end"
              className="svg-axis-label"
            >
              {formatShortTimestamp(new Date(proj.maxTs).toISOString())}
            </text>
          )}
        </svg>
      )}
    </div>
  );
};
