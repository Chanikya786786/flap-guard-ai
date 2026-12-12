import os
import sqlite3
import subprocess
import sys
from pathlib import Path

import pytest
from sqlalchemy import select

from app.models import User


def test_alembic_upgrade_downgrade_reversible(tmp_path: Path):
    db_url = f"sqlite+aiosqlite:///{(tmp_path / 'mig.db').as_posix()}"
    env = os.environ.copy()
    env["FG_DATABASE_URL"] = db_url
    root = str(Path(__file__).resolve().parents[1])

    subprocess.run([sys.executable, "-m", "alembic", "upgrade", "head"], cwd=root, env=env, check=True)
    subprocess.run([sys.executable, "-m", "alembic", "downgrade", "base"], cwd=root, env=env, check=True)
    subprocess.run([sys.executable, "-m", "alembic", "upgrade", "head"], cwd=root, env=env, check=True)


async def test_health_security_headers_and_openapi(app_client):
    _, client, _ = app_client
    r = await client.get("/api/v2/health")
    assert r.status_code == 200
    assert r.json()["service"] == "FlapGuard"
    assert r.headers["X-Content-Type-Options"] == "nosniff"
    assert r.headers["X-Frame-Options"] == "DENY"
    assert r.headers["Cache-Control"] == "no-store"

    oa = await client.get("/openapi.json")
    assert oa.status_code == 200
    assert oa.json()["openapi"].startswith("3.1")


async def test_multi_tenant_isolation_invite_gate_and_sandbox_separation(app_client):
    app, client, _ = app_client

    # Bootstrap Production Clinical Ward A
    ra = await client.post(
        "/api/v2/auth/bootstrap-ward",
        json={
            "ward_name": "OMFS Microsurgery ICU",
            "is_sandbox": False,
            "admin_full_name": "Dr. A Admin",
            "admin_email": "admin.a@hospital.org",
            "admin_password": "StrongClinicalPassword#2026",
        },
    )
    assert ra.status_code == 201
    tok_a = ra.json()["access_token"]
    hdr_a = {"Authorization": f"Bearer {tok_a}"}

    # Verify Argon2id password storage
    async with app.state.session_factory() as s:
        u = (await s.execute(select(User).where(User.email == "admin.a@hospital.org"))).scalar_one()
        assert u.password_hash.startswith("$argon2id$")

    # Clinical production ward MUST reject synthetic sandbox seeding
    seed_denied = await client.post("/api/v2/patients/sandbox-seed", headers=hdr_a)
    assert seed_denied.status_code == 403

    # Enroll patient in Ward A
    p_res = await client.post(
        "/api/v2/patients",
        headers=hdr_a,
        json={
            "mrn": "MRN-A-01",
            "full_name": "Meena Devi",
            "age": 47,
            "flap_type": "DIEP Custom Flap",
            "reconstruction_site": "Right Mandible",
            "hours_post_op": 12.0,
        },
    )
    assert p_res.status_code == 201
    patient_a_id = p_res.json()["id"]

    # Bootstrap separate Sandbox Ward B
    rb = await client.post(
        "/api/v2/auth/bootstrap-ward",
        json={
            "ward_name": "Training Sandbox",
            "is_sandbox": True,
            "admin_full_name": "Dr. B Sandbox",
            "admin_email": "admin.b@hospital.org",
            "admin_password": "StrongSandboxPassword#2026",
        },
    )
    assert rb.status_code == 201
    hdr_b = {"Authorization": f"Bearer {rb.json()['access_token']}"}

    # Sandbox ward CAN seed rich demo cases with trajectories, artifact & open alert
    seed_ok = await client.post("/api/v2/patients/sandbox-seed", headers=hdr_b)
    assert seed_ok.status_code == 201 and seed_ok.json()["seeded"] == 2
    sbx_patients = (await client.get("/api/v2/patients", headers=hdr_b)).json()
    case_b = next(p for p in sbx_patients if p["mrn"] == "SBX-102")
    case_b_series = (await client.get(f"/api/v2/patients/{case_b['id']}/series?include_artifacts=true", headers=hdr_b)).json()
    assert len(case_b_series) == 5
    assert any(a["is_artifact"] for a in case_b_series)
    sbx_alerts = (await client.get("/api/v2/alerts?status=open", headers=hdr_b)).json()
    assert len(sbx_alerts) >= 1

    # Cross-tenant isolation: Ward B cannot read Ward A's patient
    leak = await client.get(f"/api/v2/patients/{patient_a_id}", headers=hdr_b)
    assert leak.status_code == 404

    # Single-use invite enforcement
    inv = await client.post("/api/v2/auth/invites", headers=hdr_a, json={"role": "Nurse", "expires_in_hours": 12})
    assert inv.status_code == 201
    invite_token = inv.json()["invite_token"]

    reg1 = await client.post(
        "/api/v2/auth/register",
        json={
            "invite_token": invite_token,
            "full_name": "Nurse Priya",
            "email": "nurse.priya@hospital.org",
            "password": "StrongNursePassword#2026",
        },
    )
    assert reg1.status_code == 201
    assert reg1.json()["user"]["role"] == "Nurse"

    # Replaying consumed invite must fail
    reg_replay = await client.post(
        "/api/v2/auth/register",
        json={
            "invite_token": invite_token,
            "full_name": "Intruder",
            "email": "intruder@hospital.org",
            "password": "StrongIntruderPassword#2026",
        },
    )
    assert reg_replay.status_code == 409


