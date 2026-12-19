-- Network Provisioning Command Queue & NAS CoA/Disconnect Strategy Configuration
-- Issue #15 (PRD OSS-02, OSS-05)

CREATE TABLE nas_coa_configs (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    device_id UUID REFERENCES network_devices(id) ON DELETE RESTRICT,
    nas_ip INET NOT NULL UNIQUE,
    coa_port INTEGER NOT NULL DEFAULT 3799 CHECK (coa_port BETWEEN 1 AND 65535),
    vendor_profile VARCHAR(32) NOT NULL DEFAULT 'standard' CHECK (vendor_profile IN ('accel_ppp', 'mikrotik', 'standard')),
    strategy VARCHAR(16) NOT NULL DEFAULT 'coa' CHECK (strategy IN ('coa', 'disconnect')),
    secret_id UUID REFERENCES encrypted_secrets(id) ON DELETE RESTRICT,
    timeout_ms INTEGER NOT NULL DEFAULT 3000 CHECK (timeout_ms > 0),
    is_active BOOLEAN NOT NULL DEFAULT TRUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE network_provisioning_jobs (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    idempotency_key VARCHAR(128) NOT NULL UNIQUE,
    trace_id VARCHAR(128) NOT NULL,
    subscription_id UUID NOT NULL REFERENCES subscriptions(id) ON DELETE RESTRICT,
    event_type VARCHAR(32) NOT NULL CHECK (
        event_type IN (
            'service.activated',
            'service.suspended',
            'service.resumed',
            'service.plan_changed',
            'service.terminated'
        )
    ),
    username VARCHAR(64) NOT NULL,
    nas_ip INET NOT NULL,
    coa_port INTEGER NOT NULL DEFAULT 3799 CHECK (coa_port BETWEEN 1 AND 65535),
    strategy VARCHAR(16) NOT NULL CHECK (strategy IN ('coa', 'disconnect')),
    packet_type VARCHAR(24) NOT NULL CHECK (packet_type IN ('coa_request', 'disconnect_request')),
    payload JSONB NOT NULL DEFAULT '{}'::jsonb,
    status VARCHAR(16) NOT NULL DEFAULT 'queued' CHECK (
        status IN ('queued', 'running', 'succeeded', 'retrying', 'failed')
    ),
    attempts INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    max_attempts INTEGER NOT NULL DEFAULT 5 CHECK (max_attempts >= 1),
    next_attempt_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    nas_response_code VARCHAR(32),
    nas_response_message TEXT,
    last_error TEXT,
    completed_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX idx_network_provisioning_jobs_due
    ON network_provisioning_jobs (status, next_attempt_at)
    WHERE status IN ('queued', 'retrying');

CREATE INDEX idx_network_provisioning_jobs_subscription
    ON network_provisioning_jobs (subscription_id, created_at DESC);
