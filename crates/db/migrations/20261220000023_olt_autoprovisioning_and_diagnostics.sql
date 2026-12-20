-- OLT Multi-Vendor Auto-Provisioning & One-Click Customer Service Diagnostics
-- Issue #24 (PRD OSS-06, OSS-07)

CREATE TABLE olt_unconfigured_onts (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    olt_device_id UUID NOT NULL REFERENCES network_devices(id) ON DELETE RESTRICT,
    pon_slot SMALLINT NOT NULL CHECK (pon_slot >= 0),
    pon_port SMALLINT NOT NULL CHECK (pon_port >= 0),
    onu_serial VARCHAR(64) NOT NULL,
    vendor_model VARCHAR(80),
    status VARCHAR(24) NOT NULL DEFAULT 'discovered' CHECK (status IN ('discovered', 'provisioned', 'ignored')),
    discovered_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    provisioned_at TIMESTAMPTZ,
    UNIQUE (olt_device_id, onu_serial)
);

CREATE INDEX idx_olt_unconfigured_onts_olt_status
    ON olt_unconfigured_onts (olt_device_id, status, discovered_at DESC);

CREATE TABLE olt_provisioning_logs (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    olt_device_id UUID NOT NULL REFERENCES network_devices(id) ON DELETE RESTRICT,
    subscription_id UUID NOT NULL REFERENCES subscriptions(id) ON DELETE RESTRICT,
    work_order_id UUID REFERENCES field_work_orders(id) ON DELETE SET NULL,
    vendor VARCHAR(24) NOT NULL CHECK (vendor IN ('zte', 'cdata', 'huawei')),
    pon_slot SMALLINT NOT NULL,
    pon_port SMALLINT NOT NULL,
    onu_id SMALLINT NOT NULL CHECK (onu_id BETWEEN 1 AND 128),
    onu_serial VARCHAR(64) NOT NULL,
    vlan_id INTEGER NOT NULL CHECK (vlan_id BETWEEN 1 AND 4094),
    tcont_id INTEGER NOT NULL CHECK (tcont_id BETWEEN 1 AND 128),
    gem_port_id INTEGER NOT NULL CHECK (gem_port_id BETWEEN 1 AND 4095),
    line_profile VARCHAR(80) NOT NULL,
    service_profile VARCHAR(80) NOT NULL,
    command_payload JSONB NOT NULL,
    vendor_response TEXT,
    status VARCHAR(24) NOT NULL CHECK (status IN ('succeeded', 'failed')),
    error_message TEXT,
    executed_by UUID REFERENCES users(id) ON DELETE SET NULL,
    executed_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX idx_olt_provisioning_logs_subscription
    ON olt_provisioning_logs (subscription_id, executed_at DESC);

CREATE INDEX idx_olt_provisioning_logs_work_order
    ON olt_provisioning_logs (work_order_id, executed_at DESC);

CREATE TABLE ont_optical_snapshots (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    subscription_id UUID NOT NULL REFERENCES subscriptions(id) ON DELETE RESTRICT,
    olt_device_id UUID NOT NULL REFERENCES network_devices(id) ON DELETE RESTRICT,
    onu_serial VARCHAR(64) NOT NULL,
    oper_status VARCHAR(24) NOT NULL CHECK (oper_status IN ('online', 'los', 'dying_gasp', 'offline')),
    rx_power_dbm NUMERIC(6, 2),
    tx_power_dbm NUMERIC(6, 2),
    temperature_c NUMERIC(5, 2),
    voltage_v NUMERIC(5, 2),
    health VARCHAR(16) NOT NULL CHECK (health IN ('optimal', 'warning', 'critical', 'los')),
    sampled_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX idx_ont_optical_snapshots_sub_sampled
    ON ont_optical_snapshots (subscription_id, sampled_at DESC);

CREATE TABLE service_traffic_samples (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    subscription_id UUID NOT NULL REFERENCES subscriptions(id) ON DELETE RESTRICT,
    rx_mbps NUMERIC(10, 2) NOT NULL CHECK (rx_mbps >= 0),
    tx_mbps NUMERIC(10, 2) NOT NULL CHECK (tx_mbps >= 0),
    sampled_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX idx_service_traffic_samples_sub_sampled
    ON service_traffic_samples (subscription_id, sampled_at DESC);

-- RBAC permissions for OLT Auto-Provisioning (OSS-06) & One-Click Diagnostics (OSS-07)
INSERT INTO permissions (code, description) VALUES
    ('olt:provision', 'Discover unconfigured ONTs and execute multi-vendor OLT auto-provisioning'),
    ('diagnostics:read', 'View one-click customer service diagnostics (ONT optical status, PPPoE session, real-time traffic)')
ON CONFLICT (code) DO NOTHING;

INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id
FROM roles r
JOIN permissions p ON p.code = 'olt:provision'
WHERE r.slug IN ('super_admin', 'noc_engineer', 'field_technician')
ON CONFLICT DO NOTHING;

INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id
FROM roles r
JOIN permissions p ON p.code = 'diagnostics:read'
WHERE r.slug IN ('super_admin', 'noc_engineer', 'sales_cs', 'field_technician', 'auditor')
ON CONFLICT DO NOTHING;