async def test_refresh_token_rotation_and_reuse_family_revocation(app_client):
    _, client, _ = app_client
    boot = await client.post(
        "/api/v2/auth/bootstrap-ward",
        json={
            "ward_name": "Security Ward",
            "admin_full_name": "Dr. Sec",
            "admin_email": "sec@hospital.org",
            "admin_password": "StrongSecurityPassword#2026",
        },
    )
    t1 = boot.json()["refresh_token"]

    # Rotate T1 -> T2
    r1 = await client.post("/api/v2/auth/refresh", json={"refresh_token": t1})
    assert r1.status_code == 200
    t2 = r1.json()["refresh_token"]
    assert t2 != t1

    # Replay stolen T1 -> must detect reuse and revoke entire family (including T2)
    replay = await client.post("/api/v2/auth/refresh", json={"refresh_token": t1})
    assert replay.status_code == 401
    assert "reuse detected" in replay.json()["detail"].lower()

    # T2 must now be revoked immediately
    r2 = await client.post("/api/v2/auth/refresh", json={"refresh_token": t2})
    assert r2.status_code == 401

    # Explicit logout must revoke the refresh family
    login_r = await client.post("/api/v2/auth/login", json={"email": "sec@hospital.org", "password": "StrongSecurityPassword#2026"})
    assert login_r.status_code == 200
    t3 = login_r.json()["refresh_token"]
    lo = await client.post("/api/v2/auth/logout", json={"refresh_token": t3})
    assert lo.status_code == 200 and lo.json()["revoked"] is True
    assert (await client.post("/api/v2/auth/refresh", json={"refresh_token": t3})).status_code == 401


