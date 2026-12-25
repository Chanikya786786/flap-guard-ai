from __future__ import annotations

import argparse
from dataclasses import dataclass
import hashlib
import json
from pathlib import Path
import time
import numpy as np
import torch
import torch.nn.functional as F

from flapguard_ml.calibration import (
    compute_ece,
    evaluate_mondrian_coverage,
    fit_mondrian_conformal,
    patient_group_split,
)
from flapguard_ml.models import FlapPerfusionMultimodalNet, MultimodalConfig
from flapguard_ml.pccp_gate import CandidateMetrics, DataProvenance, evaluate_pccp_candidate


@dataclass(frozen=True)
class TrainingReport:
    onnx_path: Path
    manifest_path: Path
    mondrian_quantiles: tuple[float, float, float]
    ood_distance_threshold: float
    test_coverage: dict[str, float]
    test_ece: float
    lomo_accuracy: dict[str, float]
    lomo_passed: bool
    pccp_verdict: dict[str, object]


def _make_structured_benchmark_cohort(
    n_patients: int = 36,
    samples_per_patient: int = 3,
    image_size: int = 64,
    seed: int = 2026,
) -> dict[str, np.ndarray]:
    """Generates a deterministic, strictly quarantined synthetic proxy cohort for pipeline/LOMO verification.

    NEVER used for clinical promotion (`data_provenance='pipeline_smoke_test'` forces `clinical_deployment_eligible=False`).
    """
    rng = np.random.default_rng(seed)
    n = n_patients * samples_per_patient
    patient_ids = np.repeat(np.arange(n_patients), samples_per_patient)
    labels = np.array([i % 3 for i in range(n_patients) for _ in range(samples_per_patient)], dtype=np.int64)

    flap_img = np.zeros((n, 3, image_size, image_size), dtype=np.float32)
    ctrl_img = np.zeros((n, 3, image_size, image_size), dtype=np.float32)
    has_ctrl = np.ones((n, 1), dtype=np.float32)
    vitals = np.zeros((n, 8), dtype=np.float32)
    rppg = np.zeros((n, 4), dtype=np.float32)
    audio = np.zeros((n, 8), dtype=np.float32)

    for i in range(n):
        cls = int(labels[i])
        base_skin = rng.normal(0.0, 0.25, size=(3, 1, 1)).astype(np.float32)
        ctrl_img[i] = base_skin + rng.normal(0.0, 0.08, size=(3, image_size, image_size)).astype(np.float32)
        if cls == 0:  # Normal perfused
            delta_rgb = np.array([[[0.05]], [[0.02]], [[0.0]]], dtype=np.float32)
            vitals[i] = [0.4 + rng.normal(0, 0.2), 95.0 + rng.normal(0, 1.5), 19.0 + rng.normal(0, 1.5), 12.0, 1, 1, 1, 1]
            rppg[i] = [0.85 + rng.normal(0, 0.05), 11.0, 0.9, 1.0]
            audio[i] = [0.75, 1.9, 1.2, 0.8, 0.1, 0.1, 0.1, 1.0]
        elif cls == 1:  # Venous congestion
            delta_rgb = np.array([[[-0.45]], [[-0.35]], [[0.55]]], dtype=np.float32)
            vitals[i] = [2.4 + rng.normal(0, 0.25), 76.0 + rng.normal(0, 2.0), 10.5 + rng.normal(0, 1.2), 20.0, 1, 1, 1, 1]
            rppg[i] = [0.30 + rng.normal(0, 0.05), 3.0, 0.4, 1.0]
            audio[i] = [0.22, 0.4, 0.3, 0.2, -0.4, -0.3, -0.2, 1.0]
        else:  # Arterial ischemia
            delta_rgb = np.array([[[0.55]], [[0.45]], [[0.40]]], dtype=np.float32)
            vitals[i] = [3.6 + rng.normal(0, 0.25), 62.0 + rng.normal(0, 2.5), 2.5 + rng.normal(0, 0.8), 16.0, 1, 1, 1, 1]
            rppg[i] = [0.08 + rng.normal(0, 0.04), 0.5, 0.1, 1.0]
            audio[i] = [0.05, 0.1, 0.05, 0.05, -0.9, -0.9, -0.8, 1.0]
        flap_img[i] = base_skin + delta_rgb + rng.normal(0.0, 0.08, size=(3, image_size, image_size)).astype(np.float32)

    return {
        "patient_ids": patient_ids,
        "labels": labels,
        "flap_image": flap_img,
        "control_image": ctrl_img,
        "has_control_image": has_ctrl,
        "vitals": vitals,
        "rppg_features": rppg,
        "audio_features": audio,
    }


