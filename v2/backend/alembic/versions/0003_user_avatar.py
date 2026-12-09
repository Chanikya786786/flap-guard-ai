"""Add optional clinician avatar_data_url column on users.

Revision ID: 0003_user_avatar
Revises: 0002_outcomes_and_conformal
Create Date: 2026-12-09
"""
from alembic import op
import sqlalchemy as sa

revision = "0003_user_avatar"
down_revision = "0002_outcomes_and_conformal"
branch_labels = None
depends_on = None


def upgrade() -> None:
    with op.batch_alter_table("users") as batch_op:
        batch_op.add_column(sa.Column("avatar_data_url", sa.Text(), nullable=True))


def downgrade() -> None:
    with op.batch_alter_table("users") as batch_op:
        batch_op.drop_column("avatar_data_url")
