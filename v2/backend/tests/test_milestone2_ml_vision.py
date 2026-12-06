import asyncio
import base64
from io import BytesIO

import numpy as np
from PIL import Image

from app.ml_conformal import get_conformal_engine


def _encode_png(arr: np.ndarray) -> str:
    img = Image.fromarray(arr.astype(np.uint8), mode="RGB")
    buf = BytesIO()
    img.save(buf, format="PNG")
    return base64.b64encode(buf.getvalue()).decode("ascii")


def _make_textured_skin(base_rgb: tuple[int, int, int], size: int = 300, seed: int = 7) -> np.ndarray:
    rng = np.random.default_rng(seed)
    canvas = np.zeros((size, size, 3), dtype=np.float64)
    canvas[:, :, 0] = base_rgb[0]
    canvas[:, :, 1] = base_rgb[1]
    canvas[:, :, 2] = base_rgb[2]
    # Add fine realistic skin micro-texture so Laplacian sharpness passes cleanly
    noise = rng.normal(0.0, 12.0, (size, size, 3))
    return np.clip(canvas + noise, 0, 255).astype(np.uint8)


def test_conformal_engine_calibration_honesty_and_adaptivity():
    eng = get_conformal_engine()
    st = eng.stats

    # Honest synthetic overlapping benchmark: deterministic APS guarantees >=90% marginal coverage without degenerate size-1 sets
    assert 0.86 <= st.empirical_coverage_90 <= 0.95
    assert 1.03 <= st.mean_conformal_set_size <= 1.65
    assert 0.75 <= st.test_accuracy <= 0.92
    assert st.test_brier_compromise > 0.02
    print(f"LAC calibration -> acc={st.test_accuracy}, cov90={st.empirical_coverage_90}, avg_set={st.mean_conformal_set_size}, q_lac={st.conformal_q_lac}")

    clear_normal = eng.predict(temp_delta_c=0.3, tissue_spo2_pct=97.5, doppler_flow_cms=22.0)
    assert clear_normal.predicted_class == "Normal"
    assert clear_normal.conformal_set == ["Normal"]
    assert clear_normal.risk_interval_low < clear_normal.risk_score < clear_normal.risk_interval_high

    clear_venous = eng.predict(temp_delta_c=2.0, tissue_spo2_pct=76.0, doppler_flow_cms=9.5, exam_venous_score=0.9)
    assert "Venous Compromise" in clear_venous.conformal_set
    assert clear_venous.risk_score >= 0.70

    # Sweeping across the Normal -> Venous physiological boundary must produce multi-class conformal sets in the transition zone
    boundary_sets = [
        eng.predict(
            temp_delta_c=0.8 + t * 1.0,
            tissue_spo2_pct=92.0 - t * 9.0,
            doppler_flow_cms=18.5 - t * 7.0,
        ).conformal_set
        for t in (0.25, 0.40, 0.50, 0.60, 0.75)
    ]
    assert any(len(s) >= 2 for s in boundary_sets), f"Expected >=2-class set in transition zone, got {boundary_sets}"


async def test_vision_quality_gate_rejects_bad_frames_and_scores_calibrated_flap(app_client):
    _, client, _ = app_client
    boot = await client.post(
        "/api/v2/auth/bootstrap-ward",
        json={
            "ward_name": "Vision Test ICU",
            "admin_full_name": "Dr. Vision",
            "admin_email": "vision@hospital.org",
            "admin_password": "StrongVisionPassword#2026",
        },
    )
    hdr = {"Authorization": f"Bearer {boot.json()['access_token']}"}

    # 1. Tiny resolution rejected
    tiny = _encode_png(_make_textured_skin((195, 145, 130), size=120))
    r_tiny = await client.post("/api/v2/vision/analyze", headers=hdr, json={"flap_image_b64": tiny})
    assert r_tiny.status_code == 200
    assert r_tiny.json()["quality_passed"] is False
    assert any("resolution" in msg.lower() for msg in r_tiny.json()["quality_issues"])
    assert r_tiny.json()["congestion_index"] is None

    # 2. Blurry flat image rejected
    blurry = _encode_png(np.full((300, 300, 3), [190, 140, 130], dtype=np.uint8))
    r_blur = await client.post("/api/v2/vision/analyze", headers=hdr, json={"flap_image_b64": blurry})
    assert r_blur.status_code == 200
    assert r_blur.json()["quality_passed"] is False
    assert any("blurry" in msg.lower() for msg in r_blur.json()["quality_issues"])

    # 3. Specular glare blown-out flash rejected
    glare = _encode_png(np.full((300, 300, 3), [254, 254, 254], dtype=np.uint8))
    r_glare = await client.post("/api/v2/vision/analyze", headers=hdr, json={"flap_image_b64": glare})
    assert r_glare.status_code == 200
    assert r_glare.json()["quality_passed"] is False
    assert any("glare" in msg.lower() for msg in r_glare.json()["quality_issues"])

    # 4. Severely underexposed dark image rejected
    dark = _encode_png(np.full((300, 300, 3), [8, 6, 7], dtype=np.uint8))
    r_dark = await client.post("/api/v2/vision/analyze", headers=hdr, json={"flap_image_b64": dark})
    assert r_dark.status_code == 200
    assert r_dark.json()["quality_passed"] is False
    assert any("underexposed" in msg.lower() for msg in r_dark.json()["quality_issues"])

    # 5. Sharp venous-congested flap paired with healthy control skin passes & elevates congestion_index
    congested_flap = _encode_png(_make_textured_skin((165, 82, 95), size=320, seed=11))
    healthy_control = _encode_png(_make_textured_skin((205, 162, 144), size=320, seed=12))
    r_ok = await client.post(
        "/api/v2/vision/analyze",
        headers=hdr,
        json={"flap_image_b64": congested_flap, "control_image_b64": healthy_control},
    )
    assert r_ok.status_code == 200
    data = r_ok.json()
    assert data["quality_passed"] is True
    assert data["control_skin_used"] is True
    assert data["delta_a"] > 5.0
    assert data["delta_l"] < -5.0
    assert data["congestion_index"] > 40.0


