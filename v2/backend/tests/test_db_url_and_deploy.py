import pytest

from app.db_url import normalize_async_database_url, normalize_sync_database_url


def test_db_url_normalization_for_render_neon_postgres_and_sqlite():
    async_url, args = normalize_async_database_url(
        "postgres://u:p@dpg-123.oregon-postgres.render.com/flapguard?sslmode=require&application_name=fg"
    )
    assert async_url == "postgresql+asyncpg://u:p@dpg-123.oregon-postgres.render.com/flapguard?application_name=fg"
    assert args == {"ssl": "require"}

    # Neon direct URL with channel_binding=require (must strip channel_binding and set ssl=require)
    neon_direct, neon_args = normalize_async_database_url(
        "postgresql://neondb_owner:secret@ep-cool-1234.ap-southeast-1.aws.neon.tech/neondb?sslmode=require&channel_binding=require"
    )
    assert neon_direct == "postgresql+asyncpg://neondb_owner:secret@ep-cool-1234.ap-southeast-1.aws.neon.tech/neondb"
    assert neon_args == {"ssl": "require"}

    # Neon PgBouncer pooled URL must also disable asyncpg prepared statement caches
    neon_pooled, pooled_args = normalize_async_database_url(
        "postgresql://neondb_owner:secret@ep-cool-1234-pooler.ap-southeast-1.aws.neon.tech/neondb?sslmode=require&channel_binding=require"
    )
    assert neon_pooled == "postgresql+asyncpg://neondb_owner:secret@ep-cool-1234-pooler.ap-southeast-1.aws.neon.tech/neondb"
    assert pooled_args == {
        "ssl": "require",
        "statement_cache_size": 0,
        "prepared_statement_cache_size": 0,
    }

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


def test_render_blueprint_yaml_singapore_alembic_and_pg_advisory_lock():
    from pathlib import Path
    from app.audit import _pg_ward_lock_key

    repo_root = Path(__file__).resolve().parents[3]
    root_yaml = (repo_root / "render.yaml").read_text(encoding="utf-8")
    v2_yaml = (repo_root / "v2" / "render.yaml").read_text(encoding="utf-8")
    assert root_yaml == v2_yaml

    lines = root_yaml.splitlines()
    assert "  - type: web" in lines
    assert "    name: flapguard" in lines
    assert "    region: singapore" in lines
    assert "    healthCheckPath: /api/v2/health/ready" in lines
    assert "      - key: FG_DATABASE_URL" in lines
    assert "        sync: false" in lines
    assert "databases:" not in root_yaml
    assert not any(ln.startswith("- ") for ln in lines)

    try:
        import yaml  # type: ignore
        parsed = yaml.safe_load(root_yaml)
        svc = parsed["services"][0]
        assert svc["name"] == "flapguard"
        assert svc["region"] == "singapore"
        assert svc["dockerfilePath"] == "./v2/Dockerfile"
        assert len(svc["envVars"]) == 3
    except ImportError:
        pass

    alembic_env = (repo_root / "v2" / "backend" / "alembic" / "env.py").read_text(encoding="utf-8")
    assert "normalize_async_database_url" in alembic_env
    assert "create_async_engine" in alembic_env

    dockerfile = (repo_root / "v2" / "Dockerfile").read_text(encoding="utf-8")
    assert "--proxy-headers" in dockerfile

    k1 = _pg_ward_lock_key("ward-1")
    k2 = _pg_ward_lock_key("ward-2")
    assert k1 != k2
    assert -(2**63) <= k1 < 2**63


@pytest.mark.asyncio
async def test_health_ready_verifies_live_db(app_client):
    _app, client, _db = app_client
    r = await client.get("/api/v2/health/ready")
    assert r.status_code == 200
    body = r.json()
    assert body["status"] == "ready"
    assert body["database"] == "ok"
