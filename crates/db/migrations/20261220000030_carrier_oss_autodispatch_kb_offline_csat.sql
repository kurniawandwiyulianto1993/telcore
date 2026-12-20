-- Issue #30: B2B/Carrier OSS (ASN/BGP/Metro-E/Cross-Connect), Auto-Dispatch,
-- Knowledge Base & Runbook, Offline PWA WO Sync, and CSAT/NPS Analytics

CREATE TABLE IF NOT EXISTS carrier_services (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    subscription_id UUID NOT NULL REFERENCES subscriptions(id) ON DELETE RESTRICT,
    service_type VARCHAR(32) NOT NULL CHECK (service_type IN ('bgp_transit', 'metro_e', 'leased_line', 'cross_connect')),
    asn BIGINT CHECK (asn IS NULL OR (asn >= 1 AND asn <= 4294967294)),
    bgp_peer_ip TEXT,
    vlan_id INT CHECK (vlan_id IS NULL OR (vlan_id >= 1 AND vlan_id <= 4094)),
    svlan_id INT CHECK (svlan_id IS NULL OR (svlan_id >= 1 AND svlan_id <= 4094)),
    bandwidth_mbps INT NOT NULL CHECK (bandwidth_mbps > 0),
    circuit_id VARCHAR(80) NOT NULL UNIQUE,
    dc_facility VARCHAR(120),
    patch_panel_ref VARCHAR(120),
    loa_reference VARCHAR(120),
    status VARCHAR(24) NOT NULL DEFAULT 'active' CHECK (status IN ('provisioning', 'active', 'suspended', 'terminated')),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS technician_profiles (
    user_id UUID PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    latitude DOUBLE PRECISION NOT NULL,
    longitude DOUBLE PRECISION NOT NULL,
    skills TEXT[] NOT NULL DEFAULT ARRAY[]::TEXT[],
    is_available BOOLEAN NOT NULL DEFAULT TRUE,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS kb_articles (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    slug VARCHAR(120) NOT NULL UNIQUE,
    title VARCHAR(200) NOT NULL,
    category VARCHAR(48) NOT NULL,
    body_markdown TEXT NOT NULL,
    tags TEXT[] NOT NULL DEFAULT ARRAY[]::TEXT[],
    is_published BOOLEAN NOT NULL DEFAULT TRUE,
    created_by UUID REFERENCES users(id),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS offline_wo_sync_logs (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    client_sync_id VARCHAR(128) NOT NULL UNIQUE,
    work_order_id UUID NOT NULL REFERENCES field_work_orders(id) ON DELETE RESTRICT,
    technician_id UUID REFERENCES users(id),
    notes TEXT NOT NULL DEFAULT '',
    photos_json JSONB NOT NULL DEFAULT '[]'::jsonb,
    synced_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS csat_nps_surveys (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    ticket_id UUID NOT NULL UNIQUE REFERENCES tickets(id) ON DELETE RESTRICT,
    technician_id UUID REFERENCES users(id),
    customer_id UUID NOT NULL REFERENCES customers(id) ON DELETE RESTRICT,
    channel VARCHAR(24) NOT NULL CHECK (channel IN ('whatsapp', 'email', 'portal')),
    csat_score INT NOT NULL CHECK (csat_score BETWEEN 1 AND 5),
    nps_score INT NOT NULL CHECK (nps_score BETWEEN 0 AND 10),
    feedback TEXT NOT NULL DEFAULT '',
    submitted_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_csat_nps_technician ON csat_nps_surveys (technician_id, submitted_at DESC);

-- Seed RBAC permissions for Issue #30
INSERT INTO permissions (code, description) VALUES
    ('ops:read', 'Read carrier services, auto-dispatch, KB articles, and CSAT/NPS analytics'),
    ('ops:write', 'Manage carrier services, technician profiles, KB articles, offline sync, and CSAT/NPS')
ON CONFLICT (code) DO NOTHING;

INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id
FROM roles r
JOIN permissions p ON p.code IN ('ops:read', 'ops:write')
WHERE r.slug IN ('super_admin', 'noc_engineer', 'field_technician', 'sales_cs')
ON CONFLICT DO NOTHING;

INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id
FROM roles r
JOIN permissions p ON p.code = 'ops:read'
WHERE r.slug = 'auditor'
ON CONFLICT DO NOTHING;
