from datetime import datetime, timezone
from typing import Optional
from uuid import uuid4

from sqlalchemy import (
    Boolean,
    DateTime,
    Float,
    ForeignKey,
    Index,
    Integer,
    String,
    Text,
    TypeDecorator,
    UniqueConstraint,
)
from sqlalchemy.orm import Mapped, mapped_column

from app.database import Base


class UTCDateTime(TypeDecorator):
    """Stores UTC timestamps and guarantees timezone-aware UTC on readback (including SQLite)."""

    impl = DateTime(timezone=True)
    cache_ok = True

    def process_bind_param(self, value, dialect):
        if value is None:
            return None
        if value.tzinfo is None:
            return value.replace(tzinfo=timezone.utc)
        return value.astimezone(timezone.utc)

    def process_result_value(self, value, dialect):
        if value is None:
            return None
        if value.tzinfo is None:
            return value.replace(tzinfo=timezone.utc)
        return value.astimezone(timezone.utc)


def utcnow() -> datetime:
    return datetime.now(timezone.utc)


def ensure_utc(dt: datetime) -> datetime:
    if dt.tzinfo is None:
        return dt.replace(tzinfo=timezone.utc)
    return dt.astimezone(timezone.utc)


class HospitalWard(Base):
    __tablename__ = "hospital_wards"

    id: Mapped[str] = mapped_column(String(36), primary_key=True, default=lambda: str(uuid4()))
    name: Mapped[str] = mapped_column(String(120), nullable=False)
    specialty: Mapped[str] = mapped_column(String(80), nullable=False, default="Microvascular Reconstruction")
    is_sandbox: Mapped[bool] = mapped_column(Boolean, nullable=False, default=False)
    created_at: Mapped[datetime] = mapped_column(UTCDateTime(), nullable=False, default=utcnow)


class User(Base):
    __tablename__ = "users"

    id: Mapped[str] = mapped_column(String(36), primary_key=True, default=lambda: str(uuid4()))
    ward_id: Mapped[str] = mapped_column(String(36), ForeignKey("hospital_wards.id", ondelete="CASCADE"), nullable=False, index=True)
    full_name: Mapped[str] = mapped_column(String(120), nullable=False)
    email: Mapped[str] = mapped_column(String(160), nullable=False, unique=True, index=True)
    password_hash: Mapped[str] = mapped_column(String(255), nullable=False)
    role: Mapped[str] = mapped_column(String(24), nullable=False)
    phone_number: Mapped[Optional[str]] = mapped_column(String(32), nullable=True)
    avatar_data_url: Mapped[Optional[str]] = mapped_column(Text, nullable=True)
    is_active: Mapped[bool] = mapped_column(Boolean, nullable=False, default=True)
    created_at: Mapped[datetime] = mapped_column(UTCDateTime(), nullable=False, default=utcnow)


class WardInvite(Base):
    __tablename__ = "ward_invites"

    id: Mapped[str] = mapped_column(String(36), primary_key=True, default=lambda: str(uuid4()))
    ward_id: Mapped[str] = mapped_column(String(36), ForeignKey("hospital_wards.id", ondelete="CASCADE"), nullable=False, index=True)
    token_hash: Mapped[str] = mapped_column(String(64), nullable=False, unique=True, index=True)
    role: Mapped[str] = mapped_column(String(24), nullable=False)
    created_by_id: Mapped[str] = mapped_column(String(36), ForeignKey("users.id", ondelete="RESTRICT"), nullable=False)
    expires_at: Mapped[datetime] = mapped_column(UTCDateTime(), nullable=False)
    consumed_at: Mapped[Optional[datetime]] = mapped_column(UTCDateTime(), nullable=True)
    consumed_by_id: Mapped[Optional[str]] = mapped_column(String(36), ForeignKey("users.id", ondelete="SET NULL"), nullable=True)
    created_at: Mapped[datetime] = mapped_column(UTCDateTime(), nullable=False, default=utcnow)


class RefreshToken(Base):
    __tablename__ = "refresh_tokens"

    id: Mapped[str] = mapped_column(String(36), primary_key=True, default=lambda: str(uuid4()))
    user_id: Mapped[str] = mapped_column(String(36), ForeignKey("users.id", ondelete="CASCADE"), nullable=False, index=True)
    ward_id: Mapped[str] = mapped_column(String(36), ForeignKey("hospital_wards.id", ondelete="CASCADE"), nullable=False, index=True)
    family_id: Mapped[str] = mapped_column(String(36), nullable=False, index=True)
    token_hash: Mapped[str] = mapped_column(String(64), nullable=False, unique=True, index=True)
    device_label: Mapped[str] = mapped_column(String(80), nullable=False, default="Unknown Device")
    created_at: Mapped[datetime] = mapped_column(UTCDateTime(), nullable=False, default=utcnow)
    expires_at: Mapped[datetime] = mapped_column(UTCDateTime(), nullable=False)
    revoked_at: Mapped[Optional[datetime]] = mapped_column(UTCDateTime(), nullable=True)
    replaced_by_id: Mapped[Optional[str]] = mapped_column(String(36), nullable=True)


