from pathlib import Path
from contextlib import asynccontextmanager

from fastapi import FastAPI, HTTPException, Request, Response
from fastapi.responses import FileResponse, JSONResponse
from sqlalchemy import text
from fastapi.middleware.cors import CORSMiddleware

from app.clinical import CALIBRATION_BASIS
from app.config import Settings, get_settings
from app.database import build_engine, build_session_factory
from app.rate_limit import SlidingWindowLimiter
from app.routers import alerts, assessments, audit, auth, handoff, outcomes, patients, vision


def create_app(custom_settings: Settings | None = None) -> FastAPI:
    settings = custom_settings or get_settings()
    engine = build_engine(settings.database_url)
    session_factory = build_session_factory(engine)

    @asynccontextmanager
    async def lifespan(app: FastAPI):
        yield
        await engine.dispose()

    app = FastAPI(
        title="FlapGuard Clinical API",
        version=settings.app_version,
        description="Async microvascular free-flap monitoring API (research prototype; not CDSCO/FDA/CE cleared).",
        lifespan=lifespan,
    )
    app.state.settings = settings
    app.state.engine = engine
    app.state.session_factory = session_factory
    app.state.auth_limiter = SlidingWindowLimiter(max_requests=12, window_seconds=60)
    origins = [o.strip() for o in settings.cors_origins.split(",") if o.strip() and o.strip() != "*"]
    if origins:
        app.add_middleware(
            CORSMiddleware,
            allow_origins=origins,
            allow_credentials=False,
            allow_methods=["GET", "POST", "PATCH", "DELETE", "OPTIONS"],
            allow_headers=["Authorization", "Content-Type"],
        )

    @app.middleware("http")
    async def add_security_headers(request: Request, call_next) -> Response:
        response = await call_next(request)
        response.headers["X-Content-Type-Options"] = "nosniff"
        response.headers["X-Frame-Options"] = "DENY"
        response.headers["Referrer-Policy"] = "no-referrer"
        response.headers["Permissions-Policy"] = "geolocation=(), microphone=()"
        if settings.environment == "production" or request.headers.get("x-forwarded-proto") == "https":
            response.headers["Strict-Transport-Security"] = "max-age=31536000; includeSubDomains"
        if request.url.path.startswith("/api/"):
            response.headers["Cache-Control"] = "no-store"
        return response

    @app.get("/api/v2/health", tags=["System"])
    async def health() -> dict:
        return {
            "service": settings.app_name,
            "version": settings.app_version,
            "status": "ok",
            "calibration_basis": CALIBRATION_BASIS,
        }

    @app.get("/api/v2/health/ready", tags=["System"])
    async def health_ready():
        try:
            async with session_factory() as session:
                await session.execute(text("SELECT 1"))
            return {
                "service": settings.app_name,
                "status": "ready",
                "database": "ok",
                "dialect": engine.dialect.name,
            }
        except Exception:
            return JSONResponse(
                status_code=503,
                content={"service": settings.app_name, "status": "degraded", "database": "unreachable"},
            )

    app.include_router(auth.router)
    app.include_router(patients.router)
    app.include_router(assessments.router)
    app.include_router(alerts.router)
    app.include_router(handoff.router)
    app.include_router(outcomes.router)
    app.include_router(vision.router)
    app.include_router(audit.router)
    # Optional single-origin SPA hosting (activated when v2/Dockerfile copies v2/web/dist -> static_web)
    _candidates = [
        (Path(__file__).resolve().parent.parent / "static_web").resolve(),
        (Path(__file__).resolve().parent.parent.parent / "web" / "dist").resolve(),
    ]
    static_dir = next((d for d in _candidates if (d / "index.html").is_file()), None)
    if static_dir is not None:

        @app.get("/{full_path:path}", include_in_schema=False)
        async def serve_spa(full_path: str):
            if full_path.startswith("api/") or full_path == "api":
                raise HTTPException(status_code=404, detail="Not Found")
            if full_path:
                candidate = (static_dir / full_path).resolve()
                if static_dir in candidate.parents and candidate.is_file():
                    return FileResponse(candidate)
            return FileResponse(static_dir / "index.html")

    return app


app = create_app()
