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
