from datetime import timedelta
from uuid import uuid4

from fastapi import APIRouter, Depends, HTTPException, Request, status
from sqlalchemy import select, update
from sqlalchemy.ext.asyncio import AsyncSession

from app.audit import append_audit_event
from app.config import Settings
from app.deps import AuthContext, get_app_settings, get_current_context, get_session, require_roles
from app.models import HospitalWard, RefreshToken, User, WardInvite, ensure_utc, utcnow
from app.schemas import (
    BootstrapWardRequest,
    CreateInviteRequest,
    InviteResponse,
    LoginRequest,
    RefreshRequest,
    RegisterWithInviteRequest,
    TokenPairResponse,
    UserProfileResponse,
)
from app.security import (
    create_access_jwt,
    generate_opaque_token,
    hash_opaque_token,
    hash_password,
    normalize_phone_number,
    verify_password,
)

router = APIRouter(prefix="/api/v2/auth", tags=["Authentication & Multi-Tenancy"])


def _profile_payload(user: User, ward: HospitalWard) -> UserProfileResponse:
    return UserProfileResponse(
        id=user.id,
        ward_id=ward.id,
        ward_name=ward.name,
        is_sandbox=ward.is_sandbox,
        full_name=user.full_name,
        email=user.email,
        role=user.role,
        phone_number=user.phone_number,
    )


async def _issue_token_pair(
    session: AsyncSession,
    *,
    user: User,
    ward: HospitalWard,
    settings: Settings,
    device_label: str,
    family_id: str | None = None,
) -> tuple[TokenPairResponse, RefreshToken]:
    access_token, exp_sec = create_access_jwt(
        user_id=user.id,
        ward_id=ward.id,
        role=user.role,
        settings=settings,
    )
    raw_refresh = generate_opaque_token(48)
    now = utcnow()
    rt = RefreshToken(
        user_id=user.id,
        ward_id=ward.id,
        family_id=family_id or str(uuid4()),
        token_hash=hash_opaque_token(raw_refresh),
        device_label=device_label[:80],
        created_at=now,
        expires_at=now + timedelta(days=settings.refresh_token_days),
    )
    session.add(rt)
    await session.flush()
    return (
        TokenPairResponse(
            access_token=access_token,
            refresh_token=raw_refresh,
            expires_in=exp_sec,
            user=_profile_payload(user, ward),
        ),
        rt,
    )


@router.post("/bootstrap-ward", response_model=TokenPairResponse, status_code=status.HTTP_201_CREATED)
async def bootstrap_ward(
    body: BootstrapWardRequest,
    session: AsyncSession = Depends(get_session),
    settings: Settings = Depends(get_app_settings),
) -> TokenPairResponse:
    email_norm = body.admin_email.lower().strip()
    existing = await session.execute(select(User).where(User.email == email_norm))
    if existing.scalar_one_or_none() is not None:
        raise HTTPException(status_code=status.HTTP_409_CONFLICT, detail="Email is already registered.")
    try:
        phone = normalize_phone_number(body.phone_number)
    except ValueError as exc:
        raise HTTPException(status_code=status.HTTP_400_BAD_REQUEST, detail=str(exc)) from exc

    ward = HospitalWard(name=body.ward_name.strip(), specialty=body.specialty.strip(), is_sandbox=body.is_sandbox)
    session.add(ward)
    await session.flush()

    admin_user = User(
        ward_id=ward.id,
        full_name=body.admin_full_name.strip(),
        email=email_norm,
        password_hash=hash_password(body.admin_password),
        role="Admin",
        phone_number=phone,
    )
    session.add(admin_user)
    await session.flush()

    await append_audit_event(
        session,
        ward_id=ward.id,
        actor_user_id=admin_user.id,
        action="WARD_BOOTSTRAPPED",
        resource_type="hospital_ward",
        resource_id=ward.id,
        detail=f"Created ward '{ward.name}' (sandbox={ward.is_sandbox})",
    )
    pair, _ = await _issue_token_pair(
        session,
        user=admin_user,
        ward=ward,
        settings=settings,
        device_label=body.device_label,
    )
    await session.commit()
    return pair


