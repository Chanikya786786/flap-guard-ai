from dataclasses import dataclass
from functools import lru_cache
import math
from typing import Optional

import numpy as np
from sklearn.calibration import CalibratedClassifierCV
from sklearn.ensemble import HistGradientBoostingClassifier
from sklearn.metrics import accuracy_score, brier_score_loss

CLASSES = ("Normal", "Venous Compromise", "Arterial Compromise")
ALPHA_90 = 0.10


@dataclass(frozen=True)
class ConformalPrediction:
    predicted_class: str
    conformal_set: list[str]
    class_probabilities: dict[str, float]
    risk_score: float
    risk_interval_low: float
    risk_interval_high: float


@dataclass(frozen=True)
class ModelCalibrationStats:
    model_version: str
    dataset_basis: str
    calibration_n: int
    test_n: int
    nominal_coverage: float
    empirical_coverage_90: float
    mean_conformal_set_size: float
    test_accuracy: float
    test_brier_compromise: float
    conformal_q_lac: float
    conformal_q_risk: float
    regulatory_notice: str


def _generate_synthetic_dataset(n_total: int, seed: int = 202612) -> tuple[np.ndarray, np.ndarray]:
    """Generate a realistic overlapping-noise synthetic physiological dataset (NOT real clinical data).

    Features:
      0: temp_delta_c (control - flap, C)
      1: tissue_spo2_pct (%)
      2: doppler_flow_cms (cm/s)
      3: visual_delta_a (CIE-LAB redness/congestion shift vs control skin; NaN if absent)
      4: visual_delta_l (CIE-LAB lightness/pallor shift vs control skin; NaN if absent)
      5: exam_venous_score (0..1; NaN if absent)
      6: exam_arterial_score (0..1; NaN if absent)
    """
    rng = np.random.default_rng(seed)
    n0 = int(n_total * 0.50)
    n1 = int(n_total * 0.25)
    n2 = n_total - n0 - n1

    # Class 0: Normal perfusion (with realistic postoperative physiological noise)
    x0 = np.column_stack(
        [
            rng.normal(0.70, 1.05, n0).clip(-1.5, 4.0),
            rng.normal(92.5, 6.2, n0).clip(65.0, 100.0),
            rng.normal(18.8, 6.6, n0).clip(4.0, 40.0),
            rng.normal(0.0, 4.2, n0),
            rng.normal(0.0, 4.5, n0),
            rng.beta(1.4, 4.2, n0),
            rng.beta(1.4, 4.2, n0),
        ]
    )

    # Class 1: Venous compromise (overlaps borderline normal & arterial)
    x1 = np.column_stack(
        [
            rng.normal(1.80, 1.08, n1).clip(-0.8, 5.2),
            rng.normal(83.0, 8.0, n1).clip(42.0, 99.0),
            rng.normal(11.6, 5.8, n1).clip(1.0, 30.0),
            rng.normal(5.2, 4.8, n1),
            rng.normal(-4.4, 5.0, n1),
            rng.beta(3.8, 2.2, n1),
            rng.beta(1.8, 3.8, n1),
        ]
    )

    # Class 2: Arterial compromise (cooler flap, low SpO2, low Doppler, pale flap)
    x2 = np.column_stack(
        [
            rng.normal(2.35, 1.12, n2).clip(-0.4, 5.8),
            rng.normal(79.0, 8.4, n2).clip(38.0, 97.0),
            rng.normal(7.2, 5.2, n2).clip(0.0, 24.0),
            rng.normal(-4.4, 4.6, n2),
            rng.normal(4.8, 4.8, n2),
            rng.beta(1.8, 4.0, n2),
            rng.beta(3.9, 2.1, n2),
        ]
    )

    X = np.vstack([x0, x1, x2])
    y = np.concatenate([np.zeros(n0, dtype=int), np.ones(n1, dtype=int), np.full(n2, 2, dtype=int)])

    # Inject realistic clinical missingness (optional vision/exam, occasional missing 3rd modality)
    for col, drop_rate in [(0, 0.16), (1, 0.14), (2, 0.16), (3, 0.62), (4, 0.62), (5, 0.58), (6, 0.58)]:
        mask = rng.random(len(y)) < drop_rate
        X[mask, col] = np.nan

    # Guarantee at least 2 numeric modalities remain per synthetic row
    numeric_missing = np.isnan(X[:, :3]).sum(axis=1)
    for r in np.where(numeric_missing > 1)[0]:
        X[r, 1] = float(rng.normal(92.5, 5.0)) if y[r] == 0 else (float(rng.normal(83.0, 6.5)) if y[r] == 1 else float(rng.normal(79.0, 7.0)))
        X[r, 2] = float(rng.normal(18.8, 5.5)) if y[r] == 0 else (float(rng.normal(11.6, 4.8)) if y[r] == 1 else float(rng.normal(7.2, 4.2)))

    perm = rng.permutation(len(y))
    return X[perm], y[perm]


