from __future__ import annotations

from dataclasses import dataclass
import timm
import torch
import torch.nn as nn
import torch.nn.functional as F

# Recommended backbones:
# - Research SOTA: "convnext_tiny.dinov3_lvd1689m" (27.8M params, DINOv3 license)
# - Commercial Apache-2.0 swap: "convnext_tiny.fb_in22k_ft_in1k"
DEFAULT_VISION_BACKBONE = "convnext_tiny.dinov3_lvd1689m"
APACHE_VISION_BACKBONE = "convnext_tiny.fb_in22k_ft_in1k"


@dataclass(frozen=True)
class MultimodalConfig:
    backbone_name: str = DEFAULT_VISION_BACKBONE
    pretrained: bool = False
    vitals_dim: int = 8  # [temp_delta, spo2, doppler, hours_post_op, 4x availability masks]
    rppg_dim: int = 4    # [coherence, snr_db, pulse_amp_ratio, has_rppg]
    audio_dim: int = 8   # [7x Doppler morphology summary/CNN embedding + has_audio]
    fusion_dim: int = 128
    dropout: float = 0.2


class CoralOrdinalHead(nn.Module):
    """Rank-consistent ordinal head: Normal (0) < Suspicious (1) < Compromised (2).

    Enforces strictly monotonic cumulative thresholds via positive softplus gaps
    so P(y > 0) >= P(y > 1) holds algebraically for every input.
    """

    def __init__(self, in_features: int, num_ranks: int = 3) -> None:
        super().__init__()
        if num_ranks < 2:
            raise ValueError("num_ranks must be >= 2")
        self.num_thresholds = num_ranks - 1
        self.proj = nn.Linear(in_features, 1, bias=False)
        self.base_bias = nn.Parameter(torch.zeros(1))
        self.raw_gaps = nn.Parameter(torch.zeros(num_ranks - 2))

    def forward(self, x: torch.Tensor) -> torch.Tensor:
        score = self.proj(x)  # (B, 1)
        if self.raw_gaps.numel() == 0:
            biases = self.base_bias
            expanded = score
        else:
            gaps = F.softplus(self.raw_gaps) + 1e-4
            offsets = torch.cumsum(gaps, dim=0)
            biases = torch.cat([self.base_bias, self.base_bias - offsets], dim=0)
            expanded = torch.cat([score] * self.num_thresholds, dim=-1)
        return expanded + biases.unsqueeze(0)  # (B, num_ranks - 1) cumulative logits


