import json
from datetime import timedelta

from fastapi import APIRouter, Depends, HTTPException, Query, status
from sqlalchemy import func, select
from sqlalchemy.ext.asyncio import AsyncSession

from app.audit import append_audit_event
from app.clinical import CALIBRATION_BASIS, evaluate_assessment
from app.deps import AuthContext, get_current_context, get_session, require_roles
from app.models import ClinicalAlert, FlapAssessment, Patient, ensure_utc, utcnow
from app.schemas import (
    AssessmentResponse,
    CreatePatientRequest,
    PatientResponse,
    UpdatePatientRequest,
)

router = APIRouter(prefix="/api/v2/patients", tags=["Patients & Time-Scaled Trends"])


async def _enrich_patients(
    session: AsyncSession,
    ward_id: str,
    patients: list[Patient],
) -> list[PatientResponse]:
    if not patients:
        return []
    pids = [p.id for p in patients]
    now = utcnow()

    # Batch fetch valid assessments (newest first) to pick latest per patient without N+1 queries
    a_res = await session.execute(
        select(FlapAssessment)
        .where(
            FlapAssessment.ward_id == ward_id,
            FlapAssessment.patient_id.in_(pids),
            FlapAssessment.is_artifact.is_(False),
            FlapAssessment.entered_in_error.is_(False),
        )
        .order_by(FlapAssessment.recorded_at.desc())
    )
    latest_by_pid: dict[str, FlapAssessment] = {}
    for row in a_res.scalars().all():
        if row.patient_id not in latest_by_pid:
            latest_by_pid[row.patient_id] = row

    # Batch count open alerts per patient
    al_res = await session.execute(
        select(ClinicalAlert.patient_id, func.count(ClinicalAlert.id))
        .where(
            ClinicalAlert.ward_id == ward_id,
            ClinicalAlert.patient_id.in_(pids),
            ClinicalAlert.status == "open",
        )
        .group_by(ClinicalAlert.patient_id)
    )
    alert_counts: dict[str, int] = {pid: int(cnt) for pid, cnt in al_res.all()}

    out: list[PatientResponse] = []
    for p in patients:
        last = latest_by_pid.get(p.id)
        is_overdue = False
        if not p.is_discharged and last is not None:
            is_overdue = (now - ensure_utc(last.recorded_at)) > timedelta(hours=p.check_interval_hours)
        out.append(
            PatientResponse(
                id=p.id,
                ward_id=p.ward_id,
                mrn=p.mrn,
                full_name=p.full_name,
                age=p.age,
                flap_type=p.flap_type,
                reconstruction_site=p.reconstruction_site,
                surgery_completed_at=p.surgery_completed_at,
                check_interval_hours=p.check_interval_hours,
                is_discharged=p.is_discharged,
                latest_assessment_at=last.recorded_at if last else None,
                latest_classification=last.classification if last else None,
                latest_risk_band=last.risk_band if last else None,
                latest_risk_score=last.risk_score if last else None,
                is_overdue=is_overdue,
                open_alert_count=alert_counts.get(p.id, 0),
            )
        )
    return out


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
    return (await _enrich_patients(session, ctx.ward.id, [patient]))[0]


@router.get("", response_model=list[PatientResponse])
async def list_ward_patients(
    include_discharged: bool = Query(default=False),
    ctx: AuthContext = Depends(get_current_context),
    session: AsyncSession = Depends(get_session),
) -> list[PatientResponse]:
    stmt = select(Patient).where(Patient.ward_id == ctx.ward.id)
    if not include_discharged:
        stmt = stmt.where(Patient.is_discharged.is_(False))
    res = await session.execute(stmt.order_by(Patient.created_at.desc()))
    return await _enrich_patients(session, ctx.ward.id, list(res.scalars().all()))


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
    return (await _enrich_patients(session, ctx.ward.id, [patient]))[0]