class ConformalFlapEngine:
    def __init__(self) -> None:
        X, y = _generate_synthetic_dataset(n_total=2800, seed=202612)
        X_train, y_train = X[:1800], y[:1800]
        X_cal, y_cal = X[1800:2400], y[1800:2400]
        X_test, y_test = X[2400:], y[2400:]

        base = HistGradientBoostingClassifier(
            max_depth=5,
            max_iter=120,
            learning_rate=0.06,
            l2_regularization=1.5,
            random_state=42,
        )
        self._model = CalibratedClassifierCV(base, method="sigmoid", cv=3)
        self._model.fit(X_train, y_train)

        # Deterministic Split Conformal LAC (Sadinle et al., JASA 2019) on held-out calibration split (n=600)
        cal_probs = self._model.predict_proba(X_cal)
        n_cal = len(y_cal)
        q_level = min(1.0, math.ceil((n_cal + 1) * (1.0 - ALPHA_90)) / n_cal)

        lac_scores = 1.0 - cal_probs[np.arange(n_cal), y_cal]
        self._q_lac = float(np.quantile(lac_scores, q_level, method="higher"))

        # Calibrated compromise risk residual quantile for interval width
        cal_comp_y = (y_cal != 0).astype(float)
        cal_comp_p = 1.0 - cal_probs[:, 0]
        risk_residuals = np.abs(cal_comp_y - cal_comp_p)
        self._q_risk = float(np.clip(np.quantile(risk_residuals, 0.80, method="higher"), 0.06, 0.35))

        # Transparent evaluation on held-out test split (n=400)
        test_probs = self._model.predict_proba(X_test)
        test_preds = np.argmax(test_probs, axis=1)
        covered = 0
        set_sizes: list[int] = []
        for idx, true_y in enumerate(y_test):
            pset = self._lac_prediction_set_indices(test_probs[idx])
            set_sizes.append(len(pset))
            if int(true_y) in pset:
                covered += 1

        self.stats = ModelCalibrationStats(
            model_version="v2.0-conformal-lac-alpha1",
            dataset_basis="Synthetic overlapping OMFS physiological benchmark (n_train=1800, n_cal=600, n_test=400; NOT prospective patient data)",
            calibration_n=n_cal,
            test_n=len(y_test),
            nominal_coverage=1.0 - ALPHA_90,
            empirical_coverage_90=round(covered / len(y_test), 4),
            mean_conformal_set_size=round(float(np.mean(set_sizes)), 3),
            test_accuracy=round(float(accuracy_score(y_test, test_preds)), 4),
            test_brier_compromise=round(float(brier_score_loss((y_test != 0).astype(int), 1.0 - test_probs[:, 0])), 4),
            conformal_q_lac=round(self._q_lac, 4),
            conformal_q_risk=round(self._q_risk, 4),
            regulatory_notice=(
                "Research prototype \u2014 NOT CDSCO/FDA/CE cleared. Deterministic split-conformal LAC guarantees >=90% "
                "marginal coverage under exchangeability and does not substitute for prospective clinical validation or bedside judgment."
            ),
        )

    def _lac_prediction_set_indices(self, probs: np.ndarray) -> list[int]:
        """Deterministic LAC set: include all classes with p(c|x) >= 1 - q_lac, sorted by probability."""
        threshold = 1.0 - self._q_lac
        pset = [i for i, p in enumerate(probs) if float(p) >= threshold]
        if not pset:
            pset = [int(np.argmax(probs))]
        pset.sort(key=lambda i: float(probs[i]), reverse=True)
        return pset

    def predict(
        self,
        *,
        temp_delta_c: Optional[float],
        tissue_spo2_pct: Optional[float],
        doppler_flow_cms: Optional[float],
        visual_delta_a: Optional[float] = None,
        visual_delta_l: Optional[float] = None,
        exam_venous_score: Optional[float] = None,
        exam_arterial_score: Optional[float] = None,
    ) -> ConformalPrediction:
        row = np.array(
            [
                [
                    np.nan if temp_delta_c is None else float(temp_delta_c),
                    np.nan if tissue_spo2_pct is None else float(tissue_spo2_pct),
                    np.nan if doppler_flow_cms is None else float(doppler_flow_cms),
                    np.nan if visual_delta_a is None else float(visual_delta_a),
                    np.nan if visual_delta_l is None else float(visual_delta_l),
                    np.nan if exam_venous_score is None else float(exam_venous_score),
                    np.nan if exam_arterial_score is None else float(exam_arterial_score),
                ]
            ],
            dtype=float,
        )
        probs = self._model.predict_proba(row)[0]
        pset_indices = self._lac_prediction_set_indices(probs)
        top_idx = int(np.argmax(probs))

        raw_risk = float(np.clip(1.0 - float(probs[0]), 0.02, 0.98))
        present_numeric = sum(1 for v in (temp_delta_c, tissue_spo2_pct, doppler_flow_cms) if v is not None)
        missing_penalty = 0.0 if present_numeric >= 3 else 0.06
        half_width = max(0.05, self._q_risk + missing_penalty)
        low = round(max(0.01, min(raw_risk - 0.01, raw_risk - half_width)), 3)
        high = round(min(0.99, max(raw_risk + 0.01, raw_risk + half_width)), 3)

        return ConformalPrediction(
            predicted_class=CLASSES[top_idx],
            conformal_set=[CLASSES[i] for i in pset_indices],
            class_probabilities={CLASSES[i]: round(float(probs[i]), 4) for i in range(len(CLASSES))},
            risk_score=round(raw_risk, 3),
            risk_interval_low=low,
            risk_interval_high=high,
        )


@lru_cache(maxsize=1)
def get_conformal_engine() -> ConformalFlapEngine:
    return ConformalFlapEngine()
