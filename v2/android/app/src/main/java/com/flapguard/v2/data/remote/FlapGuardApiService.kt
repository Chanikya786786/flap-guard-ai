package com.flapguard.v2.data.remote

import com.flapguard.v2.data.remote.dto.*
import retrofit2.http.*

interface FlapGuardApiService {
    @POST("/api/v2/auth/bootstrap-ward")
    suspend fun bootstrapWard(@Body body: BootstrapWardRequest): TokenPairDto

    @POST("/api/v2/auth/login")
    suspend fun login(@Body body: LoginRequest): TokenPairDto

    @POST("/api/v2/auth/register")
    suspend fun registerWithInvite(@Body body: RegisterInviteRequest): TokenPairDto

    @POST("/api/v2/auth/refresh")
    suspend fun refresh(@Body body: RefreshRequest): TokenPairDto

    @POST("/api/v2/auth/logout")
    suspend fun logout(@Body body: RefreshRequest): Map<String, Boolean>

    @GET("/api/v2/auth/me")
    suspend fun getMe(): UserProfileDto

    @PATCH("/api/v2/auth/me")
    suspend fun updateMe(@Body body: UpdateProfileRequest): UserProfileDto

    @POST("/api/v2/auth/change-password")
    suspend fun changePassword(@Body body: ChangePasswordRequest): TokenPairDto

    @POST("/api/v2/auth/delete-account")
    suspend fun deleteAccount(@Body body: DeleteAccountRequest): DeleteAccountResponseDto

    @GET("/api/v2/auth/sessions")
    suspend fun listSessions(): List<SessionInfoDto>

    @POST("/api/v2/auth/sessions/{family_id}/revoke")
    suspend fun revokeSession(@Path("family_id") familyId: String): Map<String, Boolean>

    @POST("/api/v2/auth/sessions/revoke-others")
    suspend fun revokeOtherSessions(@Body body: RevokeOtherSessionsRequest): RevokeCountDto

    @GET("/api/v2/auth/members")
    suspend fun listMembers(): List<WardMemberDto>

    @PATCH("/api/v2/auth/members/{user_id}")
    suspend fun updateMember(
        @Path("user_id") userId: String,
        @Body body: UpdateMemberRequest,
    ): WardMemberDto

    @GET("/api/v2/auth/invites")
    suspend fun listInvites(): List<InviteSummaryDto>

    @POST("/api/v2/auth/invites")
    suspend fun createInvite(@Body body: CreateInviteRequest): InviteResponseDto

    @DELETE("/api/v2/auth/invites/{invite_id}")
    suspend fun revokeInvite(@Path("invite_id") inviteId: String): Map<String, Boolean>

    @PATCH("/api/v2/auth/ward")
    suspend fun updateWard(@Body body: UpdateWardRequest): WardSettingsDto

    @GET("/api/v2/patients")
    suspend fun listPatients(
        @Query("include_discharged") includeDischarged: Boolean = true,
    ): List<PatientDto>

    @POST("/api/v2/patients")
    suspend fun enrollPatient(@Body body: CreatePatientRequest): PatientDto

    @PATCH("/api/v2/patients/{id}")
    suspend fun updatePatient(
        @Path("id") patientId: String,
        @Body body: UpdatePatientRequest,
    ): PatientDto

    @POST("/api/v2/patients/sandbox-seed")
    suspend fun seedSandbox(): SandboxSeedDto

    @GET("/api/v2/patients/{id}/series")
    suspend fun getPatientSeries(
        @Path("id") patientId: String,
        @Query("include_artifacts") includeArtifacts: Boolean = true,
        @Query("include_voided") includeVoided: Boolean = true,
    ): List<AssessmentDto>

    @POST("/api/v2/patients/{id}/assessments")
    suspend fun recordAssessment(
        @Path("id") patientId: String,
        @Body body: CreateAssessmentRequest,
    ): AssessmentDto

    @POST("/api/v2/assessments/{id}/void")
    suspend fun voidAssessment(
        @Path("id") assessmentId: String,
        @Body body: VoidAssessmentRequest,
    ): AssessmentDto

    @POST("/api/v2/patients/{id}/outcomes")
    suspend fun recordOutcome(
        @Path("id") patientId: String,
        @Body body: CreateOutcomeRequest,
    ): OutcomeDto

    @GET("/api/v2/alerts")
    suspend fun listAlerts(@Query("status") status: String? = null): List<AlertDto>

    @POST("/api/v2/alerts/{id}/acknowledge")
    suspend fun acknowledgeAlert(
        @Path("id") alertId: String,
        @Body body: AlertAcknowledgeRequest,
    ): AlertDto

    @GET("/api/v2/handoffs")
    suspend fun listHandoffs(): List<HandoffDto>

    @POST("/api/v2/handoffs")
    suspend fun createHandoff(): HandoffDto

    @POST("/api/v2/handoffs/{id}/sign-off")
    suspend fun signOffHandoff(@Path("id") handoffId: String): HandoffDto

    @GET("/api/v2/audit/verify")
    suspend fun verifyAudit(): AuditVerifyDto

    @POST("/api/v2/vision/analyze")
    suspend fun analyzeVision(@Body body: VisionAnalyzeRequest): VisionAnalyzeResponseDto

    @GET("/api/v2/model/status")
    suspend fun getModelStatus(): ModelStatusDto
}
