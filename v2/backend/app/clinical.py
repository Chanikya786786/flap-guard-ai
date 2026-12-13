from dataclasses import dataclass
from typing import Optional

from app.ml_conformal import get_conformal_engine

CALIBRATION_BASIS = (
    "Split conformal HistGradientBoosting (90% nominal marginal coverage, synthetic overlapping OMFS benchmark). "
    "Research prototype — NOT CDSCO/FDA/CE cleared; confirm clinically at bedside."
)


@dataclass(frozen=True)
class EvaluationOutcome:
    temp_delta_c: Optional[float]
    is_artifact: bool
    artifact_reason: Optional[str]
    classification: str
    conformal_set: list[str]
    risk_band: str
    risk_score: Optional[float]
    risk_interval_low: Optional[float]
    risk_interval_high: Optional[float]
    reliability: str
    drivers: list[str]
    should_alert: bool
    alert_severity: Optional[str]
    alert_summary: Optional[str]


def detect_sensor_artifact(
    *,
    flap_temp_c: Optional[float],
    control_temp_c: Optional[float],
    temp_delta_c: Optional[float],
    tissue_spo2_pct: Optional[float],
    doppler_flow_cms: Optional[float],
) -> Optional[str]:
    reasons: list[str] = []
    if flap_temp_c is not None and not (24.0 <= flap_temp_c <= 42.0):
        reasons.append(f"Flap temp {flap_temp_c:.1f}\u00b0C outside physiological range (verify probe)")
    if control_temp_c is not None and not (28.0 <= control_temp_c <= 42.0):
        reasons.append(f"Control temp {control_temp_c:.1f}\u00b0C outside physiological range (verify probe)")
    if temp_delta_c is not None and not (-4.0 <= temp_delta_c <= 6.0):
        reasons.append(f"\u0394T {temp_delta_c:.1f}\u00b0C exceeds plausible contact gradient (verify probe adhesion)")
    if tissue_spo2_pct is not None and not (35.0 <= tissue_spo2_pct <= 100.0):
        reasons.append(f"Tissue SpO2 {tissue_spo2_pct:.1f}% indicates probable NIRS probe detachment")
    if doppler_flow_cms is not None and not (0.0 <= doppler_flow_cms <= 60.0):
        reasons.append(f"Doppler {doppler_flow_cms:.1f} cm/s outside instrument bounds")
    return "; ".join(reasons) if reasons else None


def evaluate_assessment(
    *,
    flap_temp_c: Optional[float],
    control_temp_c: Optional[float],
    tissue_spo2_pct: Optional[float],
    doppler_flow_cms: Optional[float],
    capillary_refill: Optional[str],
    flap_turgor: Optional[str],
    pinprick_bleeding: Optional[str],
    arterial_doppler: Optional[str],
    visual_delta_a: Optional[float] = None,
    visual_delta_l: Optional[float] = None,
) -> EvaluationOutcome:
    temp_delta: Optional[float] = None
    if flap_temp_c is not None and control_temp_c is not None:
        temp_delta = round(control_temp_c - flap_temp_c, 2)

    artifact_reason = detect_sensor_artifact(
        flap_temp_c=flap_temp_c,
        control_temp_c=control_temp_c,
        temp_delta_c=temp_delta,
        tissue_spo2_pct=tissue_spo2_pct,
        doppler_flow_cms=doppler_flow_cms,
    )
    if artifact_reason is not None:
        return EvaluationOutcome(
            temp_delta_c=temp_delta,
            is_artifact=True,
            artifact_reason=artifact_reason,
            classification="Verify Probe",
            conformal_set=[],
            risk_band="artifact_verify_probe",
            risk_score=None,
            risk_interval_low=None,
            risk_interval_high=None,
            reliability="Invalid",
            drivers=[artifact_reason],
            should_alert=False,
            alert_severity=None,
            alert_summary=None,
        )

    drivers: list[str] = []
    if temp_delta is not None and temp_delta >= 1.8:
        drivers.append(f"\u0394T {temp_delta:.1f}\u00b0C (\u22651.8)")
    if tissue_spo2_pct is not None and tissue_spo2_pct < 90.0:
        drivers.append(f"SpO2 {tissue_spo2_pct:.1f}% (<90%)")
    if doppler_flow_cms is not None and doppler_flow_cms < 12.0:
        drivers.append(f"Doppler {doppler_flow_cms:.1f} cm/s (<12)")

    exam_venous: Optional[float] = None
    exam_arterial: Optional[float] = None
    if any(v is not None for v in (capillary_refill, flap_turgor, pinprick_bleeding, arterial_doppler)):
        v_hits = sum(
            [
                capillary_refill == "<1s Brisk",
                flap_turgor == "Tense",
                pinprick_bleeding == "Dark Rapid",
                arterial_doppler == "Ven Only",
            ]
        )
        a_hits = sum(
            [
                capillary_refill in (">3s Slow", "Absent"),
                flap_turgor == "Flaccid",
                pinprick_bleeding == "Minimal",
                arterial_doppler in ("Weak", "Absent"),
            ]
        )
        exam_venous = min(1.0, v_hits / 3.0)
        exam_arterial = min(1.0, a_hits / 3.0)
        if v_hits > 0:
            drivers.append("Bedside exam indicates venous congestion")
        if a_hits > 0:
            drivers.append("Bedside exam indicates arterial inflow deficit")

    pred = get_conformal_engine().predict(
        temp_delta_c=temp_delta,
        tissue_spo2_pct=tissue_spo2_pct,
        doppler_flow_cms=doppler_flow_cms,
        visual_delta_a=visual_delta_a,
        visual_delta_l=visual_delta_l,
        exam_venous_score=exam_venous,
        exam_arterial_score=exam_arterial,
    )

    present_modalities = sum(1 for v in (temp_delta, tissue_spo2_pct, doppler_flow_cms) if v is not None)
    if len(pred.conformal_set) >= 2:
        reliability = "Uncertain"
        drivers.append(f"Ambiguous conformal set ({' / '.join(pred.conformal_set)})")
    else:
        reliability = "High" if present_modalities == 3 else "Moderate"

    if pred.risk_score >= 0.70 and pred.predicted_class != "Normal":
        risk_band = "critical"
        should_alert = True
        alert_severity = "critical"
    elif pred.risk_score >= 0.40 or (len(pred.conformal_set) >= 2 and "Normal" not in pred.conformal_set):
        risk_band = "high"
        should_alert = True
        alert_severity = "high"
    else:
        risk_band = "normal"
        should_alert = False
        alert_severity = None

    if not drivers:
        drivers = ["All measured perfusion parameters within reference range"]

    summary = None
    if should_alert:
        summary = (
            f"{pred.predicted_class} suspected (risk {pred.risk_score * 100:.0f}%, 90% interval "
            f"{pred.risk_interval_low * 100:.0f}-{pred.risk_interval_high * 100:.0f}%, "
            f"90% range: {', '.join(pred.conformal_set)}). Drivers: {', '.join(drivers)}. Confirm at bedside."
        )

    return EvaluationOutcome(
        temp_delta_c=temp_delta,
        is_artifact=False,
        artifact_reason=None,
        classification=pred.predicted_class,
        conformal_set=pred.conformal_set,
        risk_band=risk_band,
        risk_score=pred.risk_score,
        risk_interval_low=pred.risk_interval_low,
        risk_interval_high=pred.risk_interval_high,
        reliability=reliability,
        drivers=drivers,
        should_alert=should_alert,
        alert_severity=alert_severity,
        alert_summary=summary,
    )
