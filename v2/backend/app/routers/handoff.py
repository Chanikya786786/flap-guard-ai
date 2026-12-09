import json
from datetime import timedelta

from fastapi import APIRouter, Depends, HTTPException, status
from sqlalchemy import select
from sqlalchemy.ext.asyncio import AsyncSession

from app.audit import append_audit_event
from app.deps import AuthContext, get_current_context, get_session
from app.models import ClinicalAlert, FlapAssessment, Patient, ShiftHandoff, ensure_utc, utcnow
from app.schemas import HandoffResponse

def _display_name(raw: str) -> str:
    t = raw.strip()
    if t and t == t.upper() and any(ch.isalpha() for ch in t):
        return " ".join(w.capitalize() for w in t.split())
    return t


router = APIRouter(prefix="/api/v2/handoffs", tags=["SBAR Shift Handoff & Sign-Off"])


@router.get("", response_model=list[HandoffResponse])
async def list_sbar_handoffs(
    ctx: AuthContext = Depends(get_current_context),
    session: AsyncSession = Depends(get_session),
) -> list[HandoffResponse]:
    res = await session.execute(
        select(ShiftHandoff)
        .where(ShiftHandoff.ward_id == ctx.ward.id)
        .order_by(ShiftHandoff.created_at.desc())
        .limit(25)
    )
    return [HandoffResponse.model_validate(h) for h in res.scalars().all()]


@router.post("", response_model=HandoffResponse, status_code=status.HTTP_201_CREATED)
async def create_sbar_handoff(
    ctx: AuthContext = Depends(get_current_context),
    session: AsyncSession = Depends(get_session),
) -> HandoffResponse:
    p_res = await session.execute(
        select(Patient)
        .where(Patient.ward_id == ctx.ward.id, Patient.is_discharged.is_(False))
        .order_by(Patient.mrn.asc())
    )
    patients = list(p_res.scalars().all())
    a_res = await session.execute(
        select(ClinicalAlert).where(ClinicalAlert.ward_id == ctx.ward.id, ClinicalAlert.status == "open")
    )
    open_alerts = list(a_res.scalars().all())

    lines = [
        f"FLAPGUARD SBAR HANDOFF | Ward: {ctx.ward.name} | Outgoing: {_display_name(ctx.user.full_name)} ({ctx.user.role})",
        f"Active Patients: {len(patients)} | Open Alerts: {len(open_alerts)}",
    ]
    snapshot_items: list[dict] = []
    for p in patients:
        last_res = await session.execute(
            select(FlapAssessment)
            .where(
                FlapAssessment.patient_id == p.id,
                FlapAssessment.is_artifact.is_(False),
                FlapAssessment.entered_in_error.is_(False),
            )
            .order_by(FlapAssessment.recorded_at.desc())
            .limit(1)
        )
        last = last_res.scalar_one_or_none()
        status_str = f"{last.classification} ({last.risk_band})" if last else "No valid baseline reading yet"
        lines.append(f"- {p.mrn} {p.full_name} ({p.flap_type}, {p.reconstruction_site}): {status_str}")
        snapshot_items.append({"patient_id": p.id, "mrn": p.mrn, "status": status_str})

    snap_str = json.dumps({"patients": snapshot_items, "open_alerts": len(open_alerts)})
    recent_res = await session.execute(
        select(ShiftHandoff)
        .where(
            ShiftHandoff.ward_id == ctx.ward.id,
            ShiftHandoff.outgoing_user_id == ctx.user.id,
            ShiftHandoff.acknowledged_at.is_(None),
        )
        .order_by(ShiftHandoff.created_at.desc())
        .limit(1)
    )
    recent = recent_res.scalar_one_or_none()
    if (
        recent is not None
        and recent.snapshot_json == snap_str
        and (utcnow() - ensure_utc(recent.created_at)) < timedelta(seconds=60)
    ):
        raise HTTPException(
            status_code=status.HTTP_409_CONFLICT,
            detail="An identical shift handoff snapshot was just locked. Wait 60s or record new patient data first.",
        )

    handoff = ShiftHandoff(
        ward_id=ctx.ward.id,
        outgoing_user_id=ctx.user.id,
        snapshot_json=snap_str,
        sbar_text="\n".join(lines),
    )
    session.add(handoff)
    await session.flush()
    await append_audit_event(
        session,
        ward_id=ctx.ward.id,
        actor_user_id=ctx.user.id,
        action="SBAR_HANDOFF_CREATED",
        resource_type="shift_handoff",
        resource_id=handoff.id,
        detail=f"Snapshot locked for {len(patients)} patients",
    )
    await session.commit()
    return HandoffResponse.model_validate(handoff)


@router.post("/{handoff_id}/sign-off", response_model=HandoffResponse)
async def sign_off_handoff(
    handoff_id: str,
    ctx: AuthContext = Depends(get_current_context),
    session: AsyncSession = Depends(get_session),
) -> HandoffResponse:
    res = await session.execute(
        select(ShiftHandoff).where(ShiftHandoff.id == handoff_id, ShiftHandoff.ward_id == ctx.ward.id)
    )
    handoff = res.scalar_one_or_none()
    if handoff is None:
        raise HTTPException(status_code=status.HTTP_404_NOT_FOUND, detail="Shift handoff not found in your ward.")
    if handoff.outgoing_user_id == ctx.user.id:
        raise HTTPException(
            status_code=status.HTTP_400_BAD_REQUEST,
            detail="Outgoing clinician cannot self-sign-off; incoming clinician must accept handoff.",
        )
    if handoff.acknowledged_at is not None:
        raise HTTPException(status_code=status.HTTP_409_CONFLICT, detail="Shift handoff already signed off.")

    handoff.incoming_user_id = ctx.user.id
    handoff.acknowledged_at = utcnow()
    await append_audit_event(
        session,
        ward_id=ctx.ward.id,
        actor_user_id=ctx.user.id,
        action="SBAR_HANDOFF_SIGNED_OFF",
        resource_type="shift_handoff",
        resource_id=handoff.id,
        detail=f"Accepted by incoming clinician {ctx.user.id}",
    )
    await session.commit()
    return HandoffResponse.model_validate(handoff)
