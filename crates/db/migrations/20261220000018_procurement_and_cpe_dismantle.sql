-- Basic Procurement Workflow (PR -> Approval -> PO -> Goods Receipt with Bulk SN/MAC) & CPE Dismantle Work Orders on Termination (INV-04, INV-05).

-- 1. Seed COA for CPE replacement penalty revenue
INSERT INTO chart_of_accounts (code, name, category, normal_side) VALUES
    ('4210', 'Pendapatan Denda Penggantian Perangkat CPE', 'revenue', 'credit')
ON CONFLICT (code) DO NOTHING;

-- Extend journal_entries reference_type constraint with cpe_replacement_penalty
ALTER TABLE journal_entries
    DROP CONSTRAINT IF EXISTS journal_entries_reference_type_check;

ALTER TABLE journal_entries
    ADD CONSTRAINT journal_entries_reference_type_check
    CHECK (reference_type IN (
        'invoice_issued',
        'payment_received',
        'deposit_applied',
        'credit_note_approved',
        'debit_note_approved',
        'deferred_revenue_recognition',
        'inventory_inbound',
        'inventory_consumed',
        'inventory_scrap',
        'inventory_returned',
        'cpe_replacement_penalty'
    ));

-- 2. Purchase Requests (PR)
CREATE TABLE IF NOT EXISTS purchase_requests (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    pr_number VARCHAR(64) NOT NULL UNIQUE,
    branch_id UUID REFERENCES branches(id) ON DELETE RESTRICT,
    target_warehouse_id UUID NOT NULL REFERENCES inventory_warehouses(id) ON DELETE RESTRICT,
    item_id UUID NOT NULL REFERENCES inventory_items(id) ON DELETE RESTRICT,
    requested_qty NUMERIC(18, 4) NOT NULL CHECK (requested_qty > 0),
    estimated_unit_cost NUMERIC(18, 4) NOT NULL DEFAULT 0 CHECK (estimated_unit_cost >= 0),
    status VARCHAR(24) NOT NULL DEFAULT 'draft'
        CHECK (status IN ('draft', 'submitted', 'approved', 'rejected', 'converted_to_po')),
    requested_by UUID REFERENCES users(id) ON DELETE SET NULL,
    approved_by UUID REFERENCES users(id) ON DELETE SET NULL,
    approved_at TIMESTAMPTZ,
    rejection_reason TEXT,
    notes TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_purchase_requests_status
    ON purchase_requests (status, created_at DESC);

-- 3. Purchase Orders (PO)
CREATE TABLE IF NOT EXISTS purchase_orders (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    po_number VARCHAR(64) NOT NULL UNIQUE,
    purchase_request_id UUID NOT NULL UNIQUE REFERENCES purchase_requests(id) ON DELETE RESTRICT,
    vendor_name VARCHAR(160) NOT NULL,
    target_warehouse_id UUID NOT NULL REFERENCES inventory_warehouses(id) ON DELETE RESTRICT,
    item_id UUID NOT NULL REFERENCES inventory_items(id) ON DELETE RESTRICT,
    ordered_qty NUMERIC(18, 4) NOT NULL CHECK (ordered_qty > 0),
    received_qty NUMERIC(18, 4) NOT NULL DEFAULT 0 CHECK (received_qty >= 0 AND received_qty <= ordered_qty),
    unit_cost NUMERIC(18, 4) NOT NULL DEFAULT 0 CHECK (unit_cost >= 0),
    status VARCHAR(24) NOT NULL DEFAULT 'issued'
        CHECK (status IN ('issued', 'partially_received', 'received', 'cancelled')),
    issued_by UUID REFERENCES users(id) ON DELETE SET NULL,
    notes TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_purchase_orders_status
    ON purchase_orders (status, created_at DESC);

-- 4. Goods Receipts (GR) & Bulk Serialized CPE Registration Link
CREATE TABLE IF NOT EXISTS goods_receipts (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    gr_number VARCHAR(64) NOT NULL UNIQUE,
    purchase_order_id UUID NOT NULL REFERENCES purchase_orders(id) ON DELETE RESTRICT,
    warehouse_id UUID NOT NULL REFERENCES inventory_warehouses(id) ON DELETE RESTRICT,
    item_id UUID NOT NULL REFERENCES inventory_items(id) ON DELETE RESTRICT,
    received_qty NUMERIC(18, 4) NOT NULL CHECK (received_qty > 0),
    unit_cost NUMERIC(18, 4) NOT NULL DEFAULT 0 CHECK (unit_cost >= 0),
    total_value NUMERIC(18, 4) NOT NULL DEFAULT 0 CHECK (total_value >= 0),
    stock_ledger_id UUID REFERENCES inventory_stock_ledger(id) ON DELETE RESTRICT,
    journal_entry_id UUID REFERENCES journal_entries(id) ON DELETE RESTRICT,
    received_by UUID REFERENCES users(id) ON DELETE SET NULL,
    notes TEXT,
    trace_id VARCHAR(128) NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_goods_receipts_po
    ON goods_receipts (purchase_order_id, created_at DESC);

CREATE TABLE IF NOT EXISTS goods_receipt_serials (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    goods_receipt_id UUID NOT NULL REFERENCES goods_receipts(id) ON DELETE CASCADE,
    serialized_device_id UUID NOT NULL REFERENCES serialized_devices(id) ON DELETE RESTRICT,
    serial_number VARCHAR(64) NOT NULL,
    mac_address VARCHAR(32),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_goods_receipt_serials_gr
    ON goods_receipt_serials (goods_receipt_id);

-- 5. CPE Dismantle / Retrieval Work Orders (triggered automatically on subscription termination)
CREATE TABLE IF NOT EXISTS cpe_dismantle_orders (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    work_order_number VARCHAR(64) NOT NULL UNIQUE,
    subscription_id UUID NOT NULL REFERENCES subscriptions(id) ON DELETE RESTRICT,
    serialized_device_id UUID NOT NULL REFERENCES serialized_devices(id) ON DELETE RESTRICT,
    status VARCHAR(32) NOT NULL DEFAULT 'pending'
        CHECK (status IN (
            'pending',
            'assigned',
            'pulled_in_transit',
            'returned_to_warehouse',
            'penalty_billed',
            'cancelled'
        )),
    assigned_technician_id UUID REFERENCES users(id) ON DELETE SET NULL,
    return_warehouse_id UUID REFERENCES inventory_warehouses(id) ON DELETE RESTRICT,
    replacement_penalty_amount NUMERIC(18, 4) CHECK (replacement_penalty_amount IS NULL OR replacement_penalty_amount > 0),
    penalty_journal_entry_id UUID REFERENCES journal_entries(id) ON DELETE RESTRICT,
    notes TEXT,
    triggered_by UUID REFERENCES users(id) ON DELETE SET NULL,
    trace_id VARCHAR(128) NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE UNIQUE INDEX IF NOT EXISTS uq_cpe_dismantle_open_device
    ON cpe_dismantle_orders (serialized_device_id)
    WHERE status IN ('pending', 'assigned', 'pulled_in_transit');

CREATE INDEX IF NOT EXISTS idx_cpe_dismantle_subscription
    ON cpe_dismantle_orders (subscription_id, status);

-- 6. RBAC Permissions for Procurement & Dismantle
INSERT INTO permissions (code, description) VALUES
    ('procurement:read', 'Read purchase requests, purchase orders, goods receipts, and CPE dismantle work orders'),
    ('procurement:write', 'Create/approve purchase requests, issue POs, record goods receipts, and manage CPE dismantle orders')
ON CONFLICT (code) DO NOTHING;

INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id
FROM roles r
JOIN permissions p ON p.code = 'procurement:write'
WHERE r.slug IN ('super_admin', 'warehouse_procurement', 'finance_accounting', 'field_technician')
ON CONFLICT DO NOTHING;

INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id
FROM roles r
JOIN permissions p ON p.code = 'procurement:read'
WHERE r.slug IN ('super_admin', 'warehouse_procurement', 'finance_accounting', 'field_technician', 'noc_engineer', 'auditor')
ON CONFLICT DO NOTHING;
