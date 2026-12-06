import json
from datetime import timedelta

from fastapi import APIRouter, Depends, HTTPException, Query, status
from sqlalchemy import select
from sqlalchemy.ext.asyncio import AsyncSession

from app.audit import append_audit_event
from app.clinical import CALIBRATION_BASIS
from app.deps import AuthContext, get_current_context, get_session, require_roles
from app.models import FlapAssessment, Patient, utcnow
from app.schemas import AssessmentResponse, CreatePatientRequest, PatientResponse

router = APIRouter(prefix="/api/v2/patients", tags=["Patients & Time-Scaled Trends"])


@router.post("", response_model=PatientResponse, status_code=status.HTTP_201_CREATED)
async def enroll_patient(
    body: CreatePatientRequest,
    ctx: AuthContext = Depends(get_current_context),
    session: AsyncSession = Depends(get_session),
) -> PatientResponse:
    mrn_norm = body.mrn.strip().upper()
    dup = await session.execute(
        select(Patient).where(Patient.ward_id == ctx.ward.id, Patient.mrn == mrn_norm)
    )
    if dup.scalar_one_or_none() is not None:
        raise HTTPException(status_code=status.HTTP_409_CONFLICT, detail="MRN already enrolled in this ward.")

    surgery_at = utcnow() - timedelta(hours=body.hours_post_op)
    patient = Patient(
        ward_id=ctx.ward.id,
        mrn=mrn_norm,
        full_name=body.full_name.strip(),
        age=body.age,
        flap_type=body.flap_type.strip(),
        reconstruction_site=body.reconstruction_site.strip(),
        surgery_completed_at=surgery_at,
        check_interval_hours=body.check_interval_hours,
    )
    session.add(patient)
    await session.flush()
    await append_audit_event(
        session,
        ward_id=ctx.ward.id,
        actor_user_id=ctx.user.id,
        action="PATIENT_ENROLLED",
        resource_type="patient",
        resource_id=patient.id,
        detail=f"Enrolled {patient.mrn} ({patient.flap_type})",
    )
    await session.commit()
    return PatientResponse.model_validate(patient)


@router.get("", response_model=list[PatientResponse])
async def list_ward_patients(
    ctx: AuthContext = Depends(get_current_context),
    session: AsyncSession = Depends(get_session),
) -> list[PatientResponse]:
    res = await session.execute(
        select(Patient)
        .where(Patient.ward_id == ctx.ward.id, Patient.is_discharged.is_(False))
        .order_by(Patient.created_at.desc())
    )
    return [PatientResponse.model_validate(p) for p in res.scalars().all()]


@router.get("/{patient_id}", response_model=PatientResponse)
async def get_patient(
    patient_id: str,
    ctx: AuthContext = Depends(get_current_context),
    session: AsyncSession = Depends(get_session),
) -> PatientResponse:
    res = await session.execute(
        select(Patient).where(Patient.id == patient_id, Patient.ward_id == ctx.ward.id)
    )
    patient = res.scalar_one_or_none()
    if patient is None:
        raise HTTPException(status_code=status.HTTP_404_NOT_FOUND, detail="Patient not found in your ward.")
    return PatientResponse.model_validate(patient)


@router.get("/{patient_id}/series", response_model=list[AssessmentResponse])
async def get_patient_time_series(
    patient_id: str,
    include_artifacts: bool = Query(default=False),
    include_voided: bool = Query(default=False),
    ctx: AuthContext = Depends(get_current_context),
    session: AsyncSession = Depends(get_session),
) -> list[AssessmentResponse]:
    p_res = await session.execute(
        select(Patient).where(Patient.id == patient_id, Patient.ward_id == ctx.ward.id)
    )
    if p_res.scalar_one_or_none() is None:
        raise HTTPException(status_code=status.HTTP_404_NOT_FOUND, detail="Patient not found in your ward.")

    stmt = (
        select(FlapAssessment)
        .where(FlapAssessment.patient_id == patient_id, FlapAssessment.ward_id == ctx.ward.id)
        .order_by(FlapAssessment.recorded_at.asc())
    )
    if not include_artifacts:
        stmt = stmt.where(FlapAssessment.is_artifact.is_(False))
    if not include_voided:
        stmt = stmt.where(FlapAssessment.entered_in_error.is_(False))

    res = await session.execute(stmt)
    out: list[AssessmentResponse] = []
    for a in res.scalars().all():
        out.append(
            AssessmentResponse(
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
        )
    return out


@router.post("/sandbox-seed", status_code=status.HTTP_201_CREATED)
async def seed_sandbox_patients(
    ctx: AuthContext = Depends(require_roles("Admin", "Surgeon")),
    session: AsyncSession = Depends(get_session),
) -> dict:
    if not ctx.ward.is_sandbox:
        raise HTTPException(
            status_code=status.HTTP_403_FORBIDDEN,
            detail="Synthetic demo seeding is strictly prohibited on clinical production wards.",
        )
    samples = [
        ("SBX-101", "Synthetic Case A", 54, "Radial Forearm Free Flap", "Left Buccal Mucosa", 18.0),
        ("SBX-102", "Synthetic Case B", 47, "Fibula Osteocutaneous Flap", "Right Mandible", 24.0),
    ]
    created = 0
    for mrn, name, age, flap, site, hrs in samples:
        dup = await session.execute(select(Patient).where(Patient.ward_id == ctx.ward.id, Patient.mrn == mrn))
        if dup.scalar_one_or_none() is None:
            session.add(
                Patient(
                    ward_id=ctx.ward.id,
                    mrn=mrn,
                    full_name=name,
                    age=age,
                    flap_type=flap,
                    reconstruction_site=site,
                    surgery_completed_at=utcnow() - timedelta(hours=hrs),
                )
            )
            created += 1
    await append_audit_event(
        session,
        ward_id=ctx.ward.id,
        actor_user_id=ctx.user.id,
        action="SANDBOX_SEEDED",
        resource_type="hospital_ward",
        resource_id=ctx.ward.id,
        detail=f"Seeded {created} synthetic sandbox patients",
    )
    await session.commit()
    return {"seeded": created, "sandbox": True}
