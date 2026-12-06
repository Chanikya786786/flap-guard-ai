from typing import Optional

from fastapi import APIRouter, Depends, HTTPException, Query, status
from sqlalchemy import select
from sqlalchemy.ext.asyncio import AsyncSession

from app.audit import append_audit_event
from app.deps import AuthContext, get_current_context, get_session
from app.models import ClinicalAlert, utcnow
from app.schemas import AlertAcknowledgeRequest, AlertResponse

router = APIRouter(prefix="/api/v2/alerts", tags=["Deduplicated Clinical Alerts"])


@router.get("", response_model=list[AlertResponse])
async def list_alerts(
    alert_status: Optional[str] = Query(default=None, alias="status", pattern="^(open|acknowledged)$"),
    ctx: AuthContext = Depends(get_current_context),
    session: AsyncSession = Depends(get_session),
) -> list[AlertResponse]:
    stmt = (
        select(ClinicalAlert)
        .where(ClinicalAlert.ward_id == ctx.ward.id)
        .order_by(ClinicalAlert.last_triggered_at.desc())
    )
    if alert_status is not None:
        stmt = stmt.where(ClinicalAlert.status == alert_status)
    res = await session.execute(stmt)
    return [AlertResponse.model_validate(a) for a in res.scalars().all()]


@router.post("/{alert_id}/acknowledge", response_model=AlertResponse)
async def acknowledge_alert(
    alert_id: str,
    body: AlertAcknowledgeRequest,
    ctx: AuthContext = Depends(get_current_context),
    session: AsyncSession = Depends(get_session),
) -> AlertResponse:
    res = await session.execute(
        select(ClinicalAlert).where(ClinicalAlert.id == alert_id, ClinicalAlert.ward_id == ctx.ward.id)
    )
    alert = res.scalar_one_or_none()
    if alert is None:
        raise HTTPException(status_code=status.HTTP_404_NOT_FOUND, detail="Alert not found in your ward.")
    if alert.status == "acknowledged":
        raise HTTPException(status_code=status.HTTP_409_CONFLICT, detail="Alert already acknowledged.")

    alert.status = "acknowledged"
    alert.acknowledged_by_id = ctx.user.id
    alert.acknowledged_at = utcnow()
    alert.action_code = body.action_code
    alert.action_note = body.action_note.strip() or None

    await append_audit_event(
        session,
        ward_id=ctx.ward.id,
        actor_user_id=ctx.user.id,
        action="ALERT_ACKNOWLEDGED",
        resource_type="clinical_alert",
        resource_id=alert.id,
        detail=f"action={body.action_code}; note={alert.action_note or ''}",
    )
    await session.commit()
    return AlertResponse.model_validate(alert)
