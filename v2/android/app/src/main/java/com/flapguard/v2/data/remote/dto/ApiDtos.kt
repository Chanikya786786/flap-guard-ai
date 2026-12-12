package com.flapguard.v2.data.remote.dto

import com.google.gson.annotations.SerializedName

data class BootstrapWardRequest(
    @SerializedName("ward_name") val wardName: String,
    @SerializedName("specialty") val specialty: String = "Microvascular Reconstruction",
    @SerializedName("is_sandbox") val isSandbox: Boolean = false,
    @SerializedName("admin_full_name") val adminFullName: String,
    @SerializedName("admin_email") val adminEmail: String,
    @SerializedName("admin_password") val adminPassword: String,
    @SerializedName("device_label") val deviceLabel: String = "FlapGuard Android",
)

data class LoginRequest(
    @SerializedName("email") val email: String,
    @SerializedName("password") val password: String,
    @SerializedName("device_label") val deviceLabel: String = "FlapGuard Android",
)

data class RegisterInviteRequest(
    @SerializedName("invite_token") val inviteToken: String,
    @SerializedName("full_name") val fullName: String,
    @SerializedName("email") val email: String,
    @SerializedName("password") val password: String,
    @SerializedName("device_label") val deviceLabel: String = "FlapGuard Android",
)

data class RefreshRequest(
    @SerializedName("refresh_token") val refreshToken: String,
    @SerializedName("device_label") val deviceLabel: String = "FlapGuard Android",
)

data class CreateInviteRequest(
    @SerializedName("role") val role: String,
    @SerializedName("expires_in_hours") val expiresInHours: Int = 24,
)

data class InviteResponseDto(
    @SerializedName("invite_id") val inviteId: String,
    @SerializedName("invite_token") val inviteToken: String,
    @SerializedName("role") val role: String,
    @SerializedName("expires_at") val expiresAt: String,
)

data class InviteSummaryDto(
    @SerializedName("id") val id: String,
    @SerializedName("role") val role: String,
    @SerializedName("created_at") val createdAt: String,
    @SerializedName("expires_at") val expiresAt: String,
    @SerializedName("consumed_at") val consumedAt: String? = null,
    @SerializedName("status") val status: String,
)

data class UserProfileDto(
    @SerializedName("id") val id: String,
    @SerializedName("ward_id") val wardId: String,
    @SerializedName("ward_name") val wardName: String,
    @SerializedName("ward_specialty") val wardSpecialty: String = "Microvascular Reconstruction",
    @SerializedName("is_sandbox") val isSandbox: Boolean,
    @SerializedName("full_name") val fullName: String,
    @SerializedName("email") val email: String,
    @SerializedName("role") val role: String,
    @SerializedName("phone_number") val phoneNumber: String? = null,
    @SerializedName("avatar_data_url") val avatarDataUrl: String? = null,
)

data class TokenPairDto(
    @SerializedName("access_token") val accessToken: String,
    @SerializedName("refresh_token") val refreshToken: String,
    @SerializedName("expires_in") val expiresIn: Int,
    @SerializedName("session_family_id") val sessionFamilyId: String? = null,
    @SerializedName("user") val user: UserProfileDto,
)

data class UpdateProfileRequest(
    @SerializedName("full_name") val fullName: String,
    @SerializedName("phone_number") val phoneNumber: String? = null,
    @SerializedName("avatar_data_url") val avatarDataUrl: String? = null,
    @SerializedName("clear_avatar") val clearAvatar: Boolean = false,
)

data class ChangePasswordRequest(
    @SerializedName("current_password") val currentPassword: String,
    @SerializedName("new_password") val newPassword: String,
    @SerializedName("device_label") val deviceLabel: String = "FlapGuard Android",
)

data class DeleteAccountRequest(
    @SerializedName("current_password") val currentPassword: String,
)

data class DeleteAccountResponseDto(
    @SerializedName("deleted") val deleted: Boolean = true,
    @SerializedName("revoked_sessions") val revokedSessions: Int = 0,
    @SerializedName("audit_preserved") val auditPreserved: Boolean = true,
)

data class SessionInfoDto(
    @SerializedName("family_id") val familyId: String,
    @SerializedName("device_label") val deviceLabel: String,
    @SerializedName("created_at") val createdAt: String,
    @SerializedName("expires_at") val expiresAt: String,
)

data class RevokeOtherSessionsRequest(
    @SerializedName("keep_family_id") val keepFamilyId: String,
)

data class RevokeCountDto(
    @SerializedName("revoked_count") val revokedCount: Int,
)

data class WardMemberDto(
    @SerializedName("id") val id: String,
    @SerializedName("full_name") val fullName: String,
    @SerializedName("email") val email: String,
    @SerializedName("role") val role: String,
    @SerializedName("phone_number") val phoneNumber: String? = null,
    @SerializedName("avatar_data_url") val avatarDataUrl: String? = null,
    @SerializedName("is_active") val isActive: Boolean = true,
    @SerializedName("created_at") val createdAt: String = "",
)

