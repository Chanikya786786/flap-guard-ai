import os
import subprocess
import sys
from pathlib import Path

import pytest
from httpx import ASGITransport, AsyncClient

from app.config import Settings
from app.main import create_app


@pytest.fixture
async def app_client(tmp_path: Path):
    db_file = tmp_path / "test_v2.db"
    db_url = f"sqlite+aiosqlite:///{db_file.as_posix()}"

    env = os.environ.copy()
    env["FG_DATABASE_URL"] = db_url
    subprocess.run(
        [sys.executable, "-m", "alembic", "upgrade", "head"],
        cwd=str(Path(__file__).resolve().parents[1]),
        env=env,
        check=True,
    )

    settings = Settings(
        environment="test",
        database_url=db_url,
        jwt_secret="TestSecretKeyForFlapGuardV2Suite_Minimum32Chars!",
    )
    app = create_app(settings)
    transport = ASGITransport(app=app)
    async with AsyncClient(transport=transport, base_url="http://testserver") as client:
        yield app, client, db_file
    await app.state.engine.dispose()
