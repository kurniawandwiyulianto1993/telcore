-- ERP-side mapping of subscriptions to FreeRADIUS AAA accounts (credentials stored in encrypted_secrets)
-- Issue #14 (PRD OSS-01, NFR Failure Isolation)

CREATE TABLE subscription_radius_accounts (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    subscription_id UUID NOT NULL UNIQUE REFERENCES subscriptions(id) ON DELETE RESTRICT,
    username VARCHAR(64) NOT NULL UNIQUE,
    access_method VARCHAR(16) NOT NULL CHECK (access_method IN ('pppoe', 'ipoe')),
    password_secret_id UUID REFERENCES encrypted_secrets(id) ON DELETE RESTRICT,
    isolation_group VARCHAR(64) NOT NULL DEFAULT 'isolir-group',
    sync_status VARCHAR(24) NOT NULL DEFAULT 'pending' CHECK (sync_status IN ('pending', 'synced', 'failed')),
    last_synced_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX idx_subscription_radius_accounts_sync_status
    ON subscription_radius_accounts (sync_status);

INSERT INTO permissions (code, description) VALUES
    ('radius:read', 'View FreeRADIUS AAA accounts, active radacct sessions, and quota usage'),
    ('radius:write', 'Manage FreeRADIUS PPPoE/IPoE credentials and trigger AAA synchronization')
ON CONFLICT (code) DO NOTHING;

INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id
FROM roles r
JOIN permissions p ON p.code IN ('radius:read', 'radius:write')
WHERE r.slug IN ('super_admin', 'noc_engineer')
ON CONFLICT DO NOTHING;

INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id
FROM roles r
JOIN permissions p ON p.code = 'radius:read'
WHERE r.slug IN ('field_technician', 'auditor')
ON CONFLICT DO NOTHING;