@router.patch("/{patient_id}", response_model=PatientResponse)
async def update_patient(
    patient_id: str,
    body: UpdatePatientRequest,
    ctx: AuthContext = Depends(get_current_context),
    session: AsyncSession = Depends(get_session),
) -> PatientResponse:
    res = await session.execute(
        select(Patient).where(Patient.id == patient_id, Patient.ward_id == ctx.ward.id)
    )
    patient = res.scalar_one_or_none()
    if patient is None:
        raise HTTPException(status_code=status.HTTP_404_NOT_FOUND, detail="Patient not found in your ward.")

    changes: list[str] = []
    if body.full_name is not None and body.full_name.strip() != patient.full_name:
        patient.full_name = body.full_name.strip()
        changes.append("name")
    if body.age is not None and body.age != patient.age:
        patient.age = body.age
        changes.append(f"age={body.age}")
    if body.flap_type is not None and body.flap_type.strip() != patient.flap_type:
        patient.flap_type = body.flap_type.strip()
        changes.append("flap_type")
    if body.reconstruction_site is not None and body.reconstruction_site.strip() != patient.reconstruction_site:
        patient.reconstruction_site = body.reconstruction_site.strip()
        changes.append("site")
    if body.check_interval_hours is not None and body.check_interval_hours != patient.check_interval_hours:
        patient.check_interval_hours = body.check_interval_hours
        changes.append(f"interval=Q{body.check_interval_hours}h")

    action = "PATIENT_UPDATED"
    if body.is_discharged is not None and body.is_discharged != patient.is_discharged:
        if body.is_discharged:
            open_cnt_res = await session.execute(
                select(func.count(ClinicalAlert.id)).where(
                    ClinicalAlert.ward_id == ctx.ward.id,
                    ClinicalAlert.patient_id == patient.id,
                    ClinicalAlert.status == "open",
                )
            )
            open_cnt = int(open_cnt_res.scalar_one() or 0)
            if open_cnt > 0:
                raise HTTPException(
                    status_code=status.HTTP_409_CONFLICT,
                    detail=f"Resolve all {open_cnt} open clinical alert(s) for this patient before discharging.",
                )
        patient.is_discharged = body.is_discharged
        action = "PATIENT_DISCHARGED" if body.is_discharged else "PATIENT_READMITTED"
        changes.append("discharged" if body.is_discharged else "readmitted")

    if changes:
        await append_audit_event(
            session,
            ward_id=ctx.ward.id,
            actor_user_id=ctx.user.id,
            action=action,
            resource_type="patient",
            resource_id=patient.id,
            detail=f"{patient.mrn}: {', '.join(changes)}",
        )
        await session.commit()

    return (await _enrich_patients(session, ctx.ward.id, [patient]))[0]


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
    now = utcnow()
    samples = [
        (
            "SBX-101",
            "Synthetic Case A",
            54,
            "Radial Forearm Free Flap",
            "Left Buccal Mucosa",
            18.0,
            [
                (6.0, 36.1, 36.5, 96.0, 21.5, "1-3s", "Soft", "Bright Red", "Tri"),
                (4.0, 36.2, 36.5, 95.8, 21.0, "1-3s", "Soft", None, "Tri"),
                (2.0, 36.1, 36.6, 95.2, 20.4, "1-3s", "Soft", None, "Tri"),
                (0.25, 36.2, 36.6, 96.1, 21.2, "1-3s", "Soft", None, "Tri"),
            ],
        ),
        (
            "SBX-102",
            "Synthetic Case B",
            47,
            "Fibula Osteocutaneous Flap",
            "Right Mandible",
            24.0,
            [
                (8.0, 36.0, 36.5, 95.0, 20.2, "1-3s", "Soft", "Bright Red", "Tri"),
                (6.0, 35.5, 36.5, 91.2, 16.4, "1-3s", "Soft", None, "Bi"),
                (4.0, 24.5, 36.4, 22.0, 18.0, None, None, None, None),
                (2.0, 34.9, 36.5, 85.4, 12.6, "<1s Brisk", "Tense", None, "Bi"),
                (0.3, 34.3, 36.6, 78.5, 9.2, "<1s Brisk", "Tense", "Dark Rapid", "Ven Only"),
            ],
        ),
    ]
    created = 0
    for mrn, name, age, flap, site, hrs, history in samples:
        dup = await session.execute(select(Patient).where(Patient.ward_id == ctx.ward.id, Patient.mrn == mrn))
        if dup.scalar_one_or_none() is None:
            patient = Patient(
                ward_id=ctx.ward.id,
                mrn=mrn,
                full_name=name,
                age=age,
                flap_type=flap,
                reconstruction_site=site,
                surgery_completed_at=now - timedelta(hours=hrs),
            )
            session.add(patient)
            await session.flush()
            for ago_h, f_t, c_t, spo2, dop, cap, turgor, pin, art_d in history:
                ts = now - timedelta(hours=ago_h)
                ev = evaluate_assessment(
                    flap_temp_c=f_t,
                    control_temp_c=c_t,
                    tissue_spo2_pct=spo2,
                    doppler_flow_cms=dop,
                    capillary_refill=cap,
                    flap_turgor=turgor,
                    pinprick_bleeding=pin,
                    arterial_doppler=art_d,
                )
                row = FlapAssessment(
                    recorded_at=ts,
                    ward_id=ctx.ward.id,
                    patient_id=patient.id,
                    recorded_by_id=ctx.user.id,
                    flap_temp_c=f_t,
                    control_temp_c=c_t,
                    temp_delta_c=ev.temp_delta_c,
                    tissue_spo2_pct=spo2,
                    doppler_flow_cms=dop,
                    capillary_refill=cap,
                    flap_turgor=turgor,
                    pinprick_bleeding=pin,
                    arterial_doppler=art_d,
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
                        existing_alert.last_triggered_at = ts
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
                                first_triggered_at=ts,
                                last_triggered_at=ts,
                            )
                        )
            created += 1

    # Only append to the immutable SHA-256 audit chain when new patients were actually inserted
    if created > 0:
        await append_audit_event(
            session,
            ward_id=ctx.ward.id,
            actor_user_id=ctx.user.id,
            action="SANDBOX_SEEDED",
            resource_type="hospital_ward",
            resource_id=ctx.ward.id,
            detail=f"Loaded {created} demo patients with sample vital histories",
        )
        await session.commit()
    return {"seeded": created, "sandbox": True}
