"""
Secure 6-Digit Email OTP Authentication & Recovery + Clinician Contact Validation.
- Uses cryptographically secure 6-digit codes, HMAC-SHA256 salted at rest
- 10-minute expiry, single-use consumption, 5-attempt lockout & rate limiting
- Supports Resend HTTPS API (port 443, Render-friendly) with SMTP TLS fallback
- Never fakes email delivery when unconfigured (returns honest HTTP 503)
"""

import hashlib
import hmac
import json
import os
import re
import secrets
import smtplib
import http.client
import ssl
from datetime import timedelta
from email.mime.text import MIMEText
from typing import Optional, Tuple

from flask import current_app

from web_app.models import EmailOtpChallenge, User, db, utc_now
from web_app.security import (
    clear_login_failures,
    enforce_due_account_deletion,
    get_client_ip,
    is_login_rate_limited,
    log_audit,
    normalize_utc,
    record_login_failure,
)

OTP_TTL_MINUTES = 10
OTP_MAX_ATTEMPTS = 5
VALID_OTP_PURPOSES = frozenset({"login", "reset"})
PHONE_ALLOWED_RE = re.compile(r"^\+?[0-9\s\-\(\)]{7,24}$")


def normalize_phone_number(raw: Optional[str]) -> str:
    """Validate optional clinician phone number (7-15 digits) or return empty string."""
    cleaned = str(raw or "").strip()
    if not cleaned:
        return ""
    if not PHONE_ALLOWED_RE.match(cleaned):
        raise ValueError("Enter a valid phone number (7-15 digits, optional leading +).")
    digits = re.sub(r"\D", "", cleaned)
    if not (7 <= len(digits) <= 15):
        raise ValueError("Phone number must contain between 7 and 15 digits.")
    return cleaned[:30]


def _otp_hmac(email: str, purpose: str, nonce: str, code: str) -> str:
    secret = str(current_app.config["SECRET_KEY"]).encode("utf-8")
    msg = f"{email.strip().lower()}:{purpose}:{nonce}:{code}".encode("utf-8")
    return hmac.new(secret, msg, hashlib.sha256).hexdigest()


def is_email_otp_configured() -> bool:
    if current_app.config.get("EMAIL_OTP_TEST_MODE"):
        return True
    if os.environ.get("RESEND_API_KEY", "").strip():
        return True
    if os.environ.get("SMTP_HOST", "").strip():
        return True
    return False


def _send_via_resend(to_email: str, subject: str, text_body: str, html_body: str) -> Tuple[bool, str]:
    api_key = os.environ.get("RESEND_API_KEY", "").strip()
    mail_from = os.environ.get("MAIL_FROM", "").strip() or "FlapGuard AI <onboarding@resend.dev>"
    payload = json.dumps(
        {
            "from": mail_from,
            "to": [to_email],
            "subject": subject,
            "text": text_body,
            "html": html_body,
        }
    ).encode("utf-8")
    headers = {
        "Authorization": f"Bearer {api_key}",
        "Content-Type": "application/json",
        "User-Agent": "FlapGuard-AI/101.1",
    }
    conn = None
    try:
        conn = http.client.HTTPSConnection(
            "api.resend.com", 443, timeout=10, context=ssl.create_default_context()
        )
        conn.request("POST", "/emails", body=payload, headers=headers)
        resp = conn.getresponse()
        resp.read()
        if 200 <= resp.status < 300:
            return True, "resend"
        return False, f"Resend HTTP {resp.status}"
    except Exception as exc:
        return False, f"Resend error: {exc}"
    finally:
        if conn is not None:
            conn.close()


def _send_via_smtp(to_email: str, subject: str, text_body: str) -> Tuple[bool, str]:
    host = os.environ.get("SMTP_HOST", "").strip()
    port = int(os.environ.get("SMTP_PORT", "587").strip() or 587)
    user = os.environ.get("SMTP_USER", "").strip()
    pw = os.environ.get("SMTP_PASS", "").strip()
    mail_from = os.environ.get("MAIL_FROM", "").strip() or user or "noreply@flapguard.local"

    msg = MIMEText(text_body, "plain", "utf-8")
    msg["Subject"] = subject
    msg["From"] = mail_from
    msg["To"] = to_email

    try:
        if port == 465:
            with smtplib.SMTP_SSL(host, port, timeout=10) as server:
                if user and pw:
                    server.login(user, pw)
                server.sendmail(mail_from, [to_email], msg.as_string())
        else:
            with smtplib.SMTP(host, port, timeout=10) as server:
                server.ehlo()
                server.starttls()
                server.ehlo()
                if user and pw:
                    server.login(user, pw)
                server.sendmail(mail_from, [to_email], msg.as_string())
        return True, "smtp"
    except Exception as exc:
        return False, f"SMTP error: {exc}"


