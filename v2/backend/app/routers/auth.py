from datetime import timedelta
from uuid import uuid4

from fastapi import APIRouter, Depends, HTTPException, Request, status
from sqlalchemy import func, select, update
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
    ChangePasswordRequest,
    DeleteAccountRequest,
    DeleteAccountResponse,
    InviteSummaryResponse,
    SessionInfoResponse,
    UpdateMemberRequest,
    UpdateProfileRequest,
    UserProfileResponse,
    RevokeOtherSessionsRequest,
    UpdateWardRequest,
    WardMemberResponse,
    WardSettingsResponse,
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
        ward_specialty=ward.specialty,
        is_sandbox=ward.is_sandbox,
        full_name=user.full_name,
        email=user.email,
        role=user.role,
        phone_number=user.phone_number,
        avatar_data_url=user.avatar_data_url,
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
            session_family_id=rt.family_id,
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
        detail=f"Created ward '{ward.name}' ({'Demo Ward' if ward.is_sandbox else 'Clinical Ward'})",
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
        detail=f"Created {body.expires_in_hours}h invite for {body.role}",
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
@router.patch("/me", response_model=UserProfileResponse)
async def update_me(
    body: UpdateProfileRequest,
    ctx: AuthContext = Depends(get_current_context),
    session: AsyncSession = Depends(get_session),
) -> UserProfileResponse:
    try:
        phone = normalize_phone_number(body.phone_number)
    except ValueError as exc:
        raise HTTPException(status_code=status.HTTP_400_BAD_REQUEST, detail=str(exc)) from exc

    ctx.user.full_name = body.full_name.strip()
    ctx.user.phone_number = phone
    if body.clear_avatar:
        ctx.user.avatar_data_url = None
    elif body.avatar_data_url is not None:
        ctx.user.avatar_data_url = body.avatar_data_url
    await append_audit_event(
        session,
        ward_id=ctx.ward.id,
        actor_user_id=ctx.user.id,
        action="CLINICIAN_PROFILE_UPDATED",
        resource_type="user",
        resource_id=ctx.user.id,
        detail="Updated clinician display name / contact details",
    )
    await session.commit()
    return _profile_payload(ctx.user, ctx.ward)


@router.post("/change-password", response_model=TokenPairResponse)
async def change_password(
    body: ChangePasswordRequest,
    ctx: AuthContext = Depends(get_current_context),
    session: AsyncSession = Depends(get_session),
    settings: Settings = Depends(get_app_settings),
) -> TokenPairResponse:
    if not verify_password(ctx.user.password_hash, body.current_password):
        raise HTTPException(
            status_code=status.HTTP_401_UNAUTHORIZED,
            detail="Current password is incorrect.",
        )
    if body.new_password == body.current_password:
        raise HTTPException(
            status_code=status.HTTP_400_BAD_REQUEST,
            detail="New password must be different from your current password.",
        )

    now = utcnow()
    ctx.user.password_hash = hash_password(body.new_password)
    await session.execute(
        update(RefreshToken)
        .where(RefreshToken.user_id == ctx.user.id, RefreshToken.revoked_at.is_(None))
        .values(revoked_at=now)
    )
    await append_audit_event(
        session,
        ward_id=ctx.ward.id,
        actor_user_id=ctx.user.id,
        action="CLINICIAN_PASSWORD_CHANGED",
        resource_type="user",
        resource_id=ctx.user.id,
        detail="Password rotated; previous refresh token families revoked.",
    )
    pair, _ = await _issue_token_pair(
        session,
        user=ctx.user,
        ward=ctx.ward,
        settings=settings,
        device_label=body.device_label,
    )
    await session.commit()
    return pair


@router.get("/sessions", response_model=list[SessionInfoResponse])
async def list_my_sessions(
    ctx: AuthContext = Depends(get_current_context),
    session: AsyncSession = Depends(get_session),
) -> list[SessionInfoResponse]:
    now = utcnow()
    res = await session.execute(
        select(RefreshToken)
        .where(
            RefreshToken.user_id == ctx.user.id,
            RefreshToken.revoked_at.is_(None),
            RefreshToken.expires_at > now,
        )
        .order_by(RefreshToken.created_at.desc())
    )
    seen: set[str] = set()
    items: list[SessionInfoResponse] = []
    for tok in res.scalars().all():
        if tok.family_id in seen:
            continue
        seen.add(tok.family_id)
        items.append(
            SessionInfoResponse(
                family_id=tok.family_id,
                device_label=tok.device_label,
                created_at=tok.created_at,
                expires_at=tok.expires_at,
            )
        )
    return items


@router.post("/sessions/{family_id}/revoke")
async def revoke_my_session(
    family_id: str,
    ctx: AuthContext = Depends(get_current_context),
    session: AsyncSession = Depends(get_session),
) -> dict:
    now = utcnow()
    res = await session.execute(
        update(RefreshToken)
        .where(
            RefreshToken.user_id == ctx.user.id,
            RefreshToken.family_id == family_id,
            RefreshToken.revoked_at.is_(None),
        )
        .values(revoked_at=now)
    )
    if res.rowcount == 0:
        raise HTTPException(status_code=status.HTTP_404_NOT_FOUND, detail="Active session not found.")
    await append_audit_event(
        session,
        ward_id=ctx.ward.id,
        actor_user_id=ctx.user.id,
        action="SESSION_FAMILY_REVOKED",
        resource_type="refresh_token_family",
        resource_id=family_id,
        detail="Clinician revoked active device session from Profile.",
    )
    await session.commit()
    return {"revoked": True}


