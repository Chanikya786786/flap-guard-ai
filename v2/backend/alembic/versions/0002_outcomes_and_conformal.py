"""Add clinical_outcomes table and conformal/vision metadata columns on flap_assessments.

Revision ID: 0002_outcomes_and_conformal
Revises: 0001_initial_schema
Create Date: 2026-12-06
"""
from alembic import op
import sqlalchemy as sa

revision = "0002_outcomes_and_conformal"
down_revision = "0001_initial_schema"
branch_labels = None
depends_on = None


def upgrade() -> None:
    with op.batch_alter_table("flap_assessments") as batch_op:
        batch_op.add_column(sa.Column("conformal_set_json", sa.Text(), nullable=False, server_default="[]"))
        batch_op.add_column(sa.Column("vision_quality_json", sa.Text(), nullable=True))

    op.create_table(
        "clinical_outcomes",
        sa.Column("id", sa.String(36), primary_key=True),
        sa.Column("ward_id", sa.String(36), sa.ForeignKey("hospital_wards.id", ondelete="CASCADE"), nullable=False),
        sa.Column("patient_id", sa.String(36), sa.ForeignKey("patients.id", ondelete="CASCADE"), nullable=False),
        sa.Column("assessment_id", sa.String(36), sa.ForeignKey("flap_assessments.id", ondelete="SET NULL"), nullable=True),
        sa.Column("confirmed_diagnosis", sa.String(48), nullable=False),
        sa.Column("verification_method", sa.String(48), nullable=False),
        sa.Column("notes", sa.String(400), nullable=False, server_default=""),
        sa.Column("recorded_by_id", sa.String(36), sa.ForeignKey("users.id", ondelete="RESTRICT"), nullable=False),
        sa.Column("recorded_at", sa.DateTime(timezone=True), nullable=False),
    )
    op.create_index("ix_clinical_outcomes_ward_id", "clinical_outcomes", ["ward_id"])
    op.create_index("ix_clinical_outcomes_patient_id", "clinical_outcomes", ["patient_id"])


def downgrade() -> None:
    op.drop_table("clinical_outcomes")
    with op.batch_alter_table("flap_assessments") as batch_op:
        batch_op.drop_column("vision_quality_json")
        batch_op.drop_column("conformal_set_json")
