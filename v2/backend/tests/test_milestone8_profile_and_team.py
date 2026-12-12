import pytest


@pytest.mark.asyncio
async def test_profile_update_password_change_sessions_and_team_governance(app_client):
    _app, client, _db_path = app_client
    boot = await client.post(
        "/api/v2/auth/bootstrap-ward",
        json={
            "ward_name": "Microsurgery Unit A",
            "specialty": "OMFS",
            "is_sandbox": True,
            "admin_full_name": "Dr. Admin One",
            "admin_email": "admin1@ward.org",
            "admin_password": "StrongPassword#2026!",
            "device_label": "Primary Workstation",
        },
    )
    assert boot.status_code == 201
    admin_tokens = boot.json()
    admin_hdr = {"Authorization": f"Bearer {admin_tokens['access_token']}"}
    admin_id = admin_tokens["user"]["id"]

    # 1. Update profile (display name & phone)
    upd = await client.patch(
        "/api/v2/auth/me",
        headers=admin_hdr,
        json={"full_name": "Dr. Admin Updated", "phone_number": "+919876543210"},
    )
    assert upd.status_code == 200
    assert upd.json()["full_name"] == "Dr. Admin Updated"
    assert upd.json()["phone_number"] == "+919876543210"

    # 2. Mint invite, check invites list, and register a Nurse
    inv = await client.post("/api/v2/auth/invites", headers=admin_hdr, json={"role": "Nurse"})
    assert inv.status_code == 201
    inv_token = inv.json()["invite_token"]

    inv_list = await client.get("/api/v2/auth/invites", headers=admin_hdr)
    assert inv_list.status_code == 200
    assert inv_list.json()[0]["status"] == "active"

    reg = await client.post(
        "/api/v2/auth/register",
        json={
            "invite_token": inv_token,
            "full_name": "Nurse Priya",
            "email": "nurse.priya@ward.org",
            "password": "NursePassword#2026!",
        },
    )
    assert reg.status_code == 201
    nurse_tokens = reg.json()
    nurse_id = nurse_tokens["user"]["id"]
    nurse_hdr = {"Authorization": f"Bearer {nurse_tokens['access_token']}"}

    # Invite is now marked used
    inv_list2 = await client.get("/api/v2/auth/invites", headers=admin_hdr)
    assert inv_list2.json()[0]["status"] == "used"

    # Non-Admin cannot view invites or mutate members
    assert (await client.get("/api/v2/auth/invites", headers=nurse_hdr)).status_code == 403
    assert (
        await client.patch(
            f"/api/v2/auth/members/{admin_id}",
            headers=nurse_hdr,
            json={"role": "Nurse"},
        )
    ).status_code == 403

    # 3. Ward roster visible to ward clinicians; Admin can promote/deactivate Nurse, cannot self-lockout
    members = await client.get("/api/v2/auth/members", headers=nurse_hdr)
    assert members.status_code == 200
    assert len(members.json()) == 2

    self_lock = await client.patch(
        f"/api/v2/auth/members/{admin_id}",
        headers=admin_hdr,
        json={"is_active": False},
    )
    assert self_lock.status_code == 400

    last_admin_demote = await client.patch(
        f"/api/v2/auth/members/{admin_id}",
        headers=admin_hdr,
        json={"role": "Surgeon"},
    )
    assert last_admin_demote.status_code == 400

    deactivate_nurse = await client.patch(
        f"/api/v2/auth/members/{nurse_id}",
        headers=admin_hdr,
        json={"role": "Resident", "is_active": False},
    )
    assert deactivate_nurse.status_code == 200
    assert deactivate_nurse.json()["role"] == "Resident"
    assert deactivate_nurse.json()["is_active"] is False

    # Deactivated Nurse refresh token was immediately revoked
    revoked_refresh = await client.post(
        "/api/v2/auth/refresh",
        json={"refresh_token": nurse_tokens["refresh_token"]},
    )
    assert revoked_refresh.status_code == 401

    # 4. Change password rotates sessions and invalidates old refresh token
    bad_pw = await client.post(
        "/api/v2/auth/change-password",
        headers=admin_hdr,
        json={"current_password": "WrongPassword#1", "new_password": "NewStrongPassword#2026!"},
    )
    assert bad_pw.status_code == 401

    good_pw = await client.post(
        "/api/v2/auth/change-password",
        headers=admin_hdr,
        json={"current_password": "StrongPassword#2026!", "new_password": "NewStrongPassword#2026!"},
    )
    assert good_pw.status_code == 200
    fresh_hdr = {"Authorization": f"Bearer {good_pw.json()['access_token']}"}

    # Active sessions list contains the rotated session and allows explicit revoke
    sessions = await client.get("/api/v2/auth/sessions", headers=fresh_hdr)
    assert sessions.status_code == 200
    assert len(sessions.json()) == 1
    fam_id = sessions.json()[0]["family_id"]

    rev = await client.post(f"/api/v2/auth/sessions/{fam_id}/revoke", headers=fresh_hdr)
    assert rev.status_code == 200

    # Audit chain remains intact across all new events
    verify = await client.get("/api/v2/audit/verify", headers=fresh_hdr)
    assert verify.status_code == 200
    assert verify.json()["valid"] is True


