from datetime import datetime
from typing import Literal, Optional
from pydantic import BaseModel, ConfigDict, EmailStr, Field, model_validator

RoleLiteral = Literal["Admin", "Surgeon", "Nurse", "Resident"]
ActionCodeLiteral = Literal[
    "bedside_normal",
    "probe_repositioned",
    "attending_notified",
    "or_takeback_initiated",
    "anticoagulation_adjusted",
    "other",
]


class StrictModel(BaseModel):
    model_config = ConfigDict(extra="forbid", from_attributes=True)


class BootstrapWardRequest(StrictModel):
    ward_name: str = Field(min_length=2, max_length=120)
    specialty: str = Field(default="Microvascular Reconstruction", min_length=2, max_length=80)
    is_sandbox: bool = False
    admin_full_name: str = Field(min_length=2, max_length=120)
    admin_email: EmailStr
    admin_password: str = Field(min_length=12, max_length=128)
    phone_number: Optional[str] = None
    device_label: str = Field(default="Primary Device", max_length=80)


class CreateInviteRequest(StrictModel):
    role: RoleLiteral
    expires_in_hours: int = Field(default=24, ge=1, le=168)


class InviteResponse(StrictModel):
    invite_id: str
    invite_token: str
    role: RoleLiteral
    expires_at: datetime


class RegisterWithInviteRequest(StrictModel):
    invite_token: str = Field(min_length=16, max_length=256)
    full_name: str = Field(min_length=2, max_length=120)
    email: EmailStr
    password: str = Field(min_length=12, max_length=128)
    phone_number: Optional[str] = None
    device_label: str = Field(default="Clinician Device", max_length=80)


class LoginRequest(StrictModel):
    email: EmailStr
    password: str = Field(min_length=8, max_length=128)
    device_label: str = Field(default="Clinician Device", max_length=80)


class RefreshRequest(StrictModel):
    refresh_token: str = Field(min_length=16, max_length=256)
    device_label: str = Field(default="Clinician Device", max_length=80)


class UserProfileResponse(StrictModel):
    id: str
    ward_id: str
    ward_name: str
    ward_specialty: str = 'Microvascular Reconstruction'
    is_sandbox: bool
    full_name: str
    email: EmailStr
    role: RoleLiteral
    phone_number: Optional[str] = None
    avatar_data_url: Optional[str] = None


class TokenPairResponse(StrictModel):
    access_token: str
    refresh_token: str
    token_type: Literal["bearer"] = "bearer"
    expires_in: int
    session_family_id: Optional[str] = None
    user: UserProfileResponse


class CreatePatientRequest(StrictModel):
    mrn: str = Field(min_length=2, max_length=48)
    full_name: str = Field(min_length=2, max_length=120)
    age: int = Field(ge=0, le=120)
    flap_type: str = Field(min_length=2, max_length=120)
    reconstruction_site: str = Field(min_length=2, max_length=140)
    hours_post_op: float = Field(default=0.0, ge=0.0, le=720.0)
    check_interval_hours: int = Field(default=1, ge=1, le=24)


class PatientResponse(StrictModel):
    id: str
    ward_id: str
    mrn: str
    full_name: str
    age: int
    flap_type: str
    reconstruction_site: str
    surgery_completed_at: datetime
    check_interval_hours: int
    is_discharged: bool
    latest_assessment_at: Optional[datetime] = None
    latest_classification: Optional[str] = None
    latest_risk_band: Optional[str] = None
    latest_risk_score: Optional[float] = None
    is_overdue: bool = False
    open_alert_count: int = 0


class CreateAssessmentRequest(StrictModel):
    flap_temp_c: Optional[float] = Field(default=None, ge=-10.0, le=60.0)
    control_temp_c: Optional[float] = Field(default=None, ge=-10.0, le=60.0)
    tissue_spo2_pct: Optional[float] = Field(default=None, ge=0.0, le=100.0)
    doppler_flow_cms: Optional[float] = Field(default=None, ge=-5.0, le=150.0)
    capillary_refill: Optional[Literal["1-3s", "<1s Brisk", ">3s Slow", "Absent"]] = None
    flap_turgor: Optional[Literal["Soft", "Tense", "Flaccid"]] = None
    pinprick_bleeding: Optional[Literal["Bright Red", "Dark Rapid", "Minimal"]] = None
    arterial_doppler: Optional[Literal["Tri", "Bi", "Weak", "Ven Only", "Absent"]] = None
    visual_delta_a: Optional[float] = Field(default=None, ge=-60.0, le=60.0)
    visual_delta_l: Optional[float] = Field(default=None, ge=-60.0, le=60.0)
    recorded_at: Optional[datetime] = None

    @model_validator(mode="after")
    def require_minimum_signals(self) -> "CreateAssessmentRequest":
        has_temp_pair = self.flap_temp_c is not None and self.control_temp_c is not None
        numeric_count = int(has_temp_pair) + int(self.tissue_spo2_pct is not None) + int(self.doppler_flow_cms is not None)
        if numeric_count < 2:
            raise ValueError("Provide at least 2 numeric modalities (Flap+Control Temp pair, Tissue SpO2, or Doppler).")
        return self


class VoidAssessmentRequest(StrictModel):
    void_reason: str = Field(min_length=5, max_length=240)


class AssessmentResponse(StrictModel):
    id: str
    patient_id: str
    recorded_by_id: str
    recorded_at: datetime
    flap_temp_c: Optional[float]
    control_temp_c: Optional[float]
    temp_delta_c: Optional[float]
    tissue_spo2_pct: Optional[float]
    doppler_flow_cms: Optional[float]
    is_artifact: bool
    artifact_reason: Optional[str]
    classification: str
    conformal_set: list[str]
    risk_band: str
    risk_score: Optional[float]
    risk_interval_low: Optional[float]
    risk_interval_high: Optional[float]
    reliability: str
    drivers: list[str]
    entered_in_error: bool
    void_reason: Optional[str]
    calibration_basis: str


