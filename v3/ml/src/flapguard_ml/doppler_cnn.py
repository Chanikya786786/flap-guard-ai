from __future__ import annotations

from dataclasses import dataclass
from pathlib import Path
import numpy as np
import onnxruntime as ort
import torch
import torch.nn as nn
import torch.nn.functional as F

DOPPLER_MORPHOLOGY_CLASSES: tuple[str, ...] = (
    "Triphasic",
    "Biphasic",
    "Monophasic",
    "VenousOnly",
    "Absent",
)


class _DepthwiseSeparableBlock(nn.Module):
    def __init__(self, in_ch: int, out_ch: int, stride: int = 2) -> None:
        super().__init__()
        self.block = nn.Sequential(
            nn.Conv2d(in_ch, in_ch, kernel_size=3, stride=stride, padding=1, groups=in_ch, bias=False),
            nn.BatchNorm2d(in_ch),
            nn.GELU(),
            nn.Conv2d(in_ch, out_ch, kernel_size=1, bias=False),
            nn.BatchNorm2d(out_ch),
            nn.GELU(),
        )

    def forward(self, x: torch.Tensor) -> torch.Tensor:
        return self.block(x)


class DopplerAudioCNN(nn.Module):
    """Lightweight 2D CNN over `(B, 1, 64, T)` acoustic Doppler Log-Mel spectrograms.

    Outputs:
    - `morphology_probs`: `(B, 5)` over `[Triphasic, Biphasic, Monophasic, VenousOnly, Absent]`
    - `audio_features`: `(B, 8)` embedding `[7 learned features, has_audio=1.0]` compatible
      directly with `FlapPerfusionMultimodalNet`.
    """

    def __init__(self) -> None:
        super().__init__()
        self.stem = nn.Sequential(
            nn.Conv2d(1, 16, kernel_size=3, stride=2, padding=1, bias=False),
            nn.BatchNorm2d(16),
            nn.GELU(),
        )
        self.stages = nn.Sequential(
            _DepthwiseSeparableBlock(16, 32, stride=2),
            _DepthwiseSeparableBlock(32, 64, stride=2),
            _DepthwiseSeparableBlock(64, 64, stride=2),
        )
        self.embed_head = nn.Linear(64, 7)
        self.cls_head = nn.Linear(64, len(DOPPLER_MORPHOLOGY_CLASSES))

    def forward(self, log_mel: torch.Tensor) -> tuple[torch.Tensor, torch.Tensor]:
        feat = self.stages(self.stem(log_mel))
        pooled = feat.mean(dim=(-2, -1))
        morphology_probs = F.softmax(self.cls_head(pooled), dim=-1)
        emb7 = torch.tanh(self.embed_head(pooled))
        ones = torch.ones((pooled.shape[0], 1), dtype=pooled.dtype, device=pooled.device)
        audio_features = torch.cat([emb7, ones], dim=-1)
        return morphology_probs, audio_features


@dataclass(frozen=True)
class DopplerOnnxReport:
    fp32_path: Path
    max_abs_diff: float
    size_mb: float


def export_and_verify_doppler_onnx(
    model: DopplerAudioCNN,
    out_dir: Path,
    n_frames: int = 128,
) -> DopplerOnnxReport:
    out_dir.mkdir(parents=True, exist_ok=True)
    fp32_path = out_dir / "flapguard_doppler_cnn_fp32.onnx"
    model.eval()
    torch.manual_seed(11)
    sample = torch.randn(1, 1, 64, n_frames, dtype=torch.float32)

    with torch.no_grad():
        pt_out = [t.cpu().numpy() for t in model(sample)]

    torch.onnx.export(
        model,
        (sample,),
        str(fp32_path),
        input_names=["log_mel"],
        output_names=["morphology_probs", "audio_features"],
        opset_version=18,
        dynamo=True,
        external_data=False,
    )

    sess = ort.InferenceSession(str(fp32_path), providers=["CPUExecutionProvider"])
    ort_out = sess.run(["morphology_probs", "audio_features"], {"log_mel": sample.numpy()})
    max_diff = max(float(np.max(np.abs(a - b))) for a, b in zip(pt_out, ort_out))
    return DopplerOnnxReport(
        fp32_path=fp32_path,
        max_abs_diff=max_diff,
        size_mb=fp32_path.stat().st_size / (1024.0 * 1024.0),
    )
