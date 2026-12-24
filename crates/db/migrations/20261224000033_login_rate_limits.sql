-- Shared PostgreSQL backing store for login failure rate limiting (SEC-02).
-- Supports per-(identifier, client_ip) and per-client_ip scopes with progressive backoff.
CREATE TABLE IF NOT EXISTS login_rate_limits (
    bucket_key TEXT PRIMARY KEY,
    scope TEXT NOT NULL CHECK (scope IN ('pair', 'ip')),
    failure_count INTEGER NOT NULL DEFAULT 0 CHECK (failure_count >= 0),
    window_start TIMESTAMPTZ NOT NULL,
    expires_at TIMESTAMPTZ NOT NULL,
    locked_until TIMESTAMPTZ,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_login_rate_limits_expires_at
    ON login_rate_limits (expires_at);