class AlertAcknowledgeRequest(StrictModel):
    action_code: ActionCodeLiteral
    action_note: str = Field(default="", max_length=320)


class AlertResponse(StrictModel):
    id: str
    patient_id: str
    latest_assessment_id: str
    severity: str
    etiology: str
    summary: str
    status: str
    occurrence_count: int
    first_triggered_at: datetime
    last_triggered_at: datetime
    acknowledged_by_id: Optional[str]
    acknowledged_at: Optional[datetime]
    action_code: Optional[str]
    action_note: Optional[str]


class HandoffResponse(StrictModel):
    id: str
    ward_id: str
    outgoing_user_id: str
    incoming_user_id: Optional[str]
    created_at: datetime
    acknowledged_at: Optional[datetime]
    sbar_text: str


class AuditVerifyResponse(StrictModel):
    ward_id: str
    valid: bool
    checked_events: int
    broken_seq: Optional[int]


class RoiBox(StrictModel):
    x: float = Field(default=0.325, ge=0.0, le=0.9)
    y: float = Field(default=0.325, ge=0.0, le=0.9)
    w: float = Field(default=0.35, gt=0.05, le=1.0)
    h: float = Field(default=0.35, gt=0.05, le=1.0)


class VisionAnalyzeRequest(StrictModel):
    flap_image_b64: str = Field(min_length=32)
    flap_roi: RoiBox = Field(default_factory=RoiBox)
    control_image_b64: Optional[str] = Field(default=None, min_length=32)
    control_roi: RoiBox = Field(default_factory=RoiBox)


class VisionAnalyzeResponse(StrictModel):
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


class CreateOutcomeRequest(StrictModel):
    assessment_id: Optional[str] = None
    confirmed_diagnosis: Literal["Normal", "Venous Compromise", "Arterial Compromise"]
    verification_method: Literal["bedside_exam", "or_reexploration", "doppler_confirm", "discharge_viable"]
    notes: str = Field(default="", max_length=400)


class OutcomeResponse(StrictModel):
    id: str
    patient_id: str
    assessment_id: Optional[str]
    confirmed_diagnosis: str
    verification_method: str
    notes: str
    recorded_by_id: str
    recorded_at: datetime


class ModelStatusResponse(StrictModel):
    model_version: str
    dataset_basis: str
    calibration_n: int
    test_n: int
    nominal_coverage: float
    empirical_coverage_90: float
    mean_conformal_set_size: float
    test_accuracy: float
    test_brier_compromise: float
    verified_clinical_outcomes_count: int
    regulatory_notice: str
class UpdateProfileRequest(StrictModel):
    full_name: str = Field(min_length=2, max_length=120)
    phone_number: Optional[str] = None
    avatar_data_url: Optional[str] = Field(default=None, max_length=250_000)
    clear_avatar: bool = False

    @model_validator(mode="after")
    def validate_avatar(self) -> "UpdateProfileRequest":
        if self.avatar_data_url is not None:
            allowed = ("data:image/jpeg;base64,", "data:image/png;base64,", "data:image/webp;base64,")
            if not self.avatar_data_url.startswith(allowed):
                raise ValueError("Avatar must be a base64 JPEG, PNG, or WebP data URL.")
        return self


class ChangePasswordRequest(StrictModel):
    current_password: str = Field(min_length=8, max_length=128)
    new_password: str = Field(min_length=12, max_length=128)
    device_label: str = Field(default="Clinician Device", max_length=80)


class DeleteAccountRequest(StrictModel):
    current_password: str = Field(min_length=8, max_length=128)


class DeleteAccountResponse(StrictModel):
    deleted: bool = True
    revoked_sessions: int = 0
    audit_preserved: bool = True


class SessionInfoResponse(StrictModel):
    family_id: str
    device_label: str
    created_at: datetime
    expires_at: datetime


class WardMemberResponse(StrictModel):
    id: str
    full_name: str
    email: str
    role: RoleLiteral
    phone_number: Optional[str] = None
    avatar_data_url: Optional[str] = None
    is_active: bool
    created_at: datetime


class UpdateMemberRequest(StrictModel):
    role: Optional[RoleLiteral] = None
    is_active: Optional[bool] = None


class InviteSummaryResponse(StrictModel):
    id: str
    role: RoleLiteral
    created_at: datetime
    expires_at: datetime
    consumed_at: Optional[datetime] = None
    status: Literal["active", "used", "expired"]


class UpdateWardRequest(StrictModel):
    name: str = Field(min_length=2, max_length=120)
    specialty: str = Field(min_length=2, max_length=80)


class WardSettingsResponse(StrictModel):
    id: str
    name: str
    specialty: str
    is_sandbox: bool


class RevokeOtherSessionsRequest(StrictModel):
    keep_family_id: str = Field(min_length=8, max_length=64)


class UpdatePatientRequest(StrictModel):
    full_name: Optional[str] = Field(default=None, min_length=2, max_length=120)
    age: Optional[int] = Field(default=None, ge=0, le=120)
    flap_type: Optional[str] = Field(default=None, min_length=2, max_length=120)
    reconstruction_site: Optional[str] = Field(default=None, min_length=2, max_length=140)
    check_interval_hours: Optional[int] = Field(default=None, ge=1, le=24)
    is_discharged: Optional[bool] = None
