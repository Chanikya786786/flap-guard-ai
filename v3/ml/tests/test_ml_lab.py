from __future__ import annotations

from pathlib import Path
import numpy as np
import pytest
import torch

from flapguard_ml.calibration import (
    assert_zero_patient_leakage,
    compute_ece,
    evaluate_mondrian_coverage,
    fit_mondrian_conformal,
    patient_group_split,
)
from flapguard_ml.dataset_registry import VERIFIED_DATASETS
from flapguard_ml.export_onnx import export_and_verify_multimodal_onnx
from flapguard_ml.models import (
    DEFAULT_VISION_BACKBONE,
    FlapPerfusionMultimodalNet,
    FlapSegmentationFPN,
    MultimodalConfig,
)
from flapguard_ml.pccp_gate import CandidateMetrics, evaluate_pccp_candidate


def test_dinov3_backbone_instantiates_and_outputs_monotonic_ordinal() -> None:
    torch.manual_seed(7)
    model = FlapPerfusionMultimodalNet(
        MultimodalConfig(backbone_name=DEFAULT_VISION_BACKBONE, pretrained=False)
    ).eval()
    b = 2
    with torch.no_grad():
        probs, ord_p, ood = model(
            torch.randn(b, 3, 224, 224),
            torch.randn(b, 3, 224, 224),
            torch.tensor([[1.0], [0.0]]),
            torch.randn(b, 8),
            torch.randn(b, 4),
            torch.randn(b, 8),
        )
    assert probs.shape == (b, 3)
    assert ord_p.shape == (b, 2)
    assert ood.shape == (b, 1)
    assert torch.allclose(probs.sum(dim=-1), torch.ones(b), atol=1e-5)
    # Algebraic rank monotonicity: P(y > Normal) >= P(y > Suspicious)
    assert torch.all(ord_p[:, 0] >= ord_p[:, 1] - 1e-6)
    assert torch.all(torch.isfinite(ood)) and torch.all(ood >= 0.0)


def test_lomo_missing_modality_resilience() -> None:
    model = FlapPerfusionMultimodalNet(
        MultimodalConfig(backbone_name="convnext_atto", pretrained=False)
    ).eval()
    img = torch.randn(1, 3, 128, 128)
    zeros_img = torch.zeros_like(img)
    with torch.no_grad():
        for has_ctrl, vit, rppg, aud in [
            (0.0, torch.zeros(1, 8), torch.randn(1, 4), torch.randn(1, 8)),
            (1.0, torch.randn(1, 8), torch.zeros(1, 4), torch.zeros(1, 8)),
        ]:
            probs, ord_p, ood = model(
                img, zeros_img, torch.tensor([[has_ctrl]]), vit, rppg, aud
            )
            assert torch.all(torch.isfinite(probs))
            assert torch.all(torch.isfinite(ord_p))
            assert torch.all(torch.isfinite(ood))


def test_segmentation_fpn_preserves_spatial_resolution() -> None:
    seg = FlapSegmentationFPN(backbone_name="convnext_atto", pretrained=False).eval()
    with torch.no_grad():
        logits = seg(torch.randn(1, 3, 128, 128))
    assert logits.shape == (1, 3, 128, 128)
    assert torch.all(torch.isfinite(logits))


def test_patient_level_split_and_leakage_guard() -> None:
    pids = np.repeat(np.arange(30), 4)
    tr, cal, te = patient_group_split(pids, val_size=0.2, test_size=0.2, seed=123)
    assert len(tr) + len(cal) + len(te) == len(pids)
    with pytest.raises(ValueError, match="Patient leakage"):
        assert_zero_patient_leakage(pids, tr, np.append(cal, tr[0]), te)


def test_mondrian_conformal_meets_nominal_coverage_on_calibrated_probs() -> None:
    rng = np.random.default_rng(42)
    n_cal, n_test = 600, 600

    def _sample(n: int) -> tuple[np.ndarray, np.ndarray]:
        y = rng.integers(0, 3, size=n)
        logits = rng.normal(0.0, 0.8, size=(n, 3))
        logits[np.arange(n), y] += 2.2
        exp = np.exp(logits - logits.max(axis=1, keepdims=True))
        return exp / exp.sum(axis=1, keepdims=True), y

    p_cal, y_cal = _sample(n_cal)
    p_te, y_te = _sample(n_test)
    mq = fit_mondrian_conformal(p_cal, y_cal, alpha=0.10)
    cov = evaluate_mondrian_coverage(p_te, y_te, mq)
    assert cov["min_class_coverage"] >= 0.86
    assert compute_ece(p_te, y_te) < 0.25


