import base64
from dataclasses import dataclass
from io import BytesIO
from typing import Optional

import numpy as np
from PIL import Image, UnidentifiedImageError

MAX_IMAGE_BYTES = 6 * 1024 * 1024
MIN_DIM_PX = 240
MIN_LAPLACIAN_VAR = 25.0
MAX_GLARE_PCT = 12.0
MAX_UNDEREXPOSED_PCT = 35.0


@dataclass(frozen=True)
class VisionGateResult:
    quality_passed: bool
    quality_issues: list[str]
    width: int
    height: int
    blur_score: float
    glare_pct: float
    underexposed_pct: float
    control_skin_used: bool
    flap_lab: Optional[dict[str, float]]
    control_lab: Optional[dict[str, float]]
    delta_l: Optional[float]
    delta_a: Optional[float]
    delta_b: Optional[float]
    delta_e_76: Optional[float]
    congestion_index: Optional[float]
    pallor_index: Optional[float]
    advisory: str


def _decode_image(image_b64: str) -> Image.Image:
    raw = image_b64.strip()
    if "," in raw and raw.lower().startswith("data:"):
        raw = raw.split(",", 1)[1]
    try:
        blob = base64.b64decode(raw, validate=True)
    except Exception as exc:
        raise ValueError("Invalid base64 image encoding.") from exc
    if len(blob) == 0 or len(blob) > MAX_IMAGE_BYTES:
        raise ValueError("Image payload must be between 1 byte and 6 MB.")
    try:
        img = Image.open(BytesIO(blob))
        img.load()
        return img.convert("RGB")
    except (UnidentifiedImageError, OSError) as exc:
        raise ValueError("Uploaded bytes are not a valid raster image.") from exc


def _crop_normalized_roi(rgb: np.ndarray, roi: tuple[float, float, float, float]) -> np.ndarray:
    h, w, _ = rgb.shape
    x, y, rw, rh = roi
    x0 = max(0, min(w - 1, int(round(x * w))))
    y0 = max(0, min(h - 1, int(round(y * h))))
    x1 = max(x0 + 1, min(w, int(round((x + rw) * w))))
    y1 = max(y0 + 1, min(h, int(round((y + rh) * h))))
    return rgb[y0:y1, x0:x1, :]


def _laplacian_variance(rgb_crop: np.ndarray) -> float:
    # Rec. 709 luma
    gray = 0.2126 * rgb_crop[:, :, 0] + 0.7152 * rgb_crop[:, :, 1] + 0.0722 * rgb_crop[:, :, 2]
    if gray.shape[0] < 3 or gray.shape[1] < 3:
        return 0.0
    lap = (
        gray[:-2, 1:-1]
        + gray[2:, 1:-1]
        + gray[1:-1, :-2]
        + gray[1:-1, 2:]
        - 4.0 * gray[1:-1, 1:-1]
    )
    return float(np.var(lap))


def _srgb_crop_to_mean_lab_d65(rgb_crop: np.ndarray) -> tuple[float, float, float]:
    """IEC 61966-2-1 sRGB -> linear RGB -> CIE XYZ (D65) -> CIE-LAB."""
    srgb = rgb_crop.astype(np.float64) / 255.0
    linear = np.where(srgb <= 0.04045, srgb / 12.92, ((srgb + 0.055) / 1.055) ** 2.4)

    r = linear[:, :, 0]
    g = linear[:, :, 1]
    b = linear[:, :, 2]

    # Standard D65 sRGB->XYZ matrix
    x = (0.4124564 * r + 0.3575761 * g + 0.1804375 * b) / 0.95047
    y = (0.2126729 * r + 0.7151522 * g + 0.0721750 * b) / 1.00000
    z = (0.0193339 * r + 0.1191920 * g + 0.9503041 * b) / 1.08883

    eps = 216.0 / 24389.0
    kappa = 24389.0 / 27.0

    def _f(t: np.ndarray) -> np.ndarray:
        return np.where(t > eps, np.cbrt(t), (kappa * t + 16.0) / 116.0)

    fx, fy, fz = _f(x), _f(y), _f(z)
    l_star = 116.0 * fy - 16.0
    a_star = 500.0 * (fx - fy)
    b_star = 200.0 * (fy - fz)
    return float(np.mean(l_star)), float(np.mean(a_star)), float(np.mean(b_star))


