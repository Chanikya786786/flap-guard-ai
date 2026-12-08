# FlapGuard v2.0 (Clean-Sheet Multi-Platform Architecture)

Research prototype for post-operative microvascular free-flap monitoring — **NOT CDSCO/FDA/CE cleared**.

## Tiers
- `v2/backend`: Async FastAPI + SQLAlchemy (`UTCDateTime`) + Alembic (`0001`–`0002`) + multi-tenant ward isolation + Argon2id / rotating refresh tokens + hash-chained SHA-256 audit log + deterministic LAC split-conformal ML + IEC 61966-2-1 CIE-LAB vision quality gate.
- `v2/web`: React 18 + TypeScript + Vite PWA with true time-scaled SVG trajectory charts, 90% conformal uncertainty ribbon, guided 35% camera ROI reticle, live Delta-T, soft-void auditing, mandatory alert `action_code`, and dual-clinician SBAR sign-off.
- `v2/android`: Native Jetpack Compose (`com.flapguard.v2`) with AES-256 SQLCipher encrypted offline cache & outbox, WorkManager sync, single-flight OkHttp refresh rotation, `ProcessLifecycleOwner` biometric AppLock, `FLAG_SECURE`, interactive Canvas trajectory chart, and native `Camera2` guided 35% ROI vision capture.

## Cloud Deployment (Render + PostgreSQL + HTTPS)
1. In Render Dashboard, choose **New -> Blueprint** (or create a Docker Web Service pointing to `v2/Dockerfile` with repo root context `.`).
2. Provision Managed PostgreSQL and set:
   - `FG_ENVIRONMENT=production`
   - `FG_JWT_SECRET=<32+ random chars>`
   - `FG_DATABASE_URL=<Render PostgreSQL Internal URL>`
3. Point `FlapGuard v2` Android app (**API -> Switch**) to `https://<your-service>.onrender.com`. Both the web PWA and mobile API run over HTTPS from the same origin.
