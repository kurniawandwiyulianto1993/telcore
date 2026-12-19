-- Dunning Engine, Promise-to-Pay (PTP) & Mass-Isolation Circuit Breaker (BIL-07).

CREATE TABLE IF NOT EXISTS dunning_policies (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    code VARCHAR(64) NOT NULL UNIQUE,
    name VARCHAR(160) NOT NULL,
    reminder_offsets_days INT[] NOT NULL DEFAULT ARRAY[-5, -1, 1],
    grace_period_days INT NOT NULL DEFAULT 3 CHECK (grace_period_days >= 0),
    late_fee_flat NUMERIC(18, 4) NOT NULL DEFAULT 0 CHECK (late_fee_flat >= 0),
    late_fee_percent NUMERIC(8, 4) NOT NULL DEFAULT 0 CHECK (late_fee_percent >= 0),
    circuit_breaker_max_percent NUMERIC(8, 4) NOT NULL DEFAULT 5.0000
        CHECK (circuit_breaker_max_percent > 0 AND circuit_breaker_max_percent <= 100),
    circuit_breaker_min_active_base INT NOT NULL DEFAULT 20
        CHECK (circuit_breaker_min_active_base >= 0),
    is_active BOOLEAN NOT NULL DEFAULT TRUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

INSERT INTO dunning_policies (
    code,
    name,
    reminder_offsets_days,
    grace_period_days,
    late_fee_flat,
    late_fee_percent,
    circuit_breaker_max_percent,
    circuit_breaker_min_active_base
)
VALUES (
    'default',
    'Default ISP Dunning Policy',
    ARRAY[-5, -1, 1],
    3,
    0,
    0,
    5.0000,
    20
)
ON CONFLICT (code) DO NOTHING;

CREATE TABLE IF NOT EXISTS promise_to_pay (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    subscription_id UUID NOT NULL REFERENCES subscriptions(id) ON DELETE RESTRICT,
    invoice_id UUID REFERENCES invoices(id) ON DELETE SET NULL,
    promised_until DATE NOT NULL,
    reason TEXT NOT NULL,
    status VARCHAR(24) NOT NULL DEFAULT 'active'
        CHECK (status IN ('active', 'fulfilled', 'expired', 'revoked')),
    granted_by UUID,
    granted_by_username VARCHAR(128),
    request_id VARCHAR(128) NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE UNIQUE INDEX IF NOT EXISTS idx_promise_to_pay_one_active_per_sub
    ON promise_to_pay (subscription_id)
    WHERE status = 'active';

CREATE INDEX IF NOT EXISTS idx_promise_to_pay_sub_status
    ON promise_to_pay (subscription_id, status, promised_until);

CREATE TABLE IF NOT EXISTS dunning_executions (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    run_date DATE NOT NULL,
    trace_id VARCHAR(128) NOT NULL,
    policy_code VARCHAR(64) NOT NULL,
    subscription_id UUID REFERENCES subscriptions(id) ON DELETE SET NULL,
    invoice_id UUID REFERENCES invoices(id) ON DELETE SET NULL,
    action VARCHAR(32) NOT NULL
        CHECK (action IN ('reminder', 'skipped_ptp', 'suspended', 'circuit_breaker_tripped', 'resumed')),
    stage VARCHAR(32),
    channel VARCHAR(32),
    late_fee_amount NUMERIC(18, 4) NOT NULL DEFAULT 0 CHECK (late_fee_amount >= 0),
    details JSONB NOT NULL DEFAULT '{}'::jsonb,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_dunning_executions_run_date
    ON dunning_executions (run_date DESC, created_at DESC);

CREATE INDEX IF NOT EXISTS idx_dunning_executions_subscription
    ON dunning_executions (subscription_id, created_at DESC);

-- Seed Dunning & Promise-to-Pay RBAC permissions
INSERT INTO permissions (code, description) VALUES
    ('dunning:read', 'Read dunning policies, promise-to-pay records, and execution logs'),
    ('dunning:write', 'Manage dunning policies, grant promise-to-pay, run dunning cycles, and trigger auto-resume')
ON CONFLICT (code) DO NOTHING;

INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id FROM roles r, permissions p
WHERE r.slug IN ('super_admin', 'finance_billing', 'finance_manager', 'sales_cs')
  AND p.code IN ('dunning:read', 'dunning:write')
ON CONFLICT DO NOTHING;

INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id FROM roles r, permissions p
WHERE r.slug IN ('noc_engineer', 'auditor')
  AND p.code = 'dunning:read'
ON CONFLICT DO NOTHING;