class Patient(Base):
    __tablename__ = "patients"
    __table_args__ = (UniqueConstraint("ward_id", "mrn", name="uq_patients_ward_mrn"),)

    id: Mapped[str] = mapped_column(String(36), primary_key=True, default=lambda: str(uuid4()))
    ward_id: Mapped[str] = mapped_column(String(36), ForeignKey("hospital_wards.id", ondelete="CASCADE"), nullable=False, index=True)
    mrn: Mapped[str] = mapped_column(String(48), nullable=False)
    full_name: Mapped[str] = mapped_column(String(120), nullable=False)
    age: Mapped[int] = mapped_column(Integer, nullable=False)
    flap_type: Mapped[str] = mapped_column(String(120), nullable=False)
    reconstruction_site: Mapped[str] = mapped_column(String(140), nullable=False)
    surgery_completed_at: Mapped[datetime] = mapped_column(UTCDateTime(), nullable=False)
    check_interval_hours: Mapped[int] = mapped_column(Integer, nullable=False, default=1)
    is_discharged: Mapped[bool] = mapped_column(Boolean, nullable=False, default=False)
    created_at: Mapped[datetime] = mapped_column(UTCDateTime(), nullable=False, default=utcnow)


class FlapAssessment(Base):
    __tablename__ = "flap_assessments"
    __table_args__ = (Index("ix_assessments_patient_time", "patient_id", "recorded_at"),)

    id: Mapped[str] = mapped_column(String(36), primary_key=True, default=lambda: str(uuid4()))
    ward_id: Mapped[str] = mapped_column(String(36), ForeignKey("hospital_wards.id", ondelete="CASCADE"), nullable=False, index=True)
    patient_id: Mapped[str] = mapped_column(String(36), ForeignKey("patients.id", ondelete="CASCADE"), nullable=False, index=True)
    recorded_by_id: Mapped[str] = mapped_column(String(36), ForeignKey("users.id", ondelete="RESTRICT"), nullable=False)
    recorded_at: Mapped[datetime] = mapped_column(UTCDateTime(), nullable=False, default=utcnow)

    flap_temp_c: Mapped[Optional[float]] = mapped_column(Float, nullable=True)
    control_temp_c: Mapped[Optional[float]] = mapped_column(Float, nullable=True)
    temp_delta_c: Mapped[Optional[float]] = mapped_column(Float, nullable=True)
    tissue_spo2_pct: Mapped[Optional[float]] = mapped_column(Float, nullable=True)
    doppler_flow_cms: Mapped[Optional[float]] = mapped_column(Float, nullable=True)

    capillary_refill: Mapped[Optional[str]] = mapped_column(String(32), nullable=True)
    flap_turgor: Mapped[Optional[str]] = mapped_column(String(32), nullable=True)
    pinprick_bleeding: Mapped[Optional[str]] = mapped_column(String(32), nullable=True)
    arterial_doppler: Mapped[Optional[str]] = mapped_column(String(32), nullable=True)

    is_artifact: Mapped[bool] = mapped_column(Boolean, nullable=False, default=False)
    artifact_reason: Mapped[Optional[str]] = mapped_column(String(240), nullable=True)
    classification: Mapped[str] = mapped_column(String(64), nullable=False)
    risk_band: Mapped[str] = mapped_column(String(32), nullable=False)
    risk_score: Mapped[Optional[float]] = mapped_column(Float, nullable=True)
    risk_interval_low: Mapped[Optional[float]] = mapped_column(Float, nullable=True)
    risk_interval_high: Mapped[Optional[float]] = mapped_column(Float, nullable=True)
    reliability: Mapped[str] = mapped_column(String(24), nullable=False)
    drivers_json: Mapped[str] = mapped_column(Text, nullable=False, default="[]")
    conformal_set_json: Mapped[str] = mapped_column(Text, nullable=False, default="[]")
    vision_quality_json: Mapped[Optional[str]] = mapped_column(Text, nullable=True)

    entered_in_error: Mapped[bool] = mapped_column(Boolean, nullable=False, default=False)
    void_reason: Mapped[Optional[str]] = mapped_column(String(240), nullable=True)
    voided_by_id: Mapped[Optional[str]] = mapped_column(String(36), ForeignKey("users.id", ondelete="SET NULL"), nullable=True)
    voided_at: Mapped[Optional[datetime]] = mapped_column(UTCDateTime(), nullable=True)


