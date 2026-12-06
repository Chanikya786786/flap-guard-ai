import secrets
from functools import lru_cache
from pydantic import Field, model_validator
from pydantic_settings import BaseSettings, SettingsConfigDict


class Settings(BaseSettings):
    model_config = SettingsConfigDict(env_prefix="FG_", case_sensitive=False, extra="ignore")

    app_name: str = "FlapGuard"
    app_version: str = "2.0.0-alpha.1"
    environment: str = Field(default="development", pattern="^(development|test|staging|production)$")
    database_url: str = "sqlite+aiosqlite:///./flapguard_v2.db"
    jwt_secret: str = ""
    jwt_algorithm: str = "HS256"
    access_token_minutes: int = Field(default=15, ge=5, le=60)
    refresh_token_days: int = Field(default=14, ge=1, le=90)
    invite_default_hours: int = Field(default=24, ge=1, le=168)
    cors_origins: str = ""

    @model_validator(mode="after")
    def validate_secrets(self) -> "Settings":
        if self.environment == "production":
            if len(self.jwt_secret) < 32:
                raise ValueError("FG_JWT_SECRET must be at least 32 characters in production.")
        elif not self.jwt_secret:
            self.jwt_secret = secrets.token_urlsafe(48)
        return self


@lru_cache(maxsize=1)
def get_settings() -> Settings:
    return Settings()