@router.get("/members", response_model=list[WardMemberResponse])
async def list_ward_members(
    ctx: AuthContext = Depends(get_current_context),
    session: AsyncSession = Depends(get_session),
) -> list[WardMemberResponse]:
    res = await session.execute(
        select(User).where(User.ward_id == ctx.ward.id).order_by(User.created_at.asc())
    )
    return [
        WardMemberResponse(
            id=u.id,
            full_name=u.full_name,
            email=u.email,
            role=u.role,
            phone_number=u.phone_number,
            avatar_data_url=u.avatar_data_url,
            is_active=u.is_active,
            created_at=u.created_at,
        )
        for u in res.scalars().all()
    ]


@router.patch("/members/{user_id}", response_model=WardMemberResponse)
async def update_ward_member(
    user_id: str,
    body: UpdateMemberRequest,
    ctx: AuthContext = Depends(require_roles("Admin")),
    session: AsyncSession = Depends(get_session),
) -> WardMemberResponse:
    res = await session.execute(
        select(User).where(User.id == user_id, User.ward_id == ctx.ward.id)
    )
    target = res.scalar_one_or_none()
    if target is None:
        raise HTTPException(status_code=status.HTTP_404_NOT_FOUND, detail="Ward clinician not found.")
    if target.email.endswith("@deleted.example.com"):
        raise HTTPException(
            status_code=status.HTTP_409_CONFLICT,
            detail="Deleted clinician accounts cannot be reactivated or modified.",
        )

    if target.id == ctx.user.id and body.is_active is False:
        raise HTTPException(
            status_code=status.HTTP_400_BAD_REQUEST,
            detail="You cannot deactivate your own Admin account.",
        )

    removing_admin = target.role == "Admin" and (
        (body.role is not None and body.role != "Admin") or (body.is_active is False)
    )
    if removing_admin:
        cnt_res = await session.execute(
            select(func.count(User.id)).where(
                User.ward_id == ctx.ward.id,
                User.role == "Admin",
                User.is_active.is_(True),
            )
        )
        if (cnt_res.scalar_one() or 0) <= 1:
            raise HTTPException(
                status_code=status.HTTP_400_BAD_REQUEST,
                detail="Ward must retain at least one active Admin.",
            )

    changes: list[str] = []
    if body.role is not None and body.role != target.role:
        changes.append(f"role={target.role}->{body.role}")
        target.role = body.role
    if body.is_active is not None and body.is_active != target.is_active:
        changes.append(f"active={target.is_active}->{body.is_active}")
        target.is_active = body.is_active
        if not target.is_active:
            await session.execute(
                update(RefreshToken)
                .where(RefreshToken.user_id == target.id, RefreshToken.revoked_at.is_(None))
                .values(revoked_at=utcnow())
            )

    if changes:
        await append_audit_event(
            session,
            ward_id=ctx.ward.id,
            actor_user_id=ctx.user.id,
            action="WARD_MEMBER_UPDATED",
            resource_type="user",
            resource_id=target.id,
            detail=", ".join(changes),
        )
        await session.commit()

    return WardMemberResponse(
        id=target.id,
        full_name=target.full_name,
        email=target.email,
        role=target.role,
        phone_number=target.phone_number,
        avatar_data_url=target.avatar_data_url,
        is_active=target.is_active,
        created_at=target.created_at,
    )


@router.get("/invites", response_model=list[InviteSummaryResponse])
async def list_ward_invites(
    ctx: AuthContext = Depends(require_roles("Admin")),
    session: AsyncSession = Depends(get_session),
) -> list[InviteSummaryResponse]:
    now = utcnow()
    res = await session.execute(
        select(WardInvite)
        .where(WardInvite.ward_id == ctx.ward.id)
        .order_by(WardInvite.created_at.desc())
        .limit(50)
    )
    rows: list[InviteSummaryResponse] = []
    for inv in res.scalars().all():
        if inv.consumed_at is not None:
            st = "used"
        elif ensure_utc(inv.expires_at) <= now:
            st = "expired"
        else:
            st = "active"
        rows.append(
            InviteSummaryResponse(
                id=inv.id,
                role=inv.role,
                created_at=inv.created_at,
                expires_at=inv.expires_at,
                consumed_at=inv.consumed_at,
                status=st,
            )
        )
    return rows