def analyze_flap_image(
    *,
    flap_image_b64: str,
    flap_roi: tuple[float, float, float, float] = (0.325, 0.325, 0.35, 0.35),
    control_image_b64: Optional[str] = None,
    control_roi: tuple[float, float, float, float] = (0.325, 0.325, 0.35, 0.35),
) -> VisionGateResult:
    img = _decode_image(flap_image_b64)
    w, h = img.size
    rgb = np.asarray(img, dtype=np.uint8)
    crop = _crop_normalized_roi(rgb, flap_roi)

    issues: list[str] = []
    if w < MIN_DIM_PX or h < MIN_DIM_PX:
        issues.append(f"Low resolution ({w}x{h}px; minimum {MIN_DIM_PX}x{MIN_DIM_PX}px required)")

    blur_score = round(_laplacian_variance(crop), 2)
    if blur_score < MIN_LAPLACIAN_VAR:
        issues.append(f"Image too blurry for tissue color grading (sharpness {blur_score:.1f} < {MIN_LAPLACIAN_VAR:.0f})")

    glare_mask = (crop[:, :, 0] >= 248) & (crop[:, :, 1] >= 248) & (crop[:, :, 2] >= 248)
    glare_pct = round(float(np.mean(glare_mask) * 100.0), 2)
    if glare_pct > MAX_GLARE_PCT:
        issues.append(f"Specular flash glare detected ({glare_pct:.1f}% clipped white pixels > {MAX_GLARE_PCT:.0f}%)")

    luma = 0.2126 * crop[:, :, 0] + 0.7152 * crop[:, :, 1] + 0.0722 * crop[:, :, 2]
    underexposed_pct = round(float(np.mean(luma < 18.0) * 100.0), 2)
    if underexposed_pct > MAX_UNDEREXPOSED_PCT:
        issues.append(f"Frame severely underexposed ({underexposed_pct:.1f}% dark pixels > {MAX_UNDEREXPOSED_PCT:.0f}%)")

    if issues:
        return VisionGateResult(
            quality_passed=False,
            quality_issues=issues,
            width=w,
            height=h,
            blur_score=blur_score,
            glare_pct=glare_pct,
            underexposed_pct=underexposed_pct,
            control_skin_used=False,
            flap_lab=None,
            control_lab=None,
            delta_l=None,
            delta_a=None,
            delta_b=None,
            delta_e_76=None,
            congestion_index=None,
            pallor_index=None,
            advisory="Retake flap photograph under even indirect lighting inside the guide reticle before scoring.",
        )

    fl, fa, fb = _srgb_crop_to_mean_lab_d65(crop)
    flap_lab = {"L": round(fl, 2), "a": round(fa, 2), "b": round(fb, 2)}

    control_lab: Optional[dict[str, float]] = None
    control_used = False
    if control_image_b64:
        c_img = _decode_image(control_image_b64)
        c_rgb = np.asarray(c_img, dtype=np.uint8)
        c_crop = _crop_normalized_roi(c_rgb, control_roi)
        cl, ca, cb = _srgb_crop_to_mean_lab_d65(c_crop)
        control_lab = {"L": round(cl, 2), "a": round(ca, 2), "b": round(cb, 2)}
        control_used = True
        dl = round(fl - cl, 2)
        da = round(fa - ca, 2)
        db = round(fb - cb, 2)
        de = round(float(np.sqrt(dl**2 + da**2 + db**2)), 2)
    else:
        # Without paired control skin, report deltas vs neutral skin anchor and emit explicit bias advisory
        dl = round(fl - 62.0, 2)
        da = round(fa - 12.0, 2)
        db = round(fb - 14.0, 2)
        de = round(float(np.sqrt(dl**2 + da**2 + db**2)), 2)

    # Venous congestion shifts toward darker (-L*) and red/violaceous (+a*, -b*)
    congestion_index = round(float(np.clip((max(0.0, da) * 4.5) + (max(0.0, -dl) * 3.5) + (max(0.0, -db) * 2.0), 0.0, 100.0)), 1)
    # Arterial pallor shifts toward lighter (+L*) and desaturated (-a*)
    pallor_index = round(float(np.clip((max(0.0, -da) * 5.0) + (max(0.0, dl) * 3.5), 0.0, 100.0)), 1)

    advisory = (
        "Control skin calibration applied (ambient light & skin-tone offset reduced). Confirm clinically at bedside."
        if control_used
        else "No adjacent normal-skin reference provided; add a control-skin photo to cancel room lighting and skin-tone bias."
    )

    return VisionGateResult(
        quality_passed=True,
        quality_issues=[],
        width=w,
        height=h,
        blur_score=blur_score,
        glare_pct=glare_pct,
        underexposed_pct=underexposed_pct,
        control_skin_used=control_used,
        flap_lab=flap_lab,
        control_lab=control_lab,
        delta_l=dl,
        delta_a=da,
        delta_b=db,
        delta_e_76=de,
        congestion_index=congestion_index,
        pallor_index=pallor_index,
        advisory=advisory,
    )