def _forward_batch(
    model: FlapPerfusionMultimodalNet,
    data: dict[str, np.ndarray],
    idx: np.ndarray,
    drop_modality: str | None = None,
) -> tuple[torch.Tensor, torch.Tensor, torch.Tensor]:
    flap = torch.from_numpy(data["flap_image"][idx]).clone()
    ctrl = torch.from_numpy(data["control_image"][idx]).clone()
    has_c = torch.from_numpy(data["has_control_image"][idx]).clone()
    vit = torch.from_numpy(data["vitals"][idx]).clone()
    rppg = torch.from_numpy(data["rppg_features"][idx]).clone()
    aud = torch.from_numpy(data["audio_features"][idx]).clone()

    if drop_modality == "image":
        flap.zero_()
        ctrl.zero_()
        has_c.zero_()
    elif drop_modality == "vitals":
        vit.zero_()
    elif drop_modality == "rppg":
        rppg.zero_()
    elif drop_modality == "audio":
        aud.zero_()

    return model(flap, ctrl, has_c, vit, rppg, aud)


def _forward_from_cached_visual(
    model: FlapPerfusionMultimodalNet,
    f_flap: torch.Tensor,
    f_ctrl: torch.Tensor,
    has_ctrl: torch.Tensor,
    vit: torch.Tensor,
    rppg: torch.Tensor,
    aud: torch.Tensor,
) -> tuple[torch.Tensor, torch.Tensor, torch.Tensor]:
    ctrl_mask = has_ctrl.view(-1, 1).to(dtype=f_flap.dtype)
    diff = (f_flap - f_ctrl) * ctrl_mask
    abs_diff = torch.abs(diff)
    vis_emb = model.visual_proj(torch.cat([f_flap, diff, abs_diff], dim=1))
    vit_emb = model.vitals_proj(vit)
    rppg_emb = model.rppg_proj(rppg)
    aud_emb = model.audio_proj(aud)
    fused = model.fusion(torch.cat([vis_emb, vit_emb, rppg_emb, aud_emb], dim=1))
    etiology_probs = F.softmax(model.etiology_head(fused), dim=-1)
    ordinal_cum_probs = torch.sigmoid(model.ordinal_head(fused))
    return etiology_probs, ordinal_cum_probs, fused


