from __future__ import annotations

from dataclasses import asdict, dataclass
import json
from pathlib import Path
from typing import Literal

DataProvenance = Literal["irb_clinical_cohort", "public_proxy_benchmark", "pipeline_smoke_test"]


@dataclass(frozen=True)
class CandidateMetrics:
    data_provenance: DataProvenance
    patient_level_zero_leakage: bool
    venous_sensitivity: float
    arterial_sensitivity: float
    min_mondrian_class_coverage: float
    expected_calibration_error: float
    lomo_non_degradation_passed: bool
    on_device_latency_ms: float
    peak_ram_mb: float


@dataclass(frozen=True)
class PccpVerdict:
    technical_gates_passed: bool
    clinical_deployment_eligible: bool
    failed_reasons: tuple[str, ...]
    data_provenance: DataProvenance

    def to_dict(self) -> dict[str, object]:
        return asdict(self)


def load_pccp_policy(policy_path: Path | None = None) -> dict:
    if policy_path is None:
        policy_path = Path(__file__).resolve().parents[3] / "governance" / "pccp_gates.json"
    return json.loads(policy_path.read_text(encoding="utf-8"))


def evaluate_pccp_candidate(
    metrics: CandidateMetrics,
    policy_path: Path | None = None,
) -> PccpVerdict:
    policy = load_pccp_policy(policy_path)
    cg = policy["gates"]["clinical_replay"]
    eg = policy["gates"]["edge_budget"]

    reasons: list[str] = []
    if cg["patient_level_split_zero_leakage"] and not metrics.patient_level_zero_leakage:
        reasons.append("Patient-level zero-leakage check failed")
    if metrics.venous_sensitivity < cg["min_venous_compromise_sensitivity"]:
        reasons.append(
            f"Venous sensitivity {metrics.venous_sensitivity:.3f} < {cg['min_venous_compromise_sensitivity']}"
        )
    if metrics.arterial_sensitivity < cg["min_arterial_compromise_sensitivity"]:
        reasons.append(
            f"Arterial sensitivity {metrics.arterial_sensitivity:.3f} < {cg['min_arterial_compromise_sensitivity']}"
        )
    if metrics.min_mondrian_class_coverage < cg["min_mondrian_class_coverage"]:
        reasons.append(
            f"Mondrian min class coverage {metrics.min_mondrian_class_coverage:.3f} < {cg['min_mondrian_class_coverage']}"
        )
    if metrics.expected_calibration_error > cg["max_expected_calibration_error"]:
        reasons.append(
            f"ECE {metrics.expected_calibration_error:.4f} > {cg['max_expected_calibration_error']}"
        )
    if cg["require_lomo_missing_modality_non_degradation"] and not metrics.lomo_non_degradation_passed:
        reasons.append("LOMO missing-modality stability check failed")
    if metrics.on_device_latency_ms > eg["max_on_device_inference_ms"]:
        reasons.append(
            f"Edge latency {metrics.on_device_latency_ms:.1f}ms > {eg['max_on_device_inference_ms']}ms"
        )
    if metrics.peak_ram_mb > eg["max_peak_ram_mb"]:
        reasons.append(f"Peak RAM {metrics.peak_ram_mb:.1f}MB > {eg['max_peak_ram_mb']}MB")

    technical_ok = len(reasons) == 0
    if metrics.data_provenance != "irb_clinical_cohort":
        reasons.append(
            f"Data provenance is '{metrics.data_provenance}'; clinical promotion strictly requires 'irb_clinical_cohort'"
        )

    return PccpVerdict(
        technical_gates_passed=technical_ok,
        clinical_deployment_eligible=technical_ok and metrics.data_provenance == "irb_clinical_cohort",
        failed_reasons=tuple(reasons),
        data_provenance=metrics.data_provenance,
    )