@router.post("/invites", response_model=InviteResponse, status_code=status.HTTP_201_CREATED)
async def create_ward_invite(
    body: CreateInviteRequest,
    ctx: AuthContext = Depends(require_roles("Admin")),
    session: AsyncSession = Depends(get_session),
) -> InviteResponse:
    raw_token = generate_opaque_token(32)
    expires_at = utcnow() + timedelta(hours=body.expires_in_hours)
    inv = WardInvite(
        ward_id=ctx.ward.id,
        token_hash=hash_opaque_token(raw_token),
        role=body.role,
        created_by_id=ctx.user.id,
        expires_at=expires_at,
    )
    session.add(inv)
    await session.flush()
    await append_audit_event(
        session,
        ward_id=ctx.ward.id,
        actor_user_id=ctx.user.id,
        action="WARD_INVITE_CREATED",
        resource_type="ward_invite",
        resource_id=inv.id,
        detail=f"Single-use invite minted for role={body.role}",
    )
    await session.commit()
    return InviteResponse(invite_id=inv.id, invite_token=raw_token, role=body.role, expires_at=expires_at)


@router.post("/register", response_model=TokenPairResponse, status_code=status.HTTP_201_CREATED)
async def register_with_invite(
    body: RegisterWithInviteRequest,
    session: AsyncSession = Depends(get_session),
    settings: Settings = Depends(get_app_settings),
) -> TokenPairResponse:
    token_hash = hash_opaque_token(body.invite_token.strip())
    inv_res = await session.execute(select(WardInvite).where(WardInvite.token_hash == token_hash))
    invite = inv_res.scalar_one_or_none()
    if invite is None:
        raise HTTPException(status_code=status.HTTP_403_FORBIDDEN, detail="Valid ward invite token is required.")
    if invite.consumed_at is not None:
        raise HTTPException(status_code=status.HTTP_409_CONFLICT, detail="Invite token has already been used.")
    if ensure_utc(invite.expires_at) <= utcnow():
        raise HTTPException(status_code=status.HTTP_410_GONE, detail="Invite token has expired.")

    email_norm = body.email.lower().strip()
    existing = await session.execute(select(User).where(User.email == email_norm))
    if existing.scalar_one_or_none() is not None:
        raise HTTPException(status_code=status.HTTP_409_CONFLICT, detail="Email is already registered.")
    try:
        phone = normalize_phone_number(body.phone_number)
    except ValueError as exc:
        raise HTTPException(status_code=status.HTTP_400_BAD_REQUEST, detail=str(exc)) from exc

    ward_res = await session.execute(select(HospitalWard).where(HospitalWard.id == invite.ward_id))
    ward = ward_res.scalar_one()

    user = User(
        ward_id=ward.id,
        full_name=body.full_name.strip(),
        email=email_norm,
        password_hash=hash_password(body.password),
        role=invite.role,
        phone_number=phone,
    )
    session.add(user)
    await session.flush()

    invite.consumed_at = utcnow()
    invite.consumed_by_id = user.id

    await append_audit_event(
        session,
        ward_id=ward.id,
        actor_user_id=user.id,
        action="CLINICIAN_REGISTERED",
        resource_type="user",
        resource_id=user.id,
        detail=f"Joined ward via invite {invite.id} as {user.role}",
    )
    pair, _ = await _issue_token_pair(
        session,
        user=user,
        ward=ward,
        settings=settings,
        device_label=body.device_label,
    )
    await session.commit()
    return pair


@router.post("/login", response_model=TokenPairResponse)
async def login(
    request: Request,
    body: LoginRequest,
    session: AsyncSession = Depends(get_session),
    settings: Settings = Depends(get_app_settings),
) -> TokenPairResponse:
    email_norm = body.email.lower().strip()
    client_ip = request.client.host if request.client else "unknown"
    request.app.state.auth_limiter.check_or_raise(f"login:{client_ip}:{email_norm}")
    res = await session.execute(
        select(User, HospitalWard)
        .join(HospitalWard, HospitalWard.id == User.ward_id)
        .where(User.email == email_norm, User.is_active.is_(True))
    )
    row = res.first()
    if row is None or not verify_password(row[0].password_hash, body.password):
        raise HTTPException(status_code=status.HTTP_401_UNAUTHORIZED, detail="Invalid email or password.")

    user, ward = row[0], row[1]
    await append_audit_event(
        session,
        ward_id=ward.id,
        actor_user_id=user.id,
        action="CLINICIAN_LOGIN",
        resource_type="user",
        resource_id=user.id,
        detail=f"Signed in on {body.device_label[:60]}",
    )
    pair, _ = await _issue_token_pair(
        session,
        user=user,
        ward=ward,
        settings=settings,
        device_label=body.device_label,
    )
    await session.commit()
    return pair


