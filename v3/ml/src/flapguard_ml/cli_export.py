from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path
import torch

from flapguard_ml.models import FlapPerfusionMultimodalNet, MultimodalConfig


def export_fp32_with_golden_fixture(
    out_dir: Path,
    backbone: str = "convnext_atto",
    image_size: int = 128,
) -> Path:
    out_dir.mkdir(parents=True, exist_ok=True)
    onnx_path = out_dir / "flapguard_multimodal_fp32.onnx"
    fixture_path = out_dir / "parity_golden.json"
    manifest_path = out_dir / "model_manifest.json"

    torch.manual_seed(2026)
    model = FlapPerfusionMultimodalNet(
        MultimodalConfig(backbone_name=backbone, pretrained=False)
    ).eval()

    torch.manual_seed(1337)
    flap_image = torch.randn(1, 3, image_size, image_size, dtype=torch.float32)
    control_image = torch.randn(1, 3, image_size, image_size, dtype=torch.float32)
    has_control_image = torch.ones(1, 1, dtype=torch.float32)
    vitals = torch.tensor([[2.3, 78.5, 9.2, 24.0, 1.0, 1.0, 1.0, 1.0]], dtype=torch.float32)
    rppg_features = torch.tensor([[0.42, 6.5, 0.35, 1.0]], dtype=torch.float32)
    audio_features = torch.tensor([[0.1, 0.2, 0.5, 0.2, 0.0, 0.3, 0.4, 1.0]], dtype=torch.float32)

    inputs = (
        flap_image,
        control_image,
        has_control_image,
        vitals,
        rppg_features,
        audio_features,
    )
    input_names = [
        "flap_image",
        "control_image",
        "has_control_image",
        "vitals",
        "rppg_features",
        "audio_features",
    ]
    output_names = ["etiology_probs", "ordinal_cum_probs", "ood_distance"]

    with torch.no_grad():
        etiology_probs, ordinal_cum_probs, ood_distance = model(*inputs)

    torch.onnx.export(
        model,
        inputs,
        str(onnx_path),
        input_names=input_names,
        output_names=output_names,
        opset_version=18,
        dynamo=True,
        external_data=False,
    )

    onnx_bytes = onnx_path.read_bytes()
    model_sha256 = hashlib.sha256(onnx_bytes).hexdigest()
    model_sha512 = hashlib.sha512(onnx_bytes).hexdigest()
    fixture = {
        "schema_version": "3.0.0",
        "backbone": backbone,
        "image_size": image_size,
        "onnx_filename": onnx_path.name,
        "model_sha256": model_sha256,
        "model_sha512": model_sha512,
        "inputs": {
            "flap_image": flap_image.reshape(-1).tolist(),
            "control_image": control_image.reshape(-1).tolist(),
            "has_control_image": has_control_image.reshape(-1).tolist(),
            "vitals": vitals.reshape(-1).tolist(),
            "rppg_features": rppg_features.reshape(-1).tolist(),
            "audio_features": audio_features.reshape(-1).tolist(),
        },
        "expected_outputs": {
            "etiology_probs": etiology_probs.reshape(-1).tolist(),
            "ordinal_cum_probs": ordinal_cum_probs.reshape(-1).tolist(),
            "ood_distance": ood_distance.reshape(-1).tolist(),
        },
    }
    fixture_path.write_text(json.dumps(fixture), encoding="utf-8", newline="\n")

    manifest = {
        "schema_version": "3.0.0",
        "model_version": f"3.0.0-smoke-{model_sha256[:8]}",
        "backbone": backbone,
        "image_size": image_size,
        "onnx_filename": onnx_path.name,
        "model_sha256": model_sha256,
        "mondrian_alpha": 0.10,
        "mondrian_quantiles": [0.85, 0.85, 0.85],
        "ood_distance_threshold": 250.0,
        "data_provenance": "pipeline_smoke_test",
        "clinical_deployment_eligible": False,
        "ed25519_sig_hex": None,
        "ml_dsa_87_sig_hex": None,
    }
    manifest_path.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8", newline="\n")

    print(
        f"Exported {onnx_path} ({onnx_path.stat().st_size / 1048576:.2f} MB, sha256={model_sha256[:12]}) + {manifest_path.name}"
    )
    return onnx_path


def main() -> None:
    parser = argparse.ArgumentParser(description="Export FlapGuard v3 FP32 ONNX + golden parity fixture + manifest")
    parser.add_argument("--out-dir", type=Path, default=Path("artifacts"))
    parser.add_argument("--backbone", type=str, default="convnext_atto")
    parser.add_argument("--image-size", type=int, default=128)
    args = parser.parse_args()
    export_fp32_with_golden_fixture(args.out_dir, args.backbone, args.image_size)


if __name__ == "__main__":
    main()