@router.post("/sessions/revoke-others")
async def revoke_other_sessions(
    body: RevokeOtherSessionsRequest,
    ctx: AuthContext = Depends(get_current_context),
    session: AsyncSession = Depends(get_session),
) -> dict:
    now = utcnow()
    res = await session.execute(
        update(RefreshToken)
        .where(
            RefreshToken.user_id == ctx.user.id,
            RefreshToken.family_id != body.keep_family_id,
            RefreshToken.revoked_at.is_(None),
        )
        .values(revoked_at=now)
    )
    revoked_count = res.rowcount or 0
    if revoked_count > 0:
        await append_audit_event(
            session,
            ward_id=ctx.ward.id,
            actor_user_id=ctx.user.id,
            action="OTHER_SESSIONS_REVOKED",
            resource_type="user",
            resource_id=ctx.user.id,
            detail=f"Revoked {revoked_count} refresh token(s) on other devices",
        )
        await session.commit()
    return {"revoked_count": revoked_count}


@router.delete("/invites/{invite_id}")
async def revoke_ward_invite(
    invite_id: str,
    ctx: AuthContext = Depends(require_roles("Admin")),
    session: AsyncSession = Depends(get_session),
) -> dict:
    res = await session.execute(
        select(WardInvite).where(WardInvite.id == invite_id, WardInvite.ward_id == ctx.ward.id)
    )
    inv = res.scalar_one_or_none()
    if inv is None:
        raise HTTPException(status_code=status.HTTP_404_NOT_FOUND, detail="Invite not found in your ward.")
    if inv.consumed_at is not None:
        raise HTTPException(status_code=status.HTTP_409_CONFLICT, detail="Invite has already been used.")
    inv.expires_at = utcnow() - timedelta(seconds=1)
    await append_audit_event(
        session,
        ward_id=ctx.ward.id,
        actor_user_id=ctx.user.id,
        action="WARD_INVITE_REVOKED",
        resource_type="ward_invite",
        resource_id=inv.id,
        detail=f"Revoked unused {inv.role} invite",
    )
    await session.commit()
    return {"revoked": True}


@router.patch("/ward", response_model=WardSettingsResponse)
async def update_ward_settings(
    body: UpdateWardRequest,
    ctx: AuthContext = Depends(require_roles("Admin")),
    session: AsyncSession = Depends(get_session),
) -> WardSettingsResponse:
    ctx.ward.name = body.name.strip()
    ctx.ward.specialty = body.specialty.strip()
    await append_audit_event(
        session,
        ward_id=ctx.ward.id,
        actor_user_id=ctx.user.id,
        action="WARD_SETTINGS_UPDATED",
        resource_type="hospital_ward",
        resource_id=ctx.ward.id,
        detail=f"Updated ward to '{ctx.ward.name}' ({ctx.ward.specialty})",
    )
    await session.commit()
    return WardSettingsResponse(
        id=ctx.ward.id,
        name=ctx.ward.name,
        specialty=ctx.ward.specialty,
        is_sandbox=ctx.ward.is_sandbox,
    )


@router.post("/delete-account", response_model=DeleteAccountResponse)
async def delete_my_account(
    request: Request,
    body: DeleteAccountRequest,
    ctx: AuthContext = Depends(get_current_context),
    session: AsyncSession = Depends(get_session),
) -> DeleteAccountResponse:
    client_ip = request.client.host if request.client else "unknown"
    request.app.state.auth_limiter.check_or_raise(f"delete-account:{client_ip}:{ctx.user.id}")
    if not verify_password(ctx.user.password_hash, body.current_password):
        raise HTTPException(
            status_code=status.HTTP_401_UNAUTHORIZED,
            detail="Current password is incorrect.",
        )

    if ctx.user.role == "Admin":
        other_admins_res = await session.execute(
            select(func.count(User.id)).where(
                User.ward_id == ctx.ward.id,
                User.role == "Admin",
                User.is_active.is_(True),
                User.id != ctx.user.id,
            )
        )
        other_active_res = await session.execute(
            select(func.count(User.id)).where(
                User.ward_id == ctx.ward.id,
                User.is_active.is_(True),
                User.id != ctx.user.id,
            )
        )
        if (other_admins_res.scalar_one() or 0) == 0 and (other_active_res.scalar_one() or 0) > 0:
            raise HTTPException(
                status_code=status.HTTP_409_CONFLICT,
                detail="Promote another active clinician to Admin before deleting your account.",
            )

    now = utcnow()
    ctx.user.full_name = "Deleted Clinician"
    ctx.user.email = f"deleted-{ctx.user.id}@deleted.example.com"
    ctx.user.phone_number = None
    ctx.user.avatar_data_url = None
    ctx.user.password_hash = hash_password(generate_opaque_token(32))
    ctx.user.is_active = False

    rev_res = await session.execute(
        update(RefreshToken)
        .where(RefreshToken.user_id == ctx.user.id, RefreshToken.revoked_at.is_(None))
        .values(revoked_at=now)
    )
    revoked_count = rev_res.rowcount or 0

    await append_audit_event(
        session,
        ward_id=ctx.ward.id,
        actor_user_id=ctx.user.id,
        action="ACCOUNT_DELETED",
        resource_type="user",
        resource_id=ctx.user.id,
        detail="Clinician erased personal account data and revoked all sessions; clinical history preserved.",
    )
    await session.commit()
    return DeleteAccountResponse(deleted=True, revoked_sessions=revoked_count, audit_preserved=True)
