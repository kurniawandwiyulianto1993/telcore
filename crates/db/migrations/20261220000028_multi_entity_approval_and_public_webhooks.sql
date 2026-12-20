-- Issue #28: Multi-Entity/Multi-Company, Custom Approval Builder & Public API/Webhook (PLT-08, PLT-09, PLT-10)

CREATE TABLE IF NOT EXISTS legal_entities (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    code VARCHAR(32) NOT NULL UNIQUE,
    name VARCHAR(160) NOT NULL,
    entity_kind VARCHAR(32) NOT NULL CHECK (entity_kind IN ('parent', 'subsidiary', 'reseller')),
    parent_entity_id UUID REFERENCES legal_entities(id),
    npwp VARCHAR(32) NOT NULL UNIQUE,
    tax_address TEXT NOT NULL,
    invoice_prefix VARCHAR(32) NOT NULL UNIQUE,
    is_active BOOLEAN NOT NULL DEFAULT TRUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

INSERT INTO legal_entities (code, name, entity_kind, npwp, tax_address, invoice_prefix)
VALUES ('DEFAULT', 'PT Telcore Utama', 'parent', '000000000000000', 'Jakarta, Indonesia', 'TELCORE')
ON CONFLICT (code) DO NOTHING;

ALTER TABLE branches
    ADD COLUMN IF NOT EXISTS legal_entity_id UUID REFERENCES legal_entities(id);

ALTER TABLE invoices
    ADD COLUMN IF NOT EXISTS legal_entity_id UUID REFERENCES legal_entities(id);

CREATE INDEX IF NOT EXISTS idx_invoices_legal_entity_issue_date
    ON invoices(legal_entity_id, issue_date DESC);

CREATE TABLE IF NOT EXISTS entity_invoice_sequences (
    legal_entity_id UUID NOT NULL REFERENCES legal_entities(id) ON DELETE CASCADE,
    period_ym VARCHAR(6) NOT NULL,
    last_seq BIGINT NOT NULL DEFAULT 0,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (legal_entity_id, period_ym)
);

-- Custom Approval Workflow Builder (PLT-09)
CREATE TABLE IF NOT EXISTS approval_workflows (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    legal_entity_id UUID REFERENCES legal_entities(id),
    name VARCHAR(160) NOT NULL,
    resource_type VARCHAR(32) NOT NULL CHECK (resource_type IN ('discount', 'purchase_order', 'credit_note')),
    is_active BOOLEAN NOT NULL DEFAULT TRUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS approval_workflow_steps (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    workflow_id UUID NOT NULL REFERENCES approval_workflows(id) ON DELETE CASCADE,
    step_order INT NOT NULL CHECK (step_order > 0),
    approver_role VARCHAR(64) NOT NULL,
    min_threshold NUMERIC(18, 4) NOT NULL CHECK (min_threshold >= 0),
    max_threshold NUMERIC(18, 4),
    UNIQUE (workflow_id, step_order)
);

CREATE TABLE IF NOT EXISTS approval_requests (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    legal_entity_id UUID REFERENCES legal_entities(id),
    workflow_id UUID NOT NULL REFERENCES approval_workflows(id),
    resource_type VARCHAR(32) NOT NULL CHECK (resource_type IN ('discount', 'purchase_order', 'credit_note')),
    resource_id UUID NOT NULL,
    metric_value NUMERIC(18, 4) NOT NULL,
    current_step INT NOT NULL DEFAULT 1,
    total_steps INT NOT NULL CHECK (total_steps > 0),
    status VARCHAR(32) NOT NULL CHECK (status IN ('pending', 'approved', 'rejected')),
    requested_by UUID REFERENCES users(id),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_approval_requests_status
    ON approval_requests(status, created_at DESC);

CREATE TABLE IF NOT EXISTS approval_decisions (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    request_id UUID NOT NULL REFERENCES approval_requests(id) ON DELETE CASCADE,
    step_order INT NOT NULL,
    decision VARCHAR(16) NOT NULL CHECK (decision IN ('approved', 'rejected')),
    actor_id UUID REFERENCES users(id),
    actor_role VARCHAR(64) NOT NULL,
    notes TEXT,
    decided_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- Public REST API Keys & Outbound Webhooks (PLT-10)
CREATE TABLE IF NOT EXISTS public_api_keys (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    legal_entity_id UUID NOT NULL REFERENCES legal_entities(id),
    name VARCHAR(120) NOT NULL,
    key_prefix VARCHAR(32) NOT NULL,
    key_hash VARCHAR(64) NOT NULL UNIQUE,
    scopes TEXT[] NOT NULL DEFAULT ARRAY['read'],
    is_active BOOLEAN NOT NULL DEFAULT TRUE,
    last_used_at TIMESTAMPTZ,
    revoked_at TIMESTAMPTZ,
    created_by UUID REFERENCES users(id),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS webhook_subscriptions (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    legal_entity_id UUID NOT NULL REFERENCES legal_entities(id),
    name VARCHAR(120) NOT NULL,
    target_url TEXT NOT NULL,
    event_types TEXT[] NOT NULL,
    signing_secret_ciphertext BYTEA NOT NULL,
    signing_secret_nonce BYTEA NOT NULL,
    is_active BOOLEAN NOT NULL DEFAULT TRUE,
    max_attempts INT NOT NULL DEFAULT 5 CHECK (max_attempts BETWEEN 1 AND 20),
    created_by UUID REFERENCES users(id),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS webhook_deliveries (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    subscription_id UUID NOT NULL REFERENCES webhook_subscriptions(id) ON DELETE CASCADE,
    event_type VARCHAR(80) NOT NULL,
    event_id UUID NOT NULL,
    timestamp_unix BIGINT NOT NULL,
    payload JSONB NOT NULL,
    signature VARCHAR(128) NOT NULL,
    status VARCHAR(32) NOT NULL CHECK (status IN ('pending', 'retrying', 'delivered', 'failed')),
    attempts INT NOT NULL DEFAULT 0,
    max_attempts INT NOT NULL DEFAULT 5,
    next_attempt_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    last_http_status INT,
    last_error TEXT,
    delivered_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_webhook_deliveries_sub_created
    ON webhook_deliveries(subscription_id, created_at DESC);

-- Seed RBAC permissions for enterprise platform features
INSERT INTO permissions (code, description)
VALUES
    ('platform:read', 'Read multi-entity, approval workflows, API keys, and webhook delivery logs'),
    ('platform:write', 'Manage multi-entity, approval workflows, API keys, and outbound webhooks')
ON CONFLICT (code) DO NOTHING;

INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id
FROM roles r
JOIN permissions p ON p.code IN ('platform:read', 'platform:write')
WHERE r.slug = 'super_admin'
ON CONFLICT DO NOTHING;

INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id
FROM roles r
JOIN permissions p ON p.code = 'platform:read'
WHERE r.slug = 'auditor'
ON CONFLICT DO NOTHING;