def send_otp_email(to_email: str, code: str, purpose: str) -> Tuple[bool, str]:
    action_title = "Password Reset Code" if purpose == "reset" else "One-Time Sign-In Code"
    subject = f"FlapGuard AI — Your {action_title}: {code}"
    text_body = (
        f"FlapGuard AI — {action_title}\n\n"
        f"Your 6-digit verification code is: {code}\n\n"
        f"This code expires in {OTP_TTL_MINUTES} minutes and can only be used once.\n"
        f"If you did not request this code, you can safely ignore this email."
    )
    html_body = (
        f"<div style='font-family:-apple-system,BlinkMacSystemFont,Segoe UI,sans-serif;max-width:460px;padding:24px;'>"
        f"<h2 style='margin:0 0 8px;color:#000;'>FlapGuard AI</h2>"
        f"<p style='color:#3c3c43;margin:0 0 16px;'>Use this 6-digit {action_title.lower()} to continue:</p>"
        f"<div style='font-size:32px;font-weight:800;letter-spacing:6px;padding:14px 18px;background:#f2f2f7;"
        f"border-radius:12px;text-align:center;color:#007aff;'>{code}</div>"
        f"<p style='color:#8e8e93;font-size:12px;margin-top:16px;'>Expires in {OTP_TTL_MINUTES} minutes · Single use only.</p>"
        f"</div>"
    )

    if current_app.config.get("EMAIL_OTP_TEST_MODE"):
        outbox = current_app.config.setdefault("EMAIL_OTP_OUTBOX", [])
        outbox.append({"email": to_email, "code": code, "purpose": purpose, "subject": subject})
        return True, "test_outbox"
    if os.environ.get("RESEND_API_KEY", "").strip():
        return _send_via_resend(to_email, subject, text_body, html_body)
    if os.environ.get("SMTP_HOST", "").strip():
        return _send_via_smtp(to_email, subject, text_body)
    return (
        False,
        "Email OTP delivery is not configured on this server yet. Sign in with your password, "
        "or configure RESEND_API_KEY / SMTP_HOST in server environment variables.",
    )


def issue_email_otp(raw_email: str, purpose: str = "login") -> Tuple[bool, int, str]:
    email = str(raw_email or "").strip().lower()
    purpose = str(purpose or "login").strip().lower()
    if purpose not in VALID_OTP_PURPOSES:
        return False, 400, "Invalid OTP purpose. Choose 'login' or 'reset'."
    if not email or "@" not in email or "." not in email.split("@")[-1]:
        return False, 400, "Enter a valid hospital email address."

    if not is_email_otp_configured():
        return (
            False,
            503,
            "Email OTP delivery is not configured on this server yet. Sign in with your password, "
            "or add RESEND_API_KEY (or SMTP_HOST) to Render environment variables.",
        )

    ip_addr = get_client_ip()
    rate_key = f"otp_req:{email}"
    if is_login_rate_limited(ip_addr, rate_key):
        log_audit("OTP_RATE_LIMITED", "user", email, f"Purpose={purpose}, IP={ip_addr}")
        return False, 429, "Too many verification code requests. Please wait a few minutes."
    record_login_failure(ip_addr, rate_key)

    generic_ok = (
        f"If an active clinician account matches {email}, a 6-digit verification code has been sent "
        f"(valid for {OTP_TTL_MINUTES} minutes)."
    )

    user = User.query.filter_by(email=email).first()
    if user is None or enforce_due_account_deletion(user):
        log_audit("OTP_REQUEST_IGNORED", "user", email, f"Purpose={purpose} (no active account)")
        return True, 200, generic_ok

    EmailOtpChallenge.query.filter_by(user_id=user.id, purpose=purpose, consumed=False).update(
        {"consumed": True}
    )
    code = f"{secrets.randbelow(1000000):06d}"
    nonce = secrets.token_hex(8)
    challenge = EmailOtpChallenge(
        user_id=user.id,
        email=email,
        purpose=purpose,
        code_hash=f"{nonce}:{_otp_hmac(email, purpose, nonce, code)}",
        attempts=0,
        max_attempts=OTP_MAX_ATTEMPTS,
        consumed=False,
        expires_at=utc_now() + timedelta(minutes=OTP_TTL_MINUTES),
    )
    db.session.add(challenge)
    db.session.commit()

    sent_ok, transport = send_otp_email(email, code, purpose)
    if not sent_ok:
        challenge.consumed = True
        db.session.commit()
        log_audit("OTP_DELIVERY_FAILED", "user", str(user.id), f"Purpose={purpose}, Detail={transport}", actor=user)
        return False, 502, "Unable to send verification email right now. Please sign in with your password or retry shortly."

    log_audit("OTP_ISSUED", "user", str(user.id), f"Purpose={purpose}, Transport={transport}", actor=user)
    return True, 200, generic_ok


