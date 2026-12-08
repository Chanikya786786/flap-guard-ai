from urllib.parse import parse_qsl, urlencode, urlsplit, urlunsplit


def normalize_async_database_url(raw_url: str) -> tuple[str, dict]:
    """Convert Render/Neon/standard Postgres or SQLite URLs for async SQLAlchemy."""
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
    connect_args: dict = {}
    filtered_q: list[tuple[str, str]] = []
    for k, v in parse_qsl(parts.query, keep_blank_values=True):
        if k.lower() == "sslmode":
            if v.lower() in {"require", "verify-ca", "verify-full", "prefer"}:
                connect_args["ssl"] = "require"
        else:
            filtered_q.append((k, v))

    clean_url = urlunsplit(
        (parts.scheme, parts.netloc, parts.path, urlencode(filtered_q), parts.fragment)
    )
    return clean_url, connect_args


def normalize_sync_database_url(raw_url: str) -> str:
    """Convert async or Render Postgres/SQLite URLs for synchronous Alembic migrations."""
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
