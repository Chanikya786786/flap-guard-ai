import hashlib
import re
import secrets
from datetime import datetime, timedelta, timezone
from typing import Any

import jwt
from argon2 import PasswordHasher, Type
from argon2.exceptions import VerifyMismatchError

from app.config import Settings

_HASHER = PasswordHasher(
    time_cost=3,
    memory_cost=65536,
    parallelism=4,
    hash_len=32,
    salt_len=16,
    type=Type.ID,
)

PHONE_RE = re.compile(r"^\+?[0-9\s\-\(\)]{7,24}$")


def hash_password(password: str) -> str:
    return _HASHER.hash(password)


def verify_password(password_hash: str, candidate: str) -> bool:
    try:
        return bool(_HASHER.verify(password_hash, candidate))
    except VerifyMismatchError:
        return False
    except Exception:
        return False


def generate_opaque_token(nbytes: int = 48) -> str:
    return secrets.token_urlsafe(nbytes)


def hash_opaque_token(raw_token: str) -> str:
    return hashlib.sha256(raw_token.encode("utf-8")).hexdigest()


def create_access_jwt(
    *,
    user_id: str,
    ward_id: str,
    role: str,
    settings: Settings,
) -> tuple[str, int]:
    now = datetime.now(timezone.utc)
    exp_seconds = settings.access_token_minutes * 60
    payload: dict[str, Any] = {
        "sub": user_id,
        "ward_id": ward_id,
        "role": role,
        "iat": int(now.timestamp()),
        "exp": int((now + timedelta(seconds=exp_seconds)).timestamp()),
        "type": "access",
    }
    token = jwt.encode(payload, settings.jwt_secret, algorithm=settings.jwt_algorithm)
    return token, exp_seconds


def decode_access_jwt(token: str, settings: Settings) -> dict[str, Any]:
    data = jwt.decode(token, settings.jwt_secret, algorithms=[settings.jwt_algorithm])
    if data.get("type") != "access":
        raise jwt.InvalidTokenError("Not an access token.")
    return data


def normalize_phone_number(raw: str | None) -> str | None:
    cleaned = str(raw or "").strip()
    if not cleaned:
        return None
    if not PHONE_RE.match(cleaned):
        raise ValueError("Enter a valid phone number (7-15 digits, optional leading +).")
    digits = re.sub(r"\D", "", cleaned)
    if not (7 <= len(digits) <= 15):
        raise ValueError("Phone number must contain between 7 and 15 digits.")
    return cleaned[:32]
