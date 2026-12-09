from app.db_url import normalize_async_database_url, normalize_sync_database_url


def test_db_url_normalization_for_render_postgres_and_sqlite():
    async_url, args = normalize_async_database_url(
        "postgres://u:p@dpg-123.oregon-postgres.render.com/flapguard?sslmode=require&application_name=fg"
    )
    assert async_url == "postgresql+asyncpg://u:p@dpg-123.oregon-postgres.render.com/flapguard?application_name=fg"
    assert args == {"ssl": "require"}

    internal_url, internal_args = normalize_async_database_url("postgresql://u:p@dpg-internal/flapguard")
    assert internal_url == "postgresql+asyncpg://u:p@dpg-internal/flapguard"
    assert internal_args == {}

    sqlite_url, sqlite_args = normalize_async_database_url("sqlite+aiosqlite:///./flapguard_v2.db")
    assert sqlite_url == "sqlite+aiosqlite:///./flapguard_v2.db"
    assert sqlite_args == {}

    assert normalize_sync_database_url("postgres://u:p@host/db?sslmode=require").startswith("postgresql+psycopg2://")
    assert normalize_sync_database_url("sqlite+aiosqlite:///./flapguard_v2.db") == "sqlite:///./flapguard_v2.db"


def test_offline_recorded_at_validation_and_bounds():
    from datetime import datetime, timedelta, timezone
    import pytest
    from fastapi import HTTPException
    from app.routers.assessments import _resolve_recorded_at
    from app.schemas import CreateAssessmentRequest

    past = (datetime.now(timezone.utc) - timedelta(hours=3)).replace(microsecond=0)
    req = CreateAssessmentRequest(tissue_spo2_pct=94.0, doppler_flow_cms=19.0, recorded_at=past)
    resolved = _resolve_recorded_at(req.recorded_at)
    assert resolved == past
    assert resolved.tzinfo == timezone.utc

    defaulted = _resolve_recorded_at(None)
    assert defaulted.tzinfo == timezone.utc

    with pytest.raises(HTTPException) as exc_future:
        _resolve_recorded_at(datetime.now(timezone.utc) + timedelta(hours=1))
    assert exc_future.value.status_code == 422

    with pytest.raises(HTTPException) as exc_old:
        _resolve_recorded_at(datetime.now(timezone.utc) - timedelta(days=20))
    assert exc_old.value.status_code == 422