@pytest.mark.asyncio
async def test_compliant_account_deletion_pii_erasure_and_last_admin_guard(app_client):
    _app, client, _db_path = app_client
    boot = await client.post(
        "/api/v2/auth/bootstrap-ward",
        json={
            "ward_name": "Erasure Audit Ward",
            "specialty": "OMFS",
            "is_sandbox": True,
            "admin_full_name": "Dr. Sole Admin",
            "admin_email": "sole.admin@ward.org",
            "admin_password": "AdminPassword#2026!",
        },
    )
    assert boot.status_code == 201
    admin_tok = boot.json()
    admin_hdr = {"Authorization": f"Bearer {admin_tok['access_token']}"}

    # Invite and register a Nurse
    inv = await client.post("/api/v2/auth/invites", headers=admin_hdr, json={"role": "Nurse"})
    assert inv.status_code == 201
    reg = await client.post(
        "/api/v2/auth/register",
        json={
            "invite_token": inv.json()["invite_token"],
            "full_name": "Nurse Erase Me",
            "email": "nurse.erase@ward.org",
            "password": "NursePassword#2026!",
            "phone_number": "+919876543211",
        },
    )
    assert reg.status_code == 201
    nurse_tok = reg.json()
    nurse_id = nurse_tok["user"]["id"]
    nurse_hdr = {"Authorization": f"Bearer {nurse_tok['access_token']}"}

    # 1. Wrong password rejected
    bad = await client.post(
        "/api/v2/auth/delete-account",
        headers=admin_hdr,
        json={"current_password": "WrongPassword#2026!"},
    )
    assert bad.status_code == 401

    # 2. Last active Admin blocked while Nurse is still active
    blocked = await client.post(
        "/api/v2/auth/delete-account",
        headers=admin_hdr,
        json={"current_password": "AdminPassword#2026!"},
    )
    assert blocked.status_code == 409

    # 3. Nurse deletes own account -> PII erased, sessions revoked, audit intact
    del_nurse = await client.post(
        "/api/v2/auth/delete-account",
        headers=nurse_hdr,
        json={"current_password": "NursePassword#2026!"},
    )
    assert del_nurse.status_code == 200
    assert del_nurse.json()["deleted"] is True
    assert del_nurse.json()["revoked_sessions"] >= 1

    # Old Nurse credentials and refresh token no longer work
    assert (
        await client.post(
            "/api/v2/auth/login",
            json={"email": "nurse.erase@ward.org", "password": "NursePassword#2026!"},
        )
    ).status_code == 401
    assert (
        await client.post("/api/v2/auth/refresh", json={"refresh_token": nurse_tok["refresh_token"]})
    ).status_code == 401

    # Roster shows anonymized placeholder and blocks reactivation
    roster = await client.get("/api/v2/auth/members", headers=admin_hdr)
    assert roster.status_code == 200
    erased_row = next(m for m in roster.json() if m["id"] == nurse_id)
    assert erased_row["full_name"] == "Deleted Clinician"
    assert erased_row["email"] == f"deleted-{nurse_id}@deleted.example.com"
    assert erased_row["phone_number"] is None
    assert erased_row["is_active"] is False

    resurrect = await client.patch(
        f"/api/v2/auth/members/{nurse_id}",
        headers=admin_hdr,
        json={"is_active": True},
    )
    assert resurrect.status_code == 409

    # Audit chain remains cryptographically valid
    verify = await client.get("/api/v2/audit/verify", headers=admin_hdr)
    assert verify.status_code == 200
    assert verify.json()["valid"] is True

    # 4. Now that Admin is the sole active user in the ward, Admin deletion succeeds
    del_admin = await client.post(
        "/api/v2/auth/delete-account",
        headers=admin_hdr,
        json={"current_password": "AdminPassword#2026!"},
    )
    assert del_admin.status_code == 200
    assert del_admin.json()["deleted"] is True

