-- Multi-Warehouse Inventory, Technician Van Stock, Serialized CPE (SN/MAC), Consumables & ACC-01 Sub-Ledger Integration (INV-01, INV-02, INV-03).

-- 1. Seed Inventory & COGS Chart of Accounts (ACC-01)
INSERT INTO chart_of_accounts (code, name, category, normal_side) VALUES
    ('1130', 'Persediaan Perangkat & Material (Inventory)', 'asset', 'debit'),
    ('2140', 'Hutang Pembelian Persediaan (GRNI)', 'liability', 'credit'),
    ('5110', 'Beban Instalasi & Pemakaian Material (COGS)', 'expense', 'debit'),
    ('5120', 'Beban Kerusakan & Scrap Perangkat', 'expense', 'debit')
ON CONFLICT (code) DO NOTHING;

-- Allow inventory reference types in double-entry journal_entries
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
        'inventory_returned'
    ));

-- 2. Multi-Warehouse & Technician Van Stock
CREATE TABLE IF NOT EXISTS inventory_warehouses (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    code VARCHAR(32) NOT NULL UNIQUE,
    name VARCHAR(160) NOT NULL,
    warehouse_kind VARCHAR(24) NOT NULL
        CHECK (warehouse_kind IN ('central', 'branch_pop', 'van_stock')),
    branch_id UUID REFERENCES branches(id) ON DELETE RESTRICT,
    technician_user_id UUID REFERENCES users(id) ON DELETE RESTRICT,
    is_active BOOLEAN NOT NULL DEFAULT TRUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_inventory_warehouses_kind
    ON inventory_warehouses (warehouse_kind, branch_id);

-- 3. Inventory Item Catalog (Serialized CPE & Consumables)
CREATE TABLE IF NOT EXISTS inventory_items (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    sku VARCHAR(64) NOT NULL UNIQUE,
    name VARCHAR(160) NOT NULL,
    item_kind VARCHAR(24) NOT NULL
        CHECK (item_kind IN ('serialized', 'consumable')),
    category VARCHAR(64) NOT NULL,
    uom VARCHAR(24) NOT NULL DEFAULT 'unit',
    standard_unit_cost NUMERIC(18, 4) NOT NULL DEFAULT 0 CHECK (standard_unit_cost >= 0),
    is_active BOOLEAN NOT NULL DEFAULT TRUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- 4. Quantity-Based Stock Balances per (Warehouse, Item)
CREATE TABLE IF NOT EXISTS inventory_balances (
    warehouse_id UUID NOT NULL REFERENCES inventory_warehouses(id) ON DELETE RESTRICT,
    item_id UUID NOT NULL REFERENCES inventory_items(id) ON DELETE RESTRICT,
    quantity_on_hand NUMERIC(18, 4) NOT NULL DEFAULT 0 CHECK (quantity_on_hand >= 0),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (warehouse_id, item_id)
);

-- 5. Serialized Active Devices (ONT, Router, Switch, OLT Card) per SN & MAC
CREATE TABLE IF NOT EXISTS serialized_devices (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    item_id UUID NOT NULL REFERENCES inventory_items(id) ON DELETE RESTRICT,
    serial_number VARCHAR(64) NOT NULL UNIQUE,
    mac_address VARCHAR(17) UNIQUE,
    status VARCHAR(24) NOT NULL DEFAULT 'in_warehouse'
        CHECK (status IN (
            'in_warehouse',
            'reserved',
            'with_technician',
            'installed',
            'pulled_returned',
            'rma',
            'scrap'
        )),
    ownership VARCHAR(24) NOT NULL DEFAULT 'loaned'
        CHECK (ownership IN ('loaned', 'rented', 'purchased')),
    unit_cost NUMERIC(18, 4) NOT NULL DEFAULT 0 CHECK (unit_cost >= 0),
    current_warehouse_id UUID REFERENCES inventory_warehouses(id) ON DELETE RESTRICT,
    assigned_technician_id UUID REFERENCES users(id) ON DELETE RESTRICT,
    subscription_id UUID REFERENCES subscriptions(id) ON DELETE RESTRICT,
    notes TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_serialized_devices_subscription
    ON serialized_devices (subscription_id) WHERE subscription_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_serialized_devices_warehouse
    ON serialized_devices (current_warehouse_id, status);

-- 6. Immutable Serialized Device Location & Lifecycle History
CREATE TABLE IF NOT EXISTS serialized_device_history (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    device_id UUID NOT NULL REFERENCES serialized_devices(id) ON DELETE RESTRICT,
    from_status VARCHAR(24),
    to_status VARCHAR(24) NOT NULL,
    from_warehouse_id UUID REFERENCES inventory_warehouses(id) ON DELETE RESTRICT,
    to_warehouse_id UUID REFERENCES inventory_warehouses(id) ON DELETE RESTRICT,
    from_subscription_id UUID REFERENCES subscriptions(id) ON DELETE RESTRICT,
    to_subscription_id UUID REFERENCES subscriptions(id) ON DELETE RESTRICT,
    technician_id UUID REFERENCES users(id) ON DELETE RESTRICT,
    notes TEXT,
    actor_id UUID,
    trace_id VARCHAR(128) NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_serialized_device_history_device
    ON serialized_device_history (device_id, created_at ASC);

-- 7. Immutable Stock Ledger linked to ACC-01 Journal Entries
CREATE TABLE IF NOT EXISTS inventory_stock_ledger (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    item_id UUID NOT NULL REFERENCES inventory_items(id) ON DELETE RESTRICT,
    movement_kind VARCHAR(24) NOT NULL
        CHECK (movement_kind IN (
            'inbound',
            'transfer',
            'issue_to_tech',
            'consume',
            'return',
            'rma',
            'scrap',
            'adjustment'
        )),
    from_warehouse_id UUID REFERENCES inventory_warehouses(id) ON DELETE RESTRICT,
    to_warehouse_id UUID REFERENCES inventory_warehouses(id) ON DELETE RESTRICT,
    quantity NUMERIC(18, 4) NOT NULL CHECK (quantity > 0),
    unit_cost NUMERIC(18, 4) NOT NULL DEFAULT 0 CHECK (unit_cost >= 0),
    total_value NUMERIC(18, 4) NOT NULL DEFAULT 0 CHECK (total_value >= 0),
    serialized_device_id UUID REFERENCES serialized_devices(id) ON DELETE RESTRICT,
    subscription_id UUID REFERENCES subscriptions(id) ON DELETE RESTRICT,
    journal_entry_id UUID REFERENCES journal_entries(id) ON DELETE RESTRICT,
    notes TEXT,
    actor_id UUID,
    trace_id VARCHAR(128) NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_inventory_stock_ledger_item
    ON inventory_stock_ledger (item_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_inventory_stock_ledger_journal
    ON inventory_stock_ledger (journal_entry_id) WHERE journal_entry_id IS NOT NULL;

-- Append-only immutability triggers for inventory_stock_ledger and serialized_device_history
CREATE OR REPLACE FUNCTION prevent_inventory_ledger_mutation()
RETURNS TRIGGER AS $$
BEGIN
    RAISE EXCEPTION '% is append-only and cannot be modified or deleted', TG_TABLE_NAME;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS trg_inventory_stock_ledger_append_only ON inventory_stock_ledger;
CREATE TRIGGER trg_inventory_stock_ledger_append_only
    BEFORE UPDATE OR DELETE ON inventory_stock_ledger
    FOR EACH ROW
    EXECUTE FUNCTION prevent_inventory_ledger_mutation();

DROP TRIGGER IF EXISTS trg_serialized_device_history_append_only ON serialized_device_history;
CREATE TRIGGER trg_serialized_device_history_append_only
    BEFORE UPDATE OR DELETE ON serialized_device_history
    FOR EACH ROW
    EXECUTE FUNCTION prevent_inventory_ledger_mutation();

-- 8. Seed Inventory RBAC Permissions
INSERT INTO permissions (code, description) VALUES
    ('inventory:read', 'Read warehouses, stock balances, serialized CPE devices, and stock ledger'),
    ('inventory:write', 'Manage warehouses, receive/transfer/consume stock, and transition serialized CPE devices')
ON CONFLICT (code) DO NOTHING;

INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id FROM roles r, permissions p
WHERE r.slug IN ('super_admin', 'warehouse_procurement', 'field_technician', 'noc_engineer')
  AND p.code IN ('inventory:read', 'inventory:write')
ON CONFLICT DO NOTHING;

INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id FROM roles r, permissions p
WHERE r.slug IN ('finance_billing', 'finance_manager', 'sales_cs', 'auditor')
  AND p.code = 'inventory:read'
ON CONFLICT DO NOTHING;
