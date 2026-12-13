from datetime import datetime, timedelta, timezone
import json

from fastapi import APIRouter, Depends, HTTPException, status
from sqlalchemy import select
from sqlalchemy.ext.asyncio import AsyncSession

from app.audit import append_audit_event
from app.clinical import CALIBRATION_BASIS, evaluate_assessment
from app.deps import AuthContext, get_current_context, get_session
from app.models import ClinicalAlert, FlapAssessment, Patient, utcnow
from app.schemas import AssessmentResponse, CreateAssessmentRequest, VoidAssessmentRequest

def _resolve_recorded_at(raw_dt: datetime | None) -> datetime:
    now = datetime.now(timezone.utc)
    if raw_dt is None:
        return now
    dt = raw_dt.replace(tzinfo=timezone.utc) if raw_dt.tzinfo is None else raw_dt.astimezone(timezone.utc)
    if dt > now + timedelta(minutes=5):
        raise HTTPException(status_code=422, detail="recorded_at cannot be in the future.")
    if dt < now - timedelta(days=14):
        raise HTTPException(status_code=422, detail="recorded_at is older than 14-day offline sync window.")
    return dt


router = APIRouter(prefix="/api/v2", tags=["Assessments & Soft-Void"])


def _to_response(a: FlapAssessment) -> AssessmentResponse:
    return AssessmentResponse(
        id=a.id,
        patient_id=a.patient_id,
        recorded_by_id=a.recorded_by_id,
        recorded_at=a.recorded_at,
        flap_temp_c=a.flap_temp_c,
        control_temp_c=a.control_temp_c,
        temp_delta_c=a.temp_delta_c,
        tissue_spo2_pct=a.tissue_spo2_pct,
        doppler_flow_cms=a.doppler_flow_cms,
        is_artifact=a.is_artifact,
        artifact_reason=a.artifact_reason,
        classification=a.classification,
        conformal_set=json.loads(a.conformal_set_json or "[]"),
        risk_band=a.risk_band,
        risk_score=a.risk_score,
        risk_interval_low=a.risk_interval_low,
        risk_interval_high=a.risk_interval_high,
        reliability=a.reliability,
        drivers=json.loads(a.drivers_json or "[]"),
        entered_in_error=a.entered_in_error,
        void_reason=a.void_reason,
        calibration_basis=CALIBRATION_BASIS,
    )


