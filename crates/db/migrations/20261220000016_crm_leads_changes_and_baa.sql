-- CRM Lead Pipeline, ODP GPS Coverage, Service Change Requests, Lock-in Contracts & Digital BAA (CRM-01, CRM-02, CRM-06, CRM-07).

CREATE TABLE IF NOT EXISTS crm_leads (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    lead_code VARCHAR(32) NOT NULL UNIQUE,
    full_name VARCHAR(160) NOT NULL,
    company_name VARCHAR(160),
    customer_type VARCHAR(24) NOT NULL DEFAULT 'residential'
        CHECK (customer_type IN ('residential', 'corporate')),
    phone VARCHAR(32) NOT NULL,
    email VARCHAR(160),
    installation_address TEXT NOT NULL,
    latitude NUMERIC(9, 6),
    longitude NUMERIC(9, 6),
    branch_id UUID NOT NULL REFERENCES branches(id) ON DELETE RESTRICT,
    desired_package_id UUID REFERENCES service_packages(id) ON DELETE SET NULL,
    channel VARCHAR(32) NOT NULL
        CHECK (channel IN ('whatsapp', 'web', 'walk_in', 'referral', 'sales_field', 'social_media', 'other')),
    assigned_sales_id UUID REFERENCES users(id) ON DELETE SET NULL,
    status VARCHAR(24) NOT NULL DEFAULT 'new'
        CHECK (status IN ('new', 'survey', 'qualified', 'converted', 'lost')),
    lost_reason TEXT,
    nearest_odp_id UUID REFERENCES odp_boxes(id) ON DELETE SET NULL,
    estimated_cable_meters INTEGER CHECK (estimated_cable_meters IS NULL OR estimated_cable_meters >= 0),
    converted_customer_id UUID REFERENCES customers(id) ON DELETE SET NULL,
    converted_subscription_id UUID REFERENCES subscriptions(id) ON DELETE SET NULL,
    notes TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (
        (latitude IS NULL AND longitude IS NULL)
        OR (latitude BETWEEN -90 AND 90 AND longitude BETWEEN -180 AND 180)
    )
);

CREATE INDEX IF NOT EXISTS idx_crm_leads_status ON crm_leads (status, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_crm_leads_branch ON crm_leads (branch_id, status);
CREATE INDEX IF NOT EXISTS idx_crm_leads_assigned_sales ON crm_leads (assigned_sales_id);

ALTER TABLE subscriptions
    ADD COLUMN IF NOT EXISTS lock_in_months INTEGER NOT NULL DEFAULT 0
        CHECK (lock_in_months >= 0),
    ADD COLUMN IF NOT EXISTS contract_start_date DATE,
    ADD COLUMN IF NOT EXISTS contract_end_date DATE,
    ADD COLUMN IF NOT EXISTS early_termination_penalty_percent NUMERIC(8, 4) NOT NULL DEFAULT 100.0000
        CHECK (early_termination_penalty_percent BETWEEN 0 AND 100);

CREATE TABLE IF NOT EXISTS service_change_requests (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    subscription_id UUID NOT NULL REFERENCES subscriptions(id) ON DELETE RESTRICT,
    change_type VARCHAR(32) NOT NULL
        CHECK (change_type IN ('upgrade', 'downgrade', 'relocation', 'temporary_suspend')),
    effective_mode VARCHAR(32) NOT NULL DEFAULT 'immediate_prorata'
        CHECK (effective_mode IN ('immediate_prorata', 'next_cycle')),
    from_package_id UUID REFERENCES service_packages(id) ON DELETE SET NULL,
    to_package_id UUID REFERENCES service_packages(id) ON DELETE SET NULL,
    prorata_delta_amount NUMERIC(18, 4) NOT NULL DEFAULT 0,
    new_address TEXT,
    new_latitude NUMERIC(9, 6),
    new_longitude NUMERIC(9, 6),
    suspend_start_date DATE,
    suspend_end_date DATE,
    status VARCHAR(24) NOT NULL DEFAULT 'applied'
        CHECK (status IN ('scheduled', 'work_order_triggered', 'applied', 'cancelled')),
    reason TEXT,
    requested_by UUID,
    request_id VARCHAR(128) NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_service_change_requests_sub
    ON service_change_requests (subscription_id, created_at DESC);

CREATE TABLE IF NOT EXISTS activation_certificates (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    baa_number VARCHAR(64) NOT NULL UNIQUE,
    subscription_id UUID NOT NULL REFERENCES subscriptions(id) ON DELETE RESTRICT,
    activation_date DATE NOT NULL,
    technician_name VARCHAR(160) NOT NULL,
    customer_signer_name VARCHAR(160) NOT NULL,
    odp_code VARCHAR(64),
    odp_port INTEGER,
    lock_in_months INTEGER NOT NULL DEFAULT 0 CHECK (lock_in_months >= 0),
    pdf_size_bytes INTEGER NOT NULL CHECK (pdf_size_bytes > 0),
    pdf_sha256 VARCHAR(64) NOT NULL,
    created_by UUID,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_activation_certificates_sub
    ON activation_certificates (subscription_id, created_at DESC);

-- Seed CRM pipeline, service change & BAA permissions
INSERT INTO permissions (code, description) VALUES
    ('crm_lead:read', 'Read CRM leads, ODP coverage checks, service change requests, and BAA records'),
    ('crm_lead:write', 'Create, update, transition, and convert CRM leads'),
    ('crm_service_change:write', 'Submit upgrade/downgrade, relocation, and temporary suspend service change requests'),
    ('crm_baa:write', 'Generate digital Berita Acara Aktivasi (BAA) certificates and configure lock-in contracts')
ON CONFLICT (code) DO NOTHING;

INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id FROM roles r, permissions p
WHERE r.slug IN ('super_admin', 'sales_cs')
  AND p.code IN ('crm_lead:read', 'crm_lead:write', 'crm_service_change:write', 'crm_baa:write')
ON CONFLICT DO NOTHING;

INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id FROM roles r, permissions p
WHERE r.slug = 'field_technician'
  AND p.code IN ('crm_lead:read', 'crm_baa:write')
ON CONFLICT DO NOTHING;

INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id FROM roles r, permissions p
WHERE r.slug IN ('noc_engineer', 'finance_billing', 'finance_manager', 'auditor')
  AND p.code = 'crm_lead:read'
ON CONFLICT DO NOTHING;