def verify_email_otp(raw_email: str, purpose: str, raw_code: str) -> Tuple[Optional[User], str, int]:
    email = str(raw_email or "").strip().lower()
    purpose = str(purpose or "login").strip().lower()
    code = re.sub(r"\s+", "", str(raw_code or ""))

    if purpose not in VALID_OTP_PURPOSES:
        return None, "Invalid verification purpose.", 400
    if not email or "@" not in email:
        return None, "Enter a valid hospital email address.", 400
    if not re.fullmatch(r"\d{6}", code):
        return None, "Enter the 6-digit numeric verification code.", 400

    ip_addr = get_client_ip()
    rate_key = f"otp_verify:{email}"
    if is_login_rate_limited(ip_addr, rate_key):
        log_audit("OTP_VERIFY_RATE_LIMITED", "user", email, f"Purpose={purpose}, IP={ip_addr}")
        return None, "Too many invalid verification attempts. Please wait a few minutes.", 429

    challenge = (
        EmailOtpChallenge.query.filter_by(email=email, purpose=purpose, consumed=False)
        .order_by(EmailOtpChallenge.created_at.desc(), EmailOtpChallenge.id.desc())
        .first()
    )
    if challenge is None:
        record_login_failure(ip_addr, rate_key)
        return None, "Invalid or expired verification code. Request a new code.", 401

    exp = normalize_utc(challenge.expires_at)
    if exp is not None and exp < utc_now():
        challenge.consumed = True
        db.session.commit()
        return None, "Verification code has expired. Request a new 6-digit code.", 401

    if int(challenge.attempts or 0) >= int(challenge.max_attempts or OTP_MAX_ATTEMPTS):
        challenge.consumed = True
        db.session.commit()
        return None, "Too many failed attempts for this code. Request a new code.", 401

    parts = str(challenge.code_hash or "").split(":", 1)
    if len(parts) != 2:
        challenge.consumed = True
        db.session.commit()
        return None, "Invalid verification challenge. Request a new code.", 401

    nonce, expected_hash = parts
    actual_hash = _otp_hmac(email, purpose, nonce, code)
    if not hmac.compare_digest(expected_hash, actual_hash):
        challenge.attempts = int(challenge.attempts or 0) + 1
        if challenge.attempts >= int(challenge.max_attempts or OTP_MAX_ATTEMPTS):
            challenge.consumed = True
        db.session.commit()
        record_login_failure(ip_addr, rate_key)
        log_audit("OTP_VERIFY_FAILED", "user", email, f"Purpose={purpose}, Attempt={challenge.attempts}")
        remaining = max(0, int(challenge.max_attempts or OTP_MAX_ATTEMPTS) - challenge.attempts)
        if remaining == 0:
            return None, "Code locked after too many wrong attempts. Request a new 6-digit code.", 401
        return None, f"Incorrect verification code ({remaining} attempt(s) remaining).", 401

    challenge.consumed = True
    db.session.commit()
    clear_login_failures(ip_addr, rate_key)
    clear_login_failures(ip_addr, email)

    user = db.session.get(User, challenge.user_id)
    if user is None or enforce_due_account_deletion(user):
        return None, "Account is no longer active.", 401

    return user, "ok", 200