data class UpdateMemberRequest(
    @SerializedName("role") val role: String? = null,
    @SerializedName("is_active") val isActive: Boolean? = null,
)

data class UpdateWardRequest(
    @SerializedName("name") val name: String,
    @SerializedName("specialty") val specialty: String,
)

data class WardSettingsDto(
    @SerializedName("id") val id: String,
    @SerializedName("name") val name: String,
    @SerializedName("specialty") val specialty: String,
    @SerializedName("is_sandbox") val isSandbox: Boolean,
)

data class CreatePatientRequest(
    @SerializedName("mrn") val mrn: String,
    @SerializedName("full_name") val fullName: String,
    @SerializedName("age") val age: Int,
    @SerializedName("flap_type") val flapType: String,
    @SerializedName("reconstruction_site") val reconstructionSite: String,
    @SerializedName("hours_post_op") val hoursPostOp: Double = 0.0,
    @SerializedName("check_interval_hours") val checkIntervalHours: Int = 1,
)

data class UpdatePatientRequest(
    @SerializedName("full_name") val fullName: String? = null,
    @SerializedName("age") val age: Int? = null,
    @SerializedName("flap_type") val flapType: String? = null,
    @SerializedName("reconstruction_site") val reconstructionSite: String? = null,
    @SerializedName("check_interval_hours") val checkIntervalHours: Int? = null,
    @SerializedName("is_discharged") val isDischarged: Boolean? = null,
)

data class PatientDto(
    @SerializedName("id") val id: String,
    @SerializedName("ward_id") val wardId: String,
    @SerializedName("mrn") val mrn: String,
    @SerializedName("full_name") val fullName: String,
    @SerializedName("age") val age: Int,
    @SerializedName("flap_type") val flapType: String,
    @SerializedName("reconstruction_site") val reconstructionSite: String,
    @SerializedName("surgery_completed_at") val surgeryCompletedAt: String,
    @SerializedName("check_interval_hours") val checkIntervalHours: Int,
    @SerializedName("is_discharged") val isDischarged: Boolean,
    @SerializedName("latest_assessment_at") val latestAssessmentAt: String? = null,
    @SerializedName("latest_classification") val latestClassification: String? = null,
    @SerializedName("latest_risk_band") val latestRiskBand: String? = null,
    @SerializedName("latest_risk_score") val latestRiskScore: Double? = null,
    @SerializedName("is_overdue") val isOverdue: Boolean = false,
    @SerializedName("open_alert_count") val openAlertCount: Int = 0,
)

data class CreateAssessmentRequest(
    @SerializedName("flap_temp_c") val flapTempC: Double? = null,
    @SerializedName("control_temp_c") val controlTempC: Double? = null,
    @SerializedName("tissue_spo2_pct") val tissueSpo2Pct: Double? = null,
    @SerializedName("doppler_flow_cms") val dopplerFlowCms: Double? = null,
    @SerializedName("capillary_refill") val capillaryRefill: String? = null,
    @SerializedName("flap_turgor") val flapTurgor: String? = null,
    @SerializedName("pinprick_bleeding") val pinprickBleeding: String? = null,
    @SerializedName("arterial_doppler") val arterialDoppler: String? = null,
    @SerializedName("visual_delta_a") val visualDeltaA: Double? = null,
    @SerializedName("visual_delta_l") val visualDeltaL: Double? = null,
    @SerializedName("recorded_at") val recordedAt: String? = null,
)

data class AssessmentDto(
    @SerializedName("id") val id: String,
    @SerializedName("patient_id") val patientId: String,
    @SerializedName("recorded_by_id") val recordedById: String,
    @SerializedName("recorded_at") val recordedAt: String,
    @SerializedName("flap_temp_c") val flapTempC: Double? = null,
    @SerializedName("control_temp_c") val controlTempC: Double? = null,
    @SerializedName("temp_delta_c") val tempDeltaC: Double? = null,
    @SerializedName("tissue_spo2_pct") val tissueSpo2Pct: Double? = null,
    @SerializedName("doppler_flow_cms") val dopplerFlowCms: Double? = null,
    @SerializedName("is_artifact") val isArtifact: Boolean = false,
    @SerializedName("artifact_reason") val artifactReason: String? = null,
    @SerializedName("classification") val classification: String = "Normal",
    @SerializedName("conformal_set") val conformalSet: List<String>? = emptyList(),
    @SerializedName("risk_band") val riskBand: String = "normal",
    @SerializedName("risk_score") val riskScore: Double? = null,
    @SerializedName("risk_interval_low") val riskIntervalLow: Double? = null,
    @SerializedName("risk_interval_high") val riskIntervalHigh: Double? = null,
    @SerializedName("reliability") val reliability: String = "Moderate",
    @SerializedName("drivers") val drivers: List<String>? = emptyList(),
    @SerializedName("entered_in_error") val enteredInError: Boolean = false,
    @SerializedName("void_reason") val voidReason: String? = null,
    @SerializedName("calibration_basis") val calibrationBasis: String = "",
)