async def test_artifact_gate_dedup_alerts_soft_void_sbar_and_tamper_detection(app_client):
    _, client, db_file = app_client

    # Setup Ward with Admin + Nurse
    boot = await client.post(
        "/api/v2/auth/bootstrap-ward",
        json={
            "ward_name": "Clinical Safety ICU",
            "admin_full_name": "Dr. Attending",
            "admin_email": "attending@hospital.org",
            "admin_password": "StrongAttendingPassword#2026",
        },
    )
    hdr_admin = {"Authorization": f"Bearer {boot.json()['access_token']}"}
    inv = await client.post("/api/v2/auth/invites", headers=hdr_admin, json={"role": "Nurse"})
    nurse = await client.post(
        "/api/v2/auth/register",
        json={
            "invite_token": inv.json()["invite_token"],
            "full_name": "ICU Nurse",
            "email": "icu.nurse@hospital.org",
            "password": "StrongIcuNursePassword#2026",
        },
    )
    hdr_nurse = {"Authorization": f"Bearer {nurse.json()['access_token']}"}

    patient_id = (
        await client.post(
            "/api/v2/patients",
            headers=hdr_admin,
            json={
                "mrn": "MRN-SAFE-01",
                "full_name": "Karthik Sundaram",
                "age": 61,
                "flap_type": "ALT Free Flap",
                "reconstruction_site": "Anterior Maxilla",
            },
        )
    ).json()["id"]

    # 1. Probe disconnect artifact MUST suppress risk scoring and NOT trigger critical alert
    art = await client.post(
        f"/api/v2/patients/{patient_id}/assessments",
        headers=hdr_nurse,
        json={"flap_temp_c": 24.5, "control_temp_c": 36.1, "tissue_spo2_pct": 25.0, "doppler_flow_cms": 20.0},
    )
    assert art.status_code == 201
    assert art.json()["is_artifact"] is True
    assert art.json()["risk_score"] is None
    assert art.json()["risk_band"] == "artifact_verify_probe"
    assert len((await client.get("/api/v2/alerts?status=open", headers=hdr_admin)).json()) == 0

    # 2. Two genuine venous compromise readings -> calibrated interval + single deduplicated alert (count=2)
    v1 = await client.post(
        f"/api/v2/patients/{patient_id}/assessments",
        headers=hdr_nurse,
        json={"flap_temp_c": 34.5, "control_temp_c": 36.5, "tissue_spo2_pct": 78.8, "doppler_flow_cms": 9.6},
    )
    assert v1.status_code == 201
    assert v1.json()["is_artifact"] is False
    assert v1.json()["risk_interval_low"] < v1.json()["risk_score"] < v1.json()["risk_interval_high"]

    v2 = await client.post(
        f"/api/v2/patients/{patient_id}/assessments",
        headers=hdr_nurse,
        json={"flap_temp_c": 34.4, "control_temp_c": 36.5, "tissue_spo2_pct": 79.0, "doppler_flow_cms": 9.4},
    )
    assert v2.status_code == 201
    open_alerts = (await client.get("/api/v2/alerts?status=open", headers=hdr_admin)).json()
    assert len(open_alerts) == 1
    assert open_alerts[0]["occurrence_count"] == 2
    alert_id = open_alerts[0]["id"]

    # 3. Alert acknowledgement requires structured action_code
    bad_ack = await client.post(f"/api/v2/alerts/{alert_id}/acknowledge", headers=hdr_admin, json={"action_note": "ok"})
    assert bad_ack.status_code == 422
    good_ack = await client.post(
        f"/api/v2/alerts/{alert_id}/acknowledge",
        headers=hdr_admin,
        json={"action_code": "attending_notified", "action_note": "Bedside inspection scheduled in 5m"},
    )
    assert good_ack.status_code == 200
    assert good_ack.json()["status"] == "acknowledged"

    # 4. Time series excludes artifacts by default; soft-void excludes voided entry while preserving record
    series_clean = (await client.get(f"/api/v2/patients/{patient_id}/series", headers=hdr_admin)).json()
    assert len(series_clean) == 2
    assert series_clean[0]["recorded_at"].endswith(("Z", "+00:00"))

    voided = await client.post(
        f"/api/v2/assessments/{v2.json()['id']}/void",
        headers=hdr_nurse,
        json={"void_reason": "Duplicate entry typed twice during shift change"},
    )
    assert voided.status_code == 200 and voided.json()["entered_in_error"] is True
    assert len((await client.get(f"/api/v2/patients/{patient_id}/series", headers=hdr_admin)).json()) == 1
    assert len((await client.get(f"/api/v2/patients/{patient_id}/series?include_artifacts=true&include_voided=true", headers=hdr_admin)).json()) == 3

    # 5. Dual-clinician SBAR handoff sign-off (outgoing cannot self-sign-off)
    handoff = (await client.post("/api/v2/handoffs", headers=hdr_nurse)).json()
    self_sign = await client.post(f"/api/v2/handoffs/{handoff['id']}/sign-off", headers=hdr_nurse)
    assert self_sign.status_code == 400
    list_ho = await client.get("/api/v2/handoffs", headers=hdr_admin)
    assert list_ho.status_code == 200 and len(list_ho.json()) == 1
    incoming_sign = await client.post(f"/api/v2/handoffs/{handoff['id']}/sign-off", headers=hdr_admin)
    assert incoming_sign.status_code == 200 and incoming_sign.json()["acknowledged_at"] is not None

    # 6. Hash-chained audit log verifies clean, then catches out-of-band DB tampering immediately
    ok_chain = (await client.get("/api/v2/audit/verify", headers=hdr_admin)).json()
    assert ok_chain["valid"] is True and ok_chain["checked_events"] >= 8

    conn = sqlite3.connect(str(db_file))
    conn.execute("UPDATE audit_events SET detail = 'TAMPERED_BY_DBA' WHERE seq = 2")
    conn.commit()
    conn.close()

    broken_chain = (await client.get("/api/v2/audit/verify", headers=hdr_admin)).json()
    assert broken_chain["valid"] is False
    assert broken_chain["broken_seq"] == 2
