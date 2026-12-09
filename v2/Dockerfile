# Stage 1: Build React + TypeScript PWA
FROM node:22-alpine AS web-builder
WORKDIR /web
COPY v2/web/package.json v2/web/package-lock.json ./
RUN npm ci --no-audit --no-fund
COPY v2/web/ ./
RUN npm run build

# Stage 2: Production Python FastAPI + Conformal ML + Single-Origin SPA Host
FROM python:3.11-slim AS runtime
ENV PYTHONDONTWRITEBYTECODE=1 \
    PYTHONUNBUFFERED=1

WORKDIR /app

COPY v2/backend/requirements.txt ./requirements.txt
RUN pip install --no-cache-dir -r requirements.txt

COPY v2/backend/ ./
COPY --from=web-builder /web/dist ./static_web

RUN useradd --create-home --uid 10001 appuser && chown -R appuser:appuser /app
USER appuser

EXPOSE 8000

# Single worker preserves in-process hash-chained audit lock; scale horizontally with Postgres advisory locks
CMD ["sh", "-c", "alembic upgrade head && uvicorn app.main:app --host 0.0.0.0 --port ${PORT:-8000} --workers 1 --proxy-headers --forwarded-allow-ips='*'" ]