data class VoidAssessmentRequest(
    @SerializedName("void_reason") val voidReason: String,
)

data class AlertDto(
    @SerializedName("id") val id: String,
    @SerializedName("patient_id") val patientId: String,
    @SerializedName("latest_assessment_id") val latestAssessmentId: String,
    @SerializedName("severity") val severity: String,
    @SerializedName("etiology") val etiology: String,
    @SerializedName("summary") val summary: String,
    @SerializedName("status") val status: String,
    @SerializedName("occurrence_count") val occurrenceCount: Int,
    @SerializedName("first_triggered_at") val firstTriggeredAt: String,
    @SerializedName("last_triggered_at") val lastTriggeredAt: String,
    @SerializedName("action_code") val actionCode: String? = null,
    @SerializedName("action_note") val actionNote: String? = null,
)

data class AlertAcknowledgeRequest(
    @SerializedName("action_code") val actionCode: String,
    @SerializedName("action_note") val actionNote: String = "",
)

data class HandoffDto(
    @SerializedName("id") val id: String,
    @SerializedName("ward_id") val wardId: String,
    @SerializedName("outgoing_user_id") val outgoingUserId: String,
    @SerializedName("incoming_user_id") val incomingUserId: String? = null,
    @SerializedName("created_at") val createdAt: String,
    @SerializedName("acknowledged_at") val acknowledgedAt: String? = null,
    @SerializedName("sbar_text") val sbarText: String,
)

data class CreateOutcomeRequest(
    @SerializedName("confirmed_diagnosis") val confirmedDiagnosis: String,
    @SerializedName("verification_method") val verificationMethod: String,
    @SerializedName("notes") val notes: String = "",
)

data class OutcomeDto(
    @SerializedName("id") val id: String,
    @SerializedName("patient_id") val patientId: String,
    @SerializedName("confirmed_diagnosis") val confirmedDiagnosis: String,
    @SerializedName("verification_method") val verificationMethod: String,
    @SerializedName("notes") val notes: String,
    @SerializedName("recorded_at") val recordedAt: String,
)

data class ModelStatusDto(
    @SerializedName("model_version") val modelVersion: String,
    @SerializedName("dataset_basis") val datasetBasis: String,
    @SerializedName("empirical_coverage_90") val empiricalCoverage90: Double,
    @SerializedName("mean_conformal_set_size") val meanConformalSetSize: Double,
    @SerializedName("test_accuracy") val testAccuracy: Double,
    @SerializedName("test_brier_compromise") val testBrierCompromise: Double,
    @SerializedName("verified_clinical_outcomes_count") val verifiedClinicalOutcomesCount: Int,
    @SerializedName("regulatory_notice") val regulatoryNotice: String,
)

data class AuditVerifyDto(
    @SerializedName("ward_id") val wardId: String,
    @SerializedName("valid") val valid: Boolean,
    @SerializedName("checked_events") val checkedEvents: Int,
    @SerializedName("broken_seq") val brokenSeq: Int? = null,
)

data class SandboxSeedDto(
    @SerializedName("seeded") val seeded: Int,
    @SerializedName("sandbox") val sandbox: Boolean,
)

data class VisionRoiDto(
    @SerializedName("x") val x: Double = 0.325,
    @SerializedName("y") val y: Double = 0.325,
    @SerializedName("w") val w: Double = 0.35,
    @SerializedName("h") val h: Double = 0.35,
)

data class VisionAnalyzeRequest(
    @SerializedName("flap_image_b64") val flapImageB64: String,
    @SerializedName("control_image_b64") val controlImageB64: String? = null,
    @SerializedName("flap_roi") val flapRoi: VisionRoiDto = VisionRoiDto(),
    @SerializedName("control_roi") val controlRoi: VisionRoiDto = VisionRoiDto(),
)

data class VisionAnalyzeResponseDto(
    @SerializedName("quality_passed") val qualityPassed: Boolean,
    @SerializedName("quality_issues") val qualityIssues: List<String> = emptyList(),
    @SerializedName("width") val width: Int = 0,
    @SerializedName("height") val height: Int = 0,
    @SerializedName("blur_score") val blurScore: Double = 0.0,
    @SerializedName("glare_pct") val glarePct: Double = 0.0,
    @SerializedName("underexposed_pct") val underexposedPct: Double = 0.0,
    @SerializedName("control_skin_used") val controlSkinUsed: Boolean = false,
    @SerializedName("delta_l") val deltaL: Double? = null,
    @SerializedName("delta_a") val deltaA: Double? = null,
    @SerializedName("delta_b") val deltaB: Double? = null,
    @SerializedName("delta_e_76") val deltaE76: Double? = null,
    @SerializedName("congestion_index") val congestionIndex: Double? = null,
    @SerializedName("pallor_index") val pallorIndex: Double? = null,
    @SerializedName("advisory") val advisory: String = "",
)
