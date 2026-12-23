from __future__ import annotations

from dataclasses import dataclass
from pathlib import Path
import time
import numpy as np
import onnxruntime as ort
from onnxruntime.quantization import QuantType, quantize_dynamic
from onnxruntime.quantization.shape_inference import quant_pre_process
import torch

from flapguard_ml.models import FlapPerfusionMultimodalNet


@dataclass(frozen=True)
class OnnxExportReport:
    fp32_path: Path
    int8_path: Path
    fp32_max_abs_diff: float
    int8_max_abs_diff: float
    fp32_median_ms: float
    int8_median_ms: float
    fp32_size_mb: float
    int8_size_mb: float


def export_and_verify_multimodal_onnx(
    model: FlapPerfusionMultimodalNet,
    out_dir: Path,
    image_size: int = 224,
    bench_runs: int = 5,
) -> OnnxExportReport:
    """Exports model to ONNX FP32 + INT8, verifies parity against PyTorch & times CPU inference."""
    out_dir.mkdir(parents=True, exist_ok=True)
    fp32_path = out_dir / "flapguard_multimodal_fp32.onnx"
    int8_path = out_dir / "flapguard_multimodal_int8.onnx"

    model.eval()
    torch.manual_seed(0)
    sample_inputs = (
        torch.randn(1, 3, image_size, image_size),
        torch.randn(1, 3, image_size, image_size),
        torch.ones(1, 1),
        torch.randn(1, model.cfg.vitals_dim),
        torch.randn(1, model.cfg.rppg_dim),
        torch.randn(1, model.cfg.audio_dim),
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
        pt_out = [t.cpu().numpy() for t in model(*sample_inputs)]

    torch.onnx.export(
        model,
        sample_inputs,
        str(fp32_path),
        input_names=input_names,
        output_names=output_names,
        opset_version=18,
        dynamo=True,
        external_data=False,
    )

    prep_path = out_dir / "flapguard_multimodal_prep.onnx"
    quant_pre_process(
        input_model=str(fp32_path),
        output_model_path=str(prep_path),
        skip_symbolic_shape=True,
    )
    try:
        quantize_dynamic(
            model_input=str(prep_path),
            model_output=str(int8_path),
            op_types_to_quantize=["MatMul", "Gemm"],
            weight_type=QuantType.QInt8,
        )
    finally:
        if prep_path.exists():
            prep_path.unlink()

    ort_feed = {name: t.cpu().numpy() for name, t in zip(input_names, sample_inputs)}

    def _run_and_time(path: Path) -> tuple[list[np.ndarray], float]:
        sess = ort.InferenceSession(str(path), providers=["CPUExecutionProvider"])
        out = sess.run(output_names, ort_feed)
        times_ms: list[float] = []
        for _ in range(bench_runs):
            t0 = time.perf_counter()
            sess.run(output_names, ort_feed)
            times_ms.append((time.perf_counter() - t0) * 1000.0)
        return out, float(np.median(times_ms))

    fp32_out, fp32_ms = _run_and_time(fp32_path)
    int8_out, int8_ms = _run_and_time(int8_path)

    fp32_diff = max(float(np.max(np.abs(a - b))) for a, b in zip(pt_out, fp32_out))
    int8_diff = max(float(np.max(np.abs(a - b))) for a, b in zip(pt_out, int8_out))

    return OnnxExportReport(
        fp32_path=fp32_path,
        int8_path=int8_path,
        fp32_max_abs_diff=fp32_diff,
        int8_max_abs_diff=int8_diff,
        fp32_median_ms=fp32_ms,
        int8_median_ms=int8_ms,
        fp32_size_mb=fp32_path.stat().st_size / (1024.0 * 1024.0),
        int8_size_mb=int8_path.stat().st_size / (1024.0 * 1024.0),
    )