class FlapPerfusionMultimodalNet(nn.Module):
    """Siamese visual + rPPG + Doppler audio + longitudinal vitals fusion network.

    Designed for clean static ONNX export (zero data-dependent Python control flow)
    and contract parity with `v3/contracts/wit/flapguard.wit` (`inference-port`).
    """

    def __init__(self, cfg: MultimodalConfig | None = None) -> None:
        super().__init__()
        self.cfg = cfg or MultimodalConfig()
        self.encoder = timm.create_model(
            self.cfg.backbone_name,
            pretrained=self.cfg.pretrained,
            num_classes=0,
        )
        vis_dim = int(self.encoder.num_features)

        self.visual_proj = nn.Sequential(
            nn.LayerNorm(vis_dim * 3),
            nn.Linear(vis_dim * 3, self.cfg.fusion_dim),
            nn.GELU(),
            nn.Dropout(self.cfg.dropout),
        )
        self.vitals_proj = nn.Sequential(
            nn.Linear(self.cfg.vitals_dim, 32),
            nn.LayerNorm(32),
            nn.GELU(),
        )
        self.rppg_proj = nn.Sequential(
            nn.Linear(self.cfg.rppg_dim, 16),
            nn.LayerNorm(16),
            nn.GELU(),
        )
        self.audio_proj = nn.Sequential(
            nn.Linear(self.cfg.audio_dim, 24),
            nn.LayerNorm(24),
            nn.GELU(),
        )

        total_dim = self.cfg.fusion_dim + 32 + 16 + 24
        self.fusion = nn.Sequential(
            nn.LayerNorm(total_dim),
            nn.Linear(total_dim, self.cfg.fusion_dim),
            nn.GELU(),
            nn.Dropout(self.cfg.dropout),
        )
        # 3-class etiology probabilities: [Normal, VenousCompromise, ArterialCompromise]
        self.etiology_head = nn.Linear(self.cfg.fusion_dim, 3)
        # Cumulative ordinal compromise logits: [P(y > Normal), P(y > Suspicious)]
        self.ordinal_head = CoralOrdinalHead(self.cfg.fusion_dim, num_ranks=3)
        # Reference centroid buffer updated during calibration for L2 OOD distance
        self.register_buffer("in_dist_centroid", torch.zeros(self.cfg.fusion_dim))

    def forward(
        self,
        flap_image: torch.Tensor,
        control_image: torch.Tensor,
        has_control_image: torch.Tensor,
        vitals: torch.Tensor,
        rppg_features: torch.Tensor,
        audio_features: torch.Tensor,
    ) -> tuple[torch.Tensor, torch.Tensor, torch.Tensor]:
        """Returns `(etiology_probs [B,3], ordinal_cum_probs [B,2], ood_distance [B,1])`."""
        f_flap = self.encoder(flap_image)
        f_ctrl = self.encoder(control_image)
        ctrl_mask = has_control_image.view(-1, 1).to(dtype=f_flap.dtype)
        # Cancel patient skin tone & ambient lighting when control skin is provided
        diff = (f_flap - f_ctrl) * ctrl_mask
        abs_diff = torch.abs(diff)
        vis_emb = self.visual_proj(torch.cat([f_flap, diff, abs_diff], dim=1))

        vit_emb = self.vitals_proj(vitals)
        rppg_emb = self.rppg_proj(rppg_features)
        aud_emb = self.audio_proj(audio_features)

        fused = self.fusion(torch.cat([vis_emb, vit_emb, rppg_emb, aud_emb], dim=1))
        etiology_probs = F.softmax(self.etiology_head(fused), dim=-1)
        ordinal_cum_probs = torch.sigmoid(self.ordinal_head(fused))
        ood_distance = torch.linalg.vector_norm(
            fused - self.in_dist_centroid.unsqueeze(0), ord=2, dim=-1, keepdim=True
        )
        return etiology_probs, ordinal_cum_probs, ood_distance


class FlapSegmentationFPN(nn.Module):
    """Multi-scale Feature Pyramid segmentation head over timm backbone.

    Outputs 3-class pixel logits: 0=background, 1=flap_island, 2=reference_skin.
    """

    def __init__(
        self,
        backbone_name: str = DEFAULT_VISION_BACKBONE,
        pretrained: bool = False,
        fpn_dim: int = 64,
        num_classes: int = 3,
    ) -> None:
        super().__init__()
        self.encoder = timm.create_model(
            backbone_name,
            pretrained=pretrained,
            features_only=True,
        )
        channels = list(self.encoder.feature_info.channels())
        self.laterals = nn.ModuleList(
            [nn.Conv2d(ch, fpn_dim, kernel_size=1) for ch in channels]
        )
        self.head = nn.Sequential(
            nn.Conv2d(fpn_dim, fpn_dim, kernel_size=3, padding=1, bias=False),
            nn.BatchNorm2d(fpn_dim),
            nn.GELU(),
            nn.Conv2d(fpn_dim, num_classes, kernel_size=1),
        )

    def forward(self, image: torch.Tensor) -> torch.Tensor:
        feats = self.encoder(image)
        p = self.laterals[-1](feats[-1])
        for feat, lateral in zip(reversed(feats[:-1]), reversed(self.laterals[:-1])):
            up = F.interpolate(p, size=feat.shape[-2:], mode="bilinear", align_corners=False)
            p = lateral(feat) + up
        logits = self.head(p)
        return F.interpolate(logits, size=image.shape[-2:], mode="bilinear", align_corners=False)