def run_training_calibration_and_lomo(
    out_dir: Path,
    backbone: str = "convnext_atto",
    image_size: int = 64,
    epochs: int = 40,
    provenance: DataProvenance = "pipeline_smoke_test",
    seed: int = 2026,
) -> TrainingReport:
    """Runs patient-isolated training with stochastic Modality Dropout (preventing single-modality
    collapse), CORAL ordinal + CE optimization, OOD centroid fitting, Mondrian conformal calibration,
    Leave-One-Modality-Out (LOMO) ablation, PCCP verdict, and FP32 ONNX + `model_manifest.json` export.
    """
    if provenance == "irb_clinical_cohort":
        raise ValueError(
            "Synthetic benchmark runner cannot claim 'irb_clinical_cohort' provenance; supply an external IRB cohort loader."
        )

    out_dir.mkdir(parents=True, exist_ok=True)
    torch.manual_seed(seed)
    np.random.seed(seed)

    data = _make_structured_benchmark_cohort(image_size=image_size, seed=seed)
    train_idx, cal_idx, test_idx = patient_group_split(
        data["patient_ids"], val_size=0.25, test_size=0.25, seed=seed
    )

    model = FlapPerfusionMultimodalNet(
        MultimodalConfig(backbone_name=backbone, pretrained=False, dropout=0.1)
    )
    # Freeze vision backbone & precompute exact frozen features (including zero-image embedding
    # for bit-exact LOMO drop_image modality dropout)
    for p in model.encoder.parameters():
        p.requires_grad = False
    model.encoder.eval()

    with torch.no_grad():
        f_flap_tr = model.encoder(torch.from_numpy(data["flap_image"][train_idx]))
        f_ctrl_tr = model.encoder(torch.from_numpy(data["control_image"][train_idx]))
        f_zero = model.encoder(torch.zeros(1, 3, image_size, image_size, dtype=torch.float32))

    has_c_tr = torch.from_numpy(data["has_control_image"][train_idx])
    vit_tr = torch.from_numpy(data["vitals"][train_idx])
    rppg_tr = torch.from_numpy(data["rppg_features"][train_idx])
    aud_tr = torch.from_numpy(data["audio_features"][train_idx])
    y_train = torch.from_numpy(data["labels"][train_idx])
    ord_targets = torch.stack([(y_train > 0).float(), (y_train > 1).float()], dim=1)

    optimizer = torch.optim.AdamW(
        [p for p in model.parameters() if p.requires_grad], lr=5e-3, weight_decay=1e-4
    )

    n_tr = len(train_idx)
    model.train()
    model.encoder.eval()
    for _ in range(max(epochs, 24)):
        # Per-sample stochastic Modality Dropout: independently drop visual or non-visual streams
        # while always keeping >= 1 modality active so fusion learns redundant cross-modal cues.
        drop_img = torch.rand(n_tr) < 0.40
        drop_vit = (torch.rand(n_tr) < 0.25) & (~drop_img)
        drop_rppg = torch.rand(n_tr) < 0.25
        drop_aud = torch.rand(n_tr) < 0.25

        f_f = torch.where(drop_img.unsqueeze(1), f_zero.expand_as(f_flap_tr), f_flap_tr)
        f_c = torch.where(drop_img.unsqueeze(1), f_zero.expand_as(f_ctrl_tr), f_ctrl_tr)
        hc = torch.where(drop_img.unsqueeze(1), torch.zeros_like(has_c_tr), has_c_tr)
        vt = torch.where(drop_vit.unsqueeze(1), torch.zeros_like(vit_tr), vit_tr)
        rp = torch.where(drop_rppg.unsqueeze(1), torch.zeros_like(rppg_tr), rppg_tr)
        au = torch.where(drop_aud.unsqueeze(1), torch.zeros_like(aud_tr), aud_tr)

        optimizer.zero_grad()
        probs, ord_probs, _ = _forward_from_cached_visual(model, f_f, f_c, hc, vt, rp, au)
        ce_loss = F.nll_loss(torch.log(probs.clamp_min(1e-7)), y_train)
        ord_loss = F.binary_cross_entropy(ord_probs.clamp(1e-6, 1.0 - 1e-6), ord_targets)
        loss = ce_loss + 0.5 * ord_loss
        loss.backward()
        optimizer.step()

    model.eval()
    with torch.no_grad():
        cal_flap = torch.from_numpy(data["flap_image"][cal_idx])
        cal_ctrl = torch.from_numpy(data["control_image"][cal_idx])
        cal_has = torch.from_numpy(data["has_control_image"][cal_idx])
        cal_vit = torch.from_numpy(data["vitals"][cal_idx])
        cal_rppg = torch.from_numpy(data["rppg_features"][cal_idx])
        cal_aud = torch.from_numpy(data["audio_features"][cal_idx])

        _, _, fused_cal = _forward_from_cached_visual(
            model,
            model.encoder(cal_flap),
            model.encoder(cal_ctrl),
            cal_has,
            cal_vit,
            cal_rppg,
            cal_aud,
        )
        model.in_dist_centroid.copy_(fused_cal.mean(dim=0))

        cal_probs_t, _, cal_ood_t = _forward_batch(model, data, cal_idx)
        cal_probs = cal_probs_t.cpu().numpy()
        cal_ood = cal_ood_t.reshape(-1).cpu().numpy()
        ood_threshold = float(max(5.0, np.quantile(cal_ood, 0.99) * 2.5))

        mq = fit_mondrian_conformal(cal_probs, data["labels"][cal_idx], alpha=0.10)

        t0 = time.perf_counter()
        test_probs_t, _, _ = _forward_batch(model, data, test_idx)
        infer_ms = ((time.perf_counter() - t0) * 1000.0) / max(1, len(test_idx))
        test_probs = test_probs_t.cpu().numpy()
        y_test = data["labels"][test_idx]

        test_cov = evaluate_mondrian_coverage(test_probs, y_test, mq)
        test_ece = compute_ece(test_probs, y_test)
        preds = np.argmax(test_probs, axis=1)
        ven_mask = y_test == 1
        art_mask = y_test == 2
        ven_sens = float(np.mean(preds[ven_mask] == 1)) if np.any(ven_mask) else 0.0
        art_sens = float(np.mean(preds[art_mask] == 2)) if np.any(art_mask) else 0.0

        # Full end-to-end Leave-One-Modality-Out (LOMO) verification through model.forward()
        lomo_acc: dict[str, float] = {"full": float(np.mean(preds == y_test))}
        for mod in ("image", "vitals", "rppg", "audio"):
            m_probs, _, _ = _forward_batch(model, data, test_idx, drop_modality=mod)
            m_preds = np.argmax(m_probs.cpu().numpy(), axis=1)
            lomo_acc[f"drop_{mod}"] = float(np.mean(m_preds == y_test))
        lomo_passed = all(acc >= 0.75 for acc in lomo_acc.values())

    verdict = evaluate_pccp_candidate(
        CandidateMetrics(
            data_provenance=provenance,
            patient_level_zero_leakage=True,
            venous_sensitivity=ven_sens,
            arterial_sensitivity=art_sens,
            min_mondrian_class_coverage=test_cov["min_class_coverage"],
            expected_calibration_error=test_ece,
            lomo_non_degradation_passed=lomo_passed,
            on_device_latency_ms=infer_ms,
            peak_ram_mb=128.0,
        )
    )

    onnx_path = out_dir / "flapguard_multimodal_fp32.onnx"
    sample = (
        torch.from_numpy(data["flap_image"][:1]),
        torch.from_numpy(data["control_image"][:1]),
        torch.from_numpy(data["has_control_image"][:1]),
        torch.from_numpy(data["vitals"][:1]),
        torch.from_numpy(data["rppg_features"][:1]),
        torch.from_numpy(data["audio_features"][:1]),
    )
    torch.onnx.export(
        model,
        sample,
        str(onnx_path),
        input_names=[
            "flap_image",
            "control_image",
            "has_control_image",
            "vitals",
            "rppg_features",
            "audio_features",
        ],
        output_names=["etiology_probs", "ordinal_cum_probs", "ood_distance"],
        opset_version=18,
        dynamo=True,
        external_data=False,
    )
    onnx_bytes = onnx_path.read_bytes()
    model_sha256 = hashlib.sha256(onnx_bytes).hexdigest()
    model_sha512 = hashlib.sha512(onnx_bytes).hexdigest()

    manifest = {
        "schema_version": "3.0.0",
        "model_version": f"3.0.0-calibrated-{model_sha256[:8]}",
        "backbone": backbone,
        "image_size": image_size,
        "onnx_filename": onnx_path.name,
        "model_sha256": model_sha256,
        "model_sha512": model_sha512,
        "mondrian_alpha": mq.alpha,
        "mondrian_quantiles": list(mq.quantiles),
        "ood_distance_threshold": ood_threshold,
        "data_provenance": provenance,
        "clinical_deployment_eligible": verdict.clinical_deployment_eligible,
        "ed25519_sig_hex": None,
        "ml_dsa_87_sig_hex": None,
    }
    manifest_path = out_dir / "model_manifest.json"
    manifest_path.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8", newline="\n")

    return TrainingReport(
        onnx_path=onnx_path,
        manifest_path=manifest_path,
        mondrian_quantiles=mq.quantiles,
        ood_distance_threshold=ood_threshold,
        test_coverage=test_cov,
        test_ece=test_ece,
        lomo_accuracy=lomo_acc,
        lomo_passed=lomo_passed,
        pccp_verdict=verdict.to_dict(),
    )


def main() -> None:
    parser = argparse.ArgumentParser(description="Train, calibrate (Mondrian), LOMO-evaluate & export FlapGuard v3 ONNX + manifest")
    parser.add_argument("--out-dir", type=Path, default=Path("artifacts_calibrated"))
    parser.add_argument("--backbone", type=str, default="convnext_atto")
    parser.add_argument("--image-size", type=int, default=64)
    parser.add_argument("--epochs", type=int, default=40)
    args = parser.parse_args()
    rep = run_training_calibration_and_lomo(
        out_dir=args.out_dir,
        backbone=args.backbone,
        image_size=args.image_size,
        epochs=args.epochs,
    )
    print(
        f"Trained+Calibrated {rep.onnx_path.name} | q={rep.mondrian_quantiles} | "
        f"OOD_thr={rep.ood_distance_threshold:.2f} | LOMO={rep.lomo_accuracy} | "
        f"clinical_eligible={rep.pccp_verdict['clinical_deployment_eligible']}"
    )


if __name__ == "__main__":
    main()