@router.post("/refresh", response_model=TokenPairResponse)
async def rotate_refresh_token(
    request: Request,
    body: RefreshRequest,
    session: AsyncSession = Depends(get_session),
    settings: Settings = Depends(get_app_settings),
) -> TokenPairResponse:
    client_ip = request.client.host if request.client else "unknown"
    request.app.state.auth_limiter.check_or_raise(f"refresh:{client_ip}")
    token_hash = hash_opaque_token(body.refresh_token.strip())
    res = await session.execute(select(RefreshToken).where(RefreshToken.token_hash == token_hash))
    stored = res.scalar_one_or_none()
    if stored is None:
        raise HTTPException(status_code=status.HTTP_401_UNAUTHORIZED, detail="Invalid refresh token.")

    now = utcnow()
    # Reuse detection: revoked or already-rotated token compromises the whole family
    if stored.revoked_at is not None or stored.replaced_by_id is not None:
        await session.execute(
            update(RefreshToken)
            .where(RefreshToken.family_id == stored.family_id, RefreshToken.revoked_at.is_(None))
            .values(revoked_at=now)
        )
        await append_audit_event(
            session,
            ward_id=stored.ward_id,
            actor_user_id=stored.user_id,
            action="SECURITY_TOKEN_REUSE_DETECTED",
            resource_type="refresh_token_family",
            resource_id=stored.family_id,
            detail="Presented revoked/rotated refresh token; entire session family revoked.",
        )
        await session.commit()
        raise HTTPException(
            status_code=status.HTTP_401_UNAUTHORIZED,
            detail="Refresh token reuse detected; session family revoked.",
        )

    if ensure_utc(stored.expires_at) <= now:
        stored.revoked_at = now
        await session.commit()
        raise HTTPException(status_code=status.HTTP_401_UNAUTHORIZED, detail="Refresh token expired.")

    u_res = await session.execute(
        select(User, HospitalWard)
        .join(HospitalWard, HospitalWard.id == User.ward_id)
        .where(User.id == stored.user_id, User.is_active.is_(True))
    )
    row = u_res.first()
    if row is None:
        raise HTTPException(status_code=status.HTTP_401_UNAUTHORIZED, detail="User account inactive.")

    user, ward = row[0], row[1]
    pair, new_rt = await _issue_token_pair(
        session,
        user=user,
        ward=ward,
        settings=settings,
        device_label=body.device_label,
        family_id=stored.family_id,
    )
    stored.revoked_at = now
    stored.replaced_by_id = new_rt.id
    await session.commit()
    return pair


@router.get("/me", response_model=UserProfileResponse)
async def get_me(ctx: AuthContext = Depends(get_current_context)) -> UserProfileResponse:
    return _profile_payload(ctx.user, ctx.ward)


@router.post("/logout")
async def logout(
    body: RefreshRequest,
    session: AsyncSession = Depends(get_session),
) -> dict:
    token_hash = hash_opaque_token(body.refresh_token.strip())
    res = await session.execute(select(RefreshToken).where(RefreshToken.token_hash == token_hash))
    stored = res.scalar_one_or_none()
    if stored is not None:
        now = utcnow()
        await session.execute(
            update(RefreshToken)
            .where(RefreshToken.family_id == stored.family_id, RefreshToken.revoked_at.is_(None))
            .values(revoked_at=now)
        )
        await append_audit_event(
            session,
            ward_id=stored.ward_id,
            actor_user_id=stored.user_id,
            action="CLINICIAN_LOGOUT",
            resource_type="refresh_token_family",
            resource_id=stored.family_id,
            detail="Clinician explicitly revoked refresh token family.",
        )
        await session.commit()
    return {"revoked": True}
