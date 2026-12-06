"""Initial FlapGuard v2.0 multi-tenant clinical schema.

Revision ID: 0001_initial_schema
Revises:
Create Date: 2026-12-05
"""
from alembic import op
import sqlalchemy as sa

revision = "0001_initial_schema"
down_revision = None
branch_labels = None
depends_on = None


def upgrade() -> None:
    op.create_table(
        "hospital_wards",
        sa.Column("id", sa.String(36), primary_key=True),
        sa.Column("name", sa.String(120), nullable=False),
        sa.Column("specialty", sa.String(80), nullable=False),
        sa.Column("is_sandbox", sa.Boolean(), nullable=False, server_default=sa.false()),
        sa.Column("created_at", sa.DateTime(timezone=True), nullable=False),
    )
    op.create_table(
        "users",
        sa.Column("id", sa.String(36), primary_key=True),
        sa.Column("ward_id", sa.String(36), sa.ForeignKey("hospital_wards.id", ondelete="CASCADE"), nullable=False),
        sa.Column("full_name", sa.String(120), nullable=False),
        sa.Column("email", sa.String(160), nullable=False, unique=True),
        sa.Column("password_hash", sa.String(255), nullable=False),
        sa.Column("role", sa.String(24), nullable=False),
        sa.Column("phone_number", sa.String(32), nullable=True),
        sa.Column("is_active", sa.Boolean(), nullable=False, server_default=sa.true()),
        sa.Column("created_at", sa.DateTime(timezone=True), nullable=False),
    )
    op.create_index("ix_users_ward_id", "users", ["ward_id"])
    op.create_index("ix_users_email", "users", ["email"], unique=True)

    op.create_table(
        "ward_invites",
        sa.Column("id", sa.String(36), primary_key=True),
        sa.Column("ward_id", sa.String(36), sa.ForeignKey("hospital_wards.id", ondelete="CASCADE"), nullable=False),
        sa.Column("token_hash", sa.String(64), nullable=False, unique=True),
        sa.Column("role", sa.String(24), nullable=False),
        sa.Column("created_by_id", sa.String(36), sa.ForeignKey("users.id", ondelete="RESTRICT"), nullable=False),
        sa.Column("expires_at", sa.DateTime(timezone=True), nullable=False),
        sa.Column("consumed_at", sa.DateTime(timezone=True), nullable=True),
        sa.Column("consumed_by_id", sa.String(36), sa.ForeignKey("users.id", ondelete="SET NULL"), nullable=True),
        sa.Column("created_at", sa.DateTime(timezone=True), nullable=False),
    )
    op.create_index("ix_ward_invites_ward_id", "ward_invites", ["ward_id"])
    op.create_index("ix_ward_invites_token_hash", "ward_invites", ["token_hash"], unique=True)

    op.create_table(
        "refresh_tokens",
        sa.Column("id", sa.String(36), primary_key=True),
        sa.Column("user_id", sa.String(36), sa.ForeignKey("users.id", ondelete="CASCADE"), nullable=False),
        sa.Column("ward_id", sa.String(36), sa.ForeignKey("hospital_wards.id", ondelete="CASCADE"), nullable=False),
        sa.Column("family_id", sa.String(36), nullable=False),
        sa.Column("token_hash", sa.String(64), nullable=False, unique=True),
        sa.Column("device_label", sa.String(80), nullable=False),
        sa.Column("created_at", sa.DateTime(timezone=True), nullable=False),
        sa.Column("expires_at", sa.DateTime(timezone=True), nullable=False),
        sa.Column("revoked_at", sa.DateTime(timezone=True), nullable=True),
        sa.Column("replaced_by_id", sa.String(36), nullable=True),
    )
    op.create_index("ix_refresh_tokens_user_id", "refresh_tokens", ["user_id"])
    op.create_index("ix_refresh_tokens_family_id", "refresh_tokens", ["family_id"])
    op.create_index("ix_refresh_tokens_token_hash", "refresh_tokens", ["token_hash"], unique=True)

    op.create_table(
        "patients",
        sa.Column("id", sa.String(36), primary_key=True),
        sa.Column("ward_id", sa.String(36), sa.ForeignKey("hospital_wards.id", ondelete="CASCADE"), nullable=False),
        sa.Column("mrn", sa.String(48), nullable=False),
        sa.Column("full_name", sa.String(120), nullable=False),
        sa.Column("age", sa.Integer(), nullable=False),
        sa.Column("flap_type", sa.String(120), nullable=False),
        sa.Column("reconstruction_site", sa.String(140), nullable=False),
        sa.Column("surgery_completed_at", sa.DateTime(timezone=True), nullable=False),
        sa.Column("check_interval_hours", sa.Integer(), nullable=False),
        sa.Column("is_discharged", sa.Boolean(), nullable=False, server_default=sa.false()),
        sa.Column("created_at", sa.DateTime(timezone=True), nullable=False),
        sa.UniqueConstraint("ward_id", "mrn", name="uq_patients_ward_mrn"),
    )
    op.create_index("ix_patients_ward_id", "patients", ["ward_id"])

    op.create_table(
        "flap_assessments",
        sa.Column("id", sa.String(36), primary_key=True),
        sa.Column("ward_id", sa.String(36), sa.ForeignKey("hospital_wards.id", ondelete="CASCADE"), nullable=False),
        sa.Column("patient_id", sa.String(36), sa.ForeignKey("patients.id", ondelete="CASCADE"), nullable=False),
        sa.Column("recorded_by_id", sa.String(36), sa.ForeignKey("users.id", ondelete="RESTRICT"), nullable=False),
        sa.Column("recorded_at", sa.DateTime(timezone=True), nullable=False),
        sa.Column("flap_temp_c", sa.Float(), nullable=True),
        sa.Column("control_temp_c", sa.Float(), nullable=True),
        sa.Column("temp_delta_c", sa.Float(), nullable=True),
        sa.Column("tissue_spo2_pct", sa.Float(), nullable=True),
        sa.Column("doppler_flow_cms", sa.Float(), nullable=True),
        sa.Column("capillary_refill", sa.String(32), nullable=True),
        sa.Column("flap_turgor", sa.String(32), nullable=True),
        sa.Column("pinprick_bleeding", sa.String(32), nullable=True),
        sa.Column("arterial_doppler", sa.String(32), nullable=True),
        sa.Column("is_artifact", sa.Boolean(), nullable=False, server_default=sa.false()),
        sa.Column("artifact_reason", sa.String(240), nullable=True),
        sa.Column("classification", sa.String(64), nullable=False),
        sa.Column("risk_band", sa.String(32), nullable=False),
        sa.Column("risk_score", sa.Float(), nullable=True),
        sa.Column("risk_interval_low", sa.Float(), nullable=True),
        sa.Column("risk_interval_high", sa.Float(), nullable=True),
        sa.Column("reliability", sa.String(24), nullable=False),
        sa.Column("drivers_json", sa.Text(), nullable=False),
        sa.Column("entered_in_error", sa.Boolean(), nullable=False, server_default=sa.false()),
        sa.Column("void_reason", sa.String(240), nullable=True),
        sa.Column("voided_by_id", sa.String(36), sa.ForeignKey("users.id", ondelete="SET NULL"), nullable=True),
        sa.Column("voided_at", sa.DateTime(timezone=True), nullable=True),
    )
    op.create_index("ix_assessments_patient_time", "flap_assessments", ["patient_id", "recorded_at"])

    op.create_table(
        "clinical_alerts",
        sa.Column("id", sa.String(36), primary_key=True),
        sa.Column("ward_id", sa.String(36), sa.ForeignKey("hospital_wards.id", ondelete="CASCADE"), nullable=False),
        sa.Column("patient_id", sa.String(36), sa.ForeignKey("patients.id", ondelete="CASCADE"), nullable=False),
        sa.Column("latest_assessment_id", sa.String(36), sa.ForeignKey("flap_assessments.id", ondelete="CASCADE"), nullable=False),
        sa.Column("severity", sa.String(24), nullable=False),
        sa.Column("etiology", sa.String(64), nullable=False),
        sa.Column("summary", sa.String(320), nullable=False),
        sa.Column("status", sa.String(24), nullable=False),
        sa.Column("occurrence_count", sa.Integer(), nullable=False),
        sa.Column("first_triggered_at", sa.DateTime(timezone=True), nullable=False),
        sa.Column("last_triggered_at", sa.DateTime(timezone=True), nullable=False),
        sa.Column("acknowledged_by_id", sa.String(36), sa.ForeignKey("users.id", ondelete="SET NULL"), nullable=True),
        sa.Column("acknowledged_at", sa.DateTime(timezone=True), nullable=True),
        sa.Column("action_code", sa.String(48), nullable=True),
        sa.Column("action_note", sa.String(320), nullable=True),
    )
    op.create_index("ix_alerts_ward_status", "clinical_alerts", ["ward_id", "status"])

    op.create_table(
        "shift_handoffs",
        sa.Column("id", sa.String(36), primary_key=True),
        sa.Column("ward_id", sa.String(36), sa.ForeignKey("hospital_wards.id", ondelete="CASCADE"), nullable=False),
        sa.Column("outgoing_user_id", sa.String(36), sa.ForeignKey("users.id", ondelete="RESTRICT"), nullable=False),
        sa.Column("incoming_user_id", sa.String(36), sa.ForeignKey("users.id", ondelete="SET NULL"), nullable=True),
        sa.Column("created_at", sa.DateTime(timezone=True), nullable=False),
        sa.Column("acknowledged_at", sa.DateTime(timezone=True), nullable=True),
        sa.Column("snapshot_json", sa.Text(), nullable=False),
        sa.Column("sbar_text", sa.Text(), nullable=False),
    )
    op.create_index("ix_shift_handoffs_ward_id", "shift_handoffs", ["ward_id"])

    op.create_table(
        "audit_events",
        sa.Column("id", sa.String(36), primary_key=True),
        sa.Column("ward_id", sa.String(36), sa.ForeignKey("hospital_wards.id", ondelete="CASCADE"), nullable=False),
        sa.Column("seq", sa.Integer(), nullable=False),
        sa.Column("occurred_at_iso", sa.String(40), nullable=False),
        sa.Column("actor_user_id", sa.String(36), sa.ForeignKey("users.id", ondelete="SET NULL"), nullable=True),
        sa.Column("action", sa.String(64), nullable=False),
        sa.Column("resource_type", sa.String(48), nullable=False),
        sa.Column("resource_id", sa.String(64), nullable=False),
        sa.Column("detail", sa.String(360), nullable=False),
        sa.Column("prev_hash", sa.String(64), nullable=False),
        sa.Column("event_hash", sa.String(64), nullable=False),
        sa.UniqueConstraint("ward_id", "seq", name="uq_audit_ward_seq"),
    )
    op.create_index("ix_audit_events_ward_id", "audit_events", ["ward_id"])


def downgrade() -> None:
    op.drop_table("audit_events")
    op.drop_table("shift_handoffs")
    op.drop_table("clinical_alerts")
    op.drop_table("flap_assessments")
    op.drop_table("patients")
    op.drop_table("refresh_tokens")
    op.drop_table("ward_invites")
    op.drop_table("users")
    op.drop_table("hospital_wards")
