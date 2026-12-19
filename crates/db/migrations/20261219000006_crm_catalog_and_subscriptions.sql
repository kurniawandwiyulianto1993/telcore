-- CRM Service Package Catalog, Add-ons & Subscription State Machine (CRM-04, CRM-05).

CREATE TABLE IF NOT EXISTS service_packages (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    code VARCHAR(32) NOT NULL UNIQUE,
    name VARCHAR(160) NOT NULL,
    download_mbps INT NOT NULL CHECK (download_mbps > 0),
    upload_mbps INT NOT NULL CHECK (upload_mbps > 0),
    burst_ratio VARCHAR(64),
    fup_gb INT CHECK (fup_gb IS NULL OR fup_gb > 0),
    currency VARCHAR(3) NOT NULL DEFAULT 'IDR',
    otc_amount NUMERIC(18, 4) NOT NULL CHECK (otc_amount >= 0),
    mrc_amount NUMERIC(18, 4) NOT NULL CHECK (mrc_amount >= 0),
    sla_tier VARCHAR(24) NOT NULL
        CHECK (sla_tier IN ('best_effort', 'bronze', 'silver', 'gold', 'platinum')),
    radius_profile VARCHAR(96) NOT NULL,
    is_active BOOLEAN NOT NULL DEFAULT TRUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS service_addons (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    code VARCHAR(32) NOT NULL UNIQUE,
    name VARCHAR(160) NOT NULL,
    addon_kind VARCHAR(32) NOT NULL
        CHECK (addon_kind IN ('static_public_ip', 'extra_router_cpe', 'managed_wifi', 'other')),
    currency VARCHAR(3) NOT NULL DEFAULT 'IDR',
    otc_amount NUMERIC(18, 4) NOT NULL CHECK (otc_amount >= 0),
    mrc_amount NUMERIC(18, 4) NOT NULL CHECK (mrc_amount >= 0),
    is_active BOOLEAN NOT NULL DEFAULT TRUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS subscriptions (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    subscription_code VARCHAR(32) NOT NULL UNIQUE,
    customer_id UUID NOT NULL REFERENCES customers(id) ON DELETE RESTRICT,
    service_location_id UUID NOT NULL REFERENCES customer_service_locations(id) ON DELETE RESTRICT,
    package_id UUID NOT NULL REFERENCES service_packages(id) ON DELETE RESTRICT,
    status VARCHAR(24) NOT NULL DEFAULT 'draft'
        CHECK (status IN ('draft', 'survey', 'pending_install', 'provisioning', 'active', 'suspended', 'terminated')),
    discount_amount NUMERIC(18, 4) NOT NULL DEFAULT 0 CHECK (discount_amount >= 0),
    effective_date TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_subscriptions_customer_id ON subscriptions (customer_id);
CREATE INDEX IF NOT EXISTS idx_subscriptions_status ON subscriptions (status);

CREATE TABLE IF NOT EXISTS subscription_addons (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    subscription_id UUID NOT NULL REFERENCES subscriptions(id) ON DELETE CASCADE,
    addon_id UUID NOT NULL REFERENCES service_addons(id) ON DELETE RESTRICT,
    quantity INT NOT NULL DEFAULT 1 CHECK (quantity > 0),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (subscription_id, addon_id)
);

CREATE TABLE IF NOT EXISTS subscription_status_history (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    subscription_id UUID NOT NULL REFERENCES subscriptions(id) ON DELETE CASCADE,
    from_status VARCHAR(24),
    to_status VARCHAR(24) NOT NULL,
    effective_date TIMESTAMPTZ NOT NULL,
    reason TEXT,
    changed_by UUID,
    request_id VARCHAR(128) NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_subscription_status_history_sub_id
    ON subscription_status_history (subscription_id, created_at ASC);

-- Seed subscription & pricing override permissions
INSERT INTO permissions (code, description) VALUES
    ('subscription:read', 'Read customer subscriptions and status history'),
    ('subscription:write', 'Create subscriptions and transition subscription lifecycle states'),
    ('package:pricing_override', 'Override package pricing or grant subscription discounts')
ON CONFLICT (code) DO NOTHING;

INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id FROM roles r, permissions p
WHERE r.slug = 'super_admin'
  AND p.code IN ('subscription:read', 'subscription:write', 'package:pricing_override')
ON CONFLICT DO NOTHING;

INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id FROM roles r, permissions p
WHERE r.slug = 'finance_billing'
  AND p.code IN ('subscription:read', 'package:pricing_override')
ON CONFLICT DO NOTHING;

-- Sales & CS can read/write subscriptions, but CANNOT override package pricing/discounts
INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id FROM roles r, permissions p
WHERE r.slug = 'sales_cs'
  AND p.code IN ('subscription:read', 'subscription:write')
ON CONFLICT DO NOTHING;

-- Auditor gets strictly read-only permission
INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id FROM roles r, permissions p
WHERE r.slug = 'auditor'
  AND p.code = 'subscription:read'
ON CONFLICT DO NOTHING;
