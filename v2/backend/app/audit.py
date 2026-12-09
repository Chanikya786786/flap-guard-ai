import asyncio
import hashlib
from datetime import datetime, timezone
from typing import Optional

from sqlalchemy import select, text
from sqlalchemy.exc import IntegrityError
from sqlalchemy.ext.asyncio import AsyncSession

from app.models import AuditEvent

GENESIS_HASH = "0" * 64
_WARD_LOCKS: dict[str, asyncio.Lock] = {}


def _lock_for_ward(ward_id: str) -> asyncio.Lock:
    lock = _WARD_LOCKS.get(ward_id)
    if lock is None:
        lock = asyncio.Lock()
        _WARD_LOCKS[ward_id] = lock
    return lock



def _pg_ward_lock_key(ward_id: str) -> int:
    digest = hashlib.sha256(f"fg_audit:{ward_id}".encode("utf-8")).digest()[:8]
    return int.from_bytes(digest, byteorder="big", signed=True)


async def _acquire_db_ward_lock(session: AsyncSession, ward_id: str) -> None:
    bind = session.get_bind()
    if bind is not None and bind.dialect.name == "postgresql":
        await session.execute(
            text("SELECT pg_advisory_xact_lock(:k)"),
            {"k": _pg_ward_lock_key(ward_id)},
        )


def compute_event_hash(
    *,
    ward_id: str,
    seq: int,
    occurred_at_iso: str,
    actor_user_id: Optional[str],
    action: str,
    resource_type: str,
    resource_id: str,
    detail: str,
    prev_hash: str,
) -> str:
    canonical = "|".join(
        [
            ward_id,
            str(seq),
            occurred_at_iso,
            actor_user_id or "SYSTEM",
            action,
            resource_type,
            resource_id,
            detail,
            prev_hash,
        ]
    )
    return hashlib.sha256(canonical.encode("utf-8")).hexdigest()


async def append_audit_event(
    session: AsyncSession,
    *,
    ward_id: str,
    actor_user_id: Optional[str],
    action: str,
    resource_type: str,
    resource_id: str,
    detail: str = "",
) -> AuditEvent:
    safe_detail = detail[:360]
    async with _lock_for_ward(ward_id):
        await _acquire_db_ward_lock(session, ward_id)
        for attempt in range(5):
            result = await session.execute(
                select(AuditEvent)
                .where(AuditEvent.ward_id == ward_id)
                .order_by(AuditEvent.seq.desc())
                .limit(1)
            )
            last = result.scalar_one_or_none()
            next_seq = 1 if last is None else last.seq + 1
            prev_hash = GENESIS_HASH if last is None else last.event_hash
            occurred_at_iso = datetime.now(timezone.utc).isoformat()

            event_hash = compute_event_hash(
                ward_id=ward_id,
                seq=next_seq,
                occurred_at_iso=occurred_at_iso,
                actor_user_id=actor_user_id,
                action=action,
                resource_type=resource_type,
                resource_id=resource_id,
                detail=safe_detail,
                prev_hash=prev_hash,
            )
            ev = AuditEvent(
                ward_id=ward_id,
                seq=next_seq,
                occurred_at_iso=occurred_at_iso,
                actor_user_id=actor_user_id,
                action=action,
                resource_type=resource_type,
                resource_id=resource_id,
                detail=safe_detail,
                prev_hash=prev_hash,
                event_hash=event_hash,
            )
            try:
                async with session.begin_nested():
                    session.add(ev)
                    await session.flush()
                return ev
            except IntegrityError:
                if attempt == 4:
                    raise
    raise RuntimeError("Failed to append audit event after retries.")


async def verify_ward_audit_chain(session: AsyncSession, ward_id: str) -> tuple[bool, int, Optional[int]]:
    result = await session.execute(
        select(AuditEvent)
        .where(AuditEvent.ward_id == ward_id)
        .order_by(AuditEvent.seq.asc())
    )
    events = list(result.scalars().all())
    expected_prev = GENESIS_HASH
    for idx, ev in enumerate(events, start=1):
        if ev.seq != idx or ev.prev_hash != expected_prev:
            return False, len(events), ev.seq
        recomputed = compute_event_hash(
            ward_id=ev.ward_id,
            seq=ev.seq,
            occurred_at_iso=ev.occurred_at_iso,
            actor_user_id=ev.actor_user_id,
            action=ev.action,
            resource_type=ev.resource_type,
            resource_id=ev.resource_id,
            detail=ev.detail,
            prev_hash=ev.prev_hash,
        )
        if ev.event_hash != recomputed:
            return False, len(events), ev.seq
        expected_prev = ev.event_hash
    return True, len(events), None
