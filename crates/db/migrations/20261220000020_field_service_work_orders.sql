-- Field Service Work Orders, Technician Visibility Isolation, Mobile PWA Capture & ACID Order-to-Activate / Incident-to-Resolution Orchestration (TKT-05).

-- 1. Field Service Work Orders
CREATE TABLE IF NOT EXISTS field_work_orders (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    wo_number VARCHAR(64) NOT NULL UNIQUE,
    wo_kind VARCHAR(32) NOT NULL
        CHECK (wo_kind IN ('psb_installation', 'incident_repair', 'relocation', 'dismantle')),
    status VARCHAR(24) NOT NULL DEFAULT 'assigned'
        CHECK (status IN ('assigned', 'accepted', 'checked_in', 'completed', 'cancelled')),
    branch_id UUID REFERENCES branches(id) ON DELETE RESTRICT,
    ticket_id UUID REFERENCES tickets(id) ON DELETE RESTRICT,
    subscription_id UUID NOT NULL REFERENCES subscriptions(id) ON DELETE RESTRICT,
    assigned_technician_id UUID NOT NULL REFERENCES users(id) ON DELETE RESTRICT,
    team_id UUID,
    scheduled_at TIMESTAMPTZ NOT NULL,
    accepted_at TIMESTAMPTZ,
    checked_in_at TIMESTAMPTZ,
    checkin_latitude DOUBLE PRECISION,
    checkin_longitude DOUBLE PRECISION,
    optical_rx_dbm NUMERIC(6, 2),
    optical_signal_quality VARCHAR(16)
        CHECK (optical_signal_quality IS NULL OR optical_signal_quality IN ('good', 'warning', 'critical')),
    installed_device_id UUID REFERENCES serialized_devices(id) ON DELETE RESTRICT,
    replaced_device_id UUID REFERENCES serialized_devices(id) ON DELETE RESTRICT,
    odp_id UUID REFERENCES odp_boxes(id) ON DELETE RESTRICT,
    odp_port_number INT CHECK (odp_port_number IS NULL OR odp_port_number >= 1),
    first_invoice_id UUID REFERENCES invoices(id) ON DELETE RESTRICT,
    baa_signer_name VARCHAR(160),
    baa_signature_data TEXT,
    installation_photo_keys TEXT[] NOT NULL DEFAULT '{}',
    notes TEXT,
    completed_at TIMESTAMPTZ,
    created_by UUID REFERENCES users(id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_field_wo_tech_status
    ON field_work_orders (assigned_technician_id, status, scheduled_at ASC);

CREATE INDEX IF NOT EXISTS idx_field_wo_team_status
    ON field_work_orders (team_id, status)
    WHERE team_id IS NOT NULL;

CREATE INDEX IF NOT EXISTS idx_field_wo_subscription
    ON field_work_orders (subscription_id, created_at DESC);

-- 2. Work Order Consumable Material Usages (linked to immutable inventory_stock_ledger)
CREATE TABLE IF NOT EXISTS work_order_material_usages (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    work_order_id UUID NOT NULL REFERENCES field_work_orders(id) ON DELETE CASCADE,
    warehouse_id UUID NOT NULL REFERENCES inventory_warehouses(id) ON DELETE RESTRICT,
    item_id UUID NOT NULL REFERENCES inventory_items(id) ON DELETE RESTRICT,
    quantity NUMERIC(18, 4) NOT NULL CHECK (quantity > 0),
    stock_ledger_id UUID NOT NULL REFERENCES inventory_stock_ledger(id) ON DELETE RESTRICT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_wo_material_usages_wo
    ON work_order_material_usages (work_order_id);

-- 3. RBAC Permissions for Field Service
INSERT INTO permissions (code, description) VALUES
    ('field_service:read', 'Read field service work orders and material usages'),
    ('field_service:write', 'Assign, accept, check-in, and complete field service work orders')
ON CONFLICT (code) DO NOTHING;

INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id
FROM roles r
JOIN permissions p ON p.code = 'field_service:write'
WHERE r.slug IN ('super_admin', 'noc_engineer', 'field_technician', 'sales_cs')
ON CONFLICT DO NOTHING;

INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id
FROM roles r
JOIN permissions p ON p.code = 'field_service:read'
WHERE r.slug IN ('super_admin', 'noc_engineer', 'field_technician', 'sales_cs', 'warehouse_procurement', 'auditor')
ON CONFLICT DO NOTHING;
