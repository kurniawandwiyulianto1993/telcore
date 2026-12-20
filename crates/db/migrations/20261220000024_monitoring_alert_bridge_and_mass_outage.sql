-- Monitoring Alert Bridge (Zabbix/Prometheus) & Parent-Child Mass Outage Ticketing
-- Issue #25 (PRD OSS-08, TKT-06)

ALTER TABLE tickets
    ADD COLUMN IF NOT EXISTS parent_ticket_id UUID REFERENCES tickets(id) ON DELETE SET NULL,
    ADD COLUMN IF NOT EXISTS is_mass_outage_parent BOOLEAN NOT NULL DEFAULT FALSE;

DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM pg_constraint WHERE conname = 'chk_tickets_no_self_parent'
    ) THEN
        ALTER TABLE tickets
            ADD CONSTRAINT chk_tickets_no_self_parent
            CHECK (parent_ticket_id IS NULL OR parent_ticket_id <> id);
    END IF;
END $$;

CREATE INDEX IF NOT EXISTS idx_tickets_parent_ticket_id
    ON tickets (parent_ticket_id)
    WHERE parent_ticket_id IS NOT NULL;

CREATE TABLE IF NOT EXISTS monitoring_alerts (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    source VARCHAR(24) NOT NULL CHECK (source IN ('zabbix', 'prometheus')),
    external_alert_id VARCHAR(128) NOT NULL,
    status VARCHAR(16) NOT NULL CHECK (status IN ('firing', 'resolved')),
    severity VARCHAR(32) NOT NULL,
    summary VARCHAR(200) NOT NULL,
    target_kind VARCHAR(24) NOT NULL CHECK (target_kind IN ('olt', 'pon_port', 'odp')),
    olt_device_id UUID REFERENCES network_devices(id) ON DELETE SET NULL,
    olt_pon_port_id UUID REFERENCES olt_pon_ports(id) ON DELETE SET NULL,
    odp_id UUID REFERENCES odp_boxes(id) ON DELETE SET NULL,
    incident_ticket_id UUID REFERENCES tickets(id) ON DELETE SET NULL,
    affected_customer_count INTEGER NOT NULL DEFAULT 0 CHECK (affected_customer_count >= 0),
    raw_payload JSONB NOT NULL,
    fired_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    resolved_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (source, external_alert_id)
);

CREATE INDEX IF NOT EXISTS idx_monitoring_alerts_status_fired
    ON monitoring_alerts (status, fired_at DESC);

CREATE TABLE IF NOT EXISTS mass_outage_notifications (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    parent_ticket_id UUID NOT NULL REFERENCES tickets(id) ON DELETE CASCADE,
    child_ticket_id UUID NOT NULL REFERENCES tickets(id) ON DELETE CASCADE,
    customer_id UUID REFERENCES customers(id) ON DELETE SET NULL,
    channel VARCHAR(24) NOT NULL DEFAULT 'whatsapp',
    message TEXT NOT NULL,
    status VARCHAR(24) NOT NULL DEFAULT 'queued' CHECK (status IN ('queued', 'sent', 'failed')),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_mass_outage_notifications_parent
    ON mass_outage_notifications (parent_ticket_id, created_at DESC);

-- RBAC permissions for Monitoring Alert Bridge (OSS-08)
INSERT INTO permissions (code, description) VALUES
    ('monitoring:read', 'View monitoring alerts from Zabbix/Prometheus and topology impact analysis'),
    ('monitoring:write', 'Manage monitoring alert bridge rules and mass outage linkages')
ON CONFLICT (code) DO NOTHING;

INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id
FROM roles r
JOIN permissions p ON p.code IN ('monitoring:read', 'monitoring:write')
WHERE r.slug IN ('super_admin', 'noc_engineer')
ON CONFLICT DO NOTHING;

INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id
FROM roles r
JOIN permissions p ON p.code = 'monitoring:read'
WHERE r.slug IN ('sales_cs', 'auditor')
ON CONFLICT DO NOTHING;
