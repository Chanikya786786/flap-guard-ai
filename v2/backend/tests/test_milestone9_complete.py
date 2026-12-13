import pytest


@pytest.mark.asyncio
async def test_avatar_ward_settings_invite_revoke_patient_lifecycle_and_dedup(app_client):
    _app, client, _db = app_client

    boot = await client.post(
        "/api/v2/auth/bootstrap-ward",
        json={
            "ward_name": "Original Ward",
            "specialty": "OMFS",
            "is_sandbox": True,
            "admin_full_name": "Mysur Chanikya",
            "admin_email": "lead@ward.org",
            "admin_password": "StrongPassword#2026!",
            "device_label": "Primary Chrome",
        },
    )
    assert boot.status_code == 201
    bjson = boot.json()
    fam1 = bjson["session_family_id"]
    assert fam1
    hdr = {"Authorization": f"Bearer {bjson['access_token']}"}

    # 1. Avatar upload (valid JPEG accepted, SVG rejected, clear works)
    bad_svg = await client.patch(
        "/api/v2/auth/me",
        headers=hdr,
        json={"full_name": "Mysur Chanikya", "avatar_data_url": "data:image/svg+xml;base64,PHN2Zz48L3N2Zz4="},
    )
    assert bad_svg.status_code == 422

    good_jpg = "data:image/jpeg;base64,/9j/4AAQSkZJRgABAQAAAQABAAD/2wBDAA=="
    upd = await client.patch(
        "/api/v2/auth/me",
        headers=hdr,
        json={"full_name": "Mysur Chanikya", "avatar_data_url": good_jpg},
    )
    assert upd.status_code == 200
    assert upd.json()["avatar_data_url"] == good_jpg

    cleared = await client.patch(
        "/api/v2/auth/me",
        headers=hdr,
        json={"full_name": "Mysur Chanikya", "clear_avatar": True},
    )
    assert cleared.status_code == 200
    assert cleared.json()["avatar_data_url"] is None

    # 2. Second login + Sign Out Other Devices keeps fam1 alive and revokes fam2
    login2 = await client.post(
        "/api/v2/auth/login",
        json={"email": "lead@ward.org", "password": "StrongPassword#2026!", "device_label": "Secondary Phone"},
    )
    assert login2.status_code == 200
    rt2 = login2.json()["refresh_token"]
    assert len((await client.get("/api/v2/auth/sessions", headers=hdr)).json()) == 2

    rev_others = await client.post(
        "/api/v2/auth/sessions/revoke-others",
        headers=hdr,
        json={"keep_family_id": fam1},
    )
    assert rev_others.status_code == 200
    assert rev_others.json()["revoked_count"] == 1
    assert (await client.post("/api/v2/auth/refresh", json={"refresh_token": rt2})).status_code == 401

    # 3. Ward Settings update
    w_upd = await client.patch(
        "/api/v2/auth/ward",
        headers=hdr,
        json={"name": "OMFS Microsurgery ICU", "specialty": "Head & Neck Microsurgery"},
    )
    assert w_upd.status_code == 200
    assert w_upd.json()["name"] == "OMFS Microsurgery ICU"

    # 4. Invite revocation blocks registration with 410 Gone
    inv = await client.post("/api/v2/auth/invites", headers=hdr, json={"role": "Nurse"})
    inv_id = inv.json()["invite_id"]
    inv_tok = inv.json()["invite_token"]
    assert (await client.delete(f"/api/v2/auth/invites/{inv_id}", headers=hdr)).status_code == 200
    reg_revoked = await client.post(
        "/api/v2/auth/register",
        json={
            "invite_token": inv_tok,
            "full_name": "Late Nurse",
            "email": "late@ward.org",
            "password": "NursePassword#2026!",
        },
    )
    assert reg_revoked.status_code == 410

    # 5. Sandbox seed idempotency does NOT spam audit chain when seeded == 0
    s1 = await client.post("/api/v2/patients/sandbox-seed", headers=hdr)
    assert s1.status_code == 201 and s1.json()["seeded"] == 2
    cnt_before = (await client.get("/api/v2/audit/verify", headers=hdr)).json()["checked_events"]
    s2 = await client.post("/api/v2/patients/sandbox-seed", headers=hdr)
    assert s2.status_code == 201 and s2.json()["seeded"] == 0
    cnt_after = (await client.get("/api/v2/audit/verify", headers=hdr)).json()["checked_events"]
    assert cnt_after == cnt_before

    # 6. Patient live status enrichment + Edit + Discharge / Re-admit archive
    pats = (await client.get("/api/v2/patients", headers=hdr)).json()
    assert len(pats) == 2
    case_a = next(p for p in pats if p["mrn"] == "SBX-101")
    case_b = next(p for p in pats if p["mrn"] == "SBX-102")
    assert case_a["latest_assessment_at"] is not None
    assert case_b["open_alert_count"] >= 1
    # Discharging a patient with an unresolved alert must be blocked (409)
    blocked_discharge = await client.patch(
        f"/api/v2/patients/{case_b['id']}",
        headers=hdr,
        json={"is_discharged": True},
    )
    assert blocked_discharge.status_code == 409
    pid = case_a["id"]

    p_edit = await client.patch(
        f"/api/v2/patients/{pid}",
        headers=hdr,
        json={"check_interval_hours": 2, "is_discharged": True},
    )
    assert p_edit.status_code == 200
    assert p_edit.json()["check_interval_hours"] == 2
    assert p_edit.json()["is_discharged"] is True
    assert len((await client.get("/api/v2/patients", headers=hdr)).json()) == 1
    assert len((await client.get("/api/v2/patients?include_discharged=true", headers=hdr)).json()) == 2

    # 7. Identical SBAR handoff cooldown blocks accidental double-click spam
    h1 = await client.post("/api/v2/handoffs", headers=hdr)
    assert h1.status_code == 201
    h2 = await client.post("/api/v2/handoffs", headers=hdr)
    assert h2.status_code == 409

    # 8. Newly enrolled patient with zero checks starts with latest_assessment_at = None
    fresh_p = await client.post(
        "/api/v2/patients",
        headers=hdr,
        json={
            "mrn": "MRN-NEW-01",
            "full_name": "Fresh Baseline Case",
            "age": 50,
            "flap_type": "Radial Forearm Free Flap",
            "reconstruction_site": "Tongue",
        },
    )
    assert fresh_p.status_code == 201
    assert fresh_p.json()["latest_assessment_at"] is None

    # 9. Hash chain still intact
    assert (await client.get("/api/v2/audit/verify", headers=hdr)).json()["valid"] is True