@router.post("/patients/{patient_id}/assessments", response_model=AssessmentResponse, status_code=status.HTTP_201_CREATED)
async def record_assessment(
    patient_id: str,
    body: CreateAssessmentRequest,
    ctx: AuthContext = Depends(get_current_context),
    session: AsyncSession = Depends(get_session),
) -> AssessmentResponse:
    p_res = await session.execute(
        select(Patient).where(Patient.id == patient_id, Patient.ward_id == ctx.ward.id)
    )
    patient = p_res.scalar_one_or_none()
    if patient is None:
        raise HTTPException(status_code=status.HTTP_404_NOT_FOUND, detail="Patient not found in your ward.")

    ev = evaluate_assessment(
        flap_temp_c=body.flap_temp_c,
        control_temp_c=body.control_temp_c,
        tissue_spo2_pct=body.tissue_spo2_pct,
        doppler_flow_cms=body.doppler_flow_cms,
        capillary_refill=body.capillary_refill,
        flap_turgor=body.flap_turgor,
        pinprick_bleeding=body.pinprick_bleeding,
        arterial_doppler=body.arterial_doppler,
        visual_delta_a=body.visual_delta_a,
        visual_delta_l=body.visual_delta_l,
    )
    now = body.recorded_at or utcnow()
    row = FlapAssessment(
        recorded_at=_resolve_recorded_at(body.recorded_at),
        ward_id=ctx.ward.id,
        patient_id=patient.id,
        recorded_by_id=ctx.user.id,
        flap_temp_c=body.flap_temp_c,
        control_temp_c=body.control_temp_c,
        temp_delta_c=ev.temp_delta_c,
        tissue_spo2_pct=body.tissue_spo2_pct,
        doppler_flow_cms=body.doppler_flow_cms,
        capillary_refill=body.capillary_refill,
        flap_turgor=body.flap_turgor,
        pinprick_bleeding=body.pinprick_bleeding,
        arterial_doppler=body.arterial_doppler,
        is_artifact=ev.is_artifact,
        artifact_reason=ev.artifact_reason,
        classification=ev.classification,
        risk_band=ev.risk_band,
        risk_score=ev.risk_score,
        risk_interval_low=ev.risk_interval_low,
        risk_interval_high=ev.risk_interval_high,
        reliability=ev.reliability,
        drivers_json=json.dumps(ev.drivers),
        conformal_set_json=json.dumps(ev.conformal_set),
    )
    session.add(row)
    await session.flush()

    if ev.should_alert and ev.alert_severity and ev.alert_summary:
        open_res = await session.execute(
            select(ClinicalAlert).where(
                ClinicalAlert.ward_id == ctx.ward.id,
                ClinicalAlert.patient_id == patient.id,
                ClinicalAlert.etiology == ev.classification,
                ClinicalAlert.status == "open",
            )
        )
        existing_alert = open_res.scalar_one_or_none()
        if existing_alert is not None:
            existing_alert.occurrence_count += 1
            existing_alert.latest_assessment_id = row.id
            existing_alert.last_triggered_at = now
            existing_alert.severity = ev.alert_severity
            existing_alert.summary = ev.alert_summary
        else:
            session.add(
                ClinicalAlert(
                    ward_id=ctx.ward.id,
                    patient_id=patient.id,
                    latest_assessment_id=row.id,
                    severity=ev.alert_severity,
                    etiology=ev.classification,
                    summary=ev.alert_summary,
                    status="open",
                    occurrence_count=1,
                    first_triggered_at=now,
                    last_triggered_at=now,
                )
            )

    await append_audit_event(
        session,
        ward_id=ctx.ward.id,
        actor_user_id=ctx.user.id,
        action="ASSESSMENT_ARTIFACT_FLAGGED" if ev.is_artifact else "ASSESSMENT_RECORDED",
        resource_type="flap_assessment",
        resource_id=row.id,
        detail=(
            f"{patient.mrn}: Sensor issue flagged (verify probe)"
            if ev.is_artifact
            else f"{patient.mrn}: {ev.classification} ({round((ev.risk_score or 0.0) * 100)}% risk)"
        ),
    )
    await session.commit()
    return _to_response(row)


@router.post("/assessments/{assessment_id}/void", response_model=AssessmentResponse)
async def void_assessment(
    assessment_id: str,
    body: VoidAssessmentRequest,
    ctx: AuthContext = Depends(get_current_context),
    session: AsyncSession = Depends(get_session),
) -> AssessmentResponse:
    res = await session.execute(
        select(FlapAssessment).where(
            FlapAssessment.id == assessment_id,
            FlapAssessment.ward_id == ctx.ward.id,
        )
    )
    row = res.scalar_one_or_none()
    if row is None:
        raise HTTPException(status_code=status.HTTP_404_NOT_FOUND, detail="Assessment not found in your ward.")
    if row.entered_in_error:
        raise HTTPException(status_code=status.HTTP_409_CONFLICT, detail="Assessment is already marked entered in error.")

    row.entered_in_error = True
    row.void_reason = body.void_reason.strip()
    row.voided_by_id = ctx.user.id
    row.voided_at = utcnow()

    await append_audit_event(
        session,
        ward_id=ctx.ward.id,
        actor_user_id=ctx.user.id,
        action="ASSESSMENT_VOIDED",
        resource_type="flap_assessment",
        resource_id=row.id,
        detail=f"Entered in error: {row.void_reason}",
    )
    await session.commit()
    return _to_response(row)
