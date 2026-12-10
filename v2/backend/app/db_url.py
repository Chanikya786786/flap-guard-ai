from urllib.parse import parse_qsl, urlencode, urlsplit, urlunsplit

# libpq query params rejected by asyncpg.connect() when forwarded by SQLAlchemy
_ASYNCPG_UNSUPPORTED_PARAMS = {
    "channel_binding",
    "pgbouncer",
    "sslcert",
    "sslkey",
    "sslrootcert",
    "sslcrl",
    "gssencmode",
    "target_session_attrs",
}


def normalize_async_database_url(raw_url: str) -> tuple[str, dict]:
    """Convert Render/Neon/Supabase/standard Postgres or SQLite URLs for async SQLAlchemy."""
    url = raw_url.strip()
    if url.startswith("sqlite"):
        return url, {}

    if url.startswith("postgres://"):
        url = "postgresql+asyncpg://" + url[len("postgres://") :]
    elif url.startswith("postgresql+psycopg2://"):
        url = "postgresql+asyncpg://" + url[len("postgresql+psycopg2://") :]
    elif url.startswith("postgresql://"):
        url = "postgresql+asyncpg://" + url[len("postgresql://") :]

    parts = urlsplit(url)
    host = (parts.hostname or "").lower()
    connect_args: dict = {}
    filtered_q: list[tuple[str, str]] = []
    for k, v in parse_qsl(parts.query, keep_blank_values=True):
        kl = k.lower()
        if kl == "sslmode":
            if v.lower() in {"require", "verify-ca", "verify-full", "prefer"}:
                connect_args["ssl"] = "require"
        elif kl in _ASYNCPG_UNSUPPORTED_PARAMS:
            continue
        else:
            filtered_q.append((k, v))

    # Neon & Supabase managed cloud endpoints require TLS
    if "ssl" not in connect_args and (host.endswith(".neon.tech") or host.endswith(".supabase.co")):
        connect_args["ssl"] = "require"

    # PgBouncer transaction-mode poolers require disabling asyncpg prepared statement caches
    if "-pooler." in host or "pooler.supabase.com" in host:
        connect_args["statement_cache_size"] = 0
        connect_args["prepared_statement_cache_size"] = 0

    clean_url = urlunsplit(
        (parts.scheme, parts.netloc, parts.path, urlencode(filtered_q), parts.fragment)
    )
    return clean_url, connect_args


def normalize_sync_database_url(raw_url: str) -> str:
    """Convert async or Render/Neon Postgres/SQLite URLs for synchronous drivers."""
    url = raw_url.strip()
    if url.startswith("sqlite+aiosqlite://"):
        return "sqlite://" + url[len("sqlite+aiosqlite://") :]
    if url.startswith("postgres://"):
        return "postgresql+psycopg2://" + url[len("postgres://") :]
    if url.startswith("postgresql+asyncpg://"):
        return "postgresql+psycopg2://" + url[len("postgresql+asyncpg://") :]
    if url.startswith("postgresql://"):
        return "postgresql+psycopg2://" + url[len("postgresql://") :]
    return url
