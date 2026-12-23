from __future__ import annotations

from dataclasses import dataclass


@dataclass(frozen=True)
class DatasetRecord:
    key: str
    modality: str
    url: str
    license_status: str
    audit_status: str
    clinical_deployment_eligible: bool
    notes: str


VERIFIED_DATASETS: tuple[DatasetRecord, ...] = (
    DatasetRecord(
        key="ieee_tbme_zhenhun1_freeflap",
        modality="free_flap_rgb",
        url="https://github.com/zhenhun1/freeflapclassfication",
        license_status="unknown",
        audit_status="HTTP_404_UNREACHABLE_2026_12_23",
        clinical_deployment_eligible=False,
        notes="Cited in IEEE TBME 73(3):1210-1220; live probe returned 404 for both spellings.",
    ),
    DatasetRecord(
        key="azh_wound_segmentation",
        modality="wound_rgb_segmentation_proxy",
        url="https://github.com/uwm-bigdata/wound-segmentation",
        license_status="academic_public_repo",
        audit_status="REACHABLE_PUBLIC_PROXY_2026_12_23",
        clinical_deployment_eligible=False,
        notes="AZH Wound & Vascular Center annotated wound masks (Scientific Reports 2020); proxy only for segmentation pretraining.",
    ),
    DatasetRecord(
        key="dfu_tissue_segnet",
        modality="wound_tissue_classification_proxy",
        url="https://github.com/uwm-bigdata/DFUTissueSegNet",
        license_status="academic_public_repo",
        audit_status="REACHABLE_PUBLIC_PROXY_2026_12_23",
        clinical_deployment_eligible=False,
        notes="8-category wound tissue segmentation; proxy only, not microsurgical free-flap compromise.",
    ),
    DatasetRecord(
        key="mcd_rppg",
        modality="video_rppg_perfusion_proxy",
        url="https://huggingface.co/datasets/kyegorov/mcd_rppg",
        license_status="open_research_hf",
        audit_status="REACHABLE_PUBLIC_PROXY_2026_12_23",
        clinical_deployment_eligible=False,
        notes="600-subject multi-view video synchronized with ground-truth PPG (arXiv:2508.17924); proxy benchmark for rPPG extraction.",
    ),
    DatasetRecord(
        key="ubfc_rppg",
        modality="video_rppg_perfusion_proxy",
        url="https://www.kaggle.com/datasets/malekdinarito/ubfc-rppg-dataset",
        license_status="CC0_public_domain",
        audit_status="REACHABLE_PUBLIC_PROXY_2026_12_23",
        clinical_deployment_eligible=False,
        notes="Public-domain facial rPPG video benchmark for POS/bandpass pulse validation.",
    ),
)