def test_pccp_gate_blocks_non_irb_provenance_and_approves_valid_irb() -> None:
    smoke = CandidateMetrics(
        data_provenance="pipeline_smoke_test",
        patient_level_zero_leakage=True,
        venous_sensitivity=0.95,
        arterial_sensitivity=0.96,
        min_mondrian_class_coverage=0.90,
        expected_calibration_error=0.03,
        lomo_non_degradation_passed=True,
        on_device_latency_ms=42.0,
        peak_ram_mb=120.0,
    )
    v_smoke = evaluate_pccp_candidate(smoke)
    assert v_smoke.technical_gates_passed is True
    assert v_smoke.clinical_deployment_eligible is False

    irb = CandidateMetrics(**{**smoke.__dict__, "data_provenance": "irb_clinical_cohort"})
    v_irb = evaluate_pccp_candidate(irb)
    assert v_irb.technical_gates_passed is True
    assert v_irb.clinical_deployment_eligible is True


def test_onnx_fp32_and_int8_export_parity(tmp_path: Path) -> None:
    model = FlapPerfusionMultimodalNet(
        MultimodalConfig(backbone_name="convnext_atto", pretrained=False)
    ).eval()
    report = export_and_verify_multimodal_onnx(model, tmp_path, image_size=128, bench_runs=3)
    assert report.fp32_path.exists()
    assert report.int8_path.exists()
    assert report.fp32_max_abs_diff < 1e-4
    assert report.int8_max_abs_diff < 0.15
    assert report.fp32_median_ms > 0.0
    assert report.int8_median_ms > 0.0


def test_dataset_registry_marks_dead_link_and_blocks_proxy_clinical_use() -> None:
    by_key = {d.key: d for d in VERIFIED_DATASETS}
    assert "404" in by_key["ieee_tbme_zhenhun1_freeflap"].audit_status
    assert all(not d.clinical_deployment_eligible for d in VERIFIED_DATASETS)


def test_doppler_audio_cnn_and_onnx_parity(tmp_path: Path) -> None:
    from flapguard_ml.doppler_cnn import DopplerAudioCNN, export_and_verify_doppler_onnx

    torch.manual_seed(9)
    cnn = DopplerAudioCNN().eval()
    with torch.no_grad():
        probs_short, emb_short = cnn(torch.randn(2, 1, 64, 64))
        probs_long, emb_long = cnn(torch.randn(2, 1, 64, 192))

    assert probs_short.shape == (2, 5)
    assert emb_short.shape == (2, 8)
    assert probs_long.shape == (2, 5)
    assert emb_long.shape == (2, 8)
    assert torch.allclose(probs_short.sum(dim=-1), torch.ones(2), atol=1e-5)
    assert torch.all(emb_short[:, 7] == 1.0)

    rep = export_and_verify_doppler_onnx(cnn, tmp_path, n_frames=128)
    assert rep.fp32_path.exists()
    assert rep.max_abs_diff < 1e-4
    assert rep.size_mb < 1.0



def test_end_to_end_training_calibration_lomo_and_manifest_export(tmp_path: Path) -> None:
    from flapguard_ml.train_and_calibrate import run_training_calibration_and_lomo

    rep = run_training_calibration_and_lomo(
        out_dir=tmp_path,
        backbone="convnext_atto",
        image_size=64,
        epochs=10,
        provenance="pipeline_smoke_test",
    )
    assert rep.onnx_path.exists()
    assert rep.manifest_path.exists()
    assert rep.lomo_accuracy["full"] >= 0.80
    assert rep.lomo_passed is True
    assert rep.pccp_verdict["clinical_deployment_eligible"] is False
    assert all(0.0 <= q <= 1.0 for q in rep.mondrian_quantiles)
    assert rep.ood_distance_threshold >= 5.0