class ClinicalAlert(Base):
    __tablename__ = "clinical_alerts"
    __table_args__ = (Index("ix_alerts_ward_status", "ward_id", "status"),)

    id: Mapped[str] = mapped_column(String(36), primary_key=True, default=lambda: str(uuid4()))
    ward_id: Mapped[str] = mapped_column(String(36), ForeignKey("hospital_wards.id", ondelete="CASCADE"), nullable=False, index=True)
    patient_id: Mapped[str] = mapped_column(String(36), ForeignKey("patients.id", ondelete="CASCADE"), nullable=False, index=True)
    latest_assessment_id: Mapped[str] = mapped_column(String(36), ForeignKey("flap_assessments.id", ondelete="CASCADE"), nullable=False)
    severity: Mapped[str] = mapped_column(String(24), nullable=False)
    etiology: Mapped[str] = mapped_column(String(64), nullable=False)
    summary: Mapped[str] = mapped_column(String(320), nullable=False)
    status: Mapped[str] = mapped_column(String(24), nullable=False, default="open")
    occurrence_count: Mapped[int] = mapped_column(Integer, nullable=False, default=1)
    first_triggered_at: Mapped[datetime] = mapped_column(UTCDateTime(), nullable=False, default=utcnow)
    last_triggered_at: Mapped[datetime] = mapped_column(UTCDateTime(), nullable=False, default=utcnow)
    acknowledged_by_id: Mapped[Optional[str]] = mapped_column(String(36), ForeignKey("users.id", ondelete="SET NULL"), nullable=True)
    acknowledged_at: Mapped[Optional[datetime]] = mapped_column(UTCDateTime(), nullable=True)
    action_code: Mapped[Optional[str]] = mapped_column(String(48), nullable=True)
    action_note: Mapped[Optional[str]] = mapped_column(String(320), nullable=True)


class ShiftHandoff(Base):
    __tablename__ = "shift_handoffs"

    id: Mapped[str] = mapped_column(String(36), primary_key=True, default=lambda: str(uuid4()))
    ward_id: Mapped[str] = mapped_column(String(36), ForeignKey("hospital_wards.id", ondelete="CASCADE"), nullable=False, index=True)
    outgoing_user_id: Mapped[str] = mapped_column(String(36), ForeignKey("users.id", ondelete="RESTRICT"), nullable=False)
    incoming_user_id: Mapped[Optional[str]] = mapped_column(String(36), ForeignKey("users.id", ondelete="SET NULL"), nullable=True)
    created_at: Mapped[datetime] = mapped_column(UTCDateTime(), nullable=False, default=utcnow)
    acknowledged_at: Mapped[Optional[datetime]] = mapped_column(UTCDateTime(), nullable=True)
    snapshot_json: Mapped[str] = mapped_column(Text, nullable=False)
    sbar_text: Mapped[str] = mapped_column(Text, nullable=False)


class AuditEvent(Base):
    __tablename__ = "audit_events"
    __table_args__ = (UniqueConstraint("ward_id", "seq", name="uq_audit_ward_seq"),)

    id: Mapped[str] = mapped_column(String(36), primary_key=True, default=lambda: str(uuid4()))
    ward_id: Mapped[str] = mapped_column(String(36), ForeignKey("hospital_wards.id", ondelete="CASCADE"), nullable=False, index=True)
    seq: Mapped[int] = mapped_column(Integer, nullable=False)
    occurred_at_iso: Mapped[str] = mapped_column(String(40), nullable=False)
    actor_user_id: Mapped[Optional[str]] = mapped_column(String(36), ForeignKey("users.id", ondelete="SET NULL"), nullable=True)
    action: Mapped[str] = mapped_column(String(64), nullable=False)
    resource_type: Mapped[str] = mapped_column(String(48), nullable=False)
    resource_id: Mapped[str] = mapped_column(String(64), nullable=False)
    detail: Mapped[str] = mapped_column(String(360), nullable=False, default="")
    prev_hash: Mapped[str] = mapped_column(String(64), nullable=False)
    event_hash: Mapped[str] = mapped_column(String(64), nullable=False)


class ClinicalOutcome(Base):
    __tablename__ = "clinical_outcomes"

    id: Mapped[str] = mapped_column(String(36), primary_key=True, default=lambda: str(uuid4()))
    ward_id: Mapped[str] = mapped_column(String(36), ForeignKey("hospital_wards.id", ondelete="CASCADE"), nullable=False, index=True)
    patient_id: Mapped[str] = mapped_column(String(36), ForeignKey("patients.id", ondelete="CASCADE"), nullable=False, index=True)
    assessment_id: Mapped[Optional[str]] = mapped_column(String(36), ForeignKey("flap_assessments.id", ondelete="SET NULL"), nullable=True)
    confirmed_diagnosis: Mapped[str] = mapped_column(String(48), nullable=False)
    verification_method: Mapped[str] = mapped_column(String(48), nullable=False)
    notes: Mapped[str] = mapped_column(String(400), nullable=False, default="")
    recorded_by_id: Mapped[str] = mapped_column(String(36), ForeignKey("users.id", ondelete="RESTRICT"), nullable=False)
    recorded_at: Mapped[datetime] = mapped_column(UTCDateTime(), nullable=False, default=utcnow)