async def test_outcomes_rbac_model_status_concurrency_and_auth_rate_limit(app_client):
    app, client, _ = app_client
    boot = await client.post(
        "/api/v2/auth/bootstrap-ward",
        json={
            "ward_name": "Conformal Audit Ward",
            "admin_full_name": "Dr. Chief",
            "admin_email": "chief@hospital.org",
            "admin_password": "StrongChiefPassword#2026",
        },
    )
    hdr_admin = {"Authorization": f"Bearer {boot.json()['access_token']}"}
    inv = await client.post("/api/v2/auth/invites", headers=hdr_admin, json={"role": "Nurse"})
    nurse = await client.post(
        "/api/v2/auth/register",
        json={
            "invite_token": inv.json()["invite_token"],
            "full_name": "Ward Nurse",
            "email": "ward.nurse@hospital.org",
            "password": "StrongWardNursePassword#2026",
        },
    )
    hdr_nurse = {"Authorization": f"Bearer {nurse.json()['access_token']}"}

    pid = (
        await client.post(
            "/api/v2/patients",
            headers=hdr_admin,
            json={
                "mrn": "MRN-M2-01",
                "full_name": "Ramesh Kumar",
                "age": 54,
                "flap_type": "Radial Forearm Free Flap",
                "reconstruction_site": "Left Buccal Mucosa",
            },
        )
    ).json()["id"]

    # Concurrent assessment writes must not collide on hash-chained audit sequence
    async def _post_reading(spo2: float):
        return await client.post(
            f"/api/v2/patients/{pid}/assessments",
            headers=hdr_nurse,
            json={"flap_temp_c": 36.1, "control_temp_c": 36.5, "tissue_spo2_pct": spo2, "doppler_flow_cms": 20.5},
        )

    results = await asyncio.gather(*[_post_reading(95.0 + i * 0.2) for i in range(6)])
    assert all(r.status_code == 201 for r in results)
    assert all(isinstance(r.json()["conformal_set"], list) and len(r.json()["conformal_set"]) >= 1 for r in results)

    chain = (await client.get("/api/v2/audit/verify", headers=hdr_admin)).json()
    assert chain["valid"] is True and chain["checked_events"] >= 9

    # Verified clinical outcome RBAC: Nurse forbidden, Admin/Surgeon allowed
    nurse_out = await client.post(
        f"/api/v2/patients/{pid}/outcomes",
        headers=hdr_nurse,
        json={"confirmed_diagnosis": "Normal", "verification_method": "bedside_exam"},
    )
    assert nurse_out.status_code == 403

    admin_out = await client.post(
        f"/api/v2/patients/{pid}/outcomes",
        headers=hdr_admin,
        json={"confirmed_diagnosis": "Normal", "verification_method": "discharge_viable", "notes": "Viable day 7"},
    )
    assert admin_out.status_code == 201

    mstat = (await client.get("/api/v2/model/status", headers=hdr_admin)).json()
    assert mstat["verified_clinical_outcomes_count"] == 1
    assert 0.86 <= mstat["empirical_coverage_90"] <= 0.95
    assert 1.03 <= mstat["mean_conformal_set_size"] <= 1.65

    # Login brute-force rate limit -> HTTP 429 with Retry-After
    app.state.auth_limiter.reset()
    statuses = []
    for _ in range(13):
        resp = await client.post(
            "/api/v2/auth/login",
            json={"email": "chief@hospital.org", "password": "WrongPassword#12345"},
        )
        statuses.append(resp.status_code)
    assert statuses[-1] == 429
    assert "retry-after" in {k.lower() for k in resp.headers.keys()}
