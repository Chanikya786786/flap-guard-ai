from __future__ import annotations

from dataclasses import dataclass
import math
import numpy as np
from sklearn.model_selection import GroupShuffleSplit


def patient_group_split(
    patient_ids: np.ndarray,
    val_size: float = 0.2,
    test_size: float = 0.2,
    seed: int = 42,
) -> tuple[np.ndarray, np.ndarray, np.ndarray]:
    """Splits sample indices strictly by `patient_id` with zero leakage assertions."""
    patient_ids = np.asarray(patient_ids)
    n = len(patient_ids)
    unique_patients = np.unique(patient_ids)
    if len(unique_patients) < 6:
        raise ValueError(f"Need at least 6 unique patients for 3-way split, got {len(unique_patients)}")

    idx = np.arange(n)
    gss_test = GroupShuffleSplit(n_splits=1, test_size=test_size, random_state=seed)
    train_val_rel, test_idx = next(gss_test.split(idx, groups=patient_ids))

    rel_val_ratio = val_size / (1.0 - test_size)
    gss_val = GroupShuffleSplit(n_splits=1, test_size=rel_val_ratio, random_state=seed + 1)
    tr_sub, cal_sub = next(
        gss_val.split(train_val_rel, groups=patient_ids[train_val_rel])
    )
    train_idx = train_val_rel[tr_sub]
    cal_idx = train_val_rel[cal_sub]

    assert_zero_patient_leakage(patient_ids, train_idx, cal_idx, test_idx)
    return train_idx, cal_idx, test_idx


def assert_zero_patient_leakage(
    patient_ids: np.ndarray,
    train_idx: np.ndarray,
    cal_idx: np.ndarray,
    test_idx: np.ndarray,
) -> None:
    p_train = set(np.asarray(patient_ids)[train_idx].tolist())
    p_cal = set(np.asarray(patient_ids)[cal_idx].tolist())
    p_test = set(np.asarray(patient_ids)[test_idx].tolist())
    if not p_train.isdisjoint(p_cal) or not p_train.isdisjoint(p_test) or not p_cal.isdisjoint(p_test):
        raise ValueError("Patient leakage detected across train/calibration/test splits!")


@dataclass(frozen=True)
class MondrianQuantiles:
    alpha: float
    quantiles: tuple[float, float, float]
    class_counts: tuple[int, int, int]


def fit_mondrian_conformal(
    probs: np.ndarray,
    labels: np.ndarray,
    alpha: float = 0.10,
) -> MondrianQuantiles:
    """Fits finite-sample class-conditional (Mondrian) nonconformity quantiles.

    Matches `flapguard_core::build_mondrian_set`: class k is included iff
    `(1.0 - probs[k]) <= quantiles[k]`.
    """
    probs = np.asarray(probs, dtype=np.float64)
    labels = np.asarray(labels, dtype=np.int64)
    if probs.ndim != 2 or probs.shape[1] != 3:
        raise ValueError("Expected probs shape (N, 3)")
    if not (0.0 < alpha < 0.5):
        raise ValueError("alpha must lie in (0, 0.5)")

    qs: list[float] = []
    counts: list[int] = []
    for k in range(3):
        cls_probs = probs[labels == k, k]
        nk = int(cls_probs.shape[0])
        if nk == 0:
            raise ValueError(f"Calibration set missing class {k}; cannot guarantee Mondrian coverage")
        scores = np.sort(1.0 - cls_probs)
        level = min(1.0, math.ceil((1.0 - alpha) * (nk + 1)) / nk)
        rank_idx = min(nk - 1, max(0, math.ceil(level * nk) - 1))
        qs.append(float(np.clip(scores[rank_idx], 0.0, 1.0)))
        counts.append(nk)

    return MondrianQuantiles(
        alpha=alpha,
        quantiles=(qs[0], qs[1], qs[2]),
        class_counts=(counts[0], counts[1], counts[2]),
    )


def evaluate_mondrian_coverage(
    probs: np.ndarray,
    labels: np.ndarray,
    mq: MondrianQuantiles,
) -> dict[str, float]:
    probs = np.asarray(probs, dtype=np.float64)
    labels = np.asarray(labels, dtype=np.int64)
    q = np.asarray(mq.quantiles, dtype=np.float64)
    included = (1.0 - probs) <= q[None, :]
    hit = included[np.arange(len(labels)), labels]

    out = {"overall_coverage": float(np.mean(hit))}
    names = ("normal", "venous", "arterial")
    for k, name in enumerate(names):
        mask = labels == k
        out[f"{name}_coverage"] = float(np.mean(hit[mask])) if np.any(mask) else 0.0
    out["min_class_coverage"] = min(out[f"{n}_coverage"] for n in names)
    return out


def compute_ece(probs: np.ndarray, labels: np.ndarray, n_bins: int = 10) -> float:
    probs = np.asarray(probs, dtype=np.float64)
    labels = np.asarray(labels, dtype=np.int64)
    conf = np.max(probs, axis=1)
    preds = np.argmax(probs, axis=1)
    acc = (preds == labels).astype(np.float64)
    bins = np.linspace(0.0, 1.0, n_bins + 1)
    ece = 0.0
    n = len(labels)
    for b in range(n_bins):
        lo, hi = bins[b], bins[b + 1]
        in_bin = (conf >= lo) & (conf <= hi if b == n_bins - 1 else conf < hi)
        if np.any(in_bin):
            ece += (np.sum(in_bin) / n) * abs(float(np.mean(acc[in_bin])) - float(np.mean(conf[in_bin])))
    return float(ece)
