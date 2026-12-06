from fastapi import APIRouter, Depends
from sqlalchemy import select
from sqlalchemy.ext.asyncio import AsyncSession

from app.audit import verify_ward_audit_chain
from app.deps import AuthContext, get_session, require_roles
from app.models import AuditEvent
from app.schemas import AuditVerifyResponse

router = APIRouter(prefix="/api/v2/audit", tags=["Tamper-Evident Audit Log"])


@router.get("/verify", response_model=AuditVerifyResponse)
async def verify_audit_chain(
    ctx: AuthContext = Depends(require_roles("Admin", "Surgeon")),
    session: AsyncSession = Depends(get_session),
) -> AuditVerifyResponse:
    valid, checked, broken_seq = await verify_ward_audit_chain(session, ctx.ward.id)
    return AuditVerifyResponse(
        ward_id=ctx.ward.id,
        valid=valid,
        checked_events=checked,
        broken_seq=broken_seq,
    )


@router.get("/events")
async def list_audit_events(
    ctx: AuthContext = Depends(require_roles("Admin", "Surgeon")),
    session: AsyncSession = Depends(get_session),
) -> list[dict]:
    res = await session.execute(
        select(AuditEvent)
        .where(AuditEvent.ward_id == ctx.ward.id)
        .order_by(AuditEvent.seq.desc())
        .limit(100)
    )
    return [
        {
            "seq": e.seq,
            "occurred_at_iso": e.occurred_at_iso,
            "actor_user_id": e.actor_user_id,
            "action": e.action,
            "resource_type": e.resource_type,
            "resource_id": e.resource_id,
            "detail": e.detail,
            "event_hash": e.event_hash,
        }
        for e in res.scalars().all()
    ]
